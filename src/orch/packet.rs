use crate::base::{self, goal::Goal, Failure, Res};
use crate::seams::contracts::{PacketLeaf, PacketManifest};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const FALLBACK_BYTES: usize = 4000;
const REGISTRY: &str = include_str!("../../engine/registry/gates.json");

#[derive(Debug, Default)]
pub struct PacketExtras {
    pub digest: Vec<String>,
    pub git_head: Option<String>,
    pub graph: Option<String>,
    pub sources: BTreeMap<String, String>,
    pub stale_units: BTreeSet<String>,
    pub design: Option<String>,
}

type CoreBuilder = fn(&Path, Option<&Path>, Option<&str>) -> Res<String>;
static CORE_BUILDER: OnceLock<CoreBuilder> = OnceLock::new();

pub(crate) fn install_core_builder(build: CoreBuilder) {
    let _ = CORE_BUILDER.set(build);
}

pub(super) fn core_packet(store: &Path, repo: Option<&Path>, session: Option<&str>) -> Res<String> {
    match CORE_BUILDER.get() {
        Some(build) => build(store, repo, session),
        None => packet(store),
    }
}

pub fn packet(store: &Path) -> Res<String> {
    packet_with(store, &PacketExtras::default())
}

pub fn packet_with(store: &Path, extras: &PacketExtras) -> Res<String> {
    Ok(build(store, None, extras, &[])?.0)
}

pub fn packet_for_session(store: &Path, session: &str, leaves: &[(&str, &str)]) -> Res<String> {
    packet_for_session_with(store, session, &PacketExtras::default(), leaves)
}

pub fn packet_for_session_with(
    store: &Path,
    session: &str,
    extras: &PacketExtras,
    leaves: &[(&str, &str)],
) -> Res<String> {
    packet_for_session_at(store, session, None, extras, leaves)
}

pub(crate) fn packet_for_session_at(
    store: &Path,
    session: &str,
    repo: Option<&Path>,
    extras: &PacketExtras,
    leaves: &[(&str, &str)],
) -> Res<String> {
    base::require_slug("session", session)?;
    let (text, leaves) = build(store, repo, extras, leaves)?;
    let _lock = super::lock_store(store)?;
    let dir = store.join("packets");
    fs::create_dir_all(&dir).map_err(io)?;
    let path = dir.join(format!("{session}.json"));
    let manifest = serde_json::to_string(&PacketManifest {
        version: 1,
        session: session.into(),
        leaves,
    })
    .map_err(|e| Failure::new("invalid_manifest", e.to_string()))?;
    match optional(&path)? {
        Some(previous) if previous != manifest => {
            return Err(Failure::new(
                "packet_manifest_conflict",
                format!("different leaves already recorded for {session}"),
            ))
        }
        Some(_) => (),
        None => base::atomic_write(&path, manifest.as_bytes()).map_err(io)?,
    }
    Ok(text)
}

pub(crate) fn packet_preview(
    store: &Path, repo: &Path, extras: &PacketExtras, leaves: &[(&str, &str)],
) -> Res<String> {
    Ok(build(store, Some(repo), extras, leaves)?.0)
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

pub(crate) fn wish_record(store: &Path) -> Res<(PathBuf, Goal)> {
    let missing = || {
        Failure::new(
            "not_found",
            format!("no goal belongs to {}", store.display()),
        )
    };
    let wish = store
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(missing)?;
    let project = store.parent().ok_or_else(missing)?;
    let root = project
        .parent()
        .filter(|path| path.ends_with("orchestrate"))
        .and_then(Path::parent)
        .ok_or_else(missing)?;
    if !base::is_wish_id(wish) {
        return Err(missing());
    }
    let mut matches = Vec::new();
    for entry in fs::read_dir(root.join("goals")).map_err(io)? {
        let entry = entry.map_err(io)?;
        let path = entry.path();
        if !entry.file_type().map_err(io)?.is_file()
            || path.extension().is_none_or(|ext| ext != "json")
        {
            continue;
        }
        if let Some(goal) =
            optional(&path)?.and_then(|text| serde_json::from_str::<Goal>(&text).ok())
        {
            if goal.wish_id.as_deref() == Some(wish)
                && goal.project.as_deref() == project.file_name().and_then(|name| name.to_str())
            {
                matches.push((path, goal));
            }
        }
    }
    matches
        .into_iter()
        .min_by(|(a, _), (b, _)| a.cmp(b))
        .ok_or_else(missing)
}

fn packet_budget(registry_json: &str) -> Res<(usize, bool, String)> {
    let invalid = |message| Failure::new("registry_invalid", message);
    let registry: Value =
        serde_json::from_str(registry_json).map_err(|_| invalid("invalid gate registry JSON"))?;
    let entries = registry["entries"]
        .as_array()
        .ok_or_else(|| invalid("gate registry has no entries"))?;
    let mut matches = entries.iter().filter(|row| row["id"] == "budget.core-packet");
    let Some(row) = matches.next() else {
        return Ok((FALLBACK_BYTES, true, format!("fallback ({FALLBACK_BYTES} UTF-8 bytes)")));
    };
    if matches.next().is_some()
        || row["kind"] != "gate"
        || row["asserts"]["quantity"] != "estimated_context_tokens"
        || row["asserts"]["bound"] != "max"
    {
        return Err(invalid("invalid budget.core-packet gate"));
    }
    let limit = row["value"]
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| *limit > 0)
        .ok_or_else(|| invalid("budget.core-packet requires a positive integer"))?;
    Ok((limit, false, format!("budget.core-packet ({limit} estimated tokens)")))
}

