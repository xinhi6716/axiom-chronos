use crate::base::Res;
use serde_json::Value;
use std::path::Path;
pub fn pause(store: &Path) -> Res<Value> {
    super::supervise::set_hold(store, true)
}
pub fn resume(store: &Path) -> Res<Value> {
    super::supervise::set_hold(store, false)
}
