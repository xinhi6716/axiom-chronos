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

pub(super) struct Scanned {
    pub samples: Vec<Sample>,
    pub skipped_lines: u64,
    pub corrupt: bool,
}

fn unknown_sample(model: String, ms: Option<i64>) -> Sample {
    Sample {
        model,
        source: String::new(),
        counts: [None; 4],
        ms,
    }
}

fn log_name(stem: &str) -> (Option<&str>, &str) {
    let mut parts = stem.splitn(4, '-');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(d), Some(t), Some(kind), Some(rest))
            if d.len() == 8
                && d.bytes().all(|b| b.is_ascii_digit())
                && t.len() == 6
                && t.bytes().all(|b| b.is_ascii_digit())
                && !kind.is_empty()
                && kind.bytes().all(|b| b.is_ascii_alphanumeric())
                && !rest.is_empty() =>
        {
            (Some(kind), rest)
        }
        _ => (None, stem),
    }
}

fn has_gemini_hint(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let field_starts_with = |key: &str, prefix: &str| {
        text.split(key).skip(1).any(|tail| {
            tail.trim_start()
                .strip_prefix(':')
                .is_some_and(|value| value.trim_start().starts_with(prefix))
        })
    };
    field_starts_with("\"model\"", "\"gemini-")
        || field_starts_with("\"type\"", "\"gemini\"")
        || field_starts_with("\"usageMetadata\"", "")
}

fn extract_json_string(bytes: &[u8], key: &str) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let needle = format!("\"{key}\"");
    let after_key = text.split_once(&needle)?.1.trim_start();
    let after_colon = after_key.strip_prefix(':')?.trim_start();
    let after_quote = after_colon.strip_prefix('"')?;
    let end = after_quote.find('"')?;
    let value = &after_quote[..end];
    (!value.is_empty() && !value.contains('\\')).then(|| value.to_owned())
}

pub(super) fn identity(path: &Path) -> Option<(String, Option<String>)> {
    let (kind, candidate) = log_name(path.file_stem()?.to_str()?);
    let named = matches!(kind, Some("gemini" | "agy"));
    let filename_session = || {
        crate::base::require_slug("session", candidate).ok()?;
        Some(candidate.to_owned())
    };
    let bytes = match crate::storage::archive::read(path) {
        Ok(bytes) => bytes,
        Err(_) if named => return Some((filename_session()?, None)),
        Err(_) => return None,
    };
    if let Ok(doc) = serde_json::from_slice::<Value>(&bytes) {
        if let Some(session) = doc["sessionId"].as_str() {
            let gemini_messages = doc["messages"]
                .as_array()
                .is_some_and(|messages| messages.iter().any(|msg| msg["type"] == "gemini"));
            if named || gemini_messages {
                return Some((session.to_owned(), None));
            }
        }
        if doc["conversation_id"].is_string()
            && (model(&doc["model"]).is_some() || (named && doc["usage"].is_object()))
        {
            let session = doc["session_id"]
                .as_str()
                .or_else(|| doc["conversation_id"].as_str())?;
            return Some((session.to_owned(), doc["cwd"].as_str().map(str::to_owned)));
        }
    }
    let found = lines(&bytes).find_map(|line| {
        if line["type"] == "init" && model(&line["model"]).is_some() {
            return Some((
                line["session_id"].as_str()?.to_owned(),
                line["cwd"].as_str().map(str::to_owned),
            ));
        }
        if line["event"] == "init" && model(&line["init"]["model"]).is_some() {
            let session = line["session_id"]
                .as_str()
                .or_else(|| line["conversation_id"].as_str())?;
            return Some((session.to_owned(), line["cwd"].as_str().map(str::to_owned)));
        }
        None
    });
    if found.is_some() {
        return found;
    }
    if named || has_gemini_hint(&bytes) {
        let session = extract_json_string(&bytes, "session_id")
            .or_else(|| extract_json_string(&bytes, "sessionId"))
            .or_else(filename_session)?;
        return Some((session, None));
    }
    None
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = Value> + '_ {
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
}

