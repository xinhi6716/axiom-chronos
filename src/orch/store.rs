use crate::base::{self, Failure, Res};
use crate::orch::{parse_brief, Brief};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const HEADER: &str = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief";
const COMMANDS: &str = "init, map, status, unit add|set|get|list|counts, ready, verify <unit> --repo <dir>, accept <module> --repo <dir>, review <unit> --repo <dir> --reviewer chronos:reviewer --verdict-file <path>, fulltest --repo <dir> [--command <cmd>], evidence <unit>, handoff [--module <m>] --next <text> [--in-flight|--stuck|--decisions <text>] [--repo <dir>], resume [--module <m>] [--repo <dir>], release <unit> --attempt <id>, unit supersede <unit> --by <unit>, unit add <id> --track <t> [--brief <path>] [--fixes <old>] [--routing <tier>/<effort> --reason <text>], waive <unit> <n> --reason <text>, inbox push|count|drain, ledger record|check|summary, gate park|resolve|list, standing show|add, frontier show, map [--repo <dir>], module-context <module> --repo <dir>, schedule next [--cursor N] [--timeout S] | claim <module> | release <module> --reason <text>, activity start|finish --module <m> --actor core|dispatcher --phase brief|review|decide [--id <id>], setup start --repo <dir> | status | keep <id>... | cancel [<id>...], selfcheck <unit> --repo <dir> (bridge orch tool), verify <unit> --repo <dir> --refresh-proof";
const SUPERSEDED: &str = "superseded";
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unit {
    pub id: String,
    pub track: String,
    pub state: String,
    pub branch: String,
    pub pr: String,
    pub sha: String,
    pub brief: String,
}
impl Unit {
    pub fn superseded_by(&self) -> Option<&str> {
        self.state.strip_prefix(SUPERSEDED)?.strip_prefix(':')
    }
    fn state_name(&self) -> &str {
        if self.superseded_by().is_some() {
            SUPERSEDED
        } else {
            &self.state
        }
    }
    pub(crate) fn refuse_superseded(&self) -> Res<()> {
        match self.superseded_by() {
            Some(by) => Err(Failure::new(
                "superseded",
                format!(
                    "unit {} was superseded by {by}; work on {by} instead",
                    self.id
                ),
            )),
            None => Ok(()),
        }
    }
}
/// The unit whose result counts for `unit`: itself, or the end of its replacement chain. `None` when that chain is broken.
pub fn standing_unit<'a>(units: &'a [Unit], unit: &'a Unit) -> Option<&'a Unit> {
    let mut current = unit;
    for _ in 0..=units.len() {
        let Some(by) = current.superseded_by() else {
            return Some(current);
        };
        current = units.iter().find(|u| u.id == by)?;
    }
    None
}
#[derive(Debug, Clone)]
pub struct Output {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}
pub fn store_for(home: &Path, project: &str) -> Res<PathBuf> {
    base::require_slug("project", project)?;
    wish_store(home, project, current_wish(home, project)?.as_deref())
}
pub use crate::base::is_wish_id;
pub use crate::base::wish_store;
pub fn wish_stores(project_store: &Path) -> Vec<PathBuf> {
    let mut stores: Vec<_> = std::fs::read_dir(project_store)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && entry.file_name().to_str().is_some_and(is_wish_id)
        })
        .map(|entry| entry.path())
        .collect();
    stores.sort();
    stores
}
pub fn current_wish(home: &Path, project: &str) -> Res<Option<String>> {
    base::require_slug("project", project)?;
    let entries = match std::fs::read_dir(home.join("goals")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(e)),
    };
    let mut active: Option<String> = None;
    let mut any: Option<String> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(goal) = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<base::goal::Goal>(&b).ok())
        else {
            continue;
        };
        if goal.project.as_deref() != Some(project) {
            continue;
        }
        if let Some(id) = goal.wish_id {
            if goal.status == "active" && active.as_ref().map_or(true, |old| id > *old) {
                active = Some(id.clone());
            }
            if any.as_ref().map_or(true, |old| id > *old) {
                any = Some(id);
            }
        }
    }
    Ok(active.or(any))
}
pub fn store_for_goal(home: &Path, goal: &base::goal::Goal) -> Res<PathBuf> {
    let project = goal
        .project
        .as_deref()
        .ok_or_else(|| fail("goal has no project"))?;
    wish_store(home, project, goal.wish_id.as_deref())
}
#[track_caller]
pub(crate) fn storage_context(store: &Path) -> Res<(std::path::PathBuf, crate::storage::Owner)> {
    let name = store
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let wish = is_wish_id(&name).then_some(name);
    let project_dir = if wish.is_some() {
        store.parent().unwrap_or(store)
    } else {
        store
    };
    let project = project_dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let home = match project_dir
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "orchestrate"))
        .and_then(Path::parent)
    {
        Some(home) => home.to_path_buf(),
        None => crate::base::axiom_home()?,
    };
    Ok((home, crate::storage::Owner { project, wish }))
}

