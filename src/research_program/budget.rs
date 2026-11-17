use crate::base::{atomic_write, now_iso, Failure, Res};
use crate::research_program::history::{ProviderSpend, RunSummary};
use crate::seams::{sha256_hex, ApprovalRequest, Decision, PersonApproval};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RaiseReceipt {
    pub run_id: String,
    pub from_usd: f64,
    pub to_usd: f64,
    pub digest: String,
    pub approved_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BudgetState {
    pub run_id: String,
    pub initial_cap_usd: f64,
    pub spent: BTreeMap<String, MemberSpend>,
    #[serde(default)]
    pub receipts: Vec<UsageReceipt>,
    pub raises: Vec<RaiseReceipt>,
}

#[derive(Debug)]
pub struct Budget {
    path: PathBuf,
    state: BudgetState,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(into = "serde_json::Value")]
pub struct MemberSpend {
    #[serde(flatten)]
    pub totals: ProviderSpend,
    #[serde(default)]
    #[serde(deserialize_with = "count_or_unknown")]
    pub input_tokens: u64,
    #[serde(default)]
    #[serde(deserialize_with = "count_or_unknown")]
    pub cached_input_tokens: u64,
    #[serde(default)]
    #[serde(deserialize_with = "count_or_unknown")]
    pub uncached_input_tokens: u64,
    #[serde(default)]
    #[serde(deserialize_with = "count_or_unknown")]
    pub output_tokens: u64,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub usage_unknown: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(into = "serde_json::Value")]
pub struct UsageReceipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    pub model: String,
    #[serde(deserialize_with = "count_or_unknown")]
    pub input_tokens: u64,
    #[serde(deserialize_with = "count_or_unknown")]
    pub cached_input_tokens: u64,
    #[serde(deserialize_with = "count_or_unknown")]
    pub uncached_input_tokens: u64,
    #[serde(deserialize_with = "count_or_unknown")]
    pub output_tokens: u64,
    pub usd: Option<f64>,
    pub unpriced_tokens: u64,
    #[serde(default)]
    pub usage_unknown: bool,
    #[serde(default)]
    pub detail: Option<String>,
}
impl UsageReceipt {
    pub fn new(model: &str, input: u64, cached: u64, output: u64) -> Self {
        let cached = cached.min(input);
        let usd = crate::usage::price::council_usd(model, input, cached, output);
        Self { usage_unknown: false, detail: None, id: None, member: None, model: model.into(), input_tokens: input, cached_input_tokens: cached,
            uncached_input_tokens: input - cached, output_tokens: output, usd,
            unpriced_tokens: if usd.is_none() {input.saturating_add(output)} else {0} }
    }
    pub fn from_value(value: &serde_json::Value) -> Res<Self> {
        serde_json::from_value(value.clone()).map_err(|e| Failure::new("json", e.to_string()))
    }
    /// Read provider envelopes, not the member's structured answer. Streamed Claude
    /// assistant messages are individual billed calls; the result usage is their sum.
    pub fn from_raw(raw: Option<&str>, model: &str, tokens: u64) -> Self {
        use serde_json::Value;
        let values: Vec<Value> = raw.unwrap_or("").lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
        let parsed: Option<Value> = raw.and_then(|raw| serde_json::from_str(raw).ok());
        let values = parsed.as_ref().map(std::slice::from_ref).unwrap_or(&values);
        let mut actual_model = model.to_owned();
        let mut calls = BTreeMap::<String, (u64, u64, u64)>::new();
        let mut fallback = None;
        let mut claude_calls = BTreeMap::<String, (String, crate::usage::price::CallUsage)>::new();
        fn usage(value: &Value) -> Option<&Value> {
            value.get("usage").or_else(|| value.get("usageMetadata"))
                .or_else(|| value.get("message").and_then(usage))
                .or_else(|| value.get("result").filter(|v| v.is_object()).and_then(usage))
        }
        for value in values {
            if let Some(m) = value["model"].as_str().or_else(|| value["message"]["model"].as_str()) { actual_model = m.into(); }
            let Some(u) = usage(value).filter(|u| u.is_object()) else { continue; };
            if actual_model.starts_with("claude-") && (value["type"] == "assistant" || claude_calls.is_empty()) {
                if let Some(usage) = crate::usage::call_usage(u) {
                    let id = value["message"]["id"].as_str().unwrap_or("result").to_owned();
                    let call = claude_calls.entry(id).or_insert_with(|| (actual_model.clone(), Default::default()));
                    call.1.merge(&usage);
                }
            }
            let count = |keys: &[&str]| keys.iter().find_map(|key| u[*key].as_u64());
            if count(&["input_tokens", "inputTokens", "promptTokenCount", "output_tokens", "outputTokens", "candidatesTokenCount"]).is_none() { continue; }
            let n = |keys: &[&str]| count(keys).unwrap_or(0);
            let cached = n(&["cached_input_tokens", "cache_read_input_tokens", "cache_read_tokens", "cachedInputTokens", "cachedContentTokenCount"]);
            let mut input = n(&["input_tokens", "inputTokens", "promptTokenCount"]);
            if actual_model.starts_with("claude-") { input += cached + n(&["cache_creation_input_tokens"]); }
            let output = n(&["output_tokens", "outputTokens", "candidatesTokenCount"]);
            if value["type"] == "assistant" {
                let id = value["message"]["id"].as_str().unwrap_or("anonymous").to_owned();
                let counts = calls.entry(id).or_default();
                counts.0 = counts.0.max(input); counts.1 = counts.1.max(cached); counts.2 = counts.2.max(output);
            } else { fallback = Some((input, cached, output)); }
        }
        let mut counts = if calls.is_empty() { fallback.unwrap_or((tokens, 0, 0)) }
            else { calls.values().fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2)) };
        let extra_output = fallback.map_or(0, |(_, _, output)| output.saturating_sub(counts.2));
        counts.2 += extra_output;
        let mut receipt = Self::new(&actual_model, counts.0, counts.1, counts.2);
        receipt.usage_unknown = calls.is_empty() && fallback.is_none() && tokens == 0;
        if receipt.usage_unknown { receipt.usd = None; }
        receipt.detail = parsed.as_ref().and_then(|v| v["evidence_access_unavailable"].as_str()).map(str::to_owned);
        if !claude_calls.is_empty() {
            receipt.usd = claude_calls.values().try_fold(0.0, |sum, (model, usage)|
                crate::usage::price::usd(model, usage).map(|usd| sum + usd));
            if extra_output > 0 {
                receipt.usd = receipt.usd.and_then(|cost| crate::usage::price::usd(&actual_model,
                    &crate::usage::price::CallUsage { output: extra_output, ..Default::default() }).map(|extra| cost + extra));
            }
            receipt.unpriced_tokens = if receipt.usd.is_none() { counts.0.saturating_add(counts.2) } else { 0 };
        }
        receipt
    }
}

