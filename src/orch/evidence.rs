use crate::base;
use serde::{Deserialize, Serialize};

pub mod mutation;
pub mod installation;

pub const WAIVE_KIND: &str = "waive";
pub const FIXES_KIND: &str = "fixes";
pub const CARRY_ENV: &str = "AXIOM_REVIEW_CARRY";
pub const CARRIED_MARK: &str = " carried-by:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: String,
    pub command: String,
    pub exit_code: i32,
    pub commit: String,
    pub ts: String,
}

pub fn carried_by(row: &Evidence) -> Option<Vec<String>> {
    if row.kind != "review" {
        return None;
    }
    let (_, ids) = row.command.split_once(CARRIED_MARK)?;
    Some(ids.split(',').map(str::to_owned).collect())
}

pub(crate) fn review_passes(rows: &[Evidence], index: usize) -> bool {
    let review = &rows[index];
    if !rows.iter().any(|r| r.kind == "require") {
        return review.exit_code == 0
            || rows[index + 1..].iter().any(|r| {
                (r.kind == WAIVE_KIND || r.kind == super::findings::CHECKED_KIND)
                    && r.exit_code == 0
                    && r.commit == review.commit
            });
    }
    let end = rows[index + 1..]
        .iter()
        .position(|r| r.kind == "review")
        .map_or(rows.len(), |n| index + 1 + n);
    review.exit_code == 0
        || rows[index + 1..end]
            .iter()
            .any(|r| r.kind == WAIVE_KIND && r.exit_code == 0 && r.commit == review.commit)
        || rows[index + 1..].iter().any(|r| {
            r.kind == super::findings::CHECKED_KIND && r.exit_code == 0 && r.commit == review.commit
        })
}

