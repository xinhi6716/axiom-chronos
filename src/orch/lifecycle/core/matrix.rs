use super::*;
use crate::seams::{contracts::TestRow, sha256_hex};
use std::fs;

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(super) struct RowProof {
    obligation: String,
    file_sha256: String,
    tree: String,
    output_sha256: String,
    exit_code: i32,
}

fn obligation(row: &TestRow) -> String {
    sha256_hex(&serde_json::to_vec(&(&row.file, &row.case, &row.assertion, &row.command)).unwrap())
}

fn row_error(kind: &str, row: &TestRow, reason: &str) -> Failure {
    Failure::new(kind, format!("matrix row {} {reason}", row.id))
}

fn archive(store: &Path, unit: &str, attempt: &str) -> PathBuf {
    store.join("reports").join(format!("{unit}.{attempt}.red.json"))
}

fn matrix_tree(repo: &Path, brief: &Brief) -> String {
    snapshot(repo, &brief.test_matrix.iter().map(|r| r.file.clone()).collect::<Vec<_>>())
}
fn matrix_cp(store: &Path, unit: &str, attempt: &str) -> Res<Checkpoint> {
    let path = checkpoint_path(store, unit);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::read(archive(store, unit, attempt))
            .map_err(|e| Failure::new("red_invalid", format!("matrix row has no engine RED receipt: {e}")))?,
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let cp: Checkpoint = serde_json::from_slice(&bytes)
        .map_err(|e| Failure::new("io", e.to_string()))?;
    if cp.attempt_id != attempt || cp.unit != unit { return Err(Failure::new("red_invalid", "RED attempt mismatch")); }
    if cp.red_tree.is_some() && cp.red_rows.is_empty() {
        if let Some(saved) = fs::read(archive(store, unit, attempt)).ok()
            .and_then(|bytes| serde_json::from_slice::<Checkpoint>(&bytes).ok())
            .filter(|s| s.unit == unit && s.attempt_id == attempt && s.red_tree == cp.red_tree)
        {
            return Ok(saved);
        }
    }
    Ok(cp)
}
fn matrix_command(store: &Path, unit: &str, attempt: &str, row: &TestRow, repo: &Path, cwd: &Path, kind: &str) -> Res<base::proc::ShellRun> {
    let (home, owner) = crate::orch::store::storage_context(store);
    let scratch = scratch_dir(store, &[unit, attempt, kind, &row.id, &base::unique()]);
    crate::storage::ensure_dir(&home, &scratch, crate::storage::Class::Scratch, &owner)?;
    let mut env = base::proc::scratch_env(&scratch).map_err(|e| Failure::new("io", e.to_string()))?;
    let lane = crate::orch::evidence::unit_lane(store, unit, repo)?;
    env.extend(lane.iter().flat_map(|l| l.env()));
    let lease = crate::storage::Ledger::open(&home)?.lease(&scratch)?;
    let result = base::proc::run_shell_env(&row.command, cwd, Duration::from_secs(1800), &env);
    drop(lease);
    drop(lane);
    let _ = crate::storage::retention::remove_scratch(&home, &scratch, &owner, "unit_ended", false);
    result
}
fn transcript(store: &Path, unit: &str, attempt: &str, row: &TestRow, kind: &str) -> PathBuf {
    store.join("reports").join(format!("{unit}.{attempt}.{kind}.{}.txt", row.id))
}
fn save_output(store: &Path, unit: &str, attempt: &str, row: &TestRow, kind: &str, output: &str) -> Res<()> {
    let (home, owner) = crate::orch::store::storage_context(store);
    let dir = store.join("reports");
    crate::storage::ensure_dir(&home, &dir, crate::storage::Class::Evidence, &owner)?;
    base::atomic_write(&transcript(store, unit, attempt, row, kind), output.as_bytes())
        .map_err(|e| Failure::new("io", e.to_string()))
}
pub(super) fn compile_or_missing(output: &str, code: i32, case: &str) -> bool {
    let o = output.to_lowercase();
    [127,9009].contains(&code) || ["could not compile", "error[e", "syntaxerror", "compilation failed", "not recognized"].iter().any(|s|o.contains(s)) ||
        (!failing_case(output,case) && (o.contains("not found") || o.lines().any(|l|l.trim_start().starts_with("error:"))))
}
pub(super) fn failing_case(output: &str, case: &str) -> bool {
    output.lines().any(|line| {
        let l=line.trim(); let lower=l.to_lowercase();
        l.contains(case) && (lower.starts_with("fail:") || lower.starts_with("failed ") || lower.split_whitespace().any(|s|s=="failed") || lower.ends_with("... fail") || lower.ends_with("... failed") || (lower.starts_with("test ") && lower.ends_with(" failed")))
    })
}
fn passing_tests(output: &str) -> bool {
    output.lines().any(|line| {
        let l=line.trim().to_lowercase();
        (l.starts_with("test ") && l.ends_with(" ... ok")) || l.ends_with(" ... ok") ||
        l.split_whitespace().collect::<Vec<_>>().windows(2).any(|w| w[0].parse::<usize>().is_ok_and(|n|n>0) && matches!(w[1], "passed" | "passed;"))
    }) || (output.lines().any(|l|l.trim()=="OK") && output.lines().any(|l| {
        let words:Vec<_>=l.split_whitespace().collect(); words.len()>=3 && words[0]=="Ran" && words[1].parse::<usize>().is_ok_and(|n|n>0) && words[2].starts_with("test")
    }))
}
/// Only engine-observed RED rows belonging to this checkpoint and test-file tree count.
pub fn validate_red(store: &Path, unit: &str, attempt: &str, repo: &Path) -> Res<bool> {
    let brief = unit_brief(store, unit)?;
    let entries = crate::orch::brief_gate::matrix_rows(&brief);
    if entries.is_empty() { return Ok(true); }
    let cp = matrix_cp(store, unit, attempt)?;
    let Some(tree) = &cp.red_tree else { return Ok(false); };
    let rows = evidence(store, unit)?;
    for row in &entries {
        let proof = cp.red_rows.get(&row.id).ok_or_else(||
            row_error("red_invalid", row, "has no original-base receipt"))?;
        let file = matrix_base::test_file(repo, &row.file)?;
        let bytes = fs::read(file).map_err(|_| row_error("red_tampered", row, "lost its test file"))?;
        if proof.obligation != obligation(row) || proof.file_sha256 != sha256_hex(&bytes) {
            return Err(row_error("red_tampered", row, "test file or obligation changed after RED"));
        }
        let output = fs::read(transcript(store, unit, attempt, row, "red"))
            .map_err(|_| row_error("red_tampered", row, "lost its RED output"))?;
        if sha256_hex(&output) != proof.output_sha256 {
            return Err(row_error("red_tampered", row, "output changed after RED"));
        }
        let command = format!("{attempt}|{}|{}", row.id, row.command);
        if !rows.iter().skip(cp.evidence_start).any(|r| r.kind == "red" && r.command == command
            && r.commit == proof.tree && r.exit_code == proof.exit_code)
            || !named_failure(&String::from_utf8_lossy(&output), proof.exit_code, row) {
            return Err(row_error("red_invalid", row, "has no matching original-base RED"));
        }
    }
    if tree.is_empty() || *tree != matrix_tree(repo, &brief) {
        return Err(row_error("red_tampered", &entries[0], "test tree changed after RED"));
    }
    Ok(true)
}

