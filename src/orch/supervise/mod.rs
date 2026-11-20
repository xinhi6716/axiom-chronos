use crate::base::{Failure, Res};
use crate::seams::contracts::{InputTooLarge, CODEX_INPUT_LIMIT, INPUT_TOO_LARGE};
use serde_json::Value;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) mod cycle;
mod decisions;
mod gaps;
mod pool;
mod process;
mod state;

const LEASE_MS: u64 = 30_000;

pub fn start(store: &Path, repo: &Path) -> Res<u32> {
    process::start(store, repo)
}
pub fn run(store: &Path, repo: &Path) -> Res<()> {
    run_with(store, repo, &super::hooks::RealNeighbours)
}
pub fn run_with(store: &Path, repo: &Path, n: &dyn crate::orch::hooks::Neighbours) -> Res<()> {
    pool::run(store, repo, n)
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

impl From<InputTooLarge> for Failure {
    fn from(error: InputTooLarge) -> Self {
        Self::new(INPUT_TOO_LARGE, error.to_string())
    }
}