fn pending_ticket(store: &Path) -> Res<Option<String>> {
    let mut pending = BTreeMap::new();
    let mut resolved = BTreeSet::new();
    for event in super::events::read_events(store, 0)? {
        let Some(id) = event.data["id"].as_str() else { continue };
        match event.kind.as_str() {
            "core_decision_pending" | "module_brief_pending" | "adjudication_pending"
                if !resolved.contains(id) =>
            {
                let role = match event.kind.as_str() {
                    "core_decision_pending" => "core",
                    "module_brief_pending" => "architect",
                    _ => "adjudicator",
                };
                pending.insert(id.to_owned(), (event.seq, role));
            }
            "decision_resolved" | "adjudication_resolved" => {
                resolved.insert(id.to_owned());
                pending.remove(id);
            }
            _ => {}
        }
    }
    Ok(pending.into_iter().min_by_key(|(_, (seq, _))| *seq)
        .map(|(id, (_, role))| format!("{id} ({role})")))
}

fn label(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn status(store: &Path, goal: &Goal) -> Res<Value> {
    let Some(text) = optional(&store.join("status.json"))? else {
        return Ok(Value::Null);
    };
    let value: Value =
        serde_json::from_str(&text).map_err(|e| Failure::new("invalid_status", e.to_string()))?;
    if value["version"] != 1 || value["wish"].as_str() != goal.wish_id.as_deref() {
        return Err(Failure::new(
            "invalid_status",
            "status.json has the wrong version or wish",
        ));
    }
    Ok(value)
}

fn module_tag(units: &[&super::Unit], running: &BTreeSet<String>) -> String {
    if let Some(unit) = units.iter().find(|u| running.contains(&u.id)) {
        return format!("running {}", label(&unit.id));
    }
    let standing: Vec<_> = units
        .iter()
        .filter(|unit| unit.superseded_by().is_none())
        .collect();
    for failure in ["accept-failed", "review-failed"] {
        if standing.iter().any(|unit| unit.state == failure) {
            return failure.into();
        }
    }
    if !standing.is_empty() && standing.iter().all(|unit| unit.state == "verified") {
        "verified".into()
    } else if !units.is_empty()
        && (standing.is_empty() || standing.iter().all(|unit| unit.state == "reverted"))
    {
        "reverted".into()
    } else {
        "planned".into()
    }
}

fn matches_checkout(repo: &Path, unit: &super::Unit, rows: &[super::Evidence]) -> bool {
    let Some(verify) = rows.iter().rfind(|row| row.kind == "verify") else {
        return false;
    };
    let Some(brief) = fs::read_to_string(&unit.brief)
        .ok()
        .and_then(|text| super::parse_brief(&text).ok())
    else {
        return false;
    };
    let tree = super::snapshot(repo, &brief.scope);
    !tree.is_empty() && verify.commit == tree
}

fn build(
    store: &Path,
    repo: Option<&Path>,
    extras: &PacketExtras,
    candidates: &[(&str, &str)],
) -> Res<(String, Vec<PacketLeaf>)> {
    let (budget, use_bytes, budget_source) = packet_budget(REGISTRY)?;
    let size = |text: &str| if use_bytes { text.len() } else { base::estimate_context_tokens(text) };
    let append = |text: &mut String, section: &str| {
        if size(section) > budget.saturating_sub(size(text)) {
            return false;
        }
        text.push_str(section);
        true
    };
    let (goal_path, goal) = wish_record(store)?;
    let repo = repo.or_else(|| goal.cwd.as_deref().map(Path::new));
    let state = status(store, &goal)?;
    let pending = optional(&store.join("adjudication.pending"))?.unwrap_or_default();
    let ticket = pending_ticket(store)?;
    let gates = open_gates(store)?;
    let next = ticket
        .as_deref()
        .or_else(|| pending.lines().find(|line| !line.trim().is_empty()))
        .or_else(|| gates.first().and_then(|gate| gate["question"].as_str()))
        .unwrap_or("none recorded");
    let next = label(next);
    let next = if next.len() > 512 {
        "see events.jsonl, adjudication.pending or gates.md"
    } else {
        &next
    };
    let mut core = format!("PENDING DECISION: {next}\nPACKET BUDGET: {budget_source}\n");
    let summary = state["summary"].as_str().map(label);
    if let Some(summary) = summary.filter(|summary| summary.len() <= 512) {
        core.push_str(&format!("STATUS: {summary}\n"));
    }
    if let Some(playbook) = goal
        .other
        .get("playbook")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 64)
    {
        core.push_str(&format!("PLAYBOOK: {}\n", label(playbook)));
    }
    let verdict = match goal.status.as_str() {
        "blocked" | "inconclusive" => "postmortem",
        "done" => "ship",
        _ if ticket.is_some() || !gates.is_empty() || !pending.trim().is_empty() => "ratify",
        _ => "continue",
    };
    core.push_str(&format!("VERDICT: {verdict}\nSTORE REFERENCES: status.json; modules.md; units.tsv; claims.tsv; gates.md; events.jsonl; adjudication.pending; astra/ruling.md; reports/; launch.json\n"));
    let inline = format!("WISH, verbatim:\n{}\n\n", goal.wish);
    let reference = format!(
        "WISH, file reference: {} (field: wish)\n\n",
        goal_path.display()
    );
    let (mut text, upgrade) = if size(&inline) <= size(&reference) {
        (inline, None)
    } else {
        (reference, Some(inline))
    };
    let wish_header = text.len();
    if !append(&mut text, &core) {
        return Err(Failure::new(
            "packet_budget",
            "wish reference and decision do not fit",
        ));
    }

    for gate in gates {
        let line = format!("- open gate {}: {}\n", gate["id"], gate["question"]);
        if !append(&mut text, &line) {
            break;
        }
    }
    if let Some(ruling) = optional(&store.join("astra/ruling.md"))? {
        if !ruling.trim().is_empty() {
            append(&mut text, &format!("RULING:\n{}\n", ruling.trim_end()));
        }
    }
    if let Some(plan) = optional(&store.join("astra/plan-final.md"))? {
        let items = super::parse_plan(&plan);
        if !items.is_empty() {
            let heading = "PLAN ITEMS (astra/plan-final.md):\n";
            let mut titles = heading.to_owned();
            let mut ids = heading.to_owned();
            for item in items {
                titles.push_str(&format!("- {} {}\n", item.id, label(&item.title)));
                ids.push_str(&format!("- {}\n", item.id));
            }
            if !append(&mut text, &titles) && !append(&mut text, &ids) {
                return Err(Failure::new("packet_budget", "the saved plan item IDs do not fit"));
            }
        }
    }
    if let Some(inline) = upgrade {
        if size(&inline).saturating_add(size(&text[wish_header..])) <= budget {
            text.replace_range(..wish_header, &inline);
        }
    }
    if let Some(design) = &extras.design {
        if !append(&mut text, design) {
            append(&mut text, "DESIGN references: skills/poteto-mode/SKILL.md#principles; skills/figure-it-out/SKILL.md\n");
        }
    }
    if let Some(head) = &extras.git_head {
        append(&mut text, &format!("GIT HEAD: {}\n", label(head)));
    }
    if let Some(graph) = &extras.graph {
        append(&mut text, &format!("GRAPH: {}\n", label(graph)));
    }
    for (name, result) in &extras.sources {
        append(
            &mut text,
            &format!("SOURCE {}: {}\n", label(name), label(result)),
        );
    }
    for line in &extras.digest {
        append(&mut text, &format!("MEMORY: {}\n", label(line)));
    }
    let map = crate::base::read_view::read_optional(store.join("modules.md"))
        .map_err(io)?
        .map(|s| super::parse_map(&s))
        .transpose()
        .map_err(|e| Failure::new("invalid_map", e))?;
    let mapped_tracks: BTreeSet<_> = map
        .iter()
        .flat_map(|m| &m.modules)
        .map(|module| module.id.as_str())
        .collect();
    let mut units = if store.join("units.tsv").try_exists().map_err(io)? {
        super::read_units(store)?
    } else {
        Vec::new()
    };
    for unit in &mut units {
        if unit.superseded_by().is_none() && unit.state != "reverted" {
            let rows = super::evidence(store, &unit.id)?;
            if !rows.is_empty() || unit.state == "verified" {
                let needs_accept = if map.is_some() {
                    mapped_tracks.contains(unit.track.as_str())
                } else {
                    rows.iter().any(|r| r.kind == "accept")
                };
                unit.state = super::derive_unit_state(store, &unit.id, &rows, needs_accept);
            }
            if unit.state == "verified"
                && (extras.stale_units.contains(&unit.id)
                    || repo.is_none_or(|repo| !matches_checkout(repo, unit, &rows)))
            {
                unit.state = "reverted".into();
            }
        }
    }
    let mut modules = BTreeMap::<&str, Vec<&super::Unit>>::new();
    for unit in &units {
        modules.entry(&unit.track).or_default().push(unit);
    }
    let red_full = super::full_evidence(store)?
        .into_iter()
        .rfind(|r| r.kind == "full")
        .filter(|r| r.exit_code != 0);
    if let Some(row) = &red_full {
        append(
            &mut text,
            &format!(
                "- problem full test: {} (exit {})\n",
                label(&row.command),
                row.exit_code
            ),
        );
    }
    for unit in units
        .iter()
        .filter(|unit| unit.state == "reverted" || unit.superseded_by().is_some())
        .take(5 - usize::from(red_full.is_some()))
    {
        append(
            &mut text,
            &format!("- problem {}: {}\n", label(&unit.id), label(&unit.state)),
        );
    }
    let running = if store.join("claims.tsv").try_exists().map_err(io)? {
        super::read_claims(store)?
            .into_iter()
            .map(|claim| claim.unit)
            .collect()
    } else {
        state["running"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["unit"].as_str().map(str::to_owned))
            .collect()
    };
    let mut tags = BTreeMap::new();
    if let Some(map) = &map {
        for m in &map.modules {
            modules.entry(&m.id).or_default();
        }
    }
    for (module, units) in modules {
        tags.insert(module, module_tag(&units, &running));
    }
    for (&module, tag) in &tags {
        let mut tag = tag.clone();
        if tag == "planned" {
            let deps: Vec<_> = map
                .iter()
                .flat_map(|m| &m.modules)
                .filter(|m| m.id == module)
                .flat_map(|m| &m.depends)
                .filter(|d| !tags.get(d.as_str()).is_some_and(|t| t == "verified"))
                .cloned()
                .collect();
            if !deps.is_empty() {
                tag = format!("waiting {}", deps.join(","));
            }
        }
        if !append(&mut text, &format!("- {} [{tag}]\n", label(module))) {
            break;
        }
    }
    let mut leaves = Vec::new();
    let mut seen = BTreeSet::new();
    for &(id, skill) in candidates {
        base::require_slug("skill", id)?;
        if !seen.insert(id) {
            continue;
        }
        let path = format!("skills/{id}/SKILL.md");
        if !skill.trim().is_empty() && append(&mut text, &format!("\nSKILL {id}:\n{skill}\n")) {
            leaves.push(PacketLeaf {
                path,
                sha256: format!("{:x}", Sha256::digest(skill)),
            });
        } else {
            append(&mut text, &format!("SKILL reference: {path}\n"));
        }
    }
    Ok((text, leaves))
}

fn open_gates(store: &Path) -> Res<Vec<Value>> {
    if !store.join("gates.md").try_exists().map_err(io)? {
        return Ok(Vec::new());
    }
    let output = super::run(store, &["gate".into(), "list".into()], true, false);
    if output.exit_code != 0 {
        return Err(Failure::new("invalid_gates", output.stderr));
    }
    serde_json::from_str(&output.stdout).map_err(|e| Failure::new("invalid_gates", e.to_string()))
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn core_packet_budget_falls_back_only_when_the_row_is_missing() {
        assert_eq!(
            packet_budget(r#"{"entries":[]}"#).unwrap(),
            (4000, true, "fallback (4000 UTF-8 bytes)".into())
        );
        assert_eq!(
            packet_budget(r#"{"entries":[{"id":"budget.core-packet"}]}"#)
                .unwrap_err().kind,
            "registry_invalid",
        );
    }
}