fn named_failure(output: &str, code: i32, row: &TestRow) -> bool {
    code != 0 && !compile_or_missing(output, code, &row.case) && failing_case(output, &row.case)
}

fn baseline(_store: &Path, _repo: &Path, _cp: &Checkpoint, _row: &TestRow) -> Res<(RowProof, String)> {
    Err(Failure::new("not_implemented", "typed row baseline"))
}

#[cfg(test)]
#[path = "matrix_kind_tests.rs"]
mod matrix_kind_tests;

pub fn record_red(store: &Path, unit: &str, attempt: &str, repo: &Path) -> Res<()> {
    if validate_red(store, unit, attempt, repo)? { return Ok(()); }
    let (cp, brief) = with_lock(store, false, || Ok((owned_checkpoint(store, unit, attempt)?, unit_brief(store, unit)?)))?;
    let tree = matrix_tree(repo, &brief);
    let entries = crate::orch::brief_gate::matrix_rows(&brief);
    let mut samples = Vec::new();
    for row in &entries {
        let file = fs::read(matrix_base::test_file(repo, &row.file)?)
            .map_err(|_| row_error("red_invalid", row, "test file is missing"))?;
        let candidate = matrix_command(store, unit, attempt, row, repo, repo, "candidate")?;
        if !named_failure(&candidate.output, candidate.exit_code, row) {
            return Err(row_error("red_invalid", row, "did not fail its named assertion"));
        }
        let result = matrix_base::with_base(store, repo, &cp, |checkout| {
            let path = matrix_base::test_file(checkout, &row.file)?;
            let parent = path.parent().ok_or_else(|| row_error("red_invalid", row, "has no test directory"))?;
            fs::create_dir_all(parent).and_then(|_| fs::write(path, &file)).map_err(|e| Failure::new("io", e.to_string()))?;
            matrix_command(store, unit, attempt, row, repo, checkout, "baseline")
        })?;
        if !named_failure(&result.output, result.exit_code, row) {
            return Err(row_error("red_invalid", row, "did not fail its named assertion on the original base"));
        }
        let proof = RowProof { obligation: obligation(row), file_sha256: sha256_hex(&file),
            tree: snapshot(repo, std::slice::from_ref(&row.file)), exit_code: result.exit_code,
            output_sha256: sha256_hex(result.output.as_bytes()) };
        samples.push((row, result.output, proof));
    }
    if tree.is_empty() || matrix_tree(repo, &brief) != tree {
        return Err(Failure::new("red_tampered", "matrix row files changed during original-base check"));
    }
    with_lock(store, false, || {
        let mut current = owned_checkpoint(store, unit, attempt)?;
        if cp.accounting_id() != current.accounting_id() || cp.brief_sha256 != current.brief_sha256 ||
            cp.original_commit != current.original_commit {
            return Err(Failure::new("conflict", "matrix lease or base changed during RED"));
        }
        if current.red_tree.is_some() {
            return if current.red_tree.as_ref() == Some(&tree) { Ok(()) } else { Err(Failure::new("conflict", "another RED was committed")) };
        }
        let existing = evidence(store, unit)?;
        for (row, output, proof) in samples {
            save_output(store, unit, attempt, row, "red", &output)?;
            let command = format!("{attempt}|{}|{}", row.id, row.command);
            if !existing.iter().skip(current.evidence_start).any(|r| r.command == command &&
                r.kind == "red" && r.exit_code == proof.exit_code && r.commit == proof.tree) {
                crate::orch::evidence::append_evidence_locked(store, unit, &Evidence {
                    kind: "red".into(), command, exit_code: proof.exit_code, commit: proof.tree.clone(), ts: base::now_iso()
                })?;
            }
            current.red_rows.insert(row.id.clone(), proof);
        }
        current.red_tree = Some(tree);
        let bytes = serde_json::to_vec(&current).map_err(|e| Failure::new("io", e.to_string()))?;
        base::atomic_write(&archive(store, unit, attempt), &bytes).map_err(|e| Failure::new("io", e.to_string()))?;
        write_checkpoint(store, &current)
    })
}
pub fn final_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<()> {
    let brief=unit_brief(store,unit)?;
    if brief.test_matrix.is_empty() { return Ok(()); }
    if !validate_red(store,unit,attempt,repo)? { return Err(Failure::new("red_invalid","matrix row has no engine RED")); }
    let mut failed = None;
    for entry in &crate::orch::brief_gate::matrix_rows(&brief) {
        let result=matrix_command(store,unit,attempt,entry,repo,repo,"matrix")?;
        save_output(store,unit,attempt,entry,"matrix",&result.output)?;
        crate::orch::evidence::append_evidence(store,unit,&Evidence{kind:"matrix".into(),command:format!("{attempt}|{}|{}",entry.id,entry.command),exit_code:result.exit_code,commit:snapshot(repo,&brief.scope),ts:base::now_iso()})?;
        let kind=if result.exit_code!=0 { Some("matrix_failed") } else if !passing_tests(&result.output) { Some("matrix_not_run") } else { None };
        if failed.is_none() { if let Some(kind)=kind { failed=Some(Failure::new(kind,format!("matrix row {} did not pass tests",entry.id))); } }
    }
    validate_red(store,unit,attempt,repo)?;
    if let Some(error) = failed { return Err(error); }
    proof_inputs::record(store,unit)?;
    hooks::reviewer_start(store,&hooks::UnitId::new(unit),repo)?;
    Ok(())
}
