use crate::base::Res;
use serde_json::Value;
use std::path::Path;
pub fn record(store: &Path, unit: &str, receipt: &Value) -> Res<()> {
    let _ = (store, unit, receipt);
    Ok(())
}
pub fn gate(store: &Path, unit: &str) -> Res<()> {
    let _ = (store, unit);
    Ok(())
}

pub fn done_gate(store: &Path, module: &str) -> Res<()> {
    let _ = (store, module);
    Err(crate::base::Failure::new("not_implemented", "proof completion gate"))
}
