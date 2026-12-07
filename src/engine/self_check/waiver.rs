use super::{failed_checks, report_path, FAILED_CHECKS_PER_TREE};
use crate::{
    base::{self, Failure, Res},
    engine::adjudicator::{person_request::is_ruling, Ruling},
    orch,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn read_prior(store: &Path, unit: &str) -> Res<Vec<u8>> {
    let bytes = fs::read(report_path(store, unit)).map_err(|e| Failure::new("io", e.to_string()))?;
    let report: Value = serde_json::from_slice(&bytes).map_err(|e| Failure::new("selfcheck_waiver", e.to_string()))?;
    if let Some(digest) = report["waiver"]["report_sha256"].as_str() {
        let prior = fs::read(archive(store, unit)).map_err(|e| Failure::new("io", e.to_string()))?;
        if crate::seams::sha256_hex(&prior) != digest {
            return Err(Failure::new("selfcheck_waiver", "the archived findings no longer match the waiver"));
        }
        return Ok(prior);
    }
    Ok(bytes)
}

pub(in crate::engine) fn archive(store: &Path, unit: &str) -> std::path::PathBuf {
    store.join("reports").join(format!("{unit}.selfcheck.waived.json"))
}

pub(in crate::engine) fn evidence_path(store: &Path, unit: &str, digest: &str) -> Res<std::path::PathBuf> {
    for path in [report_path(store, unit), archive(store, unit)] {
        match fs::read(&path) {
            Ok(bytes) if crate::seams::sha256_hex(&bytes) == digest => return Ok(path),
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(Failure::new("io", error.to_string())),
        }
    }
    Err(Failure::new("conflict", "the self-check report has changed"))
}

fn require_idle(store: &Path, unit: &str) -> Res<()> {
    let brief = orch::unit_brief(store, unit)?;
    if orch::read_claims(store)?.iter().any(|claim| claim.unit == unit || orch::parse::overlaps(&brief.scope, &claim.scope)) {
        return Err(Failure::new("busy", "a worker owns the self-check scope"));
    }
    Ok(())
}

pub(crate) fn candidate(store: &Path, unit: &str, repo: &Path) -> Res<(String, Value)> {
    candidate_with_receipt(store, unit, || orch::premise::require_standing_receipt(store, unit, Some(repo)))
}

pub(in crate::engine) fn candidate_with_receipt(store: &Path, unit: &str,
    receipt: impl FnOnce() -> Res<orch::premise::StandingPremise>) -> Res<(String, Value)> {
    base::require_slug("unit", unit)?;
    require_idle(store, unit)?;
    let bytes = read_prior(store, unit)?;
    let digest = crate::seams::sha256_hex(&bytes);
    let report: Value = serde_json::from_slice(&bytes).map_err(|e| Failure::new("selfcheck_waiver", e.to_string()))?;
    let ineligible = || Failure::new("selfcheck_waiver", "only standing untested findings can be waived after a re-check");
    let findings = report["findings"].as_array().ok_or_else(ineligible)?;
    let attempt = orch::current_attempt(store, unit)?.ok_or_else(ineligible)?;
    let tree = report["tree"].as_str().ok_or_else(ineligible)?;
    if report["unit"] != unit || report["status"] != "fail" || report["changed"] != false
        || report["fixed"] != 0 || report["attempt_id"] != attempt
        || findings.is_empty() || findings.iter().any(|f| f["kind"] != "untested" || f["fixed"] != false)
        || orch::selfcheck_state(store, unit)? != orch::SelfCheckState::Failed
        || failed_checks(store, unit, &attempt, tree)? < FAILED_CHECKS_PER_TREE
    {
        return Err(ineligible());
    }
    let premise = receipt()?;
    let binding = premise.binding();
    if premise.unit != unit || premise.tree != tree
        || !orch::evidence(store, unit)?.iter().rev().take_while(|r| r.kind != "verify")
            .any(|r| r.kind == "premise" && r.exit_code == 0 && r.commit == tree && binding["sha256"] == r.command)
    {
        return Err(Failure::new("premise_check", "coverage waiver needs a passing premise on the current tree"));
    }
    Ok((digest, binding))
}

pub(crate) fn apply_on_standing_premise(store: &Path, unit: &str, repo: &Path, digest: &str, premise: &Value, ruling: &Ruling) -> Res<()> {
    if ruling.decision != "waive" {
        return Err(Failure::new("selfcheck_waiver", "the adjudicator declined the coverage waiver"));
    }
    let (current, binding) = candidate(store, unit, repo)?;
    if current != digest || &binding != premise {
        return Err(Failure::new("conflict", "the self-check report or premise changed during judgment"));
    }
    orch::premise::publish_on_standing_premise(store, unit, premise, || apply(store, unit, digest, premise, ruling))
}

fn waived_report(prior: &[u8], digest: &str, ruling: &Ruling) -> Res<Value> {
    let mut report: Value = serde_json::from_slice(prior).map_err(|e| Failure::new("selfcheck_waiver", e.to_string()))?;
    report["status"] = json!("pass");
    report["waiver"] = json!({"ruling":ruling.id,"reason":ruling.reason,"report_sha256":digest,
        "findings":report["findings"].take()});
    report["findings"] = json!([]);
    Ok(report)
}

pub(in crate::engine) fn already_applied(store: &Path, unit: &str, digest: &str, ruling: &Ruling) -> Res<bool> {
    if orch::selfcheck_state(store, unit)? != orch::SelfCheckState::Passed {
        return Ok(false);
    }
    let prior = read_prior(store, unit)?;
    let report = waived_report(&prior, digest, ruling)?;
    let attempt = report["attempt_id"].as_str().unwrap_or_default();
    let command = format!("{attempt}|engine-selfcheck:waiver:{}", ruling.id);
    let bytes = fs::read(report_path(store, unit)).map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(crate::seams::sha256_hex(&prior) == digest && report.to_string().as_bytes() == bytes
        && orch::evidence(store, unit)?.iter().rfind(|r| r.kind == "selfcheck")
            .is_some_and(|r| r.exit_code == 0 && r.command == command && report["tree"] == r.commit))
}

/// Called under the standing-premise lock, after the ruling is recorded.
pub(in crate::engine) fn apply(store: &Path, unit: &str, digest: &str, premise: &Value, ruling: &Ruling) -> Res<()> {
    require_idle(store, unit)?;
    let prior = read_prior(store, unit)?;
    if ruling.decision != "waive" || crate::seams::sha256_hex(&prior) != digest
        || !orch::events::read_events(store, 0)?.iter().any(|e| {
            is_ruling(e) && e.data["id"] == ruling.id
                && e.data["case"] == "fix_rounds" && e.data["subject"] == unit
                && e.data["decision"] == "waive" && e.data["reason"] == ruling.reason
                && e.data["selfcheck_sha256"] == digest && e.data["premise"] == *premise
        })
    {
        return Err(Failure::new("conflict", "coverage waiver does not bind the standing report"));
    }
    let report = waived_report(&prior, digest, ruling)?;
    let attempt = report["attempt_id"].as_str().unwrap_or_default();
    let tree = report["tree"].as_str().unwrap_or_default();
    base::atomic_write(&archive(store, unit), &prior).map_err(|e| Failure::new("io", e.to_string()))?;
    // Review still requires passing attempt evidence. After a cut here,
    // retry reads the binding and its original report from the archive.
    base::atomic_write(&report_path(store, unit), report.to_string().as_bytes()).map_err(|e| Failure::new("io", e.to_string()))?;
    orch::append_evidence_locked(store, unit, &orch::Evidence {
        kind:"selfcheck".into(), command:format!("{attempt}|engine-selfcheck:waiver:{}", ruling.id),
        exit_code:0, commit:tree.into(), ts:base::now_iso(),
    })
}
