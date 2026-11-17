use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

mod batch;
mod close;
pub(crate) mod progress;
pub use batch::{sleep_unless_stopped, wait_for_batch, Batch, BatchEnd, Waited, BATCH_POLL};

pub use crate::base::goal::{Goal, Interjection};

fn path(home: &Path, session: &str) -> Res<PathBuf> {
    if session.is_empty()
        || session.len() > 64
        || !session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(Failure::new(
            "invalid_argument",
            format!("not a session id: {session:?}"),
        ));
    }
    Ok(home.join("goals").join(format!("{session}.json")))
}
fn io_error(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
pub fn load(home: &Path, session: &str) -> Res<Option<Goal>> {
    let file = path(home, session)?;
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| Failure::new("invalid_json", e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}
fn save(home: &Path, session: &str, goal: &Goal) -> Res<()> {
    let file = path(home, session)?;
    std::fs::create_dir_all(file.parent().unwrap()).map_err(io_error)?;
    let mut bytes = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    goal.serialize(&mut serde_json::Serializer::with_formatter(
        &mut bytes, formatter,
    ))
    .map_err(io_error)?;
    base::atomic_write(&file, &bytes).map_err(io_error)
}
/// Every read-modify-write of a goal runs under this: hooks are separate processes.
fn lock(home: &Path) -> Res<crate::orch::StoreLock> {
    let dir = home.join("goals");
    std::fs::create_dir_all(&dir).map_err(io_error)?;
    crate::orch::lock_store(&dir)
}
fn required(home: &Path, session: &str) -> Res<Goal> {
    load(home, session)?
        .ok_or_else(|| Failure::new("not_found", format!("no goal for session {session}")))
}
pub fn open(home: &Path, session: &str, wish: &str, cwd: Option<&str>) -> Res<Goal> {
    let _lock = lock(home)?;
    let goal = fresh(home, wish, cwd);
    save(home, session, &goal)?;
    progress::clear(home, session)?;
    Ok(goal)
}

fn route(wish: &str, mode: &str) -> Value {
    use crate::playbook::{classify, id, Playbook};
    id(classify(wish, mode).unwrap_or(Playbook::FigureItOut)).into()
}

fn fresh(home: &Path, wish: &str, cwd: Option<&str>) -> Goal {
    Goal {
        wish: wish.into(),
        wish_id: Some(mint_wish_id(home)),
        turn_limit: None,
        need_bytes: std::env::var("AXIOM_WISH_START_NEED_BYTES")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|n| *n > 0),
        cwd: cwd.map(str::to_owned),
        status: "active".into(),
        amendments: vec![],
        note: None,
        batch: None,
        waited: None,
        project: cwd.map(|c| base::slug_for_dir(Path::new(c))),
        mode: None,
        mode_locked: false,
        asked: false,
        dispatched: false,
        reason: None,
        interjection: None,
        queued: vec![],
        interjection_counter: 0,
        provenance: vec![],
        other: Map::from_iter([("playbook".into(), route(wish, ""))]),
    }
}
fn mint_wish_id(home: &Path) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    loop {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let prefix = format!("w-{:013}-", now.as_millis());
        let mut suffix = ((now.as_nanos() as u64
            ^ u64::from(std::process::id())
            ^ COUNTER.fetch_add(1, Ordering::Relaxed))
            & 0xffffff) as u32;
        if let Ok(entries) = std::fs::read_dir(home.join("goals")) {
            for entry in entries.flatten() {
                if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let Some(goal) = std::fs::read(entry.path())
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Goal>(&b).ok())
                else {
                    continue;
                };
                if let Some(id) = goal
                    .wish_id
                    .as_deref()
                    .and_then(|id| id.strip_prefix(&prefix))
                {
                    if id.len() == 6 {
                        if let Ok(previous) = u32::from_str_radix(id, 16) {
                            suffix = suffix.max(previous + 1);
                        }
                    }
                }
            }
        }
        if suffix <= 0xffffff {
            return format!("{prefix}{suffix:06x}");
        }
        std::thread::yield_now();
    }
}
fn leave_waiting(goal: &mut Goal, end: Option<BatchEnd>) {
    if goal.status == "waiting" {
        goal.waited = Some(Waited {
            note: goal.note.clone().unwrap_or_default(),
            batch: goal.batch.clone(),
            end,
        });
    }
}
pub fn interrupt(home: &Path, session: &str, cause: &str) -> Res<Option<Goal>> {
    let _lock = lock(home)?;
    let Some(mut goal) = load(home, session)? else {
        return Ok(None);
    };
    if goal.status != "active" {
        return Ok(None);
    }
    goal.status = "blocked".into();
    goal.reason = Some("interrupted".into());
    goal.note = Some(format!(
        "{cause}. Resume with: axiom wish --resume {session}"
    ));
    goal.interjection = None;
    save(home, session, &goal)?;
    Ok(Some(goal))
}
pub fn disk_pause(home: &Path, session: &str, line: &str) -> Res<Option<Goal>> {
    let _lock = lock(home)?;
    let Some(mut goal) = load(home, session)? else {
        return Ok(None);
    };
    if goal.status == "blocked" && goal.reason.as_deref() == Some(crate::storage::preflight::REASON)
    {
        goal.note = Some(line.to_owned());
        save(home, session, &goal)?;
        return Ok(None);
    }
    if !matches!(goal.status.as_str(), "active" | "waiting" | "blocked") {
        return Ok(None);
    }
    leave_waiting(&mut goal, None);
    goal.status = "blocked".into();
    goal.reason = Some(crate::storage::preflight::REASON.into());
    goal.note = Some(line.to_owned());
    goal.batch = None;
    goal.interjection = None;
    save(home, session, &goal)?;
    Ok(Some(goal))
}

