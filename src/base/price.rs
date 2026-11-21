//! Claude API list prices in USD per million tokens, keyed by model family.
//!
//! Source: https://platform.claude.com/docs/en/about-claude/pricing, read 2026-11-09;
//! the Fable 5.2 row was read there on 2026-11-10.
//! Claude Code's own cost-state records agree with these rates to the cent for Opus 5.5
//! (5-minute and 1-hour cache writes) and Haiku 5.5 (both prompt-length tiers).
//!
//! Codex source: https://developers.openai.com/api/docs/pricing, read 2026-11-10.
//! GPT-6.2 standard rates (AM-32, 2026-11-20): docs.litellm.ai/blog/gpt-6-2-astra-sol,
//! aipricing.guru, and aicatchup.com.

pub const PRICES_AS_OF: &str = "2026-11-09";
pub const PRICES_SOURCE: &str = "https://platform.claude.com/docs/en/about-claude/pricing";

/// Source for the legacy Codex rows. See [`codex_price`] for a model's source.
pub const CODEX_PRICES_SOURCE: &str = "https://developers.openai.com/api/docs/pricing";
/// Date for the legacy Codex rows. See [`codex_price`] for a model's version.
pub const CODEX_PRICES_AS_OF: &str = "2026-11-10";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CodexUsage {
    /// Total input tokens, including cached input.
    pub input: u64,
    pub cached_input: u64,
    /// Total output tokens, including reasoning tokens.
    pub output: u64,
}

impl CodexUsage {
    pub(crate) fn from_tokens(value: &serde_json::Value) -> Option<Self> {
        let input = value["inputTokens"].as_u64()?;
        let cached_input = value["cachedInputTokens"].as_u64()?;
        let output = value["outputTokens"].as_u64()?;
        (cached_input <= input).then_some(Self { input, cached_input, output })
    }

    pub(crate) fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            input: self.input.checked_add(other.input)?,
            cached_input: self.cached_input.checked_add(other.cached_input)?,
            output: self.output.checked_add(other.output)?,
        })
    }
}

struct CodexRate {
    model: &'static str,
    rates: [f64; 3],
    sources: &'static [&'static str],
    as_of: &'static str,
    long_context_after: Option<u64>,
}

const fn legacy_codex_rate(model: &'static str, rates: [f64; 3]) -> CodexRate {
    CodexRate {
        model,
        rates,
        sources: &[CODEX_PRICES_SOURCE],
        as_of: CODEX_PRICES_AS_OF,
        long_context_after: None,
    }
}

const GPT_6_2_SOURCES: &[&str] = &[
    "docs.litellm.ai/blog/gpt-6-2-astra-sol",
    "aipricing.guru",
    "aicatchup.com",
];
const GPT_6_2_AS_OF: &str = "2026-11-20";

// USD per million tokens: uncached input, cached input, output.
#[rustfmt::skip]
const CODEX_RATES: &[CodexRate] = &[
    CodexRate {
        model: "gpt-6.2-sol",
        rates: [2.0, 0.10, 10.0],
        sources: GPT_6_2_SOURCES,
        as_of: GPT_6_2_AS_OF,
        long_context_after: None,
    },
    CodexRate {
        model: "gpt-6.2-astra",
        rates: [8.0, 0.40, 40.0],
        sources: GPT_6_2_SOURCES,
        as_of: GPT_6_2_AS_OF,
        long_context_after: Some(272_000),
    },
    legacy_codex_rate("gpt-6-astra",   [10.0, 1.0,   50.0]),
    legacy_codex_rate("gpt-6.1-sol",   [ 2.0, 0.1,   10.0]),
    legacy_codex_rate("gpt-6.1-terra", [ 1.0, 0.05,   5.0]),
    legacy_codex_rate("gpt-6-luna",    [ 0.1, 0.01,   0.5]),
    legacy_codex_rate("gpt-6-sol",     [ 2.0, 0.2,   10.0]),
    legacy_codex_rate("gpt-5.6-sol",   [ 4.0, 0.4,   20.0]),
    legacy_codex_rate("gpt-5.6-terra", [ 2.0, 0.2,   12.0]),
    legacy_codex_rate("gpt-5.6-luna",  [ 0.2, 0.02,   1.2]),
    legacy_codex_rate("gpt-5.4-mini",  [0.75, 0.075,  4.5]),
    legacy_codex_rate("gpt-5.4-nano",  [ 0.2, 0.02,  1.25]),
    legacy_codex_rate("gpt-5.2",       [1.75, 0.175, 14.0]),
    legacy_codex_rate("gpt-5.1",       [1.25, 0.125, 10.0]),
    legacy_codex_rate("gpt-5",         [1.25, 0.125, 10.0]),
    legacy_codex_rate("gpt-5-mini",    [0.25, 0.025,  2.0]),
    legacy_codex_rate("gpt-5-nano",    [0.05, 0.005,  0.4]),
    legacy_codex_rate("gpt-4.1",       [ 2.0, 0.5,    8.0]),
    legacy_codex_rate("gpt-4.1-mini",  [ 0.4, 0.1,    1.6]),
    legacy_codex_rate("gpt-4o",        [ 2.5, 1.25,  10.0]),
    legacy_codex_rate("gpt-4o-mini",   [0.15, 0.075,  0.6]),
    legacy_codex_rate("o3",            [ 2.0, 0.5,    8.0]),
];

