use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub fn tick(store: &Path) -> Res<Vec<Value>> {
    let _ = store;
    Ok(vec![])
}
pub fn write_status(store: &Path) -> Res<PathBuf> {
    let _ = store;
    Err(Failure::new(
        "not_implemented",
        "not_implemented: write_status",
    ))
}