pub fn record_need(home: &Path, session: &str, bytes: u64) -> Res<Option<Goal>> {
    let _lock = lock(home)?;
    let Some(mut goal) = load(home, session)? else {
        return Ok(None);
    };
    if goal.need_bytes.is_none() {
        goal.need_bytes = Some(bytes);
        save(home, session, &goal)?;
    }
    Ok(Some(goal))
}

pub fn resume_disk_space(
    home: &Path,
    session: &str,
    probe: &dyn crate::storage::preflight::Probe,
) -> Res<()> {
    use crate::storage::{preflight, Policy};

    let _lock = lock(home)?;
    let Some(mut goal) = load(home, session)? else {
        return Ok(());
    };
    if goal.status != "blocked" || goal.reason.as_deref() != Some(preflight::REASON) {
        return Ok(());
    }
    let cwd = goal
        .cwd
        .as_deref()
        .map(Path::new)
        .ok_or_else(|| Failure::new("invalid_argument", "goal has no working directory"))?;
    let policy = Policy::load(home)?;
    let need = preflight::need(
        &policy,
        preflight::Kind::Wish,
        goal.need_bytes,
        Some(cwd),
        None,
    )?;
    let cwd_check = preflight::check(home, probe, &policy, cwd, preflight::Kind::Wish, need)?;
    if !cwd_check.ok {
        return Err(Failure::new(preflight::REASON, cwd_check.line()));
    }
    let check = preflight::check(home, probe, &policy, home, preflight::Kind::Wish, need)?;
    if !check.ok {
        return Err(Failure::new(preflight::REASON, check.line()));
    }
    let store = crate::orch::store_for_goal(home, &goal)?;
    crate::orch::events::append_event(
        &store,
        preflight::EVENT_DISK_RESUMED,
        None,
        None,
        serde_json::json!(check),
    )?;
    goal.reason = None;
    save(home, session, &goal)
}

