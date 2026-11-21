use serde::{Serialize, Serializer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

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

pub(crate) type MeteredAttempt<'a> = (
    &'a str,
    &'a str,
    Option<&'a str>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<f64>,
);
type ModelTotals<'a> = BTreeMap<&'a str, BTreeMap<&'a str, AttemptTotals>>;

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
