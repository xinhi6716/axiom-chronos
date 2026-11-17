use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;
pub fn check_change(repo: &Path, change: &Value) -> Res<()> {
    let _ = (repo, change);
    Err(Failure::new("not_implemented", "registry check is not implemented"))
}

pub fn correction_candidates(observations: &[Value]) -> Vec<Value> {
    let _ = observations;
    Vec::new()
}

pub fn triage_pattern(pattern: &Value, finding: &Value) -> &'static str {
    let _ = (pattern, finding);
    "not_implemented"
}