pub fn derive_state(rows: &[Evidence], needs_accept: bool) -> String {
    let Some(i) = rows.iter().rposition(|r| r.kind == "run") else {
        return "pending".into();
    };
    let run = &rows[i];
    let rest = &rows[i + 1..];
    if run.exit_code != 0 || rest.iter().any(|r| r.kind == "scope" && r.exit_code != 0) {
        return "failed".into();
    }
    let Some(v) = rest.iter().rposition(|r| r.kind == "verify") else {
        return "built".into();
    };
    if rest[v].exit_code != 0 {
        return "failed".into();
    }
    let mut checks = vec![v];
    if needs_accept {
        let Some(a) = rest[v + 1..].iter().rposition(|r| r.kind == "accept") else {
            return "built".into();
        };
        let a = v + 1 + a;
        if rest[a].exit_code != 0 {
            return "accept-failed".into();
        }
        checks.push(a);
    }
    // A review stands until a later VERIFY or ACCEPT saw different files.
    let reviews: Vec<_> = rest
        .iter()
        .enumerate()
        .filter(|&(n, r)| {
            r.kind == "review" && checks.iter().all(|&c| n > c || rest[c].commit == r.commit)
        })
        .map(|(n, r)| (n, r))
        .collect();
    let Some(&(_, last)) = reviews.last() else {
        return "built".into();
    };
    let current: Vec<_> = reviews
        .iter()
        .filter(|(_, r)| r.commit == last.commit)
        .collect();
    if current.iter().any(|(n, _)| !review_passes(rest, *n)) {
        return "review-failed".into();
    }
    let expected = if carried_by(last).is_some() {
        *checks.iter().max().unwrap()
    } else {
        v
    };
    if last.commit.is_empty() || last.commit != rest[expected].commit {
        return "built".into();
    }
    if current.iter().any(|(_, r)| {
        let command = r
            .command
            .split_once(CARRIED_MARK)
            .map_or(r.command.as_str(), |(command, _)| command);
        !command.starts_with("engine-astra:")
            && base::family_of(command) == base::family_of(&run.command)
    }) {
        return "built".into();
    }
    for required in rest[v + 1..]
        .iter()
        .filter(|r| r.kind == "require" && r.commit == rest[v].commit)
    {
        if !current.iter().any(|(n, r)| {
            r.commit == required.commit
                && if required.command == "engine-astra:" {
                    r.command.starts_with("engine-astra:")
                } else {
                    r.command
                        .split_once(CARRIED_MARK)
                        .map_or(r.command.as_str(), |(s, _)| s)
                        == required.command
                }
                && review_passes(rest, *n)
        }) {
            return "built".into();
        }
    }
    "verified".into()
}
use super::{parse_map, read_claims, read_units, unit_brief, with_lock};
use crate::base::{proc::ShellRun, Failure, Res};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const HEADER: &str = "kind\tcommand\texit_code\tcommit\tts";
/// Test-only counts of the store reads made on this thread, so tests can bound what one call reads.
#[cfg(test)]
pub(crate) mod read_count {
    use std::cell::Cell;
    thread_local! {
        static EVIDENCE: Cell<usize> = const { Cell::new(0) };
        static MAP: Cell<usize> = const { Cell::new(0) };
    }
    pub(crate) fn evidence() {
        EVIDENCE.with(|c| c.set(c.get() + 1));
    }
    pub(crate) fn map() {
        MAP.with(|c| c.set(c.get() + 1));
    }
    /// The evidence files read and the modules.md parses made since the last call.
    pub(crate) fn take() -> (usize, usize) {
        (EVIDENCE.replace(0), MAP.replace(0))
    }
}
fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}
fn invalid(s: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", s)
}
fn rows(store: &Path, name: &str) -> Res<Vec<Evidence>> {
    #[cfg(test)]
    read_count::evidence();
    let path = store.join("reports").join(format!("{name}.evidence.tsv"));
    let text = match crate::storage::archive::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(io(e)),
    };
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(invalid("invalid evidence header"));
    }
    lines
        .filter(|l| !l.is_empty())
        .map(|l| {
            let c: Vec<_> = l.split('\t').collect();
            if c.len() != 5 {
                return Err(invalid("malformed evidence row"));
            }
            Ok(Evidence {
                kind: c[0].into(),
                command: c[1].into(),
                exit_code: c[2]
                    .parse()
                    .map_err(|_| invalid("invalid evidence exit code"))?,
                commit: c[3].into(),
                ts: c[4].into(),
            })
        })
        .collect()
}
pub(crate) fn full_evidence(store: &Path) -> Res<Vec<Evidence>> {
    rows(store, "_full")
}
pub fn evidence(store: &Path, unit: &str) -> Res<Vec<Evidence>> {
    base::require_slug("unit", unit)?;
    rows(store, unit)
}
/// Append one evidence row under the store lock.
pub fn append_evidence(store: &Path, unit: &str, row: &Evidence) -> Res<()> {
    with_lock(store, false, || append_evidence_locked(store, unit, row))
}
/// Append a row while the caller holds the store lock.
pub fn append_evidence_locked(store: &Path, unit: &str, row: &Evidence) -> Res<()> {
    if !["_full", "_stages"].contains(&unit) {
        base::require_slug("unit", unit)?;
    }
    let path = store.join("reports").join(format!("{unit}.evidence.tsv"));
    crate::storage::archive::restore(&path).map_err(io)?;
    let mut all = rows(store, unit)?;
    let row = stamp_row(store, row)?;
    if unit == "_stages" {
        let dir = store.join("reports");
        let path = dir.join("_stages.evidence.tsv");
        let mut text = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                format!("{HEADER}\n").into_bytes()
            }
            Err(e) => return Err(io(e)),
        };
        if !text.ends_with(b"\n") {
            text.push(b'\n');
        }
        let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
        text.extend_from_slice(
            format!(
                "{}\t{}\t{}\t{}\t{}\n",
                clean(&row.kind),
                clean(&row.command),
                row.exit_code,
                clean(&row.commit),
                clean(&row.ts)
            )
            .as_bytes(),
        );
        let (home, owner) = super::store::storage_context(store)?;
        crate::storage::ensure_dir(
            &home,
            &dir,
            crate::storage::Class::Evidence,
            &owner,
        )?;
        return base::atomic_write(&path, &text).map_err(io);
    }
    all.push(row);
    let dir = store.join("reports");
    let (home, owner) = super::store::storage_context(store)?;
    crate::storage::ensure_dir(
        &home,
        &dir,
        crate::storage::Class::Evidence,
        &owner,
    )?;
    write_evidence_rows(&path, &all)
}