fn count_or_unknown<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(Option::<u64>::deserialize(d)?.unwrap_or_default())
}

impl From<UsageReceipt> for serde_json::Value {
    fn from(r: UsageReceipt) -> Self {
        let mut value = serde_json::json!({"model":r.model, "input_tokens":r.input_tokens,
            "cached_input_tokens":r.cached_input_tokens, "uncached_input_tokens":r.uncached_input_tokens,
            "output_tokens":r.output_tokens, "usd":r.usd, "unpriced_tokens":r.unpriced_tokens});
        if let Some(id) = r.id { value["id"] = id.into(); }
        if let Some(member) = r.member { value["member"] = member.into(); }
        if let Some(detail) = r.detail { value["detail"] = detail.into(); }
        if r.usage_unknown { unknown_counts(&mut value); }
        value
    }
}
impl From<MemberSpend> for serde_json::Value {
    fn from(s: MemberSpend) -> Self {
        let mut value = serde_json::to_value(s.totals).unwrap();
        value["input_tokens"] = s.input_tokens.into();
        value["cached_input_tokens"] = s.cached_input_tokens.into();
        value["uncached_input_tokens"] = s.uncached_input_tokens.into();
        value["output_tokens"] = s.output_tokens.into();
        value["models"] = serde_json::json!(s.models);
        if s.usage_unknown { unknown_counts(&mut value); }
        value
    }
}
fn unknown_counts(value: &mut serde_json::Value) {
    for key in ["input_tokens", "cached_input_tokens", "uncached_input_tokens", "output_tokens", "usd"] {
        value[key] = serde_json::Value::Null;
    }
    value["usage_unknown"] = true.into();
    value["price"] = "unknown".into();
}

fn lock(path: &Path) -> Res<File> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).map_err(|e| Failure::new("io", e.to_string()))?; }
    let file = OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(path.with_extension("lock")).map_err(|e| Failure::new("io", e.to_string()))?;
    file.lock().map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(file)
}

