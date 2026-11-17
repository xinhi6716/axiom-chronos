use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Writer {
    pub unit: String,
    pub module: String,
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
}
pub fn writer_for(store: &Path, repo: &Path, unit: &str) -> Res<Writer> {
    let units = super::read_units(store)?;
    let u = units
        .iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let git = |args: &[&str]| -> Res<String> {
        Ok(String::from_utf8_lossy(&super::report::git(repo, args)?)
            .trim()
            .to_string())
    };
    Ok(Writer {
        unit: unit.to_string(),
        module: u.track.clone(),
        path: repo.to_path_buf(),
        branch: git(&["rev-parse", "--abbrev-ref", "HEAD"])?,
        base: git(&["rev-parse", "HEAD"])?,
    })
}
pub fn release_writer(store: &Path, repo: &Path, unit: &str) -> Res<()> {
    let _ = (store, repo, unit);
    Ok(())
}

pub fn writer_for_with(
    _store: &Path,
    _repo: &Path,
    _unit: &str,
    _build: &dyn Fn(&Path, &str) -> Res<()>,
) -> Res<Writer> {
    Err(Failure::new("not_implemented", "writer_for_with"))
}

pub fn enqueue(
    _store: &Path,
    _repo: &Path,
    _module: &str,
    _branch: &str,
    _provenance: &[String],
) -> Res<Value> {
    Err(Failure::new("not_implemented", "enqueue"))
}

pub fn merge_next_with(
    _store: &Path,
    _repo: &Path,
    _build: &dyn Fn(&Path, &str) -> Res<()>,
    _gate: &dyn Fn(&Path, &Path, &str) -> Res<()>,
) -> Res<Option<Value>> {
    Err(Failure::new("not_implemented", "merge_next_with"))
}
