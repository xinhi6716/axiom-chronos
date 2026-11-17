use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub fn tick(store: &Path) -> Res<Vec<Value>> {
    tick_at(store, 0, |_| None)
}
pub fn tick_at(store: &Path, now_ms: u64, alive: impl Fn(u32) -> Option<bool>) -> Res<Vec<Value>> {
    let _ = (store, now_ms, alive);
    Err(Failure::new("not_implemented", "not_implemented: tick"))
}
pub fn write_status(store: &Path) -> Res<PathBuf> {
    let _ = store;
    Err(Failure::new(
        "not_implemented",
        "not_implemented: write_status",
    ))
}
