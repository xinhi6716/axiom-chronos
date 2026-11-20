use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

pub(crate) fn count_or_unknown<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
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

pub(crate) fn unknown_counts(value: &mut serde_json::Value) {
    for key in ["input_tokens", "cached_input_tokens", "uncached_input_tokens", "output_tokens", "usd"] {
        value[key] = serde_json::Value::Null;
    }
    value["usage_unknown"] = true.into();
    value["price"] = "unknown".into();
}
