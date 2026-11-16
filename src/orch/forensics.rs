use crate::base::{Failure, Res};
use std::path::Path;
use std::path::PathBuf;
pub fn capture(store: &Path) -> Res<PathBuf> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: capture"))
}
