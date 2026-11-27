use crate::base::{Failure, Res};
use crate::seams::contracts::{InputTooLarge, CODEX_INPUT_LIMIT, INPUT_TOO_LARGE};
use serde_json::Value;
use std::path::Path;

pub(crate) mod cycle;
mod decisions;
mod gaps;
pub(crate) mod planning;
mod pool;
mod process;
mod state;

const LEASE_MS: u64 = 30_000;

pub fn start(store: &Path, repo: &Path) -> Res<u32> {
    start_with_bin(store, repo, &std::env::current_exe().map_err(io)?)
}
pub(crate) fn start_with_bin(store: &Path, repo: &Path, bin: &Path) -> Res<u32> {
    process::start(store, repo, bin)
}
pub fn run(store: &Path, repo: &Path) -> Res<()> {
    let result = run_with(store, repo, &super::hooks::RealNeighbours);
    #[cfg(windows)]
    if let Err(error) = &result {
        process::log_failure(store, error);
    }
    result
}
pub fn run_with(store: &Path, repo: &Path, n: &dyn crate::orch::hooks::Neighbours) -> Res<()> {
    run_with_lint(store, repo, n, super::brief_gate::pre_review_lint)
}
pub type UnitLint = fn(&Path, &str, &Path) -> Res<Vec<Value>>;
pub fn run_with_lint(
    store: &Path,
    repo: &Path,
    n: &dyn super::hooks::Neighbours,
    lint: UnitLint,
) -> Res<()> {
    let _direct = crate::base::read_view::suspend();
    pool::run(store, repo, n, lint)
}
pub fn status(store: &Path) -> Res<Value> {
    process::status(store)
}
pub fn stop(store: &Path) -> Res<()> {
    state::set_stopped(store, true)
}

pub(crate) fn set_hold(store: &Path, held: bool) -> Res<Value> {
    const NEXT: &str = "Resume the unit steps recorded in supervise-steps.json.";
    let lock = state::lock_file(&store.join("supervise-pause.lock"))?;
    lock.lock().map_err(io)?;
    if !held {
        if let Some(note) = crate::orch::read_handoff(store, None)? {
            if !note.taken && note.next == NEXT {
                crate::orch::take_delivered(store, &note)?;
            }
        }
        return state::hold(store, false);
    }
    let status = state::hold(store, true)?;
    if crate::orch::read_handoff(store, None)?.is_none_or(|n| n.taken) {
        let journal = state::load(store)?;
        let active = journal
            .entries
            .values()
            .filter(|e| e.stage.active())
            .count();
        let inflight = format!("{active} active unit steps recorded in supervise-steps.json.");
        crate::orch::record_handoff(
            store,
            &[
                "handoff".into(),
                "--next".into(),
                NEXT.into(),
                "--in-flight".into(),
                inflight,
            ],
        )?;
    }
    Ok(status)
}

pub fn preflight(sections: &[(&str, &str)]) -> Result<(), InputTooLarge> {
    let mut chars = 0usize;
    for &(section, text) in sections {
        chars = chars.saturating_add(text.chars().count());
        if chars > CODEX_INPUT_LIMIT {
            return Err(InputTooLarge {
                section: section.to_owned(),
                chars,
                limit: CODEX_INPUT_LIMIT,
            });
        }
    }
    Ok(())
}

fn io(err: impl std::fmt::Display) -> Failure {
    Failure::new("io", err.to_string())
}

/// A settle whose attempts.lock wait ran out left its receipt open, so the supervisor tries it
/// again rather than stopping; every other settle error stays fatal.
fn settle_busy(store: &Path, error: &Failure) -> bool {
    let busy = error.kind == "lock_timeout";
    if busy {
        process::log_failure(store, error);
    }
    busy
}

fn settle_until_free(
    store: &Path,
    n: &dyn crate::orch::hooks::Neighbours,
    attempt: &str,
    end: crate::orch::attempts::AttemptEnd,
    usage: &crate::orch::attempts::Usage,
) -> Res<()> {
    loop {
        match n.settle(store, attempt, end, usage) {
            Err(error) if settle_busy(store, &error) => continue,
            result => return result,
        }
    }
}

fn now_ms(store: &Path) -> Res<u64> {
    let now = u64::try_from(crate::base::clock::now_ms(Some(store))?)
        .map_err(|_| Failure::new("invalid_clock", "negative supervisor clock"))?;
    #[cfg(test)]
    state::clock_tests::after_issue(store);
    Ok(now)
}

fn orch_attempt_number(store: &Path, unit: &str) -> Res<usize> {
    crate::orch::evidence(store, unit)?
        .iter()
        .filter(|row| row.kind == "run")
        .count()
        .checked_add(1)
        .ok_or_else(|| Failure::new("invalid_attempt", "attempt number exhausted"))
}

pub(crate) fn validate_attempt(store: &Path, unit: &str, attempt: &str) -> Res<()> {
    let journal = state::load(store)?;
    let now = now_ms(store)?;
    if journal.entries.get(unit).is_some_and(|entry| {
        entry.lease.attempt_id == attempt
            && entry.lease.owner.pid == std::process::id()
            && entry.lease.expires_ms > now
            && entry.stage.active()
    }) {
        return Ok(());
    }
    Err(Failure::new(
        "conflict",
        format!("stale supervisor attempt for {unit}"),
    ))
}

impl From<InputTooLarge> for Failure {
    fn from(error: InputTooLarge) -> Self {
        Self::new(INPUT_TOO_LARGE, error.to_string())
    }
}
