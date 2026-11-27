use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, path::{Component, Path}};

fn finding_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    matches!(bytes.first(), Some(b'H' | b'M' | b'L'))
        && bytes.len() > 1
        && bytes[1..].iter().all(u8::is_ascii_digit)
}

fn findings(review: &str) -> Result<BTreeMap<&str, &str>, String> {
    let mut result = BTreeMap::new();
    for line in review.lines().filter_map(|line| line.strip_prefix("- ")) {
        let (id, description) = line.split_once(' ').unwrap_or((line, ""));
        if !finding_id(id) {
            continue;
        }
        let (_, disposition) = description.rsplit_once(" -> ")
            .ok_or_else(|| format!("{id} has no disposition"))?;
        if result.insert(id, disposition).is_some() {
            return Err(format!("duplicate finding {id}"));
        }
    }
    Ok(result)
}

fn hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ruling_id(text: &str) -> bool {
    let parts: Vec<_> = text.split('-').collect();
    matches!(parts.as_slice(), ["AM", year, month, day, number]
        if year.len() == 4 && month.len() == 2 && day.len() == 2 && !number.is_empty()
            && [year, month, day, number].iter().all(|part| part.bytes().all(|b| b.is_ascii_digit())))
}

pub fn validate_coverage(
    review: &str, manifest: &Value, commit_exists: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let findings = findings(review)?;
    for (&id, &disposition) in &findings {
        if let Some(commit) = disposition.strip_prefix("fixed ") {
            if !(7..=40).contains(&commit.len()) || !hex(commit, commit.len()) || !commit_exists(commit) {
                return Err(format!("{id} names a missing fixing commit"));
            }
        } else if let Some(reason) = disposition.strip_prefix("recorded: ") {
            if reason.is_empty() || (!id.starts_with('L') && !reason.split_ascii_whitespace().any(ruling_id)) {
                return Err(format!("{id} has no core ruling"));
            }
        } else {
            return Err(format!("{id} has no valid disposition"));
        }
    }

    let mut coverage = BTreeMap::new();
    for line in review.lines().filter_map(|line| line.strip_prefix("- case ")) {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let [key, sha, outcome] = &fields[..] else {
            return Err(format!("invalid coverage line: {line}"));
        };
        if !hex(sha, 64) || (*outcome != "ok" && outcome.split(',').any(|id| !findings.contains_key(id))) {
            return Err(format!("invalid review result for {key}"));
        }
        if coverage.insert(*key, *sha).is_some() {
            return Err(format!("duplicate review coverage for {key}"));
        }
    }
    let baseline = manifest["baseline"].as_array().ok_or("missing baseline")?;
    for entry in baseline {
        let key = ["view", "state", "lang", "theme", "size"].map(|field| entry[field].as_str());
        let [Some(view), Some(state), Some(lang), Some(theme), Some(size)] = key else {
            return Err("invalid baseline review key".into());
        };
        let case = format!("{view}/{state}/{lang}/{theme}/{size}");
        let sha = coverage.remove(case.as_str()).ok_or_else(|| format!("missing review coverage for {case}"))?;
        if entry["sha256"].as_str() != Some(sha) {
            return Err(format!("review hash differs from baseline for {case}"));
        }
    }
    if let Some(key) = coverage.keys().next() {
        return Err(format!("review coverage has no baseline case {key}"));
    }
    Ok(())
}

fn artifact(entry: &Value) -> Result<(&Path, &str), String> {
    let path = Path::new(entry["file"].as_str().ok_or("missing pair file")?);
    let digest = entry["sha256"].as_str().filter(|value| hex(value, 64)).ok_or("invalid pair hash")?;
    Ok((path, digest))
}

pub fn pair_file(entry: &Value) -> Result<(&Path, &str), String> {
    let (path, digest) = artifact(entry)?;
    if path.components().count() != 3
        || path.components().any(|c| !matches!(c, Component::Normal(_)))
        || !path.starts_with("files/pairs")
        || path.extension().and_then(|part| part.to_str()) != Some("png")
    {
        return Err("invalid pair path".into());
    }
    Ok((path, digest))
}

pub fn before_records<'a>(id: &str, entry: &'a Value) -> Result<Option<Vec<(&'a Path, &'a str)>>, String> {
    if ["ruling", "monitor", "failure_log"].iter().all(|key| entry.get(key).is_none()) {
        return Ok(None);
    }
    let shape = (id, entry["ruling"].as_str(), entry.as_object().map(|fields| fields.len()));
    match shape {
        ("H7", Some("AM-2026-11-28-219"), Some(3)) => {
            let monitor = artifact(&entry["monitor"])?;
            let log = artifact(&entry["failure_log"])?;
            if monitor.0.as_os_str() != "files/pairs/H7.monitor.txt"
                || log.0.as_os_str() != "files/pairs/H7.failure.log"
                || monitor.1 == log.1
            {
                return Err("H7 requires its distinct monitor record and failure log".into());
            }
            Ok(Some(vec![monitor, log]))
        }
        ("H8", Some("AM-2026-11-28-220"), Some(2)) => {
            let log = artifact(&entry["failure_log"])?;
            if log.0.as_os_str() != "files/pairs/H8.failure.log" {
                return Err("H8 requires its beta.1 failure log".into());
            }
            Ok(Some(vec![log]))
        }
        _ => Err(format!("{id} has no ruling for record-based before evidence")),
    }
}

pub fn validate_pair_manifest(review: &str, manifest: &Value) -> Result<(), String> {
    let mut missing: BTreeSet<_> = findings(review)?.into_iter()
        .filter_map(|(id, disposition)| disposition.starts_with("fixed ").then_some(id))
        .collect();
    if missing.is_empty() {
        return Err("visual review has no fixed interaction findings".into());
    }
    let pairs = manifest["pairs"].as_array().ok_or("missing before/after pairs")?;
    for pair in pairs {
        let id = pair["finding"].as_str().ok_or("pair has no finding id")?;
        if !missing.remove(id) {
            return Err(format!("unexpected or duplicate pair for {id}"));
        }
        let (after, after_sha) = pair_file(&pair["after"])?;
        let distinct = match before_records(id, &pair["before"])? {
            Some(records) => records.iter().all(|&(_, digest)| digest != after_sha),
            None => {
                let (before, before_sha) = pair_file(&pair["before"])?;
                before != after && before_sha != after_sha
            }
        };
        if !distinct {
            return Err(format!("{id} must have distinct before/after evidence"));
        }
    }
    if let Some(id) = missing.first() {
        return Err(format!("{id} is missing a before/after pair"));
    }
    Ok(())
}
