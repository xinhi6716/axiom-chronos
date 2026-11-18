use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

use super::{in_window, scan::parse_ms, Instance, Tally};

const FIELDS: [&str; 4] = ["input", "cached_input", "output", "reasoning"];

#[derive(Debug, Serialize)]
pub struct ModelUsage {
    pub model: String,
    pub calls: u64,
    pub input: Option<u64>,
    pub cached_input: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
    pub usd: Option<f64>,
    pub unknown: Vec<&'static str>,
}

pub(super) struct Sample {
    model: String,
    source: String,
    counts: [Option<u64>; 4],
    pub ms: Option<i64>,
}

fn model(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| s.starts_with("gemini-"))
}

fn sample(slug: &str, record: &Value, counts: &Value, keys: [&[&str]; 4]) -> Sample {
    Sample {
        model: slug.to_owned(),
        source: String::new(),
        counts: keys.map(|aliases| aliases.iter().find_map(|key| counts[*key].as_u64())),
        ms: record["timestamp"].as_str().and_then(parse_ms),
    }
}

const AGY: [&[&str]; 4] = [
    &["input_tokens"],
    &["cache_read_tokens"],
    &["output_tokens"],
    &["thinking_tokens"],
];
const CLI: [&[&str]; 4] = [
    &["input_tokens", "input"],
    &["cached"],
    &["output_tokens", "output"],
    &["thoughts_tokens", "thoughts"],
];
const API: [&[&str]; 4] = [
    &["promptTokenCount"],
    &["cachedContentTokenCount"],
    &["candidatesTokenCount"],
    &["thoughtsTokenCount"],
];

pub(super) fn read(path: &Path) -> std::io::Result<Vec<Sample>> {
    crate::storage::archive::read(path).map(|bytes| scan(&bytes))
}

pub(super) fn identity(path: &Path) -> Option<(String, Option<String>)> {
    let bytes = crate::storage::archive::read(path).ok()?;
    if let Ok(doc) = serde_json::from_slice::<Value>(&bytes) {
        if doc["messages"].is_array() && doc["startTime"].is_string() {
            return Some((doc["sessionId"].as_str()?.to_owned(), None));
        }
    }
    let mut records = lines(&bytes);
    records.find_map(|line| {
        if line["type"] != "init" || model(&line["model"]).is_none() {
            return None;
        }
        Some((
            line["session_id"].as_str()?.to_owned(),
            line["cwd"].as_str().map(str::to_owned),
        ))
    })
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = Value> + '_ {
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
}

fn scan(bytes: &[u8]) -> Vec<Sample> {
    if let Ok(doc) = serde_json::from_slice::<Value>(bytes) {
        if let Some(messages) = doc["messages"]
            .as_array()
            .filter(|_| doc["sessionId"].is_string())
        {
            return messages
                .iter()
                .filter_map(|msg| {
                    if msg["type"] != "gemini" {
                        return None;
                    }
                    Some(sample(model(&msg["model"])?, msg, &msg["tokens"], CLI))
                })
                .collect();
        }
        if doc["conversation_id"].is_string() && doc["usage"].is_object() {
            return model(&doc["model"])
                .map(|slug| sample(slug, &doc, &doc["usage"], AGY))
                .into_iter()
                .collect();
        }
    }

    let mut agy = BTreeMap::<String, String>::new();
    let mut cli = None::<String>;
    let mut samples = Vec::new();
    for line in lines(bytes) {
        match (line["event"].as_str(), line["type"].as_str()) {
            (Some("init"), _) => {
                if let (Some(id), Some(slug)) = (
                    line["conversation_id"].as_str(),
                    model(&line["init"]["model"]),
                ) {
                    agy.insert(id.to_owned(), slug.to_owned());
                }
            }
            (Some("result"), _) => {
                let result = &line["result"];
                let initial = result["conversation_id"]
                    .as_str()
                    .or_else(|| line["conversation_id"].as_str())
                    .and_then(|id| agy.remove(id));
                if let Some(slug) = model(&result["model"]).or(initial.as_deref()) {
                    let mut entry = sample(slug, result, &result["usage"], AGY);
                    entry.ms = entry
                        .ms
                        .or_else(|| line["timestamp"].as_str().and_then(parse_ms));
                    samples.push(entry);
                }
            }
            (_, Some("init")) => cli = model(&line["model"]).map(str::to_owned),
            (_, Some("result")) => {
                if let Some(slug) = model(&line["model"]).or(cli.as_deref()) {
                    let (usage, keys) = if line["usageMetadata"].is_object() {
                        (&line["usageMetadata"], API)
                    } else {
                        (&line["stats"], CLI)
                    };
                    samples.push(sample(slug, &line, usage, keys));
                }
                cli = None;
            }
            _ => {}
        }
    }
    samples
}

