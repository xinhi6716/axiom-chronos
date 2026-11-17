use crate::base::Res;
use serde_json::Value;
use std::path::Path;
pub fn check_change(repo: &Path, change: &Value) -> Res<()> {
    let _ = (repo, change);
    Ok(())
}