pub fn set_other(home: &Path, session: &str, key: &str, value: Value) -> Res<Goal> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if value.is_null() {
        goal.other.remove(key);
    } else {
        goal.other.insert(key.into(), value);
    }
    save(home, session, &goal)?;
    Ok(goal)
}
pub fn cut_off(home: &Path, session: &str, turn_limit: u32) -> Res<Option<Goal>> {
    let _lock = lock(home)?;
    let Some(mut goal) = load(home, session)? else {
        return Ok(None);
    };
    if goal.status != "active" {
        return Ok(None);
    }
    goal.status = "blocked".into();
    goal.reason = Some("max_turns".into());
    goal.turn_limit = Some(turn_limit);
    goal.note = Some(format!(
        "cut off at {turn_limit} turns. Resume with: axiom wish --resume {session}"
    ));
    goal.interjection = None;
    save(home, session, &goal)?;
    Ok(Some(goal))
}
pub fn reopen(home: &Path, session: &str) -> Res<Goal> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if goal.status == "done" {
        return Err(Failure::new(
            "invalid_argument",
            format!("goal {session} is already done"),
        ));
    }
    leave_waiting(&mut goal, None);
    goal.status = "active".into();
    goal.note = None;
    goal.batch = None;
    goal.reason = None;
    goal.turn_limit = None;
    goal.interjection = None;
    save(home, session, &goal)?;
    progress::clear(home, session)?;
    Ok(goal)
}
pub fn interject(home: &Path, session: &str, prompt: &str) -> Res<Option<Goal>> {
    if load(home, session)?.is_none() || prompt.trim_start().starts_with('<') {
        return Ok(None);
    }
    let _lock = lock(home)?;
    let Some(mut goal) = load(home, session)? else {
        return Ok(None);
    };
    let (prior_status, prior_note) = match &goal.interjection {
        Some(pending) => {
            let oldest = goal.queued.first().unwrap_or(pending);
            (oldest.prior_status.clone(), oldest.prior_note.clone())
        }
        None => (goal.status.clone(), goal.note.clone()),
    };
    leave_waiting(&mut goal, None);
    goal.interjection_counter = goal
        .interjection_counter
        .checked_add(1)
        .ok_or_else(|| Failure::new("invalid_argument", "interjection counter overflow"))?;
    let pending = Interjection {
        id: Some(format!("ij-{}", goal.interjection_counter)),
        prompt: prompt.into(),
        prior_status,
        prior_note,
        amendment_index: Some(goal.amendments.len()),
    };
    if let Some(previous) = goal.interjection.replace(pending) {
        goal.queued.push(previous);
    }
    goal.amendments.push(prompt.into());
    goal.status = "active".into();
    goal.mode_locked = false;
    goal.reason = None;
    save(home, session, &goal)?;
    Ok(Some(goal))
}
pub fn classify(home: &Path, session: &str, kind: &str) -> Res<Goal> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    let pending = goal
        .interjection
        .take()
        .ok_or_else(|| Failure::new("invalid_argument", "no pending interjection"))?;
    match kind {
        "new_task" => {
            let prior = goal
                .wish_id
                .clone()
                .ok_or_else(|| Failure::new("not_found", "wish has no id"))?;
            if !base::is_wish_id(&prior) || prior == session || goal.project.is_none() {
                return Err(Failure::new(
                    "invalid_argument",
                    "new_task needs a project wish and an independent session id",
                ));
            }
            if !goal.queued.is_empty() || goal.batch.is_some() {
                return Err(Failure::new(
                    "held",
                    "resolve outstanding interjections or the live batch before switching tasks",
                ));
            }
            let mut next = fresh(home, &pending.prompt, goal.cwd.as_deref());
            next.project.clone_from(&goal.project);
            let store = crate::orch::store_for_goal(home, &next)?;
            std::fs::create_dir_all(&store).map_err(io_error)?;
            if let Some(index) = pending
                .amendment_index
                .filter(|&i| goal.amendments.get(i) == Some(&pending.prompt))
            {
                goal.amendments.remove(index);
            }
            goal.status = "waiting".into();
            goal.note = Some(format!(
                "Parked for {}. Resume from the pending decision in the original wish store.",
                next.wish_id.as_deref().unwrap()
            ));
            save(home, &prior, &goal)?;
            progress::clear(home, session)?;
            save(home, session, &next)?;
            return Ok(next);
        }
        "amend" | "replan" | "pause_batch" => (),
        "answer" => {
            if pending.prior_status == "waiting" {
                goal.waited = None;
            }
            goal.status = pending.prior_status;
            goal.note = pending.prior_note;
            let index = pending
                .amendment_index
                .filter(|&i| goal.amendments.get(i) == Some(&pending.prompt))
                .or_else(|| goal.amendments.iter().rposition(|a| a == &pending.prompt));
            if let Some(i) = index {
                goal.amendments.remove(i);
                for queued in &mut goal.queued {
                    if let Some(index) = &mut queued.amendment_index {
                        if *index > i {
                            *index -= 1;
                        }
                    }
                }
            }
        }
        "stop" => {
            goal.status = "blocked".into();
            goal.note = Some(pending.prompt);
            goal.reason = Some("user_stop".into());
        }
        _ => {
            return Err(Failure::new(
                "invalid_argument",
                format!("invalid classification: {kind}"),
            ))
        }
    }
    if goal.status != "waiting" {
        goal.batch = None;
    }
    if let Some(mut next) = goal.queued.pop() {
        next.prior_status = goal.status.clone();
        next.prior_note = goal.note.clone();
        goal.interjection = Some(next);
    }
    save(home, session, &goal)?;
    Ok(goal)
}
pub fn set_mode(home: &Path, session: &str, mode: &str) -> Res<Goal> {
    if !["review", "answer", "change"].contains(&mode) {
        return Err(Failure::new(
            "invalid_argument",
            format!("invalid mode: {mode}"),
        ));
    }
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if goal.mode_locked {
        return Err(Failure::new("mode_locked", "goal mode is locked"));
    }
    goal.mode = Some(mode.into());
    goal.other
        .insert("playbook".into(), route(&goal.wish, mode));
    goal.mode_locked = true;
    save(home, session, &goal)?;
    Ok(goal)
}
/// Spends the goal's one round of questions; false when it is gone or work was dispatched.
pub fn mark_asked(home: &Path, session: &str) -> Res<bool> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if goal.asked || goal.dispatched {
        return Ok(false);
    }
    goal.asked = true;
    save(home, session, &goal)?;
    Ok(true)
}
pub fn mark_dispatched(home: &Path, session: &str) -> Res<()> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    goal.dispatched = true;
    save(home, session, &goal)
}
/// A resumed run that matches the last record adds nothing; one that differs is a new entry.
pub fn add_provenance(home: &Path, session: &str, block: Value) -> Res<()> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if goal.provenance.last() == Some(&block) {
        return Ok(());
    }
    goal.provenance.push(block);
    save(home, session, &goal)
}
pub fn set_status(home: &Path, session: &str, status: &str, note: Option<&str>) -> Res<Value> {
    transition(home, session, status, note, None, false)
}
pub fn set_status_with_batch(
    home: &Path,
    session: &str,
    status: &str,
    note: Option<&str>,
    batch: Option<Batch>,
) -> Res<Value> {
    transition(home, session, status, note, batch, true)
}