pub fn record_turn(store: &Path, provider: &str, receipt: &UsageReceipt, call: &str) -> Res<()> {
    use crate::{engine::{budgets::Role, kinds}, orch::events};
    let run_id = store.file_name().ok_or_else(|| Failure::new("invalid_argument", "store has no name"))?.to_string_lossy();
    Budget::open(&super::program_dir(store).join("budget.json"), &run_id, 0.0)?.charge_turn(provider, receipt)?;
    let mut data = serde_json::to_value(receipt).map_err(|e| Failure::new("json", e.to_string()))?;
    data["role"] = serde_json::json!(Role::CouncilMember.name());
    data["call"] = serde_json::json!(call);
    data["member"] = serde_json::json!(provider);
    let result = events::append_if(store, kinds::ROLE_SPEND, None, None, data, |events| {
        if receipt.id.as_ref().is_some_and(|id| events.iter().any(|e| e.kind == kinds::ROLE_SPEND && e.data["id"] == *id)) {
            Err(Failure::new("already_recorded", "usage receipt already recorded"))
        } else { Ok(()) }
    });
    if let Err(e) = result { if e.kind != "already_recorded" { return Err(e); } }
    Ok(())
}

/// Import saved council turns without charging a cached answer twice. Argon's
/// engine event is emitted by council itself; all members share this program ledger.
pub fn record_council(store: &Path, path: &Path, call: &str) -> Res<()> {
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).map_err(|e| Failure::new("io", e.to_string()))?)
        .map_err(|e| Failure::new("json", e.to_string()))?;
    let run_id = store.file_name().ok_or_else(|| Failure::new("invalid_argument", "store has no name"))?.to_string_lossy();
    for round in saved["rounds"].as_array().into_iter().flatten() {
        for turn in round["turns"].as_array().into_iter().flatten() {
            if turn.get("model").is_none() { continue; }
            let mut receipt = UsageReceipt::from_value(turn)?;
            receipt.id = Some(format!("council:{}:{}:{}:{}", saved["key"], round["phase"], round["n"], turn["member"]));
            let member = turn["member"].as_str().unwrap_or("council");
            if member == "argon" {
                Budget::open(&super::program_dir(store).join("budget.json"), &run_id, 0.0)?.charge_turn(member, &receipt)?;
            } else {
                record_turn(store, member, &receipt, call)?;
            }
        }
    }
    Ok(())
}

fn digest(run_id: &str, to_usd: f64) -> String {
    sha256_hex(format!("{run_id}\0{to_usd}").as_bytes())
}

fn persist(path: &Path, state: &BudgetState) -> Res<()> {
    let bytes =
        serde_json::to_vec_pretty(state).map_err(|e| Failure::new("json", e.to_string()))?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| Failure::new("io", format!("{}: {e}", parent.display())))?;
    }
    atomic_write(path, &bytes).map_err(|e| Failure::new("io", format!("{}: {e}", path.display())))
}

impl Budget {
    pub fn open(path: &Path, run_id: &str, initial_cap_usd: f64) -> Res<Self> {
        let _lock = lock(path)?;
        let state = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<BudgetState>(&bytes)
                .map_err(|e| Failure::new("json", e.to_string()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !initial_cap_usd.is_finite() || initial_cap_usd < 0.0 {
                    return Err(Failure::new(
                        "invalid_argument",
                        "initial cap must be finite and nonnegative",
                    ));
                }
                let state = BudgetState {
                    run_id: run_id.to_owned(),
                    initial_cap_usd,
                    spent: BTreeMap::new(),
                    raises: Vec::new(),
                    receipts: Vec::new(),
                };
                persist(path, &state)?;
                state
            }
            Err(e) => return Err(Failure::new("io", format!("{}: {e}", path.display()))),
        };
        if state.run_id != run_id {
            return Err(Failure::new(
                "budget_mismatch",
                "budget belongs to a different run",
            ));
        }
        Ok(Self {
            path: path.to_owned(),
            state,
        })
    }

    pub fn refresh(&mut self) -> Res<()> {
        let state: BudgetState = serde_json::from_slice(&fs::read(&self.path).map_err(|e| Failure::new("io", e.to_string()))?)
            .map_err(|e| Failure::new("json", e.to_string()))?;
        if state.run_id != self.state.run_id {
            return Err(Failure::new("budget_mismatch", "budget belongs to a different run"));
        }
        self.state = state;
        Ok(())
    }

