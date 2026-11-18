use super::check_change_at;
use crate::base::Res;
use serde_json::Value;
use std::path::Path;

pub struct EvalReceipt {
    pub tree: String,
    pub paths: Vec<String>,
    pub frozen_task: String,
    pub neutral_labels: bool,
    pub read_graph: Vec<String>,
}

pub struct OperatorResolution {
    pub gate: String,
    pub tree: String,
    pub owner_approved: bool,
    pub green_windows: bool,
    pub green_linux: bool,
}

#[derive(Default)]
pub struct TrustedEvidence {
    pub eval_receipts: Vec<EvalReceipt>,
    pub operator_resolutions: Vec<OperatorResolution>,
}

pub fn check_change_trusted(
    repo: &Path,
    base: &str,
    change: &Value,
    _evidence: &TrustedEvidence,
) -> Res<()> {
    check_change_at(repo, base, change)
}
