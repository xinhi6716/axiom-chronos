use super::{gemini, price, scan::Call};
use serde::{
    ser::{SerializeMap, SerializeStruct},
    Serialize,
};
use serde_json::Value;
use std::collections::BTreeSet;

fn no_missing<const N: usize>(missing: &[bool; N]) -> bool {
    !missing.iter().any(|flag| *flag)
}

fn serialize_unknown<S: serde::Serializer, const N: usize>(
    missing: &[bool; N],
    names: [&str; N],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    names
        .into_iter()
        .zip(missing)
        .filter_map(|(name, missing)| missing.then_some(name))
        .collect::<Vec<_>>()
        .serialize(serializer)
}

fn serialize_codex_unknown<S: serde::Serializer>(
    missing: &[bool; 3],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize_unknown(missing, ["input", "cached_input", "output"], serializer)
}

#[derive(Default, Clone, Debug)]
pub struct Tally {
    pub calls: u64,
    pub input: u64,
    pub cache_write: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub output: u64,
    pub reasoning: Option<u64>,
    pub web_searches: u64,
    pub usd: Option<f64>,
    pub priced_usd: f64,
    pub unpriced_calls: u64,
    pub peak_context: u64,
    pub gap_rewrites: u64,
    pub gap_rewrite_tokens: u64,
    pub gap_rewrite_usd: f64,
    pub missing: [bool; 4],
    pub overflowed: BTreeSet<&'static str>,
}

impl Serialize for Tally {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_map(None)?;
        let mut unknown = Vec::new();
        let mut count = |row: &mut S::SerializeMap, name, value, missing| {
            let value = known_total(&self.overflowed, name, value);
            if value.is_none() || missing {
                unknown.push(name);
            }
            row.serialize_entry(name, &value)
        };
        row.serialize_entry("calls", &self.calls)?;
        count(&mut row, "input", self.input, self.missing[0])?;
        count(&mut row, "cache_write", self.cache_write, self.missing[2])?;
        count(&mut row, "cache_write_5m", self.cache_write_5m, false)?;
        count(&mut row, "cache_write_1h", self.cache_write_1h, false)?;
        count(&mut row, "cache_read", self.cache_read, self.missing[1])?;
        count(&mut row, "output", self.output, self.missing[3])?;
        row.serialize_entry("reasoning", &self.reasoning)?;
        count(&mut row, "web_searches", self.web_searches, false)?;
        row.serialize_entry("usd", &self.usd)?;
        row.serialize_entry("priced_usd", &self.priced_subtotal())?;
        row.serialize_entry("unpriced_calls", &self.unpriced_calls)?;
        count(&mut row, "peak_context", self.peak_context, false)?;
        row.serialize_entry("gap_rewrites", &self.gap_rewrites)?;
        count(
            &mut row,
            "gap_rewrite_tokens",
            self.gap_rewrite_tokens,
            false,
        )?;
        let gap_usd = known_total(&self.overflowed, "gap_rewrite_usd", self.gap_rewrite_usd);
        row.serialize_entry("gap_rewrite_usd", &gap_usd)?;
        if gap_usd.is_none() {
            unknown.push("gap_rewrite_usd");
        }
        if !unknown.is_empty() {
            row.serialize_entry("unknown", &unknown)?;
        }
        row.end()
    }
}

pub(super) fn known_total<T>(
    overflowed: &BTreeSet<&'static str>,
    field: &str,
    value: T,
) -> Option<T> {
    (!overflowed.contains(field)).then_some(value)
}

fn priced_subtotal(
    usd: Option<f64>,
    calls: u64,
    unpriced_calls: u64,
    priced_usd: f64,
) -> Option<f64> {
    (usd.is_some() || calls > unpriced_calls).then_some(priced_usd)
}

pub(super) fn add_count(
    total: &mut u64,
    count: u64,
    field: &'static str,
    overflowed: &mut BTreeSet<&'static str>,
) -> bool {
    match total.checked_add(count) {
        Some(sum) => {
            *total = sum;
            false
        }
        None => {
            *total = u64::MAX;
            overflowed.insert(field);
            true
        }
    }
}

pub(super) fn add_measurement(
    total: &mut f64,
    value: f64,
    field: &'static str,
    overflowed: &mut BTreeSet<&'static str>,
) {
    let sum = *total + value;
    if sum.is_finite() {
        *total = sum;
    } else {
        *total = f64::NAN;
        overflowed.insert(field);
    }
}

impl Tally {
    pub(super) fn priced_subtotal(&self) -> Option<f64> {
        priced_subtotal(self.usd, self.calls, self.unpriced_calls, self.priced_usd)
    }

    fn add_counts(&mut self, counts: [u64; 4]) {
        let fields = [
            ("input", &mut self.input),
            ("cache_read", &mut self.cache_read),
            ("cache_write", &mut self.cache_write),
            ("output", &mut self.output),
        ];
        for (i, (name, total)) in fields.into_iter().enumerate() {
            self.missing[i] |= add_count(total, counts[i], name, &mut self.overflowed);
        }
    }