    pub fn charge_turn(&mut self, provider: &str, receipt: &UsageReceipt) -> Res<bool> {
        let _lock = lock(&self.path)?;
        self.refresh()?;
        let mut next = self.state.clone();
        if receipt.id.as_ref().is_some_and(|id| next.receipts.iter().any(|r| r.id.as_ref() == Some(id))) {
            return Ok(false);
        }
        let spend = next.spent.entry(provider.to_owned()).or_default();
        spend.usage_unknown |= receipt.usage_unknown;
        let add = |a: u64, b: u64| a.checked_add(b).ok_or_else(|| Failure::new("invalid_argument", "token count overflow"));
        let tokens = add(receipt.input_tokens, receipt.output_tokens)?;
        match receipt.usd {
            Some(usd) if usd.is_finite() && usd >= 0.0 => {
                spend.totals.usd += usd;
                if !spend.totals.usd.is_finite() { return Err(Failure::new("invalid_argument", "charge overflow")); }
                spend.totals.priced_tokens = add(spend.totals.priced_tokens, tokens)?;
            }
            None => spend.totals.unpriced_tokens = add(spend.totals.unpriced_tokens, tokens)?,
            _ => return Err(Failure::new("invalid_argument", "invalid spend")),
        }
        spend.input_tokens = add(spend.input_tokens, receipt.input_tokens)?;
        spend.cached_input_tokens = add(spend.cached_input_tokens, receipt.cached_input_tokens)?;
        spend.uncached_input_tokens = add(spend.uncached_input_tokens, receipt.uncached_input_tokens)?;
        spend.output_tokens = add(spend.output_tokens, receipt.output_tokens)?;
        if !spend.models.contains(&receipt.model) { spend.models.push(receipt.model.clone()); }
        let mut receipt = receipt.clone();
        receipt.member = Some(provider.into());
        next.receipts.push(receipt);
        persist(&self.path, &next)?;
        self.state = next;
        Ok(true)
    }

    pub fn cap_usd(&self) -> f64 {
        self.state
            .raises
            .iter()
            .rev()
            .find(|receipt| {
                receipt.run_id == self.state.run_id
                    && receipt.digest == digest(&receipt.run_id, receipt.to_usd)
            })
            .map_or(self.state.initial_cap_usd, |receipt| receipt.to_usd)
    }
    pub fn priced_spent(&self) -> f64 {
        self.state.spent.values().map(|spend| spend.totals.usd).sum()
    }
    pub fn remaining_usd(&self) -> f64 {
        (self.cap_usd() - self.priced_spent()).max(0.0)
    }
    pub fn allows(&self, estimate_usd: f64) -> bool {
        estimate_usd.is_finite()
            && estimate_usd >= 0.0
            && self.priced_spent() + estimate_usd <= self.cap_usd()
    }
    pub fn exceeded(&self) -> bool {
        self.priced_spent() > self.cap_usd()
    }

    pub fn charge(&mut self, provider: &str, usd: Option<f64>, tokens: u64) -> Res<()> {
        self.charge_total(provider, usd, Some(tokens))
    }

    pub(crate) fn charge_total(&mut self, provider: &str, usd: Option<f64>, tokens: Option<u64>) -> Res<()> {
        if usd.is_some_and(|usd| !usd.is_finite() || usd < 0.0) {
            return Err(Failure::new(
                "invalid_argument",
                "charge must be finite and nonnegative",
            ));
        }
        let _lock = lock(&self.path)?;
        self.refresh()?;
        let mut next = self.state.clone();
        let member = next.spent.entry(provider.to_owned()).or_default();
        member.usage_unknown |= tokens.is_none();
        let spend = &mut member.totals;
        let tokens = tokens.unwrap_or_default();
        match usd {
            Some(usd) => {
                spend.usd += usd;
                spend.priced_tokens = spend
                    .priced_tokens
                    .checked_add(tokens)
                    .ok_or_else(|| Failure::new("invalid_argument", "token count overflow"))?;
            }
            None => {
                spend.unpriced_tokens = spend
                    .unpriced_tokens
                    .checked_add(tokens)
                    .ok_or_else(|| Failure::new("invalid_argument", "token count overflow"))?
            }
        }
        if !spend.usd.is_finite() {
            return Err(Failure::new("invalid_argument", "charge overflow"));
        }
        persist(&self.path, &next)?;
        self.state = next;
        Ok(())
    }