fn transition(
    home: &Path,
    session: &str,
    status: &str,
    note: Option<&str>,
    batch: Option<Batch>,
    tool: bool,
) -> Res<Value> {
    if !["done", "blocked", "waiting", "inconclusive"].contains(&status) {
        return Err(Failure::new(
            "invalid_argument",
            "status must be done, blocked, inconclusive or waiting",
        ));
    }
    if status == "waiting" && note.unwrap_or("").trim().is_empty() {
        return Err(Failure::new(
            "invalid_argument",
            "a waiting goal needs a note naming the batch, its progress file and its completion marker",
        ));
    }
    if status == "blocked" && note.unwrap_or("").trim().is_empty() {
        return Err(Failure::new(
            "invalid_argument",
            "a blocked goal needs a note saying what only the user can provide",
        ));
    }
    if let Some(batch) = &batch {
        if status != "waiting" {
            return Err(Failure::new(
                "invalid_argument",
                "progress_file, marker_file and pid belong to status waiting",
            ));
        }
        batch.validate()?;
    }
    let validated = if status == "done" {
        let goal = required(home, session)?;
        if goal.project.is_some() {
            let store = crate::orch::store_for_goal(home, &goal)?;
            if let Some(repo) = goal.cwd.as_deref() {
                crate::orch::validation::done_gate(&store, Path::new(repo))?;
            } else if goal.mode.as_deref() == Some("change") || store.join("units.tsv").is_file() {
                return Err(Failure::new(
                    "not_done",
                    "repository missing for goal validation",
                ));
            }
        }
        Some(serde_json::to_value(goal).map_err(io_error)?)
    } else {
        None
    };
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if validated.is_some_and(|g| serde_json::to_value(&goal).ok().as_ref() != Some(&g)) {
        return Err(Failure::new(
            "conflict",
            "goal changed during repository validation",
        ));
    }
    if goal.status == "done" && status != "done" {
        return Err(Failure::new(
            "invalid_argument",
            format!("goal {session} is already done"),
        ));
    }
    if status == "done" {
        if goal.project.is_some() {
            crate::orch::done_gate(
                &crate::orch::store_for_goal(home, &goal)?,
                goal.mode.as_deref() == Some("change"),
            )?;
        }
    }
    let mut note = note.unwrap_or("").to_string();
    if status == "blocked" {
        if goal.project.is_some() {
            let store = crate::orch::store_for_goal(home, &goal)?;
            let pending = crate::orch::pending_handoffs(&store)?;
            if let Some(h) = pending
                .iter()
                .find(|h| !h.offered && crate::orch::stalled_out(&store, h).is_none())
            {
                return Err(Failure::new(
                    "handoff_pending",
                    crate::orch::handoff_blocker(&store, h),
                ));
            }
            close::check_blocked(&store, &note)?;
            for h in pending {
                note.push_str(&format!(
                    "\nPending handoff: {} (next: {})",
                    crate::orch::handoff_path(&store, h.module.as_deref()).display(),
                    h.next
                ));
            }
        } else if tool {
            return Err(Failure::new(
                "invalid_argument",
                "a blocked close needs a wish store for its evidence",
            ));
        }
        leave_waiting(&mut goal, None);
    } else {
        goal.waited = None;
    }
    goal.status = status.into();
    goal.note = Some(note);
    goal.batch = batch;
    goal.interjection = None;
    save(home, session, &goal)?;
    Ok(serde_json::json!({"status": "completed", "goal": goal}))
}
/// Records how the batch this goal waits on ended and makes the goal active for the resumed session.
/// False when the goal no longer waits on that batch, so the caller must not resume it.
pub fn batch_ended(home: &Path, session: &str, batch: &Batch, end: BatchEnd) -> Res<bool> {
    let _lock = lock(home)?;
    let mut goal = required(home, session)?;
    if goal.status != "waiting" || goal.batch.as_ref() != Some(batch) {
        return Ok(false);
    }
    leave_waiting(&mut goal, Some(end));
    goal.status = "active".into();
    goal.note = None;
    goal.batch = None;
    save(home, session, &goal)?;
    Ok(true)
}
pub fn find_active(home: &Path, project: &str) -> Res<Option<(String, Goal)>> {
    let entries = match std::fs::read_dir(home.join("goals")) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(e)),
    };
    let mut newest = None;
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if self::path(home, session).is_err() {
            continue;
        }
        let Some(goal) = load(home, session)? else {
            continue;
        };
        if goal.status != "active" || goal.project.as_deref() != Some(project) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .map_err(io_error)?;
        if newest
            .as_ref()
            .map_or(true, |(time, _, _)| modified > *time)
        {
            newest = Some((modified, session.to_owned(), goal));
        }
    }
    Ok(newest.map(|(_, session, goal)| (session, goal)))
}
pub fn accept_hold(home: &Path, project: &str) -> Res<Option<String>> {
    let entries = match std::fs::read_dir(home.join("goals")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(e)),
    };
    let mut newest = None;
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let file = entry.path();
        if file.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = file.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path(home, session).is_err() {
            continue;
        }
        let Some(goal) = load(home, session)? else {
            continue;
        };
        if goal.project.as_deref() != Some(project) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .map_err(io_error)?;
        if newest.as_ref().map_or(true, |(time, _)| modified > *time) {
            newest = Some((modified, goal));
        }
    }
    Ok(newest.and_then(|(_, goal)| {
        if goal.interjection.is_some() {
            Some("amend_pending".into())
        } else if goal.status == "blocked" && goal.reason.as_deref() == Some("user_stop") {
            Some("stopped".into())
        } else if goal.status == "blocked"
            && goal.reason.as_deref() == Some(crate::storage::preflight::REASON)
        {
            Some(crate::storage::preflight::REASON.into())
        } else if goal.status != "active" {
            Some(format!("goal_{}", goal.status))
        } else {
            None
        }
    }))
}
fn marker(goal: &Goal, wanted: &str) -> bool {
    let mut rest = goal.wish.trim_start();
    while rest.starts_with('[') {
        let Some(end) = rest.find(']') else { break };
        if &rest[..=end] == wanted {
            return true;
        }
        rest = rest[end + 1..].trim_start();
    }
    false
}
pub fn creative_requested(goal: &Goal) -> bool {
    marker(goal, "[creative]")
}

