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
    tree: String, output: &Path, report: &mut Value) -> Res<()> {
    let revision = head_commit(repo)?;
    with_lock(store, false, || {
        check_owner(store, &cp.unit, &cp.attempt_id)?;
        let observed = Verify {
            attempt_id: cp.attempt_id.clone(), evidence_start: cp.evidence_start,
            tree, revision, command: command.to_owned(), exit,
            output_sha256: crate::seams::sha256_hex(&fs::read(output).map_err(io)?),
        };
        report["engine_verify"] = json!(observed);
        let bytes = serde_json::to_vec_pretty(report).map_err(|e| invalid(e.to_string()))?;
        base::atomic_write(&store.join("reports").join(format!("{}.json", cp.unit)), &bytes).map_err(io)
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
    if latest.command != verify.command || latest.commit != verify.tree || latest.exit_code != verify.exit {
        return Err(Failure::new("conflict", "VERIFY changed while preparing proof"));
    }
    let status = |exit: i32| if exit == 0 { "PASS" } else { "FAIL" };
    let mut checks = vec![json!({"kind":"verify","status":status(verify.exit),"command":verify.command,"exit":verify.exit})];
    let brief = unit_brief(store, unit)?;
    let mut repro = json!({"status":"NOT_RUN"});
    let mut limits = Vec::new();
    for row in &brief.test_matrix {
        let key = format!("{}|{}|{}", verify.attempt_id, row.id, row.command);
        if let Some(result) = runs.iter().rfind(|r| matches!(r.kind.as_str(), "matrix" | "matrix-not-run") && r.command == key && r.commit == verify.tree) {
            if result.kind == "matrix-not-run" {
                checks.push(json!({"kind":"matrix","status":"NOT_RUN","command":row.command,"observed_exit":result.exit_code}));
                limits.push(json!({"check":format!("matrix {}",row.id),"reason":"runner executed zero tests","missing_tool":"executed test case"}));
            } else {
                checks.push(json!({"kind":"matrix","status":status(result.exit_code),"command":row.command,"exit":result.exit_code}));
            }
        }
        if let Some(red) = runs.iter().rfind(|r| repro["status"] == "NOT_RUN" && r.kind == "red" && r.command == key && r.exit_code != 0) {
            let log = report_dir.join(format!("{unit}.{}.red.{}.txt", verify.attempt_id, row.id));
            if let Ok(bytes) = fs::read(log) {
                let output = String::from_utf8_lossy(&bytes);
                if matrix::failing_case(&output, &row.case) && !matrix::compile_or_missing(&output, red.exit_code, &row.case) {
                    repro = json!({"status":"PASS","command":row.command,"red_output_sha256":crate::seams::sha256_hex(&bytes)});
                }
            }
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
    Ok(json!({
        "v":1, "unit":unit, "attempt_id":verify.attempt_id, "tree":verify.tree,
        "producer":"orch-core",
        "e01_revision":{"status":if verify.revision.is_some() {"PASS"} else {"NOT_RUN"}, "commit":verify.revision.as_deref().unwrap_or("unavailable")},
        "e02_repro":repro, "e03_run":checks,
        "e04_proof":{"status":status(verify.exit), "kind":"command_output", "artifact":format!("reports/{output}"), "sha256":verify.output_sha256},
        "e05_limits":{"status":"PASS","not_run":limits}
    }))
}

pub(super) fn record(store: &Path, unit: &str) -> Res<()> {
    let candidate = with_lock(store, false, || {
        let bytes = match fs::read(store.join("reports").join(format!("{unit}.json"))) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            result => result.map_err(io)?,
        };
        let report: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        let Some(value) = report.get("engine_verify") else { return Ok(None) };
        let verify: Verify = serde_json::from_value(value.clone()).map_err(|e| invalid(e.to_string()))?;
        if verify.tree.is_empty() { return Ok(None); }
        if read_claims(store)?.iter().any(|c| c.unit == unit && c.attempt != verify.attempt_id) {
            return Err(Failure::new("conflict", "proof observation belongs to a previous claim"));
        }
        let receipt = observed_rows(store, unit, &verify, &evidence(store, unit)?)?;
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
            tree: "tree:current".into(), command: "echo ok".into(), exit: 0, output_sha256: crate::seams::sha256_hex(b"ok") };
        let rows = [
            Evidence { kind: "red".into(), command: "1-aaa|a|run-case".into(), exit_code: 1, commit: "tree:test".into(), ts: "then".into() },
            Evidence { kind: "verify".into(), command: verify.command.clone(), exit_code: 0, commit: verify.tree.clone(), ts: "now".into() },
        ];
        let result = observed_rows(&store, "u", &verify, &rows);
        assert!(!result.as_ref().is_ok_and(|r| r["e02_repro"]["status"] == "PASS"),
            "a named transcript without an original-base row receipt cannot certify E02: {result:?}");
    }
}