pub(super) fn totals(samples: &[Sample], window: Option<(i64, i64)>) -> Vec<ModelUsage> {
    let mut by_model = BTreeMap::new();
    for sample in samples.iter().filter(|s| in_window(s.ms, window)) {
        let (calls, tokens) = by_model
            .entry(&sample.model)
            .or_insert((0, [Some(0u64); 4]));
        *calls += 1;
        for (total, part) in tokens.iter_mut().zip(sample.counts) {
            *total = total.zip(part).and_then(|(a, b)| a.checked_add(b));
        }
    }
    by_model
        .into_iter()
        .map(|(model, (calls, tokens))| {
            let [input, cached_input, output, reasoning] = tokens;
            let mut unknown: Vec<_> = FIELDS
                .into_iter()
                .zip(tokens)
                .filter_map(|(field, value)| value.is_none().then_some(field))
                .collect();
            unknown.push("usd");
            ModelUsage {
                model: model.to_owned(),
                calls,
                input,
                cached_input,
                output,
                reasoning,
                usd: None,
                unknown,
            }
        })
        .collect()
}

pub(super) fn read_all(paths: &[std::path::PathBuf]) -> (Vec<Sample>, Vec<String>) {
    let (mut samples, mut unreadable) = (Vec::new(), Vec::new());
    for path in paths {
        match read(path) {
            Ok(read) => {
                let source = path
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                samples.extend(read.into_iter().map(|sample| Sample {
                    source: source.clone(),
                    ..sample
                }));
            }
            Err(_) => unreadable.push(path.display().to_string()),
        }
    }
    (samples, unreadable)
}

fn tally<'a>(samples: impl Iterator<Item = &'a Sample>) -> Tally {
    let mut tally = Tally::default();
    for sample in samples {
        let [input, cached, output, _] = sample.counts;
        tally.calls += 1;
        tally.unpriced_calls += 1;
        tally.input += input.unwrap_or(0);
        tally.cache_read += cached.unwrap_or(0);
        tally.output += output.unwrap_or(0);
        tally.peak_context = tally.peak_context.max(input.unwrap_or(0));
        tally.missing[0] |= input.is_none();
        tally.missing[1] |= cached.is_none();
        tally.missing[3] |= output.is_none();
    }
    tally
}

fn merge(into: &mut Tally, from: &Tally) {
    into.calls += from.calls;
    into.unpriced_calls += from.unpriced_calls;
    into.input += from.input;
    into.cache_read += from.cache_read;
    into.output += from.output;
    into.peak_context = into.peak_context.max(from.peak_context);
    for (flag, other) in into.missing.iter_mut().zip(from.missing) {
        *flag |= other;
    }
    into.usd = (into.unpriced_calls == 0).then_some(into.priced_usd);
}

