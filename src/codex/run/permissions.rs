use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub(super) fn configure(
    thread: &mut Value,
    native: bool,
    staged: Option<&Path>,
    roots: Option<(&[PathBuf], &[PathBuf])>,
) -> bool {
    if staged.is_none() && roots.is_none() {
        return false;
    }
    let mut filesystem = Map::new();
    if native && roots.is_none_or(|(read, deny)| read.is_empty() && deny.is_empty()) {
        // The AppContainer enforces the staged read scope. Codex sees a
        // read-only root inside that process boundary.
        thread["config"]["windows"]["sandbox"] = json!("unelevated");
        filesystem.insert(":root".into(), json!("read"));
    } else {
        filesystem.insert(":minimal".into(), json!("read"));
        if let Some(cwd) = staged {
            filesystem.insert(cwd.to_string_lossy().into_owned(), json!("read"));
        } else if let Some((readable, denied)) = roots {
            for dir in readable {
                filesystem.insert(dir.to_string_lossy().into_owned(), json!("read"));
            }
            for dir in denied {
                filesystem.insert(dir.to_string_lossy().into_owned(), json!("deny"));
            }
        }
    }
    thread["config"]["permissions"]["axiom-evidence"] = json!({"filesystem":filesystem});
    true
}
