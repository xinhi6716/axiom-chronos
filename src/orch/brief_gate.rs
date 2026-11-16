use crate::base::Res;
use serde_json::Value;
use std::path::Path;
pub fn check_brief(store: &Path, module: &str, text: &str) -> Res<()> {
    let _ = (store, module, text);
    Ok(())
}
pub fn pre_review_lint(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
    let _ = (store, unit, repo);
    Ok(vec![])
}
