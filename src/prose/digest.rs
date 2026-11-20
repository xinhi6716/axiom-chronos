use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{style::words, text::*, visuals, Hit};

#[derive(Default)]
struct Unit {
    state: Option<String>,
    confidence: Option<String>,
    needs_capture_note: bool,
}

#[derive(Default)]
struct Digest {
    units: BTreeMap<String, Unit>,
    mentioned_units: BTreeSet<String>,
    confidence: BTreeSet<String>,
    paths: BTreeSet<String>,
    urls: BTreeSet<String>,
    numbers: BTreeSet<String>,
    captures: BTreeSet<String>,
    waiting: Option<Result<Vec<String>, ()>>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Url,
    Path,
    Unit,
    Number,
}

fn references(text: &str) -> Vec<(Kind, &str)> {
    let mut out = Vec::new();
    let mut used = Vec::new();
    for m in urls().find_iter(text) {
        let s = trim_destination(m.as_str());
        out.push((Kind::Url, s));
        used.push(m.start()..m.start() + s.len());
    }
    for link in links().captures_iter(text) {
        let m = link.get(2).unwrap();
        if !m.as_str().starts_with('#')
            && !used
                .iter()
                .any(|range| range.start <= m.start() && range.end >= m.end())
        {
            out.push((Kind::Path, m.as_str()));
        }
        used.push(m.range());
    }
    let masked = mask(text, used);
    let mut used = Vec::new();
    for (kind, re) in [(Kind::Path, path_pattern()), (Kind::Unit, unit_pattern())] {
        for m in re.find_iter(&masked) {
            if used
                .iter()
                .any(|span: &std::ops::Range<usize>| span.start < m.end() && m.start() < span.end)
            {
                continue;
            }
            let item = trim_destination(&text[m.range()]);
            out.push((kind, item));
            used.push(m.range());
        }
    }
    let masked = mask(&masked, used);
    for m in
        rx!(r"(?:^|[^\p{L}\p{N}_])([+-]?\d+(?:[.,]\d+)*(?:[eE][+-]?\d+)?%?)").captures_iter(&masked)
    {
        let m = m.get(1).unwrap();
        let following = masked[m.end()..].chars().next();
        if !following.is_some_and(|c| c.is_alphabetic() || c == '_') {
            out.push((Kind::Number, &text[m.range()]));
        }
    }
    out
}

fn normalized_path(path: &str) -> String {
    path.strip_prefix("./").unwrap_or(path).replace('\\', "/")
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

fn tiers() -> &'static regex::Regex {
    rx!(
        r"(?i)\b(?:direct|inferred|unknown|supported|speculative)\s+(?:confidence|claim|finding|tier|evidence)\b|\b(?:confidence|tier)\s*(?::|=|is)?\s*(?:direct|inferred|unknown|supported|speculative)\b"
    )
}

fn tier_words() -> &'static regex::Regex {
    rx!(r"(?i)\b(?:direct|inferred|unknown|supported|speculative)\b")
}

fn states() -> &'static regex::Regex {
    rx!(
        r"(?i)\b(?:not\s+|never\s+|un)?(?:verified|blocked|ready|running|built|unreviewed|queued|pending|superseded|accept-failed|review-failed|failed|planned|merged|done|passed|succeeded|closed)\b"
    )
}

