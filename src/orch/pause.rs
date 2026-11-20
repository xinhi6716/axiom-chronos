use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;
pub fn pause(store: &Path) -> Res<Value> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: pause"))
}
pub fn resume(store: &Path) -> Res<Value> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: resume"))
}
