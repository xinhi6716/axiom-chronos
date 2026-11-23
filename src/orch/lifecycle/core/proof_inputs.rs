use super::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, io::ErrorKind};

#[derive(Serialize, Deserialize)]
struct Verify {
    attempt_id: String,
    evidence_start: usize,
    revision: Option<String>,
    tree: String,
    command: String,
    exit: i32,
    output_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    journey: Option<Value>,
}

impl Verify {
    fn matches(&self, row: &Evidence) -> bool {
        self.command == row.command && self.tree == row.commit && self.exit == row.exit_code
    }
}

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("proof_incomplete", message)
}

pub(super) fn head_commit(repo: &Path) -> Res<Option<String>> {
    let output = base::proc::checked_cmd("git")?.current_dir(repo)
        .args(["rev-parse", "--verify", "HEAD^{commit}"]).output().map_err(io)?;
    Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn observe(store: &Path, cp: &Checkpoint, repo: &Path, command: &str, exit: i32,
    tree: String, output: &Path) -> Res<()> {
    let revision = head_commit(repo)?;
    let brief = unit_brief(store, &cp.unit)?;
    let journey = if surface_required(&brief) {
        let binding = base::verify::ProofBinding { tree: tree.clone(), attempt: cp.attempt_id.clone() };
        Some((crate::orch::proof::journey()?.proof)(store, &cp.unit, &binding)?
            .ok_or_else(|| invalid("missing journey proof for the owned VERIFY attempt"))?)
    } else {
        None
    };
    with_lock(store, false, || {
        check_owner(store, &cp.unit, &cp.attempt_id)?;
        let observed = Verify {
            attempt_id: cp.attempt_id.clone(), evidence_start: cp.evidence_start,
            tree, revision, journey, command: command.to_owned(), exit,
            output_sha256: crate::seams::sha256_hex(&fs::read(output).map_err(io)?),
        };
        let bytes = serde_json::to_vec_pretty(&observed).map_err(|e| invalid(e.to_string()))?;
        base::atomic_write(&store.join("reports").join(format!("{}.engine-verify.json", cp.unit)), &bytes).map_err(io)
    })
}

fn observed_rows(store: &Path, unit: &str, verify: &Verify, rows: &[Evidence]) -> Res<Value> {
    let report_dir = store.join("reports");
    let output = format!("{unit}.verify.txt");
    let output_bytes = fs::read(report_dir.join(&output)).map_err(io)?;
    if crate::seams::sha256_hex(&output_bytes) != verify.output_sha256 {
        return Err(invalid("VERIFY output no longer matches its recorded digest"));
    }
    let runs = rows.get(verify.evidence_start..).ok_or_else(|| invalid("missing attempt evidence"))?;
    let latest = runs.iter().rfind(|r| r.kind == "verify").ok_or_else(|| invalid("missing VERIFY row"))?;
    if !verify.matches(latest) {
        return Err(Failure::new("conflict", "VERIFY changed while preparing proof"));
    }
    let status = |exit: i32| if exit == 0 { "PASS" } else { "FAIL" };
    let mut checks = vec![json!({"kind":"verify","status":status(verify.exit),"command":verify.command,"exit":verify.exit})];
    let brief = unit_brief(store, unit)?;
    let mut repro = json!({"status":"NOT_RUN"});
    let mut limits = Vec::new();
    for row in &crate::orch::brief_gate::matrix_rows(&brief) {
        let key = format!("{}|{}|{}", verify.attempt_id, row.id, row.command);
        if let Some(result) = runs.iter().rfind(|r| matches!(r.kind.as_str(), "matrix" | "matrix-not-run") && r.command == key && r.commit == verify.tree) {
            if result.kind == "matrix-not-run" {
                checks.push(json!({"kind":"matrix","status":"NOT_RUN","command":row.command,"observed_exit":result.exit_code}));
                limits.push(json!({"check":format!("matrix {}",row.id),"reason":"runner executed zero tests","missing_tool":"executed test case"}));
            } else {
                checks.push(json!({"kind":"matrix","status":status(result.exit_code),"command":row.command,"exit":result.exit_code}));
            }
        }
        if repro["status"] == "NOT_RUN" && runs.iter().any(|r| matches!(r.kind.as_str(), "red" | "existing") && r.command == key && r.exit_code != 0) {
            let hash = matrix::reproduction_digest(store, unit, &verify.attempt_id, row, rows)?;
            repro = json!({"status":"PASS","command":row.command,"red_output_sha256":hash});
        }
    }
    for (kind, tool) in [("types", "project build"), ("lint", "axiom lint --code")] {
        match runs.iter().rfind(|r| r.kind == kind && r.commit == verify.tree && (kind != "lint" || r.command == tool)) {
            Some(row) => checks.push(json!({"kind":kind,"status":status(row.exit_code),"command":row.command,"exit":row.exit_code})),
            None => limits.push(json!({"check":kind,"reason":"no engine run for this VERIFY tree","missing_tool":tool})),
        }
    }
    if !checks.iter().any(|r| r["kind"] == "matrix") {
        limits.push(json!({"check":"matrix","reason":"no matrix run for this attempt and tree","missing_tool":"TEST_MATRIX runner"}));
    }
    if repro["status"] == "NOT_RUN" {
        limits.push(json!({"check":"repro","reason":"no retained named RED output for this attempt","missing_tool":"RED runner"}));
    }
    if verify.revision.is_none() {
        limits.push(json!({"check":"revision","reason":"HEAD has no commit","missing_tool":"git revision"}));
    }
    let mut receipt = json!({
        "v":1, "unit":unit, "attempt_id":verify.attempt_id, "tree":verify.tree,
        "producer":"orch-core",
        "e01_revision":{"status":if verify.revision.is_some() {"PASS"} else {"NOT_RUN"}, "commit":verify.revision.as_deref().unwrap_or("unavailable")},
        "e02_repro":repro, "e03_run":checks,
        "e04_proof":{"status":status(verify.exit), "kind":"command_output", "artifact":format!("reports/{output}"), "sha256":verify.output_sha256},
        "e05_limits":{"status":"PASS","not_run":limits}
    });
    if let Some(journey) = &verify.journey {
        receipt["e04_proof"] = journey["e04_proof"].clone();
        receipt["e05_limits"] = journey["e05_limits"].clone();
    }
    Ok(receipt)
}

pub(super) fn record(store: &Path, unit: &str) -> Res<()> {
    let candidate = with_lock(store, false, || {
        let bytes = match fs::read(store.join("reports").join(format!("{unit}.engine-verify.json"))) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            result => result.map_err(io)?,
        };
        let verify: Verify = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        if verify.tree.is_empty() { return Ok(None); }
        let rows = evidence(store, unit)?;
        if rows.iter().rfind(|row| row.kind == "verify").is_some_and(|latest| !verify.matches(latest)) {
            return Ok(None);
        }
        if read_claims(store)?.iter().any(|c| c.unit == unit && c.attempt != verify.attempt_id) {
            return Err(Failure::new("conflict", "proof observation belongs to a previous claim"));
        }
        let receipt = observed_rows(store, unit, &verify, &rows)?;
        let history = match fs::read_to_string(store.join("evidence/proof.jsonl")) {
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            result => result.map_err(io)?,
        };
        for line in history.lines().rev() {
            let row: Value = serde_json::from_str(line).map_err(|e| invalid(e.to_string()))?;
            if row["unit"] == unit && row["attempt_id"] == verify.attempt_id && row["tree"] == verify.tree {
                if row == receipt || row["producer"] != "orch-core" { return Ok(None); }
                break;
            }
        }
        Ok(Some(receipt))
    })?;
    if let Some(receipt) = candidate {
        crate::orch::proof::record(store, unit, &receipt)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repro_proof_needs_the_original_row_receipt() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("home/orchestrate/proof");
        fs::create_dir_all(store.join("reports")).unwrap();
        let brief = store.join("u.brief");
        fs::write(&brief, "GOAL g\nSCOPE test.py\nVERIFY echo ok\nCONTRACT c\nTEST_MATRIX\na | behaviour | test.py::case_a | check value | run-case\n").unwrap();
        fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n", brief.display())).unwrap();
        fs::write(store.join("reports/u.verify.txt"), "ok").unwrap();
        fs::write(store.join("reports/u.1-aaa.red.a.txt"), "FAIL: case_a\nsubstituted\n").unwrap();
        let verify = Verify { attempt_id: "1-aaa".into(), evidence_start: 0, revision: Some("a".repeat(40)),
            tree: "tree:current".into(), journey: None, command: "echo ok".into(), exit: 0, output_sha256: crate::seams::sha256_hex(b"ok") };
        let rows = [
            Evidence { kind: "red".into(), command: "1-aaa|a|run-case".into(), exit_code: 1, commit: "tree:test".into(), ts: "then".into() },
            Evidence { kind: "verify".into(), command: verify.command.clone(), exit_code: 0, commit: verify.tree.clone(), ts: "now".into() },
        ];
        let result = observed_rows(&store, "u", &verify, &rows);
        assert!(!result.as_ref().is_ok_and(|r| r["e02_repro"]["status"] == "PASS"),
            "a named transcript without an original-base row receipt cannot certify E02: {result:?}");
    }
}

