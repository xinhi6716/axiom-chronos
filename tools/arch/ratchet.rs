use crate::bypass::Diagnostic;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    pub reference: Option<Value>,
    pub merging: Vec<String>,
    pub final_check: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GateEnv {
    pub baseline_override: Option<String>,
    pub base_ref: Option<String>,
    pub merging: Vec<String>,
    pub final_check: bool,
}

#[derive(Debug, Clone)]
pub struct GateOutcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuledSummary {
    pub upward_edges: usize,
    pub upward_uses: usize,
    pub same_layer_edges: usize,
    pub same_layer_sccs: usize,
}

pub fn measure_commit(_repo: &Path, _rev: &str) -> Result<Value, String> {
    Err("not_implemented: slop::edges commit measurement".into())
}

pub fn ruled_summary(_metrics: &Value, _rules: &Value) -> Result<RuledSummary, String> {
    Err("not_implemented: ruled baseline summary".into())
}

pub fn check_repo(_repo: &Path, _baseline: &Path, _opts: &CheckOptions) -> GateOutcome {
    GateOutcome {
        code: 2,
        stdout: String::new(),
        stderr: "not_implemented: rust ratchet check".into(),
    }
}

pub fn check_repo_with_env(_repo: &Path, _baseline: &Path, _env: &GateEnv) -> GateOutcome {
    GateOutcome {
        code: 0,
        stdout: "not_implemented: reference comparison skipped".into(),
        stderr: String::new(),
    }
}

pub fn format_diagnostics(rows: &[Diagnostic]) -> String {
    let _ = rows;
    String::new()
}
