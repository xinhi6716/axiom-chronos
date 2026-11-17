use crate::base::Res;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub mod feature_map;

pub struct Harness {
    pub dir: PathBuf,
    pub features: Vec<String>,
}

pub fn detect(project: &Path) -> Option<Harness> {
    let _ = project;
    None
}

pub fn proof(store: &Path) -> Res<Option<Value>> {
    let _ = store;
    Ok(None)
}

pub fn smoke_ok(store: &Path, unit: &str) -> Res<()> {
    let _ = (store, unit);
    Ok(())
}