fn stamp_row(store: &Path, row: &Evidence) -> Res<Evidence> {
    let mut row = row.clone();
    if let Some(sampled_ms) = base::parse_timestamp(&row.ts) {
        let issued_ms = base::clock::issue(store, sampled_ms)?;
        if issued_ms > sampled_ms {
            row.ts = base::iso_ms(issued_ms);
        }
    }
    for field in [&mut row.kind, &mut row.command, &mut row.commit, &mut row.ts] {
        *field = field.replace(['\t', '\r', '\n'], " ");
    }
    Ok(row)
}

fn write_evidence_rows(path: &Path, rows: &[Evidence]) -> Res<()> {
    let mut text = format!("{HEADER}\n");
    for row in rows {
        let clean = |value: &str| value.replace(['\t', '\r', '\n'], " ");
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            clean(&row.kind),
            clean(&row.command),
            row.exit_code,
            clean(&row.commit),
            clean(&row.ts),
        ));
    }
    base::atomic_write(path, text.as_bytes()).map_err(io)
}
pub(super) mod snapshots;
use snapshots::required_snapshot;

/// The tree of the paths in `scope` as they are now. Missing paths are left out.
pub fn snapshot(repo: &Path, scope: &[String]) -> String {
    required_snapshot(repo, scope).unwrap_or_default()
}
/// The tree of `scope` before a worker runs. Paths the worker has yet to create are left out.
pub fn base_snapshot(repo: &Path, scope: &[String]) -> String {
    snapshot(repo, scope)
}
fn map(store: &Path) -> Res<super::Map> {
    #[cfg(test)]
    read_count::map();
    let text = crate::base::read_view::read_to_string(store.join("modules.md")).map_err(io)?;
    parse_map(&text).map_err(invalid)
}
pub fn needs_accept(store: &Path, unit: &str) -> Res<bool> {
    let u = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    if !store.join("modules.md").exists() {
        return Ok(false);
    }
    Ok(map(store)?.modules.iter().any(|m| m.id == u.track))
}
fn row(kind: &str, command: &str, exit_code: i32, commit: String) -> Evidence {
    Evidence {
        kind: kind.into(),
        command: command.into(),
        exit_code,
        commit,
        ts: base::now_iso(),
    }
}

mod carry;
pub use carry::append_check;
pub(in crate::orch) use carry::append_check_with_requirements;
/// Derives and saves under one lock, so a state derived from older evidence cannot land last.
pub(crate) fn update_unit_state(store: &Path, unit: &str) -> Res<String> {
    with_lock(store, false, || update_unit_state_locked(store, unit))
}
pub(super) fn update_unit_state_locked(store: &Path, unit: &str) -> Res<String> {
    update_unit_state_with_writer_locked(store, unit, None)
}
pub(in crate::orch) fn update_unit_state_with_writer_locked(
    store: &Path, unit: &str, writer: Option<(String, String)>,
) -> Res<String> {
    let previous = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let rows = evidence(store, unit)?;
    let needs_accept = store.join("modules.md").try_exists().map_err(io)?
        && map(store)?.modules.iter().any(|module| module.id == previous.track);
    update_unit_state_from_rows(store, &previous, &rows, needs_accept, writer)
}