fn scan(bytes: &[u8], known_gemini: bool) -> Scanned {
    if let Ok(doc) = serde_json::from_slice::<Value>(bytes) {
        if doc["sessionId"].is_string()
            && (doc["messages"].is_array() || doc["startTime"].is_string())
        {
            let Some(messages) = doc["messages"].as_array() else {
                return Scanned {
                    samples: Vec::new(),
                    skipped_lines: 0,
                    corrupt: true,
                };
            };
            let mut corrupt = false;
            let mut samples = Vec::new();
            for msg in messages {
                if msg["type"] != "gemini" {
                    continue;
                }
                if let Some(slug) = model(&msg["model"]) {
                    samples.push(sample(slug, msg, &msg["tokens"], CLI));
                } else {
                    corrupt = true;
                    samples.push(unknown_sample(
                        "gemini-unknown".to_owned(),
                        msg["timestamp"].as_str().and_then(parse_ms),
                    ));
                }
            }
            return Scanned {
                samples,
                skipped_lines: 0,
                corrupt,
            };
        }
        if doc["conversation_id"].is_string()
            && (doc["usage"].is_object() || model(&doc["model"]).is_some())
        {
            let mut corrupt = false;
            let mut samples = Vec::new();
            if let Some(slug) = model(&doc["model"]) {
                if doc["usage"].is_object() {
                    samples.push(sample(slug, &doc, &doc["usage"], AGY));
                } else {
                    corrupt = true;
                    samples.push(unknown_sample(
                        slug.to_owned(),
                        doc["timestamp"].as_str().and_then(parse_ms),
                    ));
                }
            } else {
                corrupt = true;
            }
            return Scanned {
                samples,
                skipped_lines: 0,
                corrupt,
            };
        }
    }

    let mut agy = BTreeMap::<String, (String, Option<i64>)>::new();
    let mut cli = None::<(String, Option<i64>)>;
    let mut samples = Vec::new();
    let mut saw_gemini = false;
    let mut malformed = 0u64;
    let mut malformed_gemini = false;
    let mut corrupt = false;

    for raw in bytes.split(|&b| b == b'\n') {
        let trimmed = raw.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(line) = serde_json::from_slice::<Value>(trimmed) else {
            malformed += 1;
            if has_gemini_hint(trimmed) {
                malformed_gemini = true;
            }
            continue;
        };
        let line_ms = line["timestamp"].as_str().and_then(parse_ms);
        match (line["event"].as_str(), line["type"].as_str()) {
            (Some("init"), _) => {
                if let (Some(id), Some(slug)) = (
                    line["conversation_id"].as_str(),
                    model(&line["init"]["model"]),
                ) {
                    saw_gemini = true;
                    let init_ms = line["init"]["timestamp"]
                        .as_str()
                        .and_then(parse_ms)
                        .or(line_ms);
                    if let Some((prev_slug, prev_ms)) =
                        agy.insert(id.to_owned(), (slug.to_owned(), init_ms))
                    {
                        samples.push(unknown_sample(prev_slug, prev_ms));
                        corrupt = true;
                    }
                }
            }
            (Some("result"), _) => {
                let result = &line["result"];
                let initial = result["conversation_id"]
                    .as_str()
                    .or_else(|| line["conversation_id"].as_str())
                    .and_then(|id| agy.remove(id));
                let initial_slug = initial.as_ref().map(|(s, _)| s.as_str());
                let initial_ms = initial.as_ref().and_then(|(_, ms)| *ms);
                if let Some(slug) = model(&result["model"]).or(initial_slug) {
                    saw_gemini = true;
                    let mut entry = sample(slug, result, &result["usage"], AGY);
                    entry.ms = entry.ms.or(line_ms).or(initial_ms);
                    samples.push(entry);
                } else if result.is_object() {
                    saw_gemini = true;
                    corrupt = true;
                    let mut entry = sample("gemini-unknown", result, &result["usage"], AGY);
                    entry.ms = entry.ms.or(line_ms).or(initial_ms);
                    samples.push(entry);
                }
            }
            (_, Some("init")) => {
                if let Some(slug) = model(&line["model"]) {
                    saw_gemini = true;
                    if let Some((prev_slug, prev_ms)) = cli.replace((slug.to_owned(), line_ms)) {
                        samples.push(unknown_sample(prev_slug, prev_ms));
                        corrupt = true;
                    }
                }
            }
            (_, Some("result")) => {
                let prev = cli.take();
                let prev_slug = prev.as_ref().map(|(s, _)| s.as_str());
                let prev_ms = prev.as_ref().and_then(|(_, ms)| *ms);
                if let Some(slug) = model(&line["model"]).or(prev_slug) {
                    saw_gemini = true;
                    let (usage, keys) = if line["usageMetadata"].is_object() {
                        (&line["usageMetadata"], API)
                    } else {
                        (&line["stats"], CLI)
                    };
                    let mut entry = sample(slug, &line, usage, keys);
                    entry.ms = entry.ms.or(prev_ms);
                    samples.push(entry);
                }
            }
            _ => {}
        }
    }
    for (_, (slug, init_ms)) in agy {
        samples.push(unknown_sample(slug, init_ms));
        corrupt = true;
    }
    if let Some((slug, init_ms)) = cli {
        samples.push(unknown_sample(slug, init_ms));
        corrupt = true;
    }
    let gemini_log = known_gemini || saw_gemini || malformed_gemini;
    if gemini_log && (malformed > 0 || !saw_gemini) {
        corrupt = true;
    }
    Scanned {
        samples,
        skipped_lines: if gemini_log { malformed } else { 0 },
        corrupt,
    }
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

pub(super) fn read_all(paths: &[std::path::PathBuf]) -> (Vec<Sample>, Vec<String>, u64) {
    let (mut samples, mut unreadable, mut skipped_lines) = (Vec::new(), Vec::new(), 0);
    for path in paths {
        match crate::storage::archive::read(path) {
            Ok(bytes) => {
                let scanned = scan(&bytes, true);
                let source = path
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                samples.extend(scanned.samples.into_iter().map(|sample| Sample {
                    source: source.clone(),
                    ..sample
                }));
                skipped_lines += scanned.skipped_lines;
                if scanned.corrupt {
                    unreadable.push(path.display().to_string());
                }
            }
            Err(_) => {
                unreadable.push(path.display().to_string());
                skipped_lines += 1;
            }
        }
    }
    (samples, unreadable, skipped_lines)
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
        let mut samples = scan(bytes.as_bytes(), false).samples;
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
        let (samples, unreadable, skipped) = read_all(&[good, missing.clone()]);
        assert_eq!(samples.len(), 1, "readable logs still count");
        assert_eq!(skipped, 1, "unreadable log increments skipped count");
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

    #[test]
    fn truncated_claude_log_is_not_flagged_as_corrupt_gemini() {
        let claude = concat!(
            r#"{"type":"system","subtype":"init","session_id":"s1"}"#,
            "\n",
            r#"{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10"#,
            "\n"
        );
        let scanned = scan(claude.as_bytes(), false);
        assert!(scanned.samples.is_empty());
        assert!(!scanned.corrupt);
        assert_eq!(scanned.skipped_lines, 0);
    }
}
