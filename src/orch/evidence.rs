use crate::base;
use serde::{Deserialize, Serialize};

pub const WAIVE_KIND: &str = "waive";
pub const FIXES_KIND: &str = "fixes";
pub const CARRY_ENV: &str = "AXIOM_REVIEW_CARRY";
pub const CARRIED_MARK: &str = " carried-by:";

#[derive(Debug, Clone, Serialize, Deserialize)]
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
use super::{
    parse_map, read_claims, read_units, save_unit_state, standing_unit, unit_brief, with_lock,
};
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
    let mut row = row.clone();
    if let Some(sampled_ms) = base::parse_timestamp(&row.ts) {
        let issued_ms = base::clock::issue(store, sampled_ms)?;
        if issued_ms > sampled_ms {
            row.ts = base::iso_ms(issued_ms);
        }
    }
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
        crate::storage::ensure_dir(
            &super::store::storage_context(store).0,
            &dir,
            crate::storage::Class::Evidence,
            &super::store::storage_context(store).1,
        )?;
        return base::atomic_write(&path, &text).map_err(io);
    }
    all.push(row);
    let mut text = format!("{HEADER}\n");
    for r in all {
        let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            clean(&r.kind),
            clean(&r.command),
            r.exit_code,
            clean(&r.commit),
            clean(&r.ts)
        ));
    }
    let dir = store.join("reports");
    crate::storage::ensure_dir(
        &super::store::storage_context(store).0,
        &dir,
        crate::storage::Class::Evidence,
        &super::store::storage_context(store).1,
    )?;
    base::atomic_write(&dir.join(format!("{unit}.evidence.tsv")), text.as_bytes()).map_err(io)
}
fn git(repo: &Path, args: &[&str]) -> String {
    base::proc::cmd("git")
        .current_dir(repo)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}
