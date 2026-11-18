use crate::base::Res;
use crate::orch::parse::Brief;
use crate::seams::contracts::{FixRoute, RowKind, TestRow, UnitId};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub fn check_brief(store: &Path, module: &str, text: &str) -> Res<()> {
    let _ = (store, module, text);
    Ok(())
}
pub fn pre_review_lint(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
    let _ = (store, unit, repo);
    Ok(vec![])
}

pub fn fix_route(
    _store: &Path,
    _unit: &UnitId,
    _fix_round: u32,
    _findings: &[Value],
) -> Res<FixRoute> {
    Ok(FixRoute::Fix)
}

pub fn matrix_rows(brief: &Brief) -> Vec<TestRow> {
    brief
        .test_matrix
        .iter()
        .map(|row| TestRow {
            id: row.id.clone(),
            kind: RowKind::New,
            class: row.kind.clone(),
            file: row.file.clone(),
            case: row.case.clone(),
            assertion: row.assertion.clone(),
            command: row.command.clone(),
        })
        .collect()
}

pub fn scratch_dir(store: &Path, unit: &UnitId) -> Res<PathBuf> {
    Ok(store.join("scratch").join(unit.as_str()))
}