#[cfg(test)]
mod disk_tests {
    use super::*;
    use crate::storage::preflight::{self, Probe};
    use serde_json::json;

    struct FakeProbe {
        home: PathBuf,
        cwd_free: u64,
        home_free: u64,
    }
    impl Probe for FakeProbe {
        fn volume(&self, path: &Path) -> Res<String> {
            Ok(path.display().to_string())
        }
        fn free_bytes(&self, path: &Path) -> Res<u64> {
            Ok(if path == self.home {
                self.home_free
            } else {
                self.cwd_free
            })
        }
    }

    #[test]
    fn disk_pause_active_and_accept_hold() {
        let home = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let mut goal = open(
            home.path(),
            "one",
            "wish",
            Some(cwd.path().to_str().unwrap()),
        )
        .unwrap();
        goal.interjection = Some(Interjection {
            prompt: "x".into(),
            prior_status: "active".into(),
            prior_note: None,
            id: None,
            amendment_index: None,
        });
        save(home.path(), "one", &goal).unwrap();
        let paused = disk_pause(home.path(), "one", "low disk").unwrap().unwrap();
        assert_eq!(paused.status, "blocked");
        assert_eq!(paused.reason.as_deref(), Some("disk_space"));
        assert_eq!(paused.note.as_deref(), Some("low disk"));
        assert!(paused.interjection.is_none());
        assert_eq!(
            accept_hold(home.path(), paused.project.as_deref().unwrap())
                .unwrap()
                .as_deref(),
            Some("disk_space")
        );
        assert!(disk_pause(home.path(), "one", "again").unwrap().is_none());
    }

