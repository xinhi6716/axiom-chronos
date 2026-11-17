use crate::{base::{Failure, Res}, orch::hooks::SupervisorCtl};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    MalformedCall,
    ValidCall,
    McpTimeout,
    Context(u64),
    Recorded,
    Exited,
}

pub trait CoreSession {
    fn next(&mut self) -> Res<Signal>;
    fn close(self) -> Res<()>;
}

pub fn run_pending<S: CoreSession>(
    ctl: &dyn SupervisorCtl,
    store: &Path,
    repo: &Path,
    pending: impl FnMut() -> Res<bool>,
    open: impl FnMut(&str, &str) -> Res<S>,
) -> Res<()> {
    let _ = (ctl, store, repo, pending, open);
    Err(Failure::new("not_implemented", "not_implemented: decision driver"))
}