pub fn codex_usd(model: &str, usage: &CodexUsage) -> Option<f64> {
    codex_price(model, usage).map(|price| price.usd)
}

pub(crate) fn codex_has_context_tier(model: &str) -> bool {
    CODEX_RATES.iter().any(|row| row.model == without_date(model) && row.long_context_after.is_some())
}

pub(crate) fn codex_report_usd(model: &str, report: &serde_json::Value) -> Option<f64> {
    let total = CodexUsage::from_tokens(&report["usage"])?;
    if !codex_has_context_tier(model) {
        return codex_usd(model, &total);
    }
    let requests = report["request_usage"].as_array().filter(|requests| !requests.is_empty())?;
    let (observed, usd) = requests.iter().try_fold((CodexUsage::default(), 0.0), |(sum, usd), row| {
        let usage = CodexUsage::from_tokens(row)?;
        Some((sum.checked_add(usage)?, usd + codex_usd(model, &usage)?))
    })?;
    (observed == total && usd.is_finite()).then_some(usd)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodexPrice {
    pub usd: f64,
    pub sources: &'static [&'static str],
    pub as_of: &'static str,
}

/// Price one request using its total input, including cache hits, for the tier threshold.
/// AM-32 records the Astra long-context tier and its multipliers from one source.
pub fn codex_price(model: &str, usage: &CodexUsage) -> Option<CodexPrice> {
    let model = without_date(model);
    let row = CODEX_RATES.iter().find(|row| row.model == model)?;
    let [input_rate, cached_rate, output_rate] = row.rates;
    let (input_multiplier, output_multiplier) =
        if row.long_context_after.is_some_and(|threshold| usage.input > threshold) {
            (2.0, 1.5)
        } else {
            (1.0, 1.0)
        };
    let cached = usage.cached_input.min(usage.input);
    let input_cost = (usage.input - cached) as f64 * input_rate + cached as f64 * cached_rate;
    let output_cost = usage.output as f64 * output_rate;
    Some(CodexPrice {
        usd: (input_cost * input_multiplier + output_cost * output_multiplier) / 1e6,
        sources: row.sources,
        as_of: row.as_of,
    })
}

/// Council pricing accepts total input (including cache hits), unlike `CallUsage`.
/// Only explicit model IDs are recognised; an unknown model is never free.
pub fn council_usd(model: &str, input: u64, cached_input: u64, output: u64) -> Option<f64> {
    council_usd_on(model, &crate::base::today(), input, cached_input, output)
}

