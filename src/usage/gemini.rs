use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

use super::{in_window, scan::parse_ms};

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
    counts: [Option<u64>; 4],
    pub ms: Option<i64>,
}

fn model(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| s.starts_with("gemini-"))
}

fn sample(slug: &str, record: &Value, counts: &Value, keys: [&[&str]; 4]) -> Sample {
    Sample {
        model: slug.to_owned(),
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
