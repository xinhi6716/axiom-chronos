use crate::base::{self, goal::Goal, Failure, Res};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Path, PathBuf}};

const PACKET_BYTES: usize = 4000;

pub fn packet(store: &Path) -> Res<String> {
    Ok(build(store, &[])?.0)
}

pub fn packet_for_session(store: &Path, session: &str, leaves: &[(&str, &str)]) -> Res<String> {
    base::require_slug("session", session)?;
    let _lock = super::lock_store(store)?;
    let (text, leaves) = build(store, leaves)?;
    let dir = store.join("packets");
    fs::create_dir_all(&dir).map_err(io)?;
    let path = dir.join(format!("{session}.json"));
    let manifest = json!({"version": 1, "session": session, "leaves": leaves}).to_string();
    match optional(&path)? {
        Some(previous) if previous != manifest => return Err(Failure::new(
            "packet_manifest_conflict", format!("different leaves already recorded for {session}"),
        )),
        Some(_) => (),
        None => base::atomic_write(&path, manifest.as_bytes()).map_err(io)?,
    }
    Ok(text)
}

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn optional(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}

fn wish_record(store: &Path) -> Res<(PathBuf, Goal)> {
    let missing = || Failure::new("not_found", format!("no goal belongs to {}", store.display()));
    let wish = store.file_name().and_then(|name| name.to_str()).ok_or_else(missing)?;
    let project = store.parent().ok_or_else(missing)?;
    let root = project.parent().filter(|path| path.ends_with("orchestrate"))
        .and_then(Path::parent).ok_or_else(missing)?;
    if !base::is_wish_id(wish) {
        return Err(missing());
    }
    let mut matches = Vec::new();
    for entry in fs::read_dir(root.join("goals")).map_err(io)? {
        let entry = entry.map_err(io)?;
        let path = entry.path();
        if !entry.file_type().map_err(io)?.is_file() || path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        if let Some(goal) = optional(&path)?.and_then(|text| serde_json::from_str::<Goal>(&text).ok()) {
            if goal.wish_id.as_deref() == Some(wish)
                && goal.project.as_deref() == project.file_name().and_then(|name| name.to_str())
            {
                matches.push((path, goal));
            }
        }
    }
    matches.into_iter().min_by(|(a, _), (b, _)| a.cmp(b)).ok_or_else(missing)
}

fn append(text: &mut String, section: &str) -> bool {
    if section.len() > PACKET_BYTES - text.len() {
        return false;
    }
    text.push_str(section);
    true
}

fn label(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn status(store: &Path, goal: &Goal) -> Res<Value> {
    let Some(text) = optional(&store.join("status.json"))? else { return Ok(Value::Null) };
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| Failure::new("invalid_status", e.to_string()))?;
    if value["version"] != 1 || value["wish"].as_str() != goal.wish_id.as_deref() {
        return Err(Failure::new("invalid_status", "status.json has the wrong version or wish"));
    }
    Ok(value)
}

fn module_tag(units: &[&super::Unit], state: &Value) -> String {
    if let Some(unit) = state["running"].as_array().into_iter().flatten()
        .filter_map(|row| row["unit"].as_str())
        .find(|id| units.iter().any(|unit| unit.id == *id))
    {
        return format!("running {}", label(unit));
    }
    let standing: Vec<_> = units.iter().filter(|unit| unit.superseded_by().is_none()).collect();
    for failure in ["accept-failed", "review-failed"] {
        if standing.iter().any(|unit| unit.state == failure) {
            return failure.into();
        }
    }
    if !standing.is_empty() && standing.iter().all(|unit| unit.state == "verified") {
        "verified".into()
    } else if standing.is_empty() || standing.iter().all(|unit| unit.state == "reverted") {
        "reverted".into()
    } else {
        "planned".into()
    }
}

fn build(store: &Path, candidates: &[(&str, &str)]) -> Res<(String, Vec<Value>)> {
    let (goal_path, goal) = wish_record(store)?;
    let state = status(store, &goal)?;
    let pending = optional(&store.join("adjudication.pending"))?.unwrap_or_default();
    let gates = open_gates(store)?;
    let next = pending.lines().find(|line| !line.trim().is_empty())
        .or_else(|| gates.first().and_then(|gate| gate["question"].as_str()))
        .unwrap_or("none recorded");
    let next = label(next);
    let next = if next.len() > 512 { "see adjudication.pending or gates.md" } else { &next };
    let mut core = format!("PENDING DECISION: {next}\n");
    let summary = state["summary"].as_str().map(label);
    if let Some(summary) = summary.filter(|summary| summary.len() <= 512) {
        core.push_str(&format!("STATUS: {summary}\n"));
    }
    if let Some(playbook) = goal.other.get("playbook").and_then(Value::as_str).filter(|s| s.len() <= 64) {
        core.push_str(&format!("PLAYBOOK: {}\n", label(playbook)));
    }
    core.push_str("STORE REFERENCES: status.json; modules.md; units.tsv; gates.md; adjudication.pending; astra/ruling.md; evidence/\n");
    let inline = format!("WISH, verbatim:\n{}\n\n", goal.wish);
    let mut text = if inline.len() + core.len() <= PACKET_BYTES / 2 {
        inline
    } else {
        format!("WISH, file reference: {} (field: wish)\n\n", goal_path.display())
    };
    if text.len() > PACKET_BYTES || !append(&mut text, &core) {
        return Err(Failure::new("packet_budget", "wish reference and decision do not fit"));
    }

    for gate in gates {
        let line = format!("- open gate {}: {}\n", gate["id"], gate["question"]);
        if !append(&mut text, &line) { break }
    }
    let units = if store.join("units.tsv").is_file() { super::read_units(store)? } else { Vec::new() };
    let mut modules = BTreeMap::<&str, Vec<&super::Unit>>::new();
    for unit in &units {
        modules.entry(&unit.track).or_default().push(unit);
    }
    for unit in units.iter().filter(|unit| unit.state == "reverted" || unit.superseded_by().is_some()).take(5) {
        append(&mut text, &format!("- problem {}: {}\n", label(&unit.id), label(&unit.state)));
    }
    let mut leaves = Vec::new();
    let mut seen = BTreeSet::new();
    for &(id, skill) in candidates {
        base::require_slug("skill", id)?;
        if !skill.trim().is_empty() && !seen.contains(id)
            && append(&mut text, &format!("\nSKILL {id}:\n{skill}\n"))
        {
            leaves.push(json!({"id": id, "sha256": format!("{:x}", Sha256::digest(skill))}));
            seen.insert(id);
        }
    }
    for (module, units) in modules {
        if !append(&mut text, &format!("- {} [{}]\n", label(module), module_tag(&units, &state))) { break }
    }
    Ok((text, leaves))
}

fn open_gates(store: &Path) -> Res<Vec<Value>> {
    if !store.join("gates.md").is_file() { return Ok(Vec::new()) }
    let output = super::run(store, &["gate".into(), "list".into()], true, false);
    if output.exit_code != 0 {
        return Err(Failure::new("invalid_gates", output.stderr));
    }
    serde_json::from_str(&output.stdout).map_err(|e| Failure::new("invalid_gates", e.to_string()))
}