    pub(super) fn add(&mut self, call: &Call) -> bool {
        let u = &call.usage;
        self.calls += 1;
        for (missing, reported) in self.missing.iter_mut().zip(call.reported) {
            *missing |= !reported;
        }
        self.add_counts([u.input, u.cache_read, u.cache_write, u.output]);
        let cache_write_5m = u.cache_write_5m();
        if let Some(value) = cache_write_5m {
            add_count(
                &mut self.cache_write_5m,
                value,
                "cache_write_5m",
                &mut self.overflowed,
            );
        } else {
            self.overflowed.insert("cache_write_5m");
        }
        add_count(
            &mut self.cache_write_1h,
            u.cache_write_1h,
            "cache_write_1h",
            &mut self.overflowed,
        );
        self.reasoning = None;
        add_count(
            &mut self.web_searches,
            u.web_searches,
            "web_searches",
            &mut self.overflowed,
        );
        match price::usd(&call.model, u) {
            Some(usd) => self.priced_usd += usd,
            None => self.unpriced_calls += 1,
        }
        self.usd = (self.unpriced_calls == 0).then_some(self.priced_usd);
        let new_peak = match u.checked_context() {
            Some(context) if context > self.peak_context => {
                self.peak_context = context;
                true
            }
            Some(_) => false,
            None => {
                self.peak_context = u64::MAX;
                self.overflowed.insert("peak_context")
            }
        };
        if call.gap_rewrite {
            self.gap_rewrites += 1;
            add_count(
                &mut self.gap_rewrite_tokens,
                u.cache_write,
                "gap_rewrite_tokens",
                &mut self.overflowed,
            );
            if let Some(usd) = price::cache_write_usd(&call.model, u) {
                add_measurement(
                    &mut self.gap_rewrite_usd,
                    usd,
                    "gap_rewrite_usd",
                    &mut self.overflowed,
                );
            } else {
                self.overflowed.insert("gap_rewrite_usd");
            }
        }
        new_peak
    }

    pub(super) fn add_gemini(&mut self, counts: [Option<u64>; 4]) {
        let [input, cached, output, reasoning] = counts;
        self.reasoning = if self.calls == 0 {
            reasoning
        } else {
            self.reasoning
                .zip(reasoning)
                .and_then(|(sum, count)| sum.checked_add(count))
        };
        self.calls += 1;
        self.unpriced_calls += 1;
        self.usd = None;
        self.add_counts([
            input.unwrap_or(0),
            cached.unwrap_or(0),
            0,
            output.unwrap_or(0),
        ]);
        self.peak_context = self.peak_context.max(input.unwrap_or(0));
        self.missing[0] |= input.is_none();
        self.missing[1] |= cached.is_none();
        self.missing[3] |= output.is_none();
    }
}

#[derive(Serialize, Debug)]
pub struct AgentRow {
    pub agent_type: String,
    pub model: String,
    #[serde(flatten)]
    pub tally: Tally,
}

#[derive(Serialize, Debug)]
pub struct Instance {
    pub id: String,
    pub agent_type: String,
    pub description: Option<String>,
    pub peak_model: String,
    pub compactions: u64,
    #[serde(flatten)]
    pub tally: Tally,
}

#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
pub struct CodexTokens {
    pub input: u64,
    pub cached_input: u64,
    pub output: u64,
    pub reasoning_output: u64,
    pub total: u64,
    #[serde(
        rename = "unknown",
        skip_serializing_if = "no_missing",
        serialize_with = "serialize_codex_unknown"
    )]
    pub missing: [bool; 3],
}
impl CodexTokens {
    pub(super) fn from_report(usage: &Value) -> Option<Self> {
        usage.as_object()?;
        let n = |key: &str| usage[key].as_u64().unwrap_or(0);
        Some(Self {
            input: n("inputTokens"),
            cached_input: n("cachedInputTokens"),
            output: n("outputTokens"),
            reasoning_output: n("reasoningOutputTokens"),
            total: n("totalTokens"),
            missing: ["inputTokens", "cachedInputTokens", "outputTokens"]
                .map(|key| usage[key].as_u64().is_none()),
        })
    }
}

#[derive(Debug)]
pub struct CodexRow {
    pub model: String,
    pub runs: u64,
    pub tokens: CodexTokens,
    pub(super) overflowed: BTreeSet<&'static str>,
}

impl CodexRow {
    pub(super) fn new(model: String) -> Self {
        Self {
            model,
            runs: 0,
            tokens: CodexTokens::default(),
            overflowed: BTreeSet::new(),
        }
    }