pub(in crate::orch) fn surface_required(brief: &crate::orch::Brief) -> bool {
    brief.surface.is_some() || brief.verify_feature.is_some()
}

pub(in crate::orch) fn run_journey(
    store: &Path, unit: &str, repo: &Path, brief: &crate::orch::Brief,
) -> Res<base::proc::ShellRun> {
    let cp = read_checkpoint(store, unit)?;
    let binding = || {
        owned_checkpoint(store, unit, &cp.attempt_id)?;
        Ok(base::verify::ProofBinding {
            tree: crate::orch::evidence::snapshots::required_snapshot(repo, &brief.scope)?,
            attempt: cp.attempt_id.clone(),
        })
    };
    let record = (crate::orch::proof::journey()?.run)(store, repo, unit, brief, &binding)?;
    let proof = &record["e04_proof"];
    Ok(base::proc::ShellRun {
        exit_code: match proof["status"].as_str() { Some("PASS") => 0, Some("NOT_RUN") => 125, _ => 1 },
        output: proof.to_string(),
        timed_out: proof["checks"].as_array().is_some_and(|checks| {
            checks.iter().any(|check| check["reason"] == "timeout")
        }),
    })
}

pub(in crate::orch) fn record_journey(
    store: &Path, unit: &str, repo: &Path, command: &str,
    exit: i32, tree: String, output: &Path,
) -> Res<()> {
    let cp = read_checkpoint(store, unit)?;
    observe(store, &cp, repo, command, exit, tree, output)?;
    record(store, unit)?;
    if exit == 125 {
        crate::orch::proof::block_missing_journey(store, unit, &cp.attempt_id)?;
    }
    Ok(())
}
