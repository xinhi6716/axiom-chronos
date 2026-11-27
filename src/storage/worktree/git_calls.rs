use super::{checked_git_output, run_git};
use crate::base::{Failure, Res};
use std::{cell::Cell, path::Path};

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
    static FAIL_NEXT_ADD: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn record() {
    CALLS.set(CALLS.get() + 1);
}

pub(crate) fn take() -> usize {
    CALLS.replace(0)
}

pub(crate) fn fail_next_worktree_add() {
    FAIL_NEXT_ADD.set(true);
}

pub(super) fn inject_worktree_add_failure(repo: &Path, before: &[&str], after: &[&str]) -> Res<()> {
    if !before.starts_with(&["worktree", "add"]) || !FAIL_NEXT_ADD.replace(false) {
        return Ok(());
    }
    if let Some(pair) = before.windows(2).find(|pair| pair[0] == "-b") {
        checked_git_output(run_git(repo, ["branch", "--no-track", pair[1], after[0]], None)?)?;
    }
    Err(Failure::new("git", "fatal: failed to read .git/worktrees/peer/commondir: No error"))
}