    pub fn raise(
        &mut self,
        to_usd: f64,
        approval: &dyn PersonApproval,
    ) -> Res<Option<RaiseReceipt>> {
        let _lock = lock(&self.path)?;
        self.refresh()?;
        let from_usd = self.cap_usd();
        if !to_usd.is_finite() || to_usd <= from_usd || to_usd > 1000.0 {
            return Err(Failure::new(
                "invalid_argument",
                "new cap must exceed the current cap and be at most $1000",
            ));
        }
        let digest = digest(&self.state.run_id, to_usd);
        let request = ApprovalRequest {
            subject: format!("research:{}", self.state.run_id),
            action: "raise_budget".into(),
            summary: format!("Raise research budget from ${from_usd:.2} to ${to_usd:.2}"),
            digest: digest.clone(),
        };
        if approval.decide(&request) == Decision::Denied {
            return Ok(None);
        }
        let receipt = RaiseReceipt {
            run_id: self.state.run_id.clone(),
            from_usd,
            to_usd,
            digest,
            approved_at: now_iso(),
        };
        let mut next = self.state.clone();
        next.raises.push(receipt.clone());
        persist(&self.path, &next)?;
        self.state = next;
        Ok(Some(receipt))
    }

    pub fn summary(&self, program_type: &str, models: &[String], completed: bool) -> RunSummary {
        let mut models = models.to_vec();
        models.sort();
        RunSummary {
            run_id: self.state.run_id.clone(),
            program_type: program_type.to_owned(),
            models,
            per_provider: self.state.spent.iter().map(|(name, spend)| (name.clone(), spend.totals.clone())).collect(),
            completed,
            at: now_iso(),
        }
    }
}

/// Add the council's per-round Argon calls to a program model list.
pub fn council_models(models: &mut Vec<String>, home: &Path) -> Res<()> {
    let setting = crate::council::settings::parse_argon_every_round(
        crate::council::budgets::env_value(crate::council::settings::ARGON_EVERY_ROUND_ENV),
    )?.map_or_else(|| crate::council::settings::load(home).map(|s| s.argon_every_round), Ok)?;
    if setting {
        let rounds = crate::council::Budgets::from_env()?.rounds;
        for _ in 0..rounds {
            models.extend(["argon".to_owned(), "argon".to_owned(), "argon".to_owned()]);
        }
    }
    Ok(())
}

pub fn estimate_line(estimate: &crate::research_program::history::Estimate, models: &[String]) -> String {
    let mut line = estimate.line();
    if models.iter().any(|model| model.eq_ignore_ascii_case("argon")) {
        line.push_str("; Argon spend lands in the Argon pool");
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_stream_usage_is_read_from_the_result_envelope() {
        let raw = serde_json::json!({"event":"result", "result":{"usage":{
            "input_tokens":17414, "cache_read_tokens":13108, "output_tokens":169,
            "thinking_tokens":136, "total_tokens":17583}}}).to_string();
        let r = UsageReceipt::from_raw(Some(&raw), crate::council::ARGON_MODEL, 17583);
        assert_eq!((r.input_tokens, r.cached_input_tokens, r.output_tokens), (17414, 13108, 169));
        assert_eq!(r.usd, crate::usage::price::council_usd(crate::council::ARGON_MODEL, 17414, 13108, 169));
    }

    #[test]
    fn repeated_stream_usage_keeps_cache_write_prices() {
        let message = serde_json::json!({"type":"assistant","message":{"id":"same",
            "model":"claude-fable-5-2","usage":{"input_tokens":1000,
            "cache_read_input_tokens":2000,"cache_creation_input_tokens":4000,"output_tokens":500}}});
        let raw = format!("{message}\n{message}\n{message}");
        let receipt = UsageReceipt::from_raw(Some(&raw), "claude-fable-5-2", 7500);
        assert_eq!((receipt.input_tokens, receipt.cached_input_tokens, receipt.output_tokens), (7000, 2000, 500));
        assert!((receipt.usd.unwrap() - 0.0684).abs() < 1e-12);
    }

    #[test]
    fn recovered_council_receipt_is_charged_and_recorded_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("run");
        let path = super::super::program_dir(&store).join("budget.json");
        let mut receipt = UsageReceipt::new("gpt-6-astra", 100, 20, 10);
        receipt.id = Some("council-key:A:2:astra".into());
        Budget::open(&path, "run", 0.0).unwrap().charge_turn("astra", &receipt).unwrap();
        record_turn(&store, "astra", &receipt, "program").unwrap();
        record_turn(&store, "astra", &receipt, "program").unwrap();
        let budget = Budget::open(&path, "run", 0.0).unwrap();
        assert_eq!(budget.summary("research", &[], true).per_provider["astra"].priced_tokens, 110);
        assert_eq!(crate::orch::events::read_events(&store, 0).unwrap().len(), 1);
    }
}
