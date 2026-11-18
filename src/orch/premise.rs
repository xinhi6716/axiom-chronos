use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;
pub fn record(store: &Path, unit: &str, premise: &str, check: &str) -> Res<Value> {
    let _ = (store, unit, premise, check);
    Err(Failure::new("not_implemented", "not_implemented: record"))
}