fn canonical_state(state: &str) -> String {
    match state.to_lowercase().as_str() {
        "built" | "unreviewed" => "unreviewed".into(),
        "done" | "passed" | "succeeded" => "verified".into(),
        state if state.starts_with("superseded") => "superseded".into(),
        state => state.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

impl Digest {
    fn record_text(&mut self, text: &str) {
        for (kind, item) in references(text) {
            match kind {
                Kind::Path => self.paths.insert(normalized_path(item)),
                Kind::Url => self.urls.insert(item.into()),
                Kind::Unit => self.mentioned_units.insert(item.to_ascii_lowercase()),
                Kind::Number => self.numbers.insert(item.into()),
            };
        }
    }

    fn record_waiting(&mut self, items: &Value) {
        let waiting = self.waiting.get_or_insert_with(|| Ok(Vec::new()));
        let Ok(ids) = waiting else {
            return;
        };
        let parsed: Option<Vec<_>> = items.as_array().and_then(|items| {
            items
                .iter()
                .map(|item| {
                    let id = item.as_str().or_else(|| field(item, "id"))?.trim();
                    (!id.is_empty()).then(|| id.to_owned())
                })
                .collect()
        });
        match parsed {
            Some(parsed) => ids.extend(parsed),
            None => *waiting = Err(()),
        }
    }

    fn record_json(&mut self, value: &Value) {
        match value {
            Value::Object(entries) => {
                let state = field(value, "state").map(canonical_state);
                let confidence = field(value, "confidence")
                    .or_else(|| field(value, "tier"))
                    .map(str::to_ascii_lowercase);
                if let Some(c) = &confidence {
                    self.confidence.insert(c.clone());
                }
                if let Some(captures) = value.get("captures").and_then(Value::as_array) {
                    for path in captures
                        .iter()
                        .filter_map(|v| v.as_str().or_else(|| field(v, "path")))
                    {
                        if urls().is_match(path) {
                            self.urls.insert(path.into());
                        } else {
                            self.paths.insert(normalized_path(path));
                        }
                        self.captures.insert(normalized_path(path));
                    }
                }
                if let Some(id) = field(value, "unit_id").or_else(|| field(value, "id")) {
                    let visible =
                        value.get("visible_surface").and_then(Value::as_bool) == Some(true);
                    let has_capture =
                        value
                            .get("captures")
                            .and_then(Value::as_array)
                            .is_some_and(|a| {
                                a.iter().any(|v| {
                                    v.as_str()
                                        .or_else(|| field(v, "path"))
                                        .is_some_and(|s| !s.is_empty())
                                })
                            });
                    if state.is_some()
                        || confidence.is_some()
                        || visible
                        || unit_pattern().is_match(id)
                    {
                        let unit = self.units.entry(id.to_ascii_lowercase()).or_default();
                        if state.is_some() {
                            unit.state = state;
                        }
                        if confidence.is_some() {
                            unit.confidence = confidence;
                        }
                        unit.needs_capture_note |= visible && !has_capture;
                    }
                }
                if let Some(items) = value.get("waiting_on_owner") {
                    self.record_waiting(items);
                }
                for child in entries.values() {
                    self.record_json(child);
                }
            }
            Value::Array(values) => values.iter().for_each(|v| self.record_json(v)),
            Value::String(text) => self.record_text(text),
            Value::Number(n) => {
                self.numbers.insert(n.to_string());
                if let Some(number) = n.as_f64().filter(|v| n.is_f64() && v.fract() == 0.0) {
                    let integer = if number == 0.0 { 0.0 } else { number };
                    self.numbers.insert(integer.to_string());
                }
            }
            _ => {}
        }
    }

    fn parse(text: &str) -> Self {
        let mut snapshot = Self::default();
        if let Ok(data) = serde_json::from_str(text) {
            snapshot.record_json(&data);
        } else {
            for line in text.lines() {
                if let Some(items) = line.trim_start().strip_prefix("waiting_on_owner:") {
                    let items = serde_json::from_str(items).unwrap_or(Value::Null);
                    snapshot.record_waiting(&items);
                    snapshot.record_json(&items);
                    continue;
                }
                if let Ok(json) = serde_json::from_str::<Value>(line.trim()) {
                    if json.is_object() {
                        snapshot.record_json(&json);
                        continue;
                    }
                }
                snapshot.record_text(line);
                if let Some(parts) = rx!(r"(?i)^\s*(?:[-*]\s+)?([\w.-]+)\s*(?:[:|]\s*|\s+)(verified|blocked|ready|running|built|unreviewed|queued|pending|superseded|accept-failed|review-failed|failed|planned|merged|done|closed)\b").captures(line) {
                    snapshot.units.entry(parts[1].to_ascii_lowercase()).or_default().state = Some(canonical_state(&parts[2]));
                }
                if let Some(tier) = tiers()
                    .find(line)
                    .and_then(|m| tier_words().find(m.as_str()))
                {
                    snapshot
                        .confidence
                        .insert(tier.as_str().to_ascii_lowercase());
                }
            }
        }
        snapshot
    }

    fn check_refs(&self, text: &str, line: usize, label: bool, out: &mut Vec<Hit>) {
        let labeled = !label && rx!(r"(?i)(?:^\s*(?:[-*]\s+)?(?:measured|inferred|guess)\b|\b(?:measured|inferred)\s+(?:from|at|by|in)\b|\((?:measured|inferred|guess)\)|\b(?:my|our) guess\b)").is_match(&visible(text));
        for (kind, item) in references(text) {
            let rule = match kind {
                Kind::Path if !self.paths.contains(&normalized_path(item)) => "digest-path",
                Kind::Url if !self.urls.contains(item) => "digest-url",
                Kind::Unit
                    if !self.units.contains_key(&item.to_ascii_lowercase())
                        && !self.mentioned_units.contains(&item.to_ascii_lowercase()) =>
                {
                    "digest-unit"
                }
                Kind::Number if !self.numbers.contains(item) && !labeled => "digest-number",
                _ => continue,
            };
            hit(out, rule, line, text);
        }
        for link in links().captures_iter(text) {
            if link[0].starts_with('!') && !self.captures.contains(&normalized_path(&link[2])) {
                hit(out, "digest-image", line, text);
            }
        }
    }

    fn check_claims(&self, text: &str, line: usize, out: &mut Vec<Hit>) {
        let plain = mask(
            text,
            links()
                .captures_iter(text)
                .filter_map(|m| m.get(2).map(|m| m.range()))
                .chain(urls().find_iter(text).map(|m| m.range())),
        );
        let known_ids = rx!(r"[\w.-]+")
            .find_iter(&plain)
            .filter_map(|m| {
                let id = m.as_str().trim_end_matches('.');
                self.units
                    .get(&id.to_ascii_lowercase())
                    .map(|unit| (m.start(), m.start() + id.len(), unit))
            })
            .collect::<Vec<_>>();
        for (i, &(start, end, unit)) in known_ids.iter().enumerate() {
            let next = known_ids
                .get(i + 1)
                .map_or(plain.len(), |(start, _, _)| *start);
            let statement = &plain[end..next];
            let prefix = &plain[..start];
            let preceding = prefix.rsplit([',', ';']).next().unwrap_or("");
            let state = states()
                .find(statement)
                .or_else(|| (i == 0).then(|| states().find(preceding)).flatten());
            if let Some(state) = state {
                if unit.state.as_deref() != Some(&canonical_state(state.as_str())) {
                    hit(out, "digest-state", line, text);
                }
            }
            for tier in tiers()
                .find_iter(statement)
                .filter_map(|m| tier_words().find(m.as_str()))
            {
                if unit.confidence.as_deref() != Some(&tier.as_str().to_ascii_lowercase()) {
                    hit(out, "digest-confidence", line, text);
                }
            }
        }
        if known_ids.is_empty() {
            for tier in tiers()
                .find_iter(&plain)
                .filter_map(|m| tier_words().find(m.as_str()))
            {
                if !self
                    .confidence
                    .contains(&tier.as_str().to_ascii_lowercase())
                {
                    hit(out, "digest-confidence", line, text);
                }
            }
        }
    }
}

fn mentions(text: &str, id: &str) -> bool {
    rx!(r"[\w.-]+")
        .find_iter(text)
        .any(|m| m.as_str().trim_end_matches('.').eq_ignore_ascii_case(id))
}

pub(super) fn run(doc: &Markdown<'_>, digest: &str, out: &mut Vec<Hit>) {
    let snapshot = Digest::parse(digest);
    let mut first = None;
    for para in doc.paragraphs() {
        let joined = para
            .iter()
            .map(|(_, raw)| *raw)
            .collect::<Vec<_>>()
            .join("\n");
        let plain = visible(&joined);
        if first.is_none() && !plain.trim_start().starts_with(['#', '|']) {
            if let Some(span) = sentence_ranges(&plain).first() {
                first = Some((para[0].0, joined[span.clone()].to_owned()));
            }
        }
        for span in sentence_ranges(&plain) {
            let raw = &joined[span.clone()];
            let offset = span.start + raw.len() - raw.trim_start().len();
            let line = para[0].0 + joined[..offset].bytes().filter(|&b| b == b'\n').count();
            let clean = rx!(r"^\s*\d+[.)]\s+").replace(raw, "");
            snapshot.check_refs(&clean, line, false, out);
            snapshot.check_claims(&clean, line, out);
        }
    }
    for fence in doc.fences.iter().filter(|f| visuals::is_mermaid(f)) {
        for (line, label) in visuals::parse(fence).labels {
            snapshot.check_refs(label, line, true, out);
        }
    }
    if let Some(Ok(waiting)) = &snapshot.waiting {
        let (line, lead) = first
            .as_ref()
            .map_or((1, ""), |(line, text)| (*line, text.as_str()));
        let negative = rx!(r"(?i)\b(?:nothing|no (?:items?|decisions?|approvals?|requests?|action)|none)\b.{0,40}\b(?:wait\w*|pending|required|needed)\b|\byou (?:have|need) nothing\b").is_match(lead);
        if if waiting.is_empty() {
            !negative
        } else {
            negative || !waiting.iter().any(|id| mentions(lead, id))
        } {
            hit(out, "digest-wait-lead", line, lead);
        }
        for id in waiting {
            if !doc.prose.iter().any(|(_, text)| mentions(text, id)) {
                hit(out, "digest-wait-item", 1, id);
            }
        }
    } else {
        hit(
            out,
            "digest-wait-unknown",
            1,
            "waiting_on_owner must be an array of item IDs",
        );
    }
    for (id, _) in snapshot
        .units
        .iter()
        .filter(|(_, unit)| unit.needs_capture_note)
    {
        let mut noted = false;
        let mut described = false;
        for para in doc.paragraphs() {
            let joined = para
                .iter()
                .map(|(_, raw)| *raw)
                .collect::<Vec<_>>()
                .join(" ");
            if mentions(&joined, id) && joined.contains("No screenshot yet") {
                noted = true;
                let detail = joined.replace("No screenshot yet", "");
                described |= words(&detail) >= 4 && rx!(r"(?i)\b(?:add\w*|remov\w*|chang\w*|show\w*|display\w*|hid\w*|mov\w*|open\w*|render\w*|appear\w*|replac\w*|rename\w*)\b").is_match(&detail);
            }
        }
        if !noted {
            hit(out, "digest-screenshot", 1, id);
        } else if !described {
            hit(out, "digest-visible-change", 1, id);
        }
    }
}