/// Joins in-window Gemini calls to the run's totals, per-model rows and instances.
/// Pricing is unknown, so the run's `usd` becomes unknown; reasoning counts stay in `totals()`.
pub(super) fn join(
    samples: &[Sample],
    window: Option<(i64, i64)>,
    totals: &mut Tally,
    rows: &mut BTreeMap<(String, String), Tally>,
    instances: &mut Vec<Instance>,
) {
    let live = || samples.iter().filter(|s| in_window(s.ms, window));
    for model in live()
        .map(|s| &s.model)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let row = tally(live().filter(|s| &s.model == model));
        merge(totals, &row);
        merge(
            rows.entry(("gemini".to_owned(), model.clone()))
                .or_default(),
            &row,
        );
    }
    for source in live()
        .map(|s| &s.source)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let mut own = live().filter(|s| &s.source == source).peekable();
        let peak_model = own.peek().map_or_else(String::new, |s| s.model.clone());
        instances.push(Instance {
            id: source.clone(),
            agent_type: "gemini".to_owned(),
            description: None,
            peak_model,
            compactions: 0,
            tally: tally(own),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(bytes: &str) -> Sample {
        let mut samples = scan(bytes.as_bytes());
        assert_eq!(samples.len(), 1, "exactly one sample in {bytes}");
        samples.remove(0)
    }

    #[test]
    fn unreadable_log_is_listed_not_zeroed() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.jsonl");
        std::fs::write(
            &good,
            "{\"type\":\"init\",\"model\":\"gemini-3-pro\"}
{\"type\":\"result\",\"stats\":{\"input_tokens\":1}}
",
        )
        .unwrap();
        let missing = dir.path().join("gone.jsonl");
        let (samples, unreadable) = read_all(&[good, missing.clone()]);
        assert_eq!(samples.len(), 1, "readable logs still count");
        assert_eq!(
            unreadable,
            vec![missing.display().to_string()],
            "the unreadable log is named instead of becoming zero samples"
        );
    }

    #[test]
    fn session_document_uses_cli_aliases() {
        let sample = one(
            r#"{"sessionId":"s","startTime":"2026-11-16T00:00:00Z","messages":[{"type":"user"},{"type":"gemini","model":"gemini-2.5-flash","timestamp":"2026-11-16T00:03:00Z","tokens":{"input":50,"cached":5,"output":9,"thoughts":3}}]}"#,
        );
        assert_eq!(sample.model, "gemini-2.5-flash");
        assert_eq!(sample.counts, [Some(50), Some(5), Some(9), Some(3)]);
        assert!(sample.ms.is_some(), "session document keeps its timestamp");
    }

    #[test]
    fn agy_single_document_uses_agy_aliases() {
        let sample = one(
            r#"{"conversation_id":"c","model":"gemini-4-argon-high","timestamp":"2026-11-16T00:00:00Z","usage":{"input_tokens":7,"cache_read_tokens":2,"output_tokens":3,"thinking_tokens":1}}"#,
        );
        assert_eq!(sample.counts, [Some(7), Some(2), Some(3), Some(1)]);
    }

    #[test]
    fn api_usage_metadata_aliases() {
        let sample = one(
            "{\"type\":\"init\",\"model\":\"gemini-2.5-pro\"}
{\"type\":\"result\",\"usageMetadata\":{\"promptTokenCount\":100,\"cachedContentTokenCount\":40,\"candidatesTokenCount\":20,\"thoughtsTokenCount\":7}}
",
        );
        assert_eq!(sample.counts, [Some(100), Some(40), Some(20), Some(7)]);
    }

    #[test]
    fn window_keeps_only_dated_samples_inside_it() {
        let dated = |ms| Sample {
            model: "gemini-3-pro".into(),
            source: String::new(),
            counts: [Some(1); 4],
            ms,
        };
        let samples = [dated(Some(10)), dated(Some(99)), dated(None)];
        let rows = totals(&samples, Some((0, 50)));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].calls, 1, "only the dated sample inside the window");
        assert_eq!(totals(&samples, None)[0].calls, 3, "no window keeps all");
    }
}
