use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct ArenaSpec {
    pub id: String,
    pub kind: String,
    pub task: PathBuf,
    pub rubric: PathBuf,
    pub runners: Vec<String>,
    pub incumbent: Option<PathBuf>,
    pub references: Option<PathBuf>,
}

pub fn start(store: &Path, spec: &ArenaSpec) -> Res<String> {
    let _ = (store, spec);
    Err(Failure::new(
        "not_implemented",
        "not_implemented: arena start",
    ))
}

pub fn close(store: &Path, id: &str, synthesis: &Path) -> Res<()> {
    let _ = (store, id, synthesis);
    Err(Failure::new(
        "not_implemented",
        "not_implemented: arena close",
    ))
}

pub fn record(store: &Path, scope: &str) -> Res<Option<Value>> {
    let _ = (store, scope);
    Ok(None)
}

pub fn command(args: &[String]) -> i32 {
    let _ = args;
    eprintln!("axiom: not_implemented: arena");
    2
}