    pub(super) fn add(&mut self, tokens: CodexTokens) {
        self.runs += 1;
        let fields = [
            ("input", &mut self.tokens.input, tokens.input),
            (
                "cached_input",
                &mut self.tokens.cached_input,
                tokens.cached_input,
            ),
            ("output", &mut self.tokens.output, tokens.output),
            (
                "reasoning_output",
                &mut self.tokens.reasoning_output,
                tokens.reasoning_output,
            ),
            ("total", &mut self.tokens.total, tokens.total),
        ];
        for (i, (field, total, value)) in fields.into_iter().enumerate() {
            let overflowed = add_count(total, value, field, &mut self.overflowed);
            if let Some(missing) = self.tokens.missing.get_mut(i) {
                *missing |= overflowed || tokens.missing[i];
            }
        }
    }
}

impl Serialize for CodexRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_map(None)?;
        row.serialize_entry("model", &self.model)?;
        row.serialize_entry("runs", &self.runs)?;
        let fields = [
            ("input", self.tokens.input),
            ("cached_input", self.tokens.cached_input),
            ("output", self.tokens.output),
            ("reasoning_output", self.tokens.reasoning_output),
            ("total", self.tokens.total),
        ];
        let mut unknown = Vec::new();
        for (i, (name, value)) in fields.into_iter().enumerate() {
            let value = known_total(&self.overflowed, name, value);
            if value.is_none() || self.tokens.missing.get(i) == Some(&true) {
                unknown.push(name);
            }
            row.serialize_entry(name, &value)?;
        }
        if !unknown.is_empty() {
            row.serialize_entry("unknown", &unknown)?;
        }
        row.end()
    }
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Warning {
    ContextHigh {
        agent_type: String,
        instance: String,
        model: String,
        peak_context: u64,
    },
    CacheRewritesAfterGap {
        agent_type: String,
        instance: String,
        count: u64,
        tokens: u64,
        usd: f64,
    },
    LargeFileRead {
        agent_type: String,
        instance: String,
        path: String,
        reads: u64,
        largest_bytes: u64,
    },
    CopiedHistoryNotSeparable {
        file: String,
        zeroed_calls: u64,
    },
}

impl Warning {
    pub(super) fn severity(&self) -> (u8, u64) {
        match self {
            Self::ContextHigh { peak_context, .. } => (3, *peak_context),
            Self::CacheRewritesAfterGap { tokens, .. } => (2, *tokens),
            Self::LargeFileRead { largest_bytes, .. } => (1, *largest_bytes),
            Self::CopiedHistoryNotSeparable { zeroed_calls, .. } => (0, *zeroed_calls),
        }
    }
}

#[derive(Serialize, Debug)]
pub struct Thresholds {
    pub context_warn: u64,
    pub large_cache_write: u64,
    pub cache_gap_seconds: i64,
    pub large_read_bytes: u64,
}

#[derive(Serialize, Debug)]
pub struct Prices {
    pub as_of: &'static str,
    pub source: &'static str,
}

#[derive(Serialize, Debug)]
pub struct Ledger {
    pub session: String,
    pub cwd: Option<String>,
    pub source: &'static str,
    pub subagent_files: u64,
    pub output_tokens_partial: bool,
    pub totals: Tally,
    pub by_agent: Vec<AgentRow>,
    pub instances: Vec<Instance>,
    pub codex: Vec<CodexRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gemini: Vec<gemini::ModelUsage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gemini_unreadable: Vec<String>,
    #[serde(skip)]
    pub codex_missing_models: Vec<String>,
    pub codex_runs_without_usage: u64,
    pub warnings: Vec<Warning>,
    pub copied_calls: u64,
    pub compactions: u64,
    pub skipped_lines: u64,
    pub claude_code_usd: Option<f64>,
    pub prices: Prices,
    pub thresholds: Thresholds,
}

#[derive(Serialize, Debug)]
pub struct PeriodRun {
    pub session: String,
    pub cwd: Option<String>,
    pub skill: Option<String>,
    pub first_ms: Option<i64>,
    pub last_ms: Option<i64>,
    pub ledger: Ledger,
}

#[derive(Debug, Clone)]
pub struct RunCost {
    pub session: String,
    pub skill: Option<String>,
    pub last_ms: Option<i64>,
    pub calls: u64,
    pub usd: Option<f64>,
    pub priced_usd: f64,
    pub unpriced_calls: u64,
}

impl Serialize for RunCost {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_struct("RunCost", 7)?;
        let subtotal = priced_subtotal(self.usd, self.calls, self.unpriced_calls, self.priced_usd);
        row.serialize_field("session", &self.session)?;
        row.serialize_field("skill", &self.skill)?;
        row.serialize_field("last_ms", &self.last_ms)?;
        row.serialize_field("calls", &self.calls)?;
        row.serialize_field("usd", &self.usd)?;
        row.serialize_field("priced_usd", &subtotal)?;
        row.serialize_field("unpriced_calls", &self.unpriced_calls)?;
        row.end()
    }
}

#[derive(Serialize, Debug)]
pub struct Period {
    pub start_ms: i64,
    pub end_ms: i64,
    pub runs: Vec<PeriodRun>,
    pub history: Vec<RunCost>,
    pub undated_calls: u64,
    pub skipped_lines: u64,
}