fn update_unit_state_from_rows(
    store: &Path,
    previous: &super::Unit,
    rows: &[Evidence],
    needs_accept: bool,
    writer: Option<(String, String)>,
) -> Res<String> {
    let unit = &previous.id;
    let state = derive_state(rows, needs_accept);
    if previous.state != state || writer.is_some() {
        super::store::save_unit_state_with_writer(store, unit, &state, writer)?;
    }
    if previous.state != state {
        super::events::append_event(
            store,
            super::events::UNIT_STATE,
            Some(&previous.track),
            Some(unit),
            serde_json::json!({"state":state,"previous":previous.state}),
        )?;
        if state == "verified" && previous.state != "verified"
            && super::lifecycle::scheduler::module_verified(store, &previous.track)?
        {
            super::events::append_event(
                store,
                super::events::MODULE_VERIFIED,
                Some(&previous.track),
                None,
                serde_json::json!({}),
            )?;
        }
    }
    Ok(state)
}
mod runner;
pub(crate) use runner::{guard_verify, record_verify_tree};
pub(super) use runner::{record_accept_with_lane, reuse_accept};
pub(in crate::orch) use runner::full_build_hold;
pub use runner::{
    accept_output_path, module_lane, record_accept, record_verify, scratch_dir, unit_lane,
    REQUIRED_REVIEWS,
};
use runner::{run_scratch, run_scratch_with, unit_module, Build};
mod quality;
pub(in crate::orch) use quality::{quality_rows, record_quality, type_environment};
pub fn record_full(store: &Path, repo: &Path, command: Option<&str>) -> Res<ShellRun> {
    let command = match command {
        Some(c) if !c.trim().is_empty() => c.to_string(),
        Some(_) => return Err(invalid("full test command is empty")),
        None => {
            if !store.join("modules.md").exists() {
                return Err(invalid("missing FULL TEST command"));
            }
            map(store)?
                .full_test
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| invalid("missing FULL TEST command"))?
        }
    };
    let (result, _) = run_scratch(
        store,
        &command,
        repo,
        &scratch_dir(store, &["fulltest", &base::unique()]),
        Build::Shared,
    )?;
    append_evidence(
        store,
        "_full",
        &row(
            "full",
            &command,
            result.exit_code,
            snapshot(repo, &[".".into()]),
        ),
    )?;
    Ok(result)
}
/// A failure seen outside orch, such as on CI. It is a plain `full` row so the sol and done gates read it as they read a local failure.
pub fn record_external_full(
    store: &Path,
    repo: &Path,
    label: &str,
    exit_code: i32,
    log: &Path,
) -> Res<ShellRun> {
    let label = label.trim();
    if label.is_empty() {
        return Err(invalid("external full test label is empty"));
    }
    if exit_code == 0 {
        return Err(invalid(
            "external full test records failures only; a pass needs a real fulltest run",
        ));
    }
    if !store.is_dir() {
        return Err(invalid(format!(
            "store is not initialized at {}; run orch init",
            store.display()
        )));
    }
    if !repo.is_dir() {
        return Err(invalid(format!("not a directory: {}", repo.display())));
    }
    let bytes = std::fs::read(log)
        .map_err(|e| Failure::new("io", format!("cannot read {}: {e}", log.display())))?;
    let text = String::from_utf8_lossy(&bytes).replace('\0', "");
    if text.trim().is_empty() {
        return Err(invalid(format!(
            "external full test log is empty: {}",
            log.display()
        )));
    }
    let output: String = text
        .chars()
        .rev()
        .take(20000)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let dir = store.join("reports");
    let (home, owner) = super::store::storage_context(store)?;
    crate::storage::ensure_dir(
        &home,
        &dir,
        crate::storage::Class::Evidence,
        &owner,
    )?;
    let saved = format!("_full.external-{}.txt", base::unique());
    base::atomic_write(&dir.join(&saved), output.as_bytes()).map_err(io)?;
    append_evidence(
        store,
        "_full",
        &row(
            "full",
            &format!("external:{label} log={saved}"),
            exit_code,
            snapshot(repo, &[".".into()]),
        ),
    )?;
    Ok(ShellRun {
        exit_code,
        output,
        timed_out: false,
    })
}
pub fn record_review(
    store: &Path,
    units: &[String],
    reviewer: &str,
    pass: bool,
    repo: &Path,
) -> Res<Vec<(String, String)>> {
    record_review_with_verdict(store, units, reviewer, pass, repo, None)
}

