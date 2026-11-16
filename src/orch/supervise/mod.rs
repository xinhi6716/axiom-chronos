use crate::base::{Failure, Res};
use crate::seams::contracts::{InputTooLarge, INPUT_TOO_LARGE};
use serde_json::Value;
use std::path::Path;
pub fn start(store: &Path, repo: &Path) -> Res<u32> {
    let _ = (store, repo);
    Err(Failure::new("not_implemented", "not_implemented: start"))
}
pub fn run(store: &Path, repo: &Path) -> Res<()> {
    let _ = (store, repo);
    Err(Failure::new("not_implemented", "not_implemented: run"))
}
pub fn run_with(store: &Path, repo: &Path, n: &dyn crate::orch::hooks::Neighbours) -> Res<()> {
    let _ = (store, repo, n);
    Err(Failure::new("not_implemented", "not_implemented: run_with"))
}
pub fn status(store: &Path) -> Res<Value> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: status"))
}
pub fn stop(store: &Path) -> Res<()> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: stop"))
}

pub fn preflight(sections: &[(&str, &str)]) -> Result<(), InputTooLarge> {
    let _ = sections;
    Ok(())
}

impl From<InputTooLarge> for Failure {
    fn from(error: InputTooLarge) -> Self {
        Self::new(INPUT_TOO_LARGE, error.to_string())
    }
}
