use super::{check, conflict, git, ident_char, invalid, text, Entry};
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
    evidence: &TrustedEvidence,
) -> Res<()> {
    if !matches!(base.len(), 40 | 64) || !base.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(crate::base::Failure::new(
            "registry_base",
            "Supply a full trusted attempt base object ID",
        ));
    }
    check(repo, base, change, evidence)
}

fn clean_head_tree(repo: &Path, path: &str) -> Res<Option<String>> {
    if !git(repo, &["status", "--porcelain", "-z", "--", path])?.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        git(repo, &["rev-parse", "HEAD^{tree}"])?.trim().to_owned(),
    ))
}

pub(super) fn prompt_edit_allowed(repo: &Path, path: &str, evidence: &TrustedEvidence) -> Res<()> {
    let tree = clean_head_tree(repo, path)?;
    let bound = tree.is_some_and(|tree| {
        evidence.eval_receipts.iter().any(|receipt| {
            receipt.tree == tree
                && receipt.paths.iter().any(|p| p == path)
                && !receipt.frozen_task.trim().is_empty()
                && receipt.neutral_labels
                && receipt
                    .read_graph
                    .iter()
                    .any(|node| !node.trim().is_empty())
        })
    });
    if bound {
        Ok(())
    } else {
        Err(conflict(format!(
            "Trusted eval evidence bound to the committed tree is required for {path}"
        )))
    }
}

pub(super) fn operator_authorized(
    repo: &Path,
    gate: &Entry,
    evidence: &TrustedEvidence,
) -> Res<()> {
    let tree = clean_head_tree(repo, ".")?;
    let preapproved = gate.meta("preapproved_on_green_both") == true;
    let authorized = tree.is_some_and(|tree| {
        evidence.operator_resolutions.iter().any(|resolution| {
            resolution.gate == gate.id
                && resolution.tree == tree
                && (resolution.owner_approved
                    || (preapproved && resolution.green_windows && resolution.green_linux))
        })
    });
    if authorized {
        Ok(())
    } else {
        Err(conflict(format!(
            "{} requires a trusted operator resolution for the committed tree before executing",
            gate.id
        )))
    }
}

pub(super) fn failure_evidence_exists(repo: &Path, row: &Entry) -> Res<()> {
    for item in row.meta("failed_on").as_array().into_iter().flatten() {
        let fail = |what: String| invalid(format!("{}: failed_on {what}", row.id));
        if let Some(commit) = text(&item["commit"]) {
            let hex =
                (7..=64).contains(&commit.len()) && commit.bytes().all(|c| c.is_ascii_hexdigit());
            if !hex || git(repo, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_err() {
                return Err(fail(format!(
                    "commit {commit} does not resolve in this repository"
                )));
            }
        }
        if let Some(name) = text(&item["fixture"]) {
            let found = name.chars().all(ident_char)
                && git(
                    repo,
                    &[
                        "grep",
                        "-q",
                        "-F",
                        "--untracked",
                        "-e",
                        &format!("fn {name}("),
                        "--",
                        "tests",
                        "src",
                    ],
                )
                .is_ok();
            if !found {
                return Err(fail(format!(
                    "fixture {name} names no test function in tests/ or src/"
                )));
            }
        }
    }
    Ok(())
}
