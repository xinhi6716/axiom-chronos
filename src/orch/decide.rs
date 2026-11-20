use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;
pub fn decide(store: &Path, row: &Value) -> Res<()> {
    let _ = (store, row);
    Err(Failure::new("not_implemented", "not_implemented: decide"))
}
