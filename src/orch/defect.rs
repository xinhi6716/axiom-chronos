use crate::base::{Failure, Res};
use std::path::Path;
pub fn add(store: &Path, code: &str, evidence: &str) -> Res<()> {
    let _ = (store, code, evidence);
    Err(Failure::new("not_implemented", "not_implemented: add"))
}