    #[test]
    fn disk_pause_waiting_preserves_batch() {
        let home = tempfile::tempdir().unwrap();
        let mut goal = open(home.path(), "one", "wish", None).unwrap();
        let batch = Batch {
            progress_file: "progress".into(),
            marker_file: "marker".into(),
            pid: 42,
        };
        goal.status = "waiting".into();
        goal.note = Some("waiting for batch".into());
        goal.batch = Some(batch.clone());
        save(home.path(), "one", &goal).unwrap();
        let paused = disk_pause(home.path(), "one", "low disk").unwrap().unwrap();
        assert_eq!(paused.status, "blocked");
        assert!(paused.batch.is_none());
        let waited = paused.waited.unwrap();
        assert_eq!(waited.batch, Some(batch));
        assert_eq!(waited.note, "waiting for batch");
        assert_eq!(waited.end, None);
    }

    #[test]
    fn interrupted_hold_is_not_disk_space() {
        let home = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let goal = open(
            home.path(),
            "one",
            "wish",
            Some(cwd.path().to_str().unwrap()),
        )
        .unwrap();
        interrupt(home.path(), "one", "stopped").unwrap();
        assert_eq!(
            accept_hold(home.path(), goal.project.as_deref().unwrap())
                .unwrap()
                .as_deref(),
            Some("goal_blocked")
        );
    }

