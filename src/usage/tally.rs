use super::{gemini, price, scan::Call};
use serde::Serialize;
use serde_json::Value;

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

fn serialize_tally_unknown<S: serde::Serializer>(
    missing: &[bool; 4],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let [input, cache_read, cache_write, output] = *missing;
    serialize_unknown(
        &[input, cache_write, cache_read, output],
        ["input", "cache_write", "cache_read", "output"],
        serializer,
    )
}

fn serialize_codex_unknown<S: serde::Serializer>(
    missing: &[bool; 3],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serialize_unknown(missing, ["input", "cached_input", "output"], serializer)
}

#[derive(Serialize, Default, Clone, Debug)]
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
    #[serde(
        rename = "unknown",
        skip_serializing_if = "no_missing",
        serialize_with = "serialize_tally_unknown"
    )]
    pub missing: [bool; 4],
}
impl Tally {
    pub(super) fn add(&mut self, call: &Call) {
        let u = &call.usage;
        self.calls += 1;
        for (missing, reported) in self.missing.iter_mut().zip(call.reported) {
            *missing |= !reported;
        }
        self.input += u.input;
        self.cache_write += u.cache_write;
        self.cache_write_5m += u.cache_write_5m();
        self.cache_write_1h += u.cache_write_1h;
        self.cache_read += u.cache_read;
        self.output += u.output;
        self.reasoning = None;
        self.web_searches += u.web_searches;
        match price::usd(&call.model, u) {
            Some(usd) => self.priced_usd += usd,
            None => self.unpriced_calls += 1,
        }
        self.usd = (self.unpriced_calls == 0).then_some(self.priced_usd);
        self.peak_context = self.peak_context.max(u.context());
        if call.gap_rewrite {
            self.gap_rewrites += 1;
            self.gap_rewrite_tokens += u.cache_write;
            self.gap_rewrite_usd += price::cache_write_usd(&call.model, u).unwrap_or(0.0);
        }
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
        self.input += input.unwrap_or(0);
        self.cache_read += cached.unwrap_or(0);
        self.output += output.unwrap_or(0);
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

#[derive(Serialize, Debug)]
pub struct CodexRow {
    pub model: String,
    pub runs: u64,
    #[serde(flatten)]
    pub tokens: CodexTokens,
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

#[derive(Serialize, Debug, Clone)]
pub struct RunCost {
    pub session: String,
    pub skill: Option<String>,
    pub last_ms: Option<i64>,
    pub calls: u64,
    pub usd: Option<f64>,
    pub priced_usd: f64,
    pub unpriced_calls: u64,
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
