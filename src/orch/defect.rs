use crate::base::{Failure, Res};
use std::path::Path;
pub fn add(store: &Path, code: &str, evidence: &str) -> Res<()> {
    let _ = (store, code, evidence);
    Err(Failure::new("planned_feature", "orch defect add is planned (3.1) by evolve-loop"))
}