/// Argon and Hydrogen USD/million prices from https://aistudio.google.com/docs/pricing,
/// read 2026-11-16. Argon doubles on 2026-12-01. Effort does not affect prices.
///
/// AM-86 Neon sources, read 2026-11-21: datacamp.com/blog/gemini-4-neon,
/// lindy.ai/blog/gemini-4-neon, models.litellm.ai/models/gemini-4-neon, and
/// ofox.ai/blog/gemini-4-neon-pricing. Google's own Neon pricing page was not checked.
/// Thinking tokens are billed at the Neon output rate.
/// The date is the call date in YYYY-MM-DD format.
pub fn council_usd_on(model: &str, date: &str, input: u64, cached_input: u64, output: u64) -> Option<f64> {
    let cached = cached_input.min(input);
    if model.starts_with("claude-") {
        return usd(
            model,
            &CallUsage {
                input: input - cached,
                cache_read: cached,
                output,
                ..Default::default()
            },
        );
    }
    if let Some(cost) = codex_usd(
        model,
        &CodexUsage {
            input,
            cached_input: cached,
            output,
        },
    ) {
        return Some(cost);
    }
    let model = without_date(model);
    let model = model.rsplit_once('-')
        .filter(|(_, effort)| matches!(*effort, "minimal" | "low" | "medium" | "high" | "xhigh" | "max"))
        .map_or(model, |(base, _)| base);
    let (i, c, o) = match model {
        "gemini-4-neon" => (3.0, 0.15, 15.0),
        "gemini-4-argon" if date >= "2026-12-01" => (4.0, 0.2, 20.0),
        "gemini-4-argon" => (2.0, 0.1, 10.0),
        "gemini-4-hydrogen" => (1.5, 0.075, 7.5),
        _ => return None,
    };
    Some(((input - cached) as f64 * i + cached as f64 * c + output as f64 * o) / 1e6)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PriceOutcome {
    Usd(f64),
    Unknown { unpriced_tokens: u64 },
}

pub fn price_or_unknown(model: &str, input: u64, cached_input: u64, output: u64) -> PriceOutcome {
    match council_usd(model, input, cached_input, output) {
        Some(cost) => PriceOutcome::Usd(cost),
        None => PriceOutcome::Unknown {
            unpriced_tokens: input.saturating_add(output),
        },
    }
}

const LONG_PROMPT_TOKENS: u64 = 100_000;
const FAST_MULTIPLIER: f64 = 2.0;
const US_ONLY_MULTIPLIER: f64 = 1.1;
const WEB_SEARCH_USD: f64 = 0.01;

#[derive(Clone, Copy)]
struct Rates {
    input: f64,
    write_5m: f64,
    write_1h: f64,
    read: f64,
    output: f64,
}

struct Family {
    id: &'static str,
    rates: Rates,
    over_100k: Option<Rates>,
    fast: bool,
}

const fn rates(input: f64, write_5m: f64, write_1h: f64, read: f64, output: f64) -> Rates {
    Rates {
        input,
        write_5m,
        write_1h,
        read,
        output,
    }
}
const fn family(
    id: &'static str,
    input: f64,
    write_5m: f64,
    write_1h: f64,
    read: f64,
    output: f64,
) -> Family {
    Family {
        id,
        rates: rates(input, write_5m, write_1h, read, output),
        over_100k: None,
        fast: false,
    }
}
impl Family {
    const fn with_fast_mode(mut self) -> Self {
        self.fast = true;
        self
    }
    const fn over_100k(mut self, rates: Rates) -> Self {
        self.over_100k = Some(rates);
        self
    }
}

#[rustfmt::skip]
const FAMILIES: &[Family] = &[
    //     family               input  5m write  1h write  read   output
    family("claude-fable-5-2",   8.0,  10.0,     16.0,     0.20,  40.0).with_fast_mode(),
    family("claude-fable-5-1",  10.0,  12.5,     20.0,     0.25,  50.0),
    family("claude-mythos-5-1", 10.0,  12.5,     20.0,     0.25,  50.0),
    family("claude-fable-5",    10.0,  12.5,     20.0,     1.0,   50.0),
    family("claude-mythos-5",   10.0,  12.5,     20.0,     1.0,   50.0),
    family("claude-opus-5-5",    4.0,   5.0,      8.0,     0.20,  20.0).with_fast_mode(),
    family("claude-opus-5",      5.0,   6.25,    10.0,     0.50,  25.0).with_fast_mode(),
    family("claude-opus-4-8",    5.0,   6.25,    10.0,     0.50,  25.0).with_fast_mode(),
    family("claude-opus-4-7",    5.0,   6.25,    10.0,     0.50,  25.0),
    family("claude-opus-4-6",    5.0,   6.25,    10.0,     0.50,  25.0),
    family("claude-opus-4-5",    5.0,   6.25,    10.0,     0.50,  25.0),
    family("claude-opus-4-1",   15.0,  18.75,    30.0,     1.50,  75.0),
    family("claude-opus-4",     15.0,  18.75,    30.0,     1.50,  75.0),
    family("claude-sonnet-5-5",  2.0,   2.50,     4.0,     0.10,  10.0),
    family("claude-sonnet-5",    2.0,   2.50,     4.0,     0.20,  10.0),
    family("claude-sonnet-4-6",  3.0,   3.75,     6.0,     0.30,  15.0),
    family("claude-sonnet-4-5",  3.0,   3.75,     6.0,     0.30,  15.0),
    family("claude-sonnet-4",    3.0,   3.75,     6.0,     0.30,  15.0),
    family("claude-haiku-5-5",   0.10,  0.125,    0.20,    0.01,  0.50)
        .over_100k(rates(        0.50,  0.625,    1.0,     0.05,  2.50)),
    family("claude-haiku-4-5",   1.0,   1.25,     2.0,     0.10,  5.0),
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CallUsage {
    pub input: u64,
    pub cache_write: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub output: u64,
    pub web_searches: u64,
    pub fast: bool,
    pub us_only: bool,
    pub non_standard_tier: bool,
}
impl CallUsage {
    pub fn cache_write_5m(&self) -> Option<u64> {
        self.cache_write.checked_sub(self.cache_write_1h)
    }

    pub fn context(&self) -> u64 {
        self.checked_context().unwrap_or(u64::MAX)
    }

    pub(crate) fn checked_context(&self) -> Option<u64> {
        self.input
            .checked_add(self.cache_read)?
            .checked_add(self.cache_write)
    }
    pub fn is_zero(&self) -> bool {
        self.input == 0 && self.cache_read == 0 && self.cache_write == 0 && self.output == 0
    }
    pub fn merge(&mut self, other: &CallUsage) {
        self.input = self.input.max(other.input);
        self.cache_write = self.cache_write.max(other.cache_write);
        self.cache_write_1h = self.cache_write_1h.max(other.cache_write_1h);
        self.cache_read = self.cache_read.max(other.cache_read);
        self.output = self.output.max(other.output);
        self.web_searches = self.web_searches.max(other.web_searches);
        self.fast |= other.fast;
        self.us_only |= other.us_only;
        self.non_standard_tier |= other.non_standard_tier;
    }
}

impl Rates {
    fn scaled(self, k: f64) -> Self {
        rates(
            self.input * k,
            self.write_5m * k,
            self.write_1h * k,
            self.read * k,
            self.output * k,
        )
    }
    fn write_cost(&self, u: &CallUsage) -> Option<f64> {
        Some(
            (u.cache_write_5m()? as f64 * self.write_5m
                + u.cache_write_1h as f64 * self.write_1h)
                / 1e6,
        )
    }
    fn cost(&self, u: &CallUsage) -> Option<f64> {
        Some(
            (u.input as f64 * self.input
                + u.cache_read as f64 * self.read
                + u.output as f64 * self.output)
                / 1e6
                + self.write_cost(u)?,
        )
    }
}

fn without_date(model: &str) -> &str {
    match model.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => model,
    }
}

fn family_of(model: &str) -> Option<&'static Family> {
    FAMILIES.iter().find(|f| f.id == without_date(model))
}

