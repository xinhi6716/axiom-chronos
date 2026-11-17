use crate::base::Res;
use serde_json::{json, Value};
use std::path::Path;

pub enum Lane {
    Adversary,
    CommentSicko,
    Why,
    Judge,
    TrailAudit,
    BlastRadius,
}

pub enum Confidence {
    Direct,
    Inferred,
    Unknown,
}

pub struct LaneFinding {
    pub lane: Lane,
    pub severity: String,
    pub location: Option<String>,
    pub command: Option<String>,
    pub output: Option<String>,
    pub expected: Option<String>,
    pub confidence: Confidence,
    pub text: String,
}

pub fn run(store: &Path, repo: &Path, unit: &str, lanes: &[Lane]) -> Res<Vec<LaneFinding>> {
    let _ = (store, repo, unit, lanes);
    Ok(vec![])
}

pub fn rerun_proof(store: &Path, repo: &Path, f: &LaneFinding) -> Res<bool> {
    let _ = (store, repo, f);
    Ok(true)
}

pub fn close_audit(store: &Path) -> Res<Value> {
    let _ = store;
    Ok(json!({"reviewed_by": null, "flags": []}))
}