    #[test]
    fn resume_checks_both_paths_and_preserves_goal_on_failure() {
        let home = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let goal = open(
            home.path(),
            "one",
            "wish",
            Some(cwd.path().to_str().unwrap()),
        )
        .unwrap();
        std::fs::create_dir_all(home.path().join("storage")).unwrap();
        std::fs::write(
            home.path().join("storage/policy.json"),
            r#"{"reserve_bytes": 1, "estimates": {"wish": 10}}"#,
        )
        .unwrap();
        disk_pause(home.path(), "one", "low disk").unwrap();
        let before = std::fs::read(path(home.path(), "one").unwrap()).unwrap();
        for (cwd_free, home_free) in [(0, 100), (100, 0)] {
            let probe = FakeProbe {
                home: home.path().into(),
                cwd_free,
                home_free,
            };
            let err = resume_disk_space(home.path(), "one", &probe).unwrap_err();
            assert_eq!(err.kind, "disk_space");
            assert!(err.message.contains("paused, free space then resume"));
            assert_eq!(
                std::fs::read(path(home.path(), "one").unwrap()).unwrap(),
                before
            );
        }
        let probe = FakeProbe {
            home: home.path().into(),
            cwd_free: 100,
            home_free: 100,
        };
        resume_disk_space(home.path(), "one", &probe).unwrap();
        let resumed = load(home.path(), "one").unwrap().unwrap();
        assert_eq!(resumed.status, "blocked");
        assert!(resumed.reason.is_none());
        let store = crate::orch::store_for_goal(home.path(), &goal).unwrap();
        let events = crate::orch::events::read_events(&store, 0).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, preflight::EVENT_DISK_RESUMED);
        assert_eq!(events[0].data["ok"], true);
        assert_eq!(events[0].data["path"], json!(home.path()));
        resume_disk_space(home.path(), "one", &probe).unwrap();
        assert_eq!(
            crate::orch::events::read_events(&store, 0).unwrap().len(),
            1
        );
    }

    #[test]
    fn recorded_need_controls_disk_resume_and_old_files_load() {
        let home = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("storage")).unwrap();
        std::fs::write(
            home.path().join("storage/policy.json"),
            r#"{"reserve_bytes":0,"estimates":{"wish":20}}"#,
        )
        .unwrap();
        let probe = FakeProbe {
            home: home.path().into(),
            cwd_free: 50,
            home_free: 50,
        };
        for (id, need, policy_need, passes) in [("large", 100, 20, false), ("small", 10, 80, true)]
        {
            std::fs::write(
                home.path().join("storage/policy.json"),
                format!(r#"{{"reserve_bytes":0,"estimates":{{"wish":{policy_need}}}}}"#),
            )
            .unwrap();
            open(home.path(), id, "wish", cwd.path().to_str()).unwrap();
            record_need(home.path(), id, need).unwrap();
            disk_pause(home.path(), id, "paused").unwrap();
            assert_eq!(resume_disk_space(home.path(), id, &probe).is_ok(), passes);
        }
        open(home.path(), "old", "wish", cwd.path().to_str()).unwrap();
        assert!(load(home.path(), "old")
            .unwrap()
            .unwrap()
            .need_bytes
            .is_none());
        disk_pause(home.path(), "old", "paused").unwrap();
        std::fs::write(
            home.path().join("storage/policy.json"),
            r#"{"reserve_bytes":0,"estimates":{"wish":20}}"#,
        )
        .unwrap();
        assert!(resume_disk_space(home.path(), "old", &probe).is_ok());
    }

    #[test]
    fn set_other_saves_and_removes_values() {
        let home = tempfile::tempdir().unwrap();
        open(home.path(), "one", "wish", None).unwrap();
        let goal = set_other(home.path(), "one", "extra", json!({"x": 1})).unwrap();
        assert_eq!(goal.other["extra"], json!({"x": 1}));
        assert_eq!(
            load(home.path(), "one").unwrap().unwrap().other["extra"],
            json!({"x": 1})
        );
        let goal = set_other(home.path(), "one", "extra", Value::Null).unwrap();
        assert!(!goal.other.contains_key("extra"));
        assert!(!load(home.path(), "one")
            .unwrap()
            .unwrap()
            .other
            .contains_key("extra"));
    }
}