/// The tree of the paths in `scope` as they are now. A path that does not exist (deleted, or
/// not yet created) is left out, since `git add` refuses a pathspec that matches nothing.
pub fn snapshot(repo: &Path, scope: &[String]) -> String {
    if git(repo, &["rev-parse", "--is-inside-work-tree"]) != "true" {
        return String::new();
    }
    let (dirs, files): (Vec<&String>, Vec<&String>) = scope
        .iter()
        .filter(|path| repo.join(path).exists())
        .partition(|path| path.ends_with('/') || !repo.join(path).is_file());
    let index = std::env::temp_dir().join(format!(
        "orch-index-{}-{}",
        std::process::id(),
        base::unique()
    ));
    let run = |args: &[&str]| {
        base::proc::cmd("git")
            .current_dir(repo)
            .env("GIT_INDEX_FILE", &index)
            .args(args)
            .output()
    };
    let result = (|| {
        if !run(&["read-tree", "--empty"]).ok()?.status.success() {
            return None;
        }
        if !dirs.is_empty() {
            let mut args = vec!["add", "-A", "--"];
            args.extend(dirs.iter().map(|path| path.as_str()));
            if !run(&args).ok()?.status.success() {
                return None;
            }
        }
        if !files.is_empty() {
            let mut args = vec!["--literal-pathspecs", "add", "-A", "--force", "--"];
            args.extend(files.iter().map(|path| path.as_str()));
            if !run(&args).ok()?.status.success() {
                return None;
            }
        }
        let out = run(&["write-tree"]).ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    })()
    .unwrap_or_default();
    let _ = std::fs::remove_file(index);
    if result.is_empty() {
        result
    } else {
        format!("tree:{result}")
    }
}
/// The tree of `scope` before a worker runs. Paths the worker has yet to create are left out.
pub fn base_snapshot(repo: &Path, scope: &[String]) -> String {
    snapshot(repo, scope)
}
fn map(store: &Path) -> Res<super::Map> {
    #[cfg(test)]
    read_count::map();
    let text = std::fs::read_to_string(store.join("modules.md")).map_err(io)?;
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

// Fail closed on invalid or unavailable trees; -z preserves unusual path names.
fn changed_paths(repo: &Path, from: &str, to: &str) -> Option<std::collections::BTreeSet<String>> {
    let from = from.strip_prefix("tree:").filter(|s| !s.is_empty())?;
    let to = to.strip_prefix("tree:").filter(|s| !s.is_empty())?;
    let output = base::proc::cmd("git")
        .current_dir(repo)
        .args([
            "diff-tree",
            "-r",
            "--name-only",
            "--no-renames",
            "-z",
            from,
            to,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut paths = std::collections::BTreeSet::new();
    for path in output.stdout.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        paths.insert(std::str::from_utf8(path).ok()?.to_owned());
    }
    Some(paths)
}

/// Append a check and, when its changes are covered by other units, carry the review.
pub fn append_check(
    store: &Path,
    unit: &str,
    repo: &Path,
    check: &Evidence,
) -> Res<Option<Vec<String>>> {
    append_check_with_requirements(store, unit, repo, check, &[])
}

fn append_check_with_requirements(
    store: &Path,
    unit: &str,
    repo: &Path,
    check: &Evidence,
    required: &[&str],
) -> Res<Option<Vec<String>>> {
    if !["accept", "verify"].contains(&check.kind.as_str()) {
        return Err(invalid("expected an accept or verify row"));
    }
    with_lock(store, false, || {
        let units = read_units(store)?;
        let target = units
            .iter()
            .find(|u| u.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        let rs = evidence(store, unit)?;
        let mut carried = None;
        if check.exit_code == 0
            && std::env::var_os(CARRY_ENV).as_deref() != Some(std::ffi::OsStr::new("0"))
        {
            if let Some(i) = rs.iter().rposition(|r| r.kind == "review") {
                let review = &rs[i];
                if review_passes(&rs, i) && review.commit != check.commit {
                    if let Some(mut remaining) =
                        changed_paths(repo, &review.commit, &check.commit).filter(|d| !d.is_empty())
                    {
                        let mut ids = carried_by(review).unwrap_or_default();
                        for other in units
                            .iter()
                            .filter(|u| u.id != unit && u.track == target.track)
                        {
                            let other_rows = evidence(store, &other.id)?;
                            let Some(latest) = other_rows
                                .iter()
                                .rev()
                                .find(|r| r.commit.starts_with("tree:"))
                            else {
                                continue;
                            };
                            let mut contributed = false;
                            for run in other_rows
                                .iter()
                                .filter(|r| r.kind == "run" && r.exit_code == 0 && r.ts > review.ts)
                            {
                                if let Some(paths) =
                                    changed_paths(repo, &run.commit, &latest.commit)
                                {
                                    for path in paths {
                                        contributed |= remaining.remove(&path);
                                    }
                                }
                            }
                            if contributed && !ids.contains(&other.id) {
                                ids.push(other.id.clone());
                            }
                            if remaining.is_empty() {
                                break;
                            }
                        }
                        if remaining.is_empty() {
                            let command = review
                                .command
                                .split_once(CARRIED_MARK)
                                .map_or(review.command.as_str(), |(command, _)| command);
                            carried = Some((
                                ids.clone(),
                                row(
                                    "review",
                                    &format!("{command}{CARRIED_MARK}{}", ids.join(",")),
                                    0,
                                    check.commit.clone(),
                                ),
                            ));
                        }
                    }
                }
            }
        }
        append_evidence_locked(store, unit, check)?;
        for reviewer in required {
            append_evidence_locked(
                store,
                unit,
                &row("require", reviewer, 0, check.commit.clone()),
            )?;
        }
        if let Some((_, review)) = &carried {
            append_evidence_locked(store, unit, review)?;
            review_event(store, unit, review, repo, None)?;
        }
        update_unit_state_locked(store, unit)?;
        Ok(carried.map(|(ids, _)| ids))
    })
}
/// Derives and saves under one lock, so a state derived from older evidence cannot land last.
pub(crate) fn update_unit_state(store: &Path, unit: &str) -> Res<String> {
    with_lock(store, false, || update_unit_state_locked(store, unit))
}
fn update_unit_state_locked(store: &Path, unit: &str) -> Res<String> {
    let previous = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let state = derive_state(&evidence(store, unit)?, needs_accept(store, unit)?);
    save_unit_state(store, unit, &state)?;
    if previous.state != state {
        super::events::append_event(
            store,
            super::events::UNIT_STATE,
            Some(&previous.track),
            Some(unit),
            serde_json::json!({"state":state,"previous":previous.state}),
        )?;
        if previous.state != "verified"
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
pub fn accept_output_path(store: &Path, module: &str) -> PathBuf {
    store.join("reports").join(format!("{module}.accept.txt"))
}

pub fn scratch_dir(store: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(store.join("scratch"), |path, part| path.join(part))
}

/// The build lane of `module` (its own Cargo target), leased while the value lives; None
/// when `repo` is not an eligible Cargo repository.
pub fn module_lane(
    store: &Path,
    module: &str,
    repo: &Path,
) -> Res<Option<crate::storage::lane::Lane>> {
    let (home, owner) = super::store::storage_context(store);
    crate::storage::lane::acquire(&home, repo, &owner, module)
}

/// The module (track) of `unit`.
fn unit_module(store: &Path, unit: &str) -> Res<String> {
    read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .map(|u| u.track)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))
}

/// The build lane of the module of `unit`.
pub fn unit_lane(store: &Path, unit: &str, repo: &Path) -> Res<Option<crate::storage::lane::Lane>> {
    module_lane(store, &unit_module(store, unit)?, repo)
}

/// Where a command's Cargo builds land.
#[derive(Clone, Copy)]
enum Build<'a> {
    /// The repository's shared warm target: FULL TEST.
    Shared,
    /// The lane of a module: its units' VERIFY, TEST_MATRIX and the module ACCEPT.
    Lane(&'a str),
}

fn run_scratch(
    store: &Path,
    command: &str,
    repo: &Path,
    dir: &Path,
    build: Build,
) -> Res<ShellRun> {
    let (home, owner) = super::store::storage_context(store);
    crate::storage::ensure_dir(&home, dir, crate::storage::Class::Scratch, &owner)?;
    let lease = crate::storage::Ledger::open(&home)?.lease(dir)?;
    let result = (|| {
        let mut env = base::proc::scratch_env(dir).map_err(io)?;
        let _lane = match build {
            Build::Shared => {
                env.extend(crate::storage::worktree::worker_env(&home, repo, &owner)?);
                None
            }
            Build::Lane(module) => {
                let lane = module_lane(store, module, repo)?;
                env.extend(lane.iter().flat_map(|l| l.env()));
                lane
            }
        };
        base::proc::run_shell_env(command, repo, Duration::from_secs(1800), &env)
    })();
    drop(lease);
    let cleanup =
        crate::storage::retention::remove_scratch(&home, dir, &owner, "unit_ended", false);
    if cleanup.outcome != "done" {
        return Err(Failure::new("storage", cleanup.outcome));
    }
    result
}

pub fn record_accept(store: &Path, module: &str, repo: &Path) -> Res<ShellRun> {
    let m = map(store)?
        .modules
        .into_iter()
        .find(|m| m.id == module)
        .ok_or_else(|| Failure::new("not_found", format!("module {module} not found")))?;
    let units: Vec<_> = read_units(store)?
        .into_iter()
        .filter(|u| u.track == module && u.superseded_by().is_none())
        .collect();
    let scopes = units
        .iter()
        .map(|u| unit_brief(store, &u.id).map(|b| b.scope))
        .collect::<Res<Vec<_>>>()?;
    let result = run_scratch(
        store,
        &m.accept_command,
        repo,
        &scratch_dir(store, &[&format!("accept-{module}"), &base::unique()]),
        Build::Lane(module),
    )?;
    crate::storage::ensure_dir(
        &super::store::storage_context(store).0,
        &store.join("reports"),
        crate::storage::Class::Evidence,
        &super::store::storage_context(store).1,
    )?;
    base::atomic_write(&accept_output_path(store, module), result.output.as_bytes()).map_err(io)?;
    for (u, scope) in units.into_iter().zip(scopes) {
        append_check(
            store,
            &u.id,
            repo,
            &row(
                "accept",
                &m.accept_command,
                result.exit_code,
                snapshot(repo, &scope),
            ),
        )?;
    }
    Ok(result)
}
pub(crate) fn guard_verify(store: &Path, unit: &str, repo: &Path) -> Res<()> {
    use crate::storage::{preflight, Policy};

    let (home, owner) = super::store::storage_context(store);
    let mut session_goal = None;
    let goals = match std::fs::read_dir(home.join("goals")) {
        Ok(goals) => Some(goals),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    for entry in goals.into_iter().flatten() {
        let entry = entry.map_err(io)?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if session.is_empty()
            || session.len() > 64
            || !session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            continue;
        }
        let Some(goal) = crate::goal::load(&home, session)? else {
            continue;
        };
        if goal.project.as_deref() != Some(owner.project.as_str())
            || !(goal.status == "active"
                || goal.status == "blocked" && goal.reason.as_deref() == Some(preflight::REASON))
            || !super::store::store_for_goal(&home, &goal).is_ok_and(|p| p == store)
        {
            continue;
        }
        let modified = entry.metadata().and_then(|m| m.modified()).map_err(io)?;
        if session_goal
            .as_ref()
            .is_none_or(|(time, _, _)| modified > *time)
        {
            session_goal = Some((modified, session.to_owned(), goal));
        }
    }
    let policy = Policy::load(&home)?;
    let need = preflight::need(
        &policy,
        preflight::Kind::Wish,
        session_goal
            .as_ref()
            .and_then(|(_, _, goal)| goal.need_bytes),
        Some(repo),
        None,
    )?;
    if let Some(check) = preflight::guard(
        &home,
        &*preflight::os_probe(),
        &policy,
        &[repo, &home],
        preflight::Kind::Wish,
        need,
    )? {
        let line = check.owner_line();
        if let Some((_, session, _)) = &session_goal {
            crate::goal::disk_pause(&home, session, &line)?;
        }
        preflight::notify_paused(
            store,
            preflight::EVENT_DISK_PAUSE,
            &check,
            serde_json::json!({"unit": unit, "stage": "verify"}),
        )?;
        return Err(Failure::new(preflight::REASON, line));
    }
    Ok(())
}

pub fn record_verify(store: &Path, unit: &str, repo: &Path) -> Res<ShellRun> {
    if let Some(u) = read_units(store)?.iter().find(|u| u.id == unit) {
        u.refuse_superseded()?;
    }
    let rows = evidence(store, unit)?;
    if !rows
        .iter()
        .rev()
        .find(|r| r.kind == "run")
        .is_some_and(|r| r.exit_code == 0)
    {
        return Err(invalid(format!(
            "unit {unit} has no completed worker run to verify; dispatch it with codex_run"
        )));
    }
    let brief = unit_brief(store, unit)?;
    guard_verify(store, unit, repo)?;
    let module = unit_module(store, unit)?;
    let result = run_scratch(
        store,
        &brief.verify,
        repo,
        &scratch_dir(store, &[unit, &format!("verify-{}", base::unique())]),
        Build::Lane(&module),
    )?;
    let dir = store.join("reports");
    crate::storage::ensure_dir(
        &super::store::storage_context(store).0,
        &dir,
        crate::storage::Class::Evidence,
        &super::store::storage_context(store).1,
    )?;
    base::atomic_write(
        &dir.join(format!("{unit}.verify.txt")),
        result.output.as_bytes(),
    )
    .map_err(io)?;
    let policy = crate::engine::policy::load(store)?;
    let tree = snapshot(repo, &brief.scope);
    use crate::engine::policy::ReviewerMode;
    let mut required = Vec::new();
    if policy.reviewer != ReviewerMode::Claude || policy.pm_qa {
        if matches!(policy.reviewer, ReviewerMode::Claude | ReviewerMode::Both) {
            required.push("chronos:reviewer");
        }
        if matches!(policy.reviewer, ReviewerMode::AstraMax | ReviewerMode::Both) {
            required.push("engine-astra:");
        }
        if policy.pm_qa {
            required.push("chronos:pm-qa");
        }
    }
    append_check_with_requirements(
        store,
        unit,
        repo,
        &row("verify", &brief.verify, result.exit_code, tree.clone()),
        &required,
    )?;
    Ok(result)
}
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
    let result = run_scratch(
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
    crate::storage::ensure_dir(
        &super::store::storage_context(store).0,
        &dir,
        crate::storage::Class::Evidence,
        &super::store::storage_context(store).1,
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
        crate::engine::kinds::REVIEW_RECORDED,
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
pub fn record_stage(store: &Path, kind: &str, model: &str, ok: bool) -> Res<()> {
    if !["astra", "second_review"].contains(&kind) {
        return Err(invalid("invalid stage"));
    }
    append_evidence(
        store,
        "_stages",
        &row(kind, model, if ok { 0 } else { 1 }, String::new()),
    )
}
pub fn astra_gate(store: &Path) -> Res<()> {
    let stages = rows(store, "_stages")?;
    let astra = stages.iter().rposition(|r| {
        r.kind == "astra"
            && r.exit_code == 0
            && base::family_of(&r.command) == base::Family::OpenAi
            && r.command.ends_with("-astra")
    });
    astra.ok_or_else(|| Failure::new("astra_gate", "missing successful OpenAI -astra stage"))?;
    for file in [
        "astra/plan.json",
        "astra/review.json",
        "astra/ruling.md",
        "astra/plan-final.md",
    ] {
        if !store.join(file).is_file() {
            return Err(Failure::new("astra_gate", format!("missing {file}")));
        }
    }
    for file in ["astra/review.json", "astra/ruling.md"] {
        let contents = std::fs::read_to_string(store.join(file)).map_err(io)?;
        if contents.trim().is_empty() {
            return Err(Failure::new("astra_gate", format!("empty {file}")));
        }
    }
    crate::research_program::gate(store).map_err(|e| Failure::new("astra_gate", e.message))?;
    Ok(())
}
pub fn done_gate(store: &Path, change_mode: bool) -> Res<()> {
    let units = if !store.join("units.tsv").exists() {
        vec![]
    } else {
        read_units(store)?
    };
    if units.is_empty() {
        return if change_mode {
            Err(Failure::new("not_done", "no verified units"))
        } else {
            Ok(())
        };
    }
    let unfinished: Vec<_> = units
        .iter()
        .filter(|u| standing_unit(&units, u).is_none_or(|s| s.state != "verified"))
        .map(|u| format!("{}={}", u.id, u.state))
        .collect();
    if !unfinished.is_empty() {
        return Err(Failure::new("not_done", unfinished.join(", ")));
    }
    let running: Vec<_> = read_claims(store)?
        .into_iter()
        .map(|c| format!("{} is running attempt {}", c.unit, c.attempt))
        .collect();
    if !running.is_empty() {
        return Err(Failure::new("not_done", running.join(", ")));
    }
    let mut latest = String::new();
    for u in units {
        for r in evidence(store, &u.id)? {
            if r.ts > latest {
                latest = r.ts;
            }
        }
    }
    let full = rows(store, "_full")?
        .into_iter()
        .filter(|r| r.kind == "full")
        .last();
    if !full.is_some_and(|r| r.exit_code == 0 && r.ts > latest) {
        return Err(Failure::new(
            "not_done",
            "missing successful, current full test",
        ));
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
        let result = run_scratch(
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