pub(crate) fn record_review_with_verdict(
    store: &Path,
    units: &[String],
    reviewer: &str,
    pass: bool,
    repo: &Path,
    verdict: Option<&super::Verdict>,
) -> Res<Vec<(String, String)>> {
    let existing = read_units(store)?;
    let mut commits = Vec::new();
    let mut stale = Vec::new();
    for unit in units {
        if !matches!(
            selfcheck_state(store, unit)?,
            SelfCheckState::NotRequired | SelfCheckState::Passed
        ) {
            return Err(selfcheck_required(unit));
        }
        existing
            .iter()
            .find(|u| u.id == *unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?
            .refuse_superseded()?;
        let rs = evidence(store, unit)?;
        if !reviewer.starts_with("engine-astra:")
            && rs.iter().any(|r| {
                r.kind == "run" && base::family_of(&r.command) == base::family_of(reviewer)
            })
        {
            return Err(Failure::new(
                "same_family",
                format!("reviewer {reviewer} has the same family as worker for {unit}"),
            ));
        }
        let commit = unit_brief(store, unit)
            .map(|brief| snapshot(repo, &brief.scope))
            .unwrap_or_default();
        let verify = rs.iter().rev().find(|r| r.kind == "verify");
        if commit.is_empty() || !verify.is_some_and(|r| !r.commit.is_empty() && r.commit == commit)
        {
            stale.push(unit.clone());
        }
        commits.push(commit);
    }
    if !stale.is_empty() {
        return Err(Failure::new(
            "stale_review",
            format!(
                "stale review for units: {}; files in SCOPE changed after VERIFY ran (another unit or a test run wrote there); run orch verify <unit> --repo <dir>, then review again",
                stale.join(", ")
            ),
        ));
    }
    let mut result = Vec::new();
    for (unit, commit) in units.iter().zip(commits) {
        let review = row("review", reviewer, if pass { 0 } else { 1 }, commit);
        with_lock(store, false, || {
            append_evidence_locked(store, unit, &review)?;
            review_event(store, unit, &review, repo, verdict)
        })?;
        result.push((unit.clone(), update_unit_state(store, unit)?));
    }
    Ok(result)
}

fn review_event(
    store: &Path,
    unit: &str,
    row: &Evidence,
    repo: &Path,
    supplied: Option<&super::Verdict>,
) -> Res<()> {
    let reviewer = row
        .command
        .split_once(CARRIED_MARK)
        .map_or(row.command.as_str(), |(s, _)| s);
    let commit = &row.commit;
    let rs = evidence(store, unit)?;
    let n = rs.iter().filter(|r| r.kind == "review").count();
    let loaded = std::fs::read_to_string(super::review_verdict_path(store, unit, reviewer))
        .ok()
        .and_then(|s| super::parse_verdict(&s).ok());
    let verdict = supplied
        .or(loaded.as_ref())
        .filter(|v| v.unit == unit && v.tree == *commit);
    let findings: Vec<_> = verdict.iter().flat_map(|v| &v.findings).map(|f| serde_json::json!({
            "number": f.number, "severity": match f.severity { super::Severity::Blocker => "blocker", super::Severity::Major => "major", super::Severity::Minor => "minor" }, "location": f.location
        })).collect();
    let model = reviewer.strip_prefix("engine-astra:").unwrap_or(reviewer);
    let family = match base::family_of(model) {
        base::Family::OpenAi => "openai",
        base::Family::Anthropic => "anthropic",
        base::Family::Google => "google",
        base::Family::Unknown => "unknown",
    };
    let role = if reviewer.starts_with("engine-astra:") {
        "astra-max"
    } else if reviewer == "chronos:pm-qa" {
        "pm-qa"
    } else {
        "reviewer"
    };
    let paths: Vec<String> = unit_brief(store, unit)
        .map(|b| b.scope)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| {
            let path = Path::new(&s);
            let relative = if path.is_absolute() {
                path.strip_prefix(repo).ok()?
            } else {
                path
            };
            if relative.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_)
                )
            }) {
                return None;
            }
            Some(relative.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    let routing = super::receipts::read_routing(store)?
        .into_iter()
        .rev()
        .find(|receipt| receipt.unit == unit);
    super::events::append_event(
        store,
        "review_recorded",
        None,
        Some(unit),
        serde_json::json!({
            "review_id": super::review_id(unit, n), "unit": unit, "role": role, "reviewer": reviewer, "model": model, "family": family, "tree": commit, "paths": paths, "findings": findings, "pass": row.exit_code == 0,
            "worker_model": routing.as_ref().map(|r| r.model_used.as_ref().unwrap_or(&r.model_assigned)),
            "worker_tier": routing.as_ref().and_then(|r| r.tier.as_ref()),
            "worker_effort": routing.as_ref().and_then(|r| r.effort.as_ref()),
            "risk": routing.as_ref().and_then(|r| r.risk.as_ref()),
            "routing_rule": routing.as_ref().map(|r| &r.rule),
            "attempt": routing.as_ref().map(|r| &r.attempt)
        }),
    )?;
    Ok(())
}
mod completion;
pub use completion::{astra_gate, done_gate, record_stage};