pub use crate::base::wish_of_store;
fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}
fn fail(message: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", message)
}
pub(super) fn clean(s: &str) -> String {
    let s = s.replace(['\t', '\r', '\n'], " ");
    if s.starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s
    }
}
fn required(s: &str, name: &str) -> Res<String> {
    let s = clean(s);
    if s.trim().is_empty() {
        Err(fail(format!("{name} must not be empty")))
    } else {
        Ok(s)
    }
}
fn read_file(store: &Path, name: &str) -> Res<String> {
    #[cfg(test)]
    if name == "modules.md" { crate::orch::evidence::read_count::map(); }
    let path = store.join(name);
    let text = if name == "modules.md" {
        crate::base::read_view::read_to_string(&path)
    } else {
        std::fs::read_to_string(&path)
    };
    text.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            fail(format!(
                "store is not initialized at {}; run orch init",
                store.display()
            ))
        } else {
            io(e)
        }
    })
}
fn write(store: &Path, name: &str, text: &str) -> Res<()> {
    base::atomic_write(&store.join(name), text.as_bytes()).map_err(io)
}

pub(super) fn adjudication_entries(store: &Path) -> Res<Vec<String>> {
    match std::fs::read_to_string(store.join("adjudication.pending")) {
        Ok(text) => Ok(text.lines().filter(|s| !s.trim().is_empty()).map(str::to_owned).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io(e)),
    }
}

// Caller holds the store lock, including the read/modify/write cycle.
pub(crate) fn add_adjudication_locked(store: &Path, reason: &str, target: &str) -> Res<()> {
    let mut entries = adjudication_entries(store)?;
    let entry = format!("{reason} {target}");
    if !entries.contains(&entry) {
        entries.push(entry);
        write(store, "adjudication.pending", &(entries.join("\n") + "\n"))?;
    }
    Ok(())
}

pub(crate) fn clear_adjudication(store: &Path, target: &str, module: bool) -> Res<()> {
    with_lock(store, false, || {
        clear_adjudication_locked(store, target, module)
    })
}

pub(super) fn clear_adjudication_locked(store: &Path, target: &str, module: bool) -> Res<()> {
    let mut entries = adjudication_entries(store)?;
    if entries.is_empty() { return Ok(()); }
    let units = read_units(store)?;
    let track = units.iter().find(|u| u.id == target).map(|u| u.track.as_str());
    let mut module_resolved = !module && track.is_some();
    if module_resolved {
        for unit in units.iter().filter(|u| Some(u.track.as_str()) == track && u.id != target && !u.state.starts_with(SUPERSEDED)) {
            if entries.contains(&format!("fix_rounds {}", unit.id)) {
                module_resolved = false;
                break;
            }
            if let Some(verdict) = super::read_verdict(store, &unit.id)? {
                let waived = super::waivers(&super::evidence(store, &unit.id)?)
                    .into_iter().map(|w| w.number).collect();
                if !super::passes(&verdict, &waived) {
                    module_resolved = false;
                    break;
                }
            }
        }
    }
    let before = entries.len();
    entries.retain(|entry| match entry.split_once(' ') {
        Some(("fix_rounds", unit)) => {
            if module { !units.iter().any(|u| u.id == unit && u.track == target) }
            else { unit != target }
        }
        Some(("stuck", id)) => if module { id != target } else { !(module_resolved && Some(id) == track) },
        _ => true,
    });
    if entries.len() != before {
        let text = if entries.is_empty() { String::new() } else { entries.join("\n") + "\n" };
        write(store, "adjudication.pending", &text)?;
    }
    Ok(())
}