fn rates_for(model: &str, u: &CallUsage) -> Option<Rates> {
    let family = family_of(model)?;
    if u.non_standard_tier || (u.fast && !family.fast) {
        return None;
    }
    let mut rates = match family.over_100k {
        Some(long) if u.checked_context().is_none_or(|n| n > LONG_PROMPT_TOKENS) => long,
        _ => family.rates,
    };
    if u.fast {
        rates = rates.scaled(FAST_MULTIPLIER);
    }
    if u.us_only {
        rates = rates.scaled(US_ONLY_MULTIPLIER);
    }
    Some(rates)
}

pub fn usd(model: &str, usage: &CallUsage) -> Option<f64> {
    let rates = rates_for(model, usage)?;
    Some(rates.cost(usage)? + usage.web_searches as f64 * WEB_SEARCH_USD)
}

pub fn cache_write_usd(model: &str, usage: &CallUsage) -> Option<f64> {
    rates_for(model, usage)?.write_cost(usage)
}

#[cfg(test)]
mod codex_tests {
    use super::*;

    #[test]
    fn gpt_6_2_prices_uncached_cached_and_output_separately() {
        for (model, rates) in [
            ("gpt-6.2-sol", [2.0, 0.10, 10.0]),
            ("gpt-6.2-astra", [8.0, 0.40, 40.0]),
        ] {
            for ((input, cached_input, output), rate) in
                [(250_000, 0, 0), (250_000, 250_000, 0), (0, 0, 250_000)]
                    .into_iter()
                    .zip(rates.map(|rate| rate / 4.0))
            {
                let usage = CodexUsage {
                    input,
                    cached_input,
                    output,
                };
                assert_eq!(
                    codex_usd(model, &usage),
                    Some(rate),
                    "AM-32: Codex runtime must price {model} at the approved list rate for {usage:?}"
                );
                assert_eq!(
                    council_usd_on(model, "2026-11-21", input, cached_input, output),
                    Some(rate)
                );
            }
        }
    }