pub(crate) fn require_change_project(goal: &base::goal::Goal) -> Res<()> {
    if goal.project.is_none() && goal.mode.as_deref() == Some("change") {
        return Err(Failure::new("not_done", "change goal has no project"));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfCheckState {
    NotRequired,
    Missing,
    Stale,
    Failed,
    Passed,
}
pub fn selfcheck_state(store: &Path, unit: &str) -> Res<SelfCheckState> {
    if unit_brief(store, unit)?.test_matrix.is_empty() {
        return Ok(SelfCheckState::NotRequired);
    }
    let rows = evidence(store, unit)?;
    let Some((index, check)) = rows
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| r.kind == "selfcheck")
    else {
        return Ok(SelfCheckState::Missing);
    };
    let verify = rows.iter().rev().find(|r| r.kind == "verify");
    if rows[index + 1..].iter().any(|r| r.kind == "run")
        || !verify.is_some_and(|v| !v.commit.is_empty() && v.commit == check.commit)
    {
        return Ok(SelfCheckState::Stale);
    }
    if let Some(current) = current_attempt_in(store, unit, &rows)? {
        if check.command.split('|').next() != Some(current.as_str()) {
            return Ok(SelfCheckState::Stale);
        }
    }
    Ok(if check.exit_code == 0 {
        SelfCheckState::Passed
    } else {
        SelfCheckState::Failed
    })
}

/// The block every review gate raises until the unit's self-check passes. It names the
/// recovery so a core never edits the brief or re-dispatches a built unit to get past it.
pub fn selfcheck_required(unit: &str) -> Failure {
    Failure::new(
        "selfcheck_required",
        format!("self-check required for {unit}; re-run it once with orch [\"selfcheck\", \"{unit}\", \"--repo\", <dir>]"),
    )
}

fn attempt_number(attempt_id: &str) -> Option<usize> {
    attempt_id.split_once('-')?.0.parse().ok()
}

/// The attempt whose worker run the unit's evidence describes, as attempt ids
/// `<n>-<unique>` number the runs. Starting an attempt writes its routing snapshot; an
/// attempt that ended, unclaimed, before its worker ran (red_invalid, for example)
/// leaves that snapshot behind without rebuilding anything, so it never replaces the
/// attempt that built the unit. An attempt still claimed stays current, and so does the
/// snapshot's when no row names the built attempt. None when the store has no routing
/// snapshot.
pub fn current_attempt(store: &Path, unit: &str) -> Res<Option<String>> {
    current_attempt_in(store, unit, &evidence(store, unit)?)
}

fn current_attempt_in(store: &Path, unit: &str, rows: &[Evidence]) -> Res<Option<String>> {
    let Some(snapshot) = crate::codex::routing::read_snapshot(store, unit)? else {
        return Ok(None);
    };
    let runs = rows.iter().filter(|r| r.kind == "run").count();
    if attempt_number(&snapshot.attempt_id).is_none_or(|n| n <= runs)
        || read_claims(store)?
            .iter()
            .any(|c| c.unit == unit && c.attempt == snapshot.attempt_id)
    {
        return Ok(Some(snapshot.attempt_id));
    }
    // Without a row naming the built attempt, the snapshot stays current: the comparison
    // stays strict rather than accepting a self-check of any attempt.
    Ok(Some(
        rows.iter()
            .rev()
            .filter(|r| matches!(r.kind.as_str(), "red" | "matrix" | "selfcheck"))
            .filter_map(|r| r.command.split('|').next())
            .find(|id| attempt_number(id) == Some(runs))
            .map_or(snapshot.attempt_id, str::to_owned),
    ))
}

pub fn record_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<()> {
    let brief = unit_brief(store, unit)?;
    let module = unit_module(store, unit)?;
    for entry in &brief.test_matrix {
        let (result, _) = run_scratch(
            store,
            &entry.command,
            repo,
            &scratch_dir(store, &[unit, &format!("matrix-{}", base::unique())]),
            Build::Lane(&module),
        )?;
        append_evidence(
            store,
            unit,
            &row(
                "matrix",
                &format!("{}|{}|{}", attempt, entry.id, entry.command),
                result.exit_code,
                snapshot(repo, &brief.scope),
            ),
        )?;
        if result.exit_code != 0 {
            return Err(Failure::new(
                "matrix_failed",
                format!("matrix row {} failed", entry.id),
            ));
        }
    }
    Ok(())
}
