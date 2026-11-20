use super::{tally::known_total, Instance, Ledger, Tally, Warning};
use crate::base::comma;
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, fmt::Write};

const INSTANCE_LINES: usize = 10;
const WARNING_LINES: usize = 15;

#[derive(Serialize)]
struct AttemptTotals {
    #[serde(serialize_with = "token_total")]
    input_cached: Option<u128>,
    #[serde(serialize_with = "token_total")]
    input_uncached: Option<u128>,
    #[serde(serialize_with = "token_total")]
    output: Option<u128>,
    usd: Option<f64>,
    known_usd: Option<f64>,
    unknown_count: usize,
}

impl Default for AttemptTotals {
    fn default() -> Self {
        Self {
            input_cached: Some(0),
            input_uncached: Some(0),
            output: Some(0),
            usd: None,
            known_usd: None,
            unknown_count: 0,
        }
    }
}

fn token_total<S: Serializer>(total: &Option<u128>, serializer: S) -> Result<S::Ok, S::Error> {
    match total {
        Some(n) => match u64::try_from(*n) {
            Ok(n) => serializer.serialize_u64(n),
            Err(_) => serializer.collect_str(n),
        },
        None => serializer.serialize_none(),
    }
}

impl AttemptTotals {
    fn add(
        &mut self,
        cached: Option<u64>,
        uncached: Option<u64>,
        output: Option<u64>,
        usd: Option<f64>,
    ) -> bool {
        for (total, value) in [
            (&mut self.input_cached, cached),
            (&mut self.input_uncached, uncached),
            (&mut self.output, output),
        ] {
            *total = total.zip(value).map(|(sum, count)| sum + u128::from(count));
        }
        if let Some(usd) = usd {
            self.known_usd = Some(self.known_usd.unwrap_or_default() + usd);
        }
        let unknown = cached.is_none() || uncached.is_none() || output.is_none() || usd.is_none();
        self.unknown_count += usize::from(unknown);
        self.usd = if self.unknown_count == 0 {
            self.known_usd
        } else {
            None
        };
        unknown
    }
}

type MeteredAttempt<'a> = (
    &'a str,
    &'a str,
    Option<&'a str>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<f64>,
);
type ModelTotals<'a> = BTreeMap<&'a str, BTreeMap<&'a str, AttemptTotals>>;

impl Ledger {
    pub(crate) fn attempt_summary<'a>(
        attempts: impl IntoIterator<Item = MeteredAttempt<'a>>,
    ) -> Value {
        let mut by_provider = BTreeMap::<&str, AttemptTotals>::new();
        let mut by_model = ModelTotals::new();
        let mut by_verified_module = BTreeMap::<&str, ModelTotals<'_>>::new();
        let mut unknown_usage = Vec::new();
        for (id, model, module, cached, uncached, output, usd) in attempts {
            let provider = if model.starts_with("claude-") {
                "claude"
            } else if model.starts_with("gpt-") || model == "o3" || model.starts_with("o3-") {
                "codex"
            } else if model.starts_with("gemini-") {
                "gemini"
            } else {
                "unknown"
            };
            if by_provider
                .entry(provider)
                .or_default()
                .add(cached, uncached, output, usd)
            {
                unknown_usage.push(id);
            }
            by_model
                .entry(provider)
                .or_default()
                .entry(model)
                .or_default()
                .add(cached, uncached, output, usd);
            if let Some(module) = module {
                by_verified_module
                    .entry(module)
                    .or_default()
                    .entry(provider)
                    .or_default()
                    .entry(model)
                    .or_default()
                    .add(cached, uncached, output, usd);
            }
        }
        json!({
            "by_provider": by_provider,
            "by_model": by_model,
            "by_verified_module": by_verified_module,
            "unknown_usage": unknown_usage,
        })
    }
}

fn dollars(usd: Option<f64>) -> String {
    usd.map_or_else(|| "unpriced".to_owned(), |v| format!("${v:.2}"))
}

fn count(overflowed: &BTreeSet<&'static str>, field: &str, value: u64) -> String {
    known_total(overflowed, field, value).map_or_else(|| "unknown".to_owned(), comma)
}

fn row(out: &mut String, agent: &str, model: &str, t: &Tally) {
    let tokens = |field, value| count(&t.overflowed, field, value);
    let _ = writeln!(
        out,
        "{agent:<26} {model:<20} {:>6} {:>10} {:>13} {:>13} {:>14} {:>11} {:>10} {:>10} {:>5}",
        comma(t.calls),
        tokens("input", t.input),
        tokens("cache_write", t.cache_write),
        tokens("cache_write_1h", t.cache_write_1h),
        tokens("cache_read", t.cache_read),
        tokens("output", t.output),
        dollars(t.usd),
        tokens("peak_context", t.peak_context),
        comma(t.gap_rewrites),
    );
}

fn instance_line(out: &mut String, i: &Instance) {
    let _ = writeln!(
        out,
        "  {:>10}  {:<26} {:<20} {}{}",
        count(&i.tally.overflowed, "peak_context", i.tally.peak_context),
        i.agent_type,
        i.id,
        i.description.as_deref().unwrap_or(""),
        if i.compactions > 0 {
            format!(" ({} compacted)", i.compactions)
        } else {
            String::new()
        }
    );
}

fn who(agent_type: &str, instance: &str) -> String {
    if agent_type == instance {
        agent_type.to_owned()
    } else {
        format!("{agent_type} {instance}")
    }
}