    #[test]
    fn astra_long_context_prices_all_tokens_above_272k_input() {
        for (input, expected) in [(271_999, 5.415_992), (272_000, 5.416), (272_001, 8.832_016)] {
            let usage = CodexUsage {
                input,
                cached_input: 100_000,
                output: 100_000,
            };
            for (entry, cost) in [
                ("Codex", codex_usd("gpt-6.2-astra-20261120", &usage)),
                (
                    "council",
                    council_usd_on("gpt-6.2-astra", "2026-11-21", input, 100_000, 100_000),
                ),
            ] {
                assert!(
                    cost.is_some_and(|cost| (cost - expected).abs() < 1e-12),
                    "AM-32: {entry} Astra with {input} total input must cost ${expected}, got {cost:?}"
                );
            }
        }
        let usage = CodexUsage {
            input: 272_001,
            cached_input: 100_000,
            output: 100_000,
        };
        assert!(
            codex_usd("gpt-6.2-sol", &usage).is_some_and(|cost| (cost - 1.354_002).abs() < 1e-12),
            "AM-32: Sol keeps its standard rates above 272K input"
        );
    }

    #[test]
    fn neon_prices_both_efforts_at_flat_rates() {
        for model in ["gemini-4-neon-high", "gemini-4-neon-xhigh"] {
            for (input, cached, output, rate) in [
                (1_000_000, 0, 0, 3.0),
                (1_000_000, 1_000_000, 0, 0.15),
                (0, 0, 1_000_000, 15.0),
            ] {
                let cost = council_usd_on(model, "2026-12-01", input, cached, output);
                assert!(
                    cost.is_some_and(|cost| (cost - rate).abs() < 1e-12),
                    "AM-86: {model} must account for input={input}, cached={cached}, output={output} at ${rate}, got {cost:?}"
                );
            }
        }
    }

    #[test]
    fn computes_cost_from_literal_rates() {
        let terra = CodexUsage {
            input: 1_000_000,
            cached_input: 400_000,
            output: 200_000,
        };
        let expected_terra = (600_000.0 * 1.0 + 400_000.0 * 0.05 + 200_000.0 * 5.0) / 1e6;
        assert!((codex_usd("gpt-6.1-terra", &terra).unwrap() - expected_terra).abs() < 1e-12);

        let astra = CodexUsage {
            input: 500_000,
            cached_input: 0,
            output: 100_000,
        };
        let expected_astra = (500_000.0 * 10.0 + 100_000.0 * 50.0) / 1e6;
        assert!((codex_usd("gpt-6-astra", &astra).unwrap() - expected_astra).abs() < 1e-12);
    }

    #[test]
    fn cached_input_saturates_at_total_input() {
        let usage = CodexUsage {
            input: 1_000_000,
            cached_input: 2_000_000,
            output: 0,
        };
        assert!((codex_usd("gpt-6.1-terra", &usage).unwrap() - 0.05).abs() < 1e-12);
    }

    #[test]
    fn model_lookup_is_exact_except_for_date_suffix() {
        let usage = CodexUsage {
            input: 1_000_000,
            cached_input: 0,
            output: 0,
        };
        assert_eq!(codex_usd("gpt-9-unknown", &usage), None);
        assert_eq!(codex_usd("gpt-5.1-codex", &usage), None);
        assert_eq!(codex_usd("gpt-5", &usage), Some(1.25));
        assert_eq!(codex_usd("gpt-5-mini", &usage), Some(0.25));
        assert_eq!(
            codex_usd("gpt-6.1-terra-20260101", &usage),
            codex_usd("gpt-6.1-terra", &usage)
        );
    }

    #[test]
    fn codex_price_reports_its_model_tariff_source_and_date() {
        let usage = CodexUsage {
            input: 250_000,
            ..CodexUsage::default()
        };
        assert_eq!(
            codex_price("gpt-6.1-sol", &usage),
            Some(CodexPrice {
                usd: 0.5,
                sources: &["https://developers.openai.com/api/docs/pricing"],
                as_of: "2026-11-10",
            }),
            "legacy Codex rows retain their original provenance"
        );
        for (model, usd) in [("gpt-6.2-sol", 0.5), ("gpt-6.2-astra-20261120", 2.0)] {
            assert_eq!(
                codex_price(model, &usage),
                Some(CodexPrice {
                    usd,
                    sources: &[
                        "docs.litellm.ai/blog/gpt-6-2-astra-sol",
                        "aipricing.guru",
                        "aicatchup.com",
                    ],
                    as_of: "2026-11-20",
                }),
                "AM-32: {model} must report its own tariff date and sources together with the price"
            );
        }
        assert_eq!(codex_price("gpt-9-unknown", &usage), None);
    }
}
