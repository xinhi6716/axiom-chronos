use crate::base::Res;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub mod feature_map;

pub fn run(store: &Path, project: &Path, unit: Option<&str>, feature: Option<&str>) -> Res<Value> {
    let _ = (store, project, unit, feature);
    Err(crate::base::Failure::new("not_implemented", "harness run"))
}

pub fn setup(store: &Path, project: &Path) -> Res<Option<Value>> {
    let _ = (store, project);
    Err(crate::base::Failure::new("not_implemented", "harness setup"))
}

pub fn maintenance(store: &Path, project: &Path, args: &Value) -> Res<Value> {
    let _ = (store, project, args);
    Err(crate::base::Failure::new("not_implemented", "maintain verify"))
}

pub fn maintenance_policy(store: &Path, project: &Path, owner_enabled: bool) -> Res<Value> {
    let _ = (store, project, owner_enabled);
    Err(crate::base::Failure::new("not_implemented", "maintenance policy"))
}

pub fn repro_gate(record: &Value) -> Res<Value> {
    let _ = record;
    Err(crate::base::Failure::new("not_implemented", "repro gate"))
}

pub fn repro_enabled(store: &Path, project: &Path) -> Res<()> {
    let _ = (store, project);
    Err(crate::base::Failure::new("not_implemented", "repro enablement"))
}

pub fn verify_existing_fix(
    store: &Path, project: &Path, base: &str, patched: &str, argv: &[String],
) -> Res<Value> {
    let _ = (store, project, base, patched, argv);
    Err(crate::base::Failure::new("not_implemented", "verify existing fix"))
}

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