pub fn read_units(store: &Path) -> Res<Vec<Unit>> {
    let text = read_file(store, "units.tsv")?.replace('\r', "");
    let mut lines = text.split('\n');
    if lines.next() != Some(HEADER) {
        return Err(fail("units.tsv has an invalid header"));
    }
    lines
        .filter(|l| !l.is_empty())
        .map(|l| {
            let c: Vec<_> = l.split('\t').collect();
            if c.len() != 7 {
                return Err(fail("units.tsv has a malformed row"));
            }
            Ok(Unit {
                id: c[0].into(),
                track: c[1].into(),
                state: c[2].into(),
                branch: c[3].into(),
                pr: c[4].into(),
                sha: c[5].into(),
                brief: c[6].into(),
            })
        })
        .collect()
}
fn unit_line(u: &Unit) -> String {
    [
        &u.id, &u.track, &u.state, &u.branch, &u.pr, &u.sha, &u.brief,
    ]
    .iter()
    .map(|s| clean(s))
    .collect::<Vec<_>>()
    .join("\t")
}
fn save_units(store: &Path, rows: &[Unit]) -> Res<()> {
    let mut s = format!("{HEADER}\n");
    for row in rows {
        s.push_str(&unit_line(row));
        s.push('\n');
    }
    write(store, "units.tsv", &s)
}
pub fn unit_brief(store: &Path, unit: &str) -> Res<Brief> {
    let row = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    brief_for_row(&row)
}
pub(super) fn brief_for_row(row: &Unit) -> Res<Brief> {
    if row.brief.is_empty() {
        return Err(Failure::new(
            "no_brief",
            format!("unit {} has no brief", row.id),
        ));
    }
    let text = std::fs::read_to_string(&row.brief).map_err(io)?;
    parse_brief(&text).map_err(|why| fail(format!("brief {} {why}", row.brief)))
}
fn validate_add_brief(store: &Path, row: &Unit) -> Res<()> {
    if !row.brief.is_empty() {
        let text = std::fs::read_to_string(&row.brief).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                fail(format!(
                    "brief {} does not exist; write the brief file, then add the unit",
                    row.brief
                ))
            } else {
                io(e)
            }
        })?;
        let b = parse_brief(&text).map_err(|why| fail(format!("brief {} {why}", row.brief)))?;
        crate::orch::brief_gate::refuse_deferred_race(&text)?;
        let path = store.join("modules.md");
        if path.exists() {
            #[cfg(test)]
            crate::orch::evidence::read_count::map();
            let map = crate::orch::parse_map(&crate::base::read_view::read_to_string(path).map_err(io)?)
                .map_err(fail)?;
            if let Some(module) = map.modules.iter().find(|m| m.id == row.track) {
                for path in &b.scope {
                    if !crate::orch::covers(&module.paths, path) {
                        return Err(fail(format!(
                            "{path} is outside module {}; its PATHS are {}",
                            module.id,
                            module.paths.join(", ")
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}
pub fn fixed_unit(store: &Path, unit: &str) -> Res<Option<String>> {
    Ok(crate::orch::evidence(store, unit)?
        .into_iter()
        .find(|row| row.kind == crate::orch::FIXES_KIND)
        .map(|row| row.command))
}
mod locking;
pub use locking::*;
use locking::locked;

#[derive(Clone, Debug, PartialEq)]
pub struct DiskClaim {
    pub unit: String,
    pub attempt: String,
    pub scope: Vec<String>,
    pub started: String,
    pub module: String,
    pub wish: String,
    pub pid: String,
    pub peers: Vec<String>,
}
pub fn claims_columns(header: &str) -> Option<usize> {
    match header.strip_suffix('\r').unwrap_or(header) {
        "unit\tattempt\tscope\tstarted" => Some(4),
        "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers" => Some(8),
        _ => None,
    }
}
pub fn parse_claim_row(line: &str, columns: usize) -> Option<DiskClaim> {
    let c: Vec<_> = line
        .strip_suffix('\r')
        .unwrap_or(line)
        .split('\t')
        .collect();
    if !matches!(columns, 4 | 8) || c.len() != columns || c[0].is_empty() || c[1].is_empty() {
        return None;
    }
    Some(DiskClaim {
        unit: c[0].into(),
        attempt: c[1].into(),
        scope: c[2].split_whitespace().map(str::to_owned).collect(),
        started: c[3].into(),
        module: c.get(4).unwrap_or(&"").to_string(),
        wish: c.get(5).unwrap_or(&"").to_string(),
        pid: c.get(6).unwrap_or(&"").to_string(),
        peers: c
            .get(7)
            .unwrap_or(&"")
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    })
}
pub(crate) fn read_claims(store: &Path) -> Res<Vec<DiskClaim>> {
    let text = match std::fs::read_to_string(store.join("claims.tsv")) {
        Ok(s) => s.replace('\r', ""),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(io(e)),
    };
    let mut lines = text.lines();
    let columns = lines
        .next()
        .and_then(claims_columns)
        .ok_or_else(|| fail("claims.tsv has an invalid header"))?;
    lines
        .filter(|l| !l.is_empty())
        .map(|line| {
            parse_claim_row(line, columns).ok_or_else(|| fail("claims.tsv has a malformed row"))
        })
        .collect()
}
pub(crate) fn save_claims(store: &Path, rows: &[DiskClaim]) -> Res<()> {
    write(store, "claims.tsv", &encode_claims(rows))
}

pub(crate) fn encode_claims(rows: &[DiskClaim]) -> String {
    let mut text = String::from("unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\n");
    for c in rows {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            c.unit.replace(['\t', '\r', '\n'], " "),
            c.attempt.replace(['\t', '\r', '\n'], " "),
            c.scope.join(" ").replace(['\t', '\r', '\n'], " "),
            c.started.replace(['\t', '\r', '\n'], " "),
            c.module.replace(['\t', '\r', '\n'], " "),
            c.wish.replace(['\t', '\r', '\n'], " "),
            c.pid.replace(['\t', '\r', '\n'], " "),
            c.peers.join(" ").replace(['\t', '\r', '\n'], " ")
        ));
    }
    text
}
pub fn set_unit_state(store: &Path, unit: &str, state: &str) -> Res<()> {
    with_lock(store, false, || save_unit_state(store, unit, state))
}
/// The caller holds the store lock.
pub(crate) fn save_unit_state(store: &Path, unit: &str, state: &str) -> Res<()> {
    save_unit_state_with_writer(store, unit, state, None)
}

pub(crate) fn save_unit_state_with_writer(
    store: &Path, unit: &str, state: &str, writer: Option<(String, String)>,
) -> Res<()> {
    let mut rows = read_units(store)?;
    let row = rows
        .iter_mut()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    if row.superseded_by().is_some() {
        return Ok(());
    }
    row.state = required(state, "state")?;
    if let Some((branch, sha)) = writer {
        row.branch = branch;
        row.sha = sha;
    }
    save_units(store, &rows)
}
mod changes;
pub(crate) use changes::fix_rounds_exhausted;
pub use changes::append_inbox;
pub(crate) use changes::push as push_inbox_locked;
use changes::{fix_readiness_scan, plan_fix, push, supersede, FixPlan};

fn option<'a>(args: &'a [String], name: &str) -> Res<Option<&'a str>> {
    match args.iter().position(|x| x == name) {
        Some(i) => Ok(Some(
            args.get(i + 1)
                .ok_or_else(|| fail(format!("{name} requires a value")))?,
        )),
        None => Ok(None),
    }
}
fn arg<'a>(args: &'a [String], i: usize) -> Res<&'a str> {
    args.get(i)
        .map(String::as_str)
        .ok_or_else(|| fail("a valid command is required"))
}
fn emit(value: serde_json::Value, compact: String, json: bool) -> String {
    let mut s = if json {
        serde_json::to_string_pretty(&value).unwrap_or_default()
    } else {
        compact
    };
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

mod views;
use views::*;

mod cli;
mod map_amend;
mod map_command;
pub use cli::run;

#[cfg(test)]
mod tests;