fn warning_line(w: &Warning) -> String {
    match w {
        Warning::ContextHigh {
            agent_type,
            instance,
            model,
            peak_context,
        } => format!(
            "{}: context reached {} tokens on {model}",
            who(agent_type, instance),
            comma(*peak_context)
        ),
        Warning::CacheRewritesAfterGap {
            agent_type,
            instance,
            count,
            tokens,
            usd,
        } => format!(
            "{}: {count} large cache write(s) after a long gap, {} tokens, ${usd:.2}",
            who(agent_type, instance),
            comma(*tokens)
        ),
        Warning::LargeFileRead {
            agent_type,
            instance,
            path,
            reads,
            largest_bytes,
        } => format!(
            "{}: whole read of {path} ({reads}x, largest {} bytes)",
            who(agent_type, instance),
            comma(*largest_bytes)
        ),
        Warning::CopiedHistoryNotSeparable { file, zeroed_calls } => format!(
            "{file}: holds history copied from an earlier session that this format cannot separate ({zeroed_calls} zeroed calls); totals may include it"
        ),
    }
}

pub fn render(ledger: &Ledger) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Session {}", ledger.session);
    if let Some(cwd) = &ledger.cwd {
        let _ = writeln!(out, "Project {cwd}");
    }
    let _ = writeln!(
        out,
        "Source  {} ({} subagent transcripts)\n",
        ledger.source, ledger.subagent_files
    );
    let _ = writeln!(
        out,
        "{:<26} {:<20} {:>6} {:>10} {:>13} {:>13} {:>14} {:>11} {:>10} {:>10} {:>5}",
        "agent",
        "model",
        "calls",
        "input",
        "cache write",
        "of it 1h",
        "cache read",
        "output",
        "USD",
        "peak ctx",
        "gaps"
    );
    for r in &ledger.by_agent {
        row(&mut out, &r.agent_type, &r.model, &r.tally);
    }
    row(&mut out, "total", "", &ledger.totals);
    if ledger.totals.unpriced_calls > 0 {
        let _ = writeln!(
            out,
            "\n{} calls have no known price.",
            comma(ledger.totals.unpriced_calls),
        );
        if let Some(usd) = ledger.totals.priced_subtotal() {
            let _ = writeln!(out, "Priced calls come to ${usd:.2}.");
        }
    }

    let _ = writeln!(out, "\nLargest agent contexts (tokens):");
    for i in ledger.instances.iter().take(INSTANCE_LINES) {
        instance_line(&mut out, i);
    }
    if ledger.instances.len() > INSTANCE_LINES {
        let _ = writeln!(
            out,
            "  and {} more",
            ledger.instances.len() - INSTANCE_LINES
        );
    }

    if ledger.totals.gap_rewrites > 0 {
        let totals = &ledger.totals;
        let gap_usd = known_total(
            &totals.overflowed,
            "gap_rewrite_usd",
            totals.gap_rewrite_usd,
        )
        .map_or_else(|| "unknown cost".to_owned(), |usd| format!("${usd:.2}"));
        let _ =
            writeln!(
            out,
            "\nLarge cache writes after a gap over {} minutes: {} ({} tokens, {gap_usd} of writes)",
            ledger.thresholds.cache_gap_seconds / 60,
            comma(totals.gap_rewrites),
            count(&totals.overflowed, "gap_rewrite_tokens", totals.gap_rewrite_tokens),
        );
    }

    if !ledger.codex.is_empty() || ledger.codex_runs_without_usage > 0 {
        let _ = writeln!(out, "\nCodex:");
        for c in &ledger.codex {
            let tokens = |field, value| count(&c.overflowed, field, value);
            let _ = writeln!(
                out,
                "  {}: {} runs, {} input ({} cached), {} output ({} reasoning)",
                c.model,
                comma(c.runs),
                tokens("input", c.tokens.input),
                tokens("cached_input", c.tokens.cached_input),
                tokens("output", c.tokens.output),
                tokens("reasoning_output", c.tokens.reasoning_output)
            );
        }
        if ledger.codex_runs_without_usage > 0 {
            let _ = writeln!(
                out,
                "  {} runs recorded no usage",
                comma(ledger.codex_runs_without_usage)
            );
        }
    }

    if !ledger.warnings.is_empty() {
        let _ = writeln!(out, "\nWarnings:");
        for w in ledger.warnings.iter().take(WARNING_LINES) {
            let _ = writeln!(out, "  {}", warning_line(w));
        }
        if ledger.warnings.len() > WARNING_LINES {
            let _ = writeln!(out, "  and {} more", ledger.warnings.len() - WARNING_LINES);
        }
    }

    let _ = writeln!(out);
    if let Some(usd) = ledger.claude_code_usd {
        let _ = writeln!(out, "Claude Code's own last saved total: ${usd:.2}");
    }
    if ledger.compactions > 0 {
        let _ = writeln!(
            out,
            "Compactions: {}. Transcripts do not record their usage, so USD is a lower bound.",
            comma(ledger.compactions)
        );
    }
    if ledger.copied_calls > 0 {
        let _ = writeln!(
            out,
            "{} calls copied from an earlier session are excluded.",
            comma(ledger.copied_calls)
        );
    }
    if ledger.skipped_lines > 0 {
        let _ = writeln!(
            out,
            "{} unreadable lines were skipped (a truncated last line is normal during a run).",
            comma(ledger.skipped_lines)
        );
    }
    if ledger.output_tokens_partial {
        let _ = writeln!(
            out,
            "No transcript was found: output tokens come from the stream log and are lower bounds."
        );
    }
    let _ = writeln!(
        out,
        "Prices as of {} ({}).",
        ledger.prices.as_of, ledger.prices.source
    );
    out
}
