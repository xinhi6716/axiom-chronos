use super::*;
use crate::seams::{contracts::{RowKind, TestRow}, sha256_hex};
use std::fs;

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Origin {
    unit: String,
    attempt: String,
    row: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(super) struct RowProof {
    obligation: String,
    file_sha256: String,
    tree: String,
    output_sha256: String,
    exit_code: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Origin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<RowKind>,
}

fn obligation(row: &TestRow) -> String {
    sha256_hex(&serde_json::to_vec(&(&row.file, &row.case, &row.assertion, &row.command)).unwrap())
}

fn row_error(kind: &str, row: &TestRow, reason: &str) -> Failure {
    Failure::new(kind, format!("matrix row {} {reason}", row.id))
}

fn evidence_kind(kind: RowKind) -> &'static str {
    if kind.needs_red() { "red" } else { kind.as_str() }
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
    let (home, owner) = crate::orch::store::storage_context(store)?;
    let scratch = scratch_dir(store, &[unit, attempt, kind, &row.id, &base::unique()]);
    crate::storage::ensure_dir(&home, &scratch, crate::storage::Class::Scratch, &owner)?;
    let mut env = base::proc::scratch_env(&scratch).map_err(|e| Failure::new("io", e.to_string()))?;
    let lane = crate::orch::evidence::unit_lane(store, unit, repo)?;
    env.extend(lane.iter().flat_map(|l| l.env()));
    let lease = crate::storage::Ledger::open(&home)?.lease(&scratch)?;
    let held = lane
        .as_ref()
        .map(|lane| lane.hold(store, cwd))
        .transpose();
    let result = held.and_then(|_hold| base::proc::run_shell_env(&row.command, cwd, crate::orch::validation::VALIDATION_COMMAND_TIMEOUT, &env));
    drop(lease);
    drop(lane);
    let _ = crate::storage::retention::remove_scratch(&home, &scratch, &owner, "unit_ended", false);
    result
}
fn transcript(store: &Path, unit: &str, attempt: &str, row: &TestRow, kind: &str) -> PathBuf {
    store.join("reports").join(format!("{unit}.{attempt}.{kind}.{}.txt", row.id))
}
fn save_output(store: &Path, unit: &str, attempt: &str, row: &TestRow, kind: &str, output: &str) -> Res<()> {
    let (home, owner) = crate::orch::store::storage_context(store)?;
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
        let identifier = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
        let named = !case.is_empty() && l.match_indices(case).any(|(start, value)|
            !l[..start].chars().next_back().is_some_and(identifier)
                && !l[start + value.len()..].chars().next().is_some_and(identifier));
        named && (lower.starts_with("fail:") || lower.starts_with("failed ") || lower.split_whitespace().any(|s|s=="failed") || lower.ends_with("... fail") || lower.ends_with("... failed") || (lower.starts_with("test ") && lower.ends_with(" failed")))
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
    validate_rows(store, unit, attempt, repo, &entries)
}

/// The frozen test-file snapshot and attested baseline belong to this attempt,
/// independently of what the shared checkout contained at dispatch.
pub(crate) fn recorded_red_for_selfcheck(store: &Path, unit: &str, attempt: &str, repo: &Path, brief: &Brief) -> Res<String> {
    let rows = crate::orch::brief_gate::matrix_rows(brief);
    if rows.is_empty() || !archive(store, unit, attempt).try_exists().map_err(|e| Failure::new("io", e.to_string()))? {
        return Ok(String::new());
    }
    if !validate_rows(store, unit, attempt, repo, &rows)? {
        return Err(Failure::new("red_invalid", "the attempt has no frozen matrix snapshot"));
    }
    let cp = matrix_cp(store, unit, attempt)?;
    let mut out = format!(
        "\nRECORDED TEST FREEZE\nAttempt {attempt}; starting scope {}; original Git commit {}; frozen matrix tree {}. The engine validated that the matrix files still match their frozen bytes. A deletion in the starting-scope-to-final diff can be a reset of earlier work before RED; it is not evidence of a post-RED edit.\n",
        cp.base_tree, cp.original_commit.as_deref().unwrap_or_default(), cp.red_tree.as_deref().unwrap_or_default(),
    );
    let original = cp.original_commit.as_deref().unwrap_or_default();
    let red = cp.red_tree.as_deref().and_then(|tree| tree.strip_prefix("tree:"))
        .ok_or_else(|| Failure::new("red_invalid", "invalid frozen matrix tree"))?;
    let mut checked = std::collections::BTreeSet::new();
    for row in &rows {
        if !row.kind.needs_red() || matches!(row.kind, RowKind::Command) || !checked.insert(&row.file) {
            continue;
        }
        let git = |args: &[&str]| -> Res<Vec<u8>> {
            let output = base::proc::cmd("git").current_dir(repo)
                .arg("--literal-pathspecs").args(args).output()
                .map_err(|err| Failure::new("selfcheck", err.to_string()))?;
            if !output.status.success() {
                return Err(Failure::new("selfcheck", "cannot read the original and frozen matrix files"));
            }
            Ok(output.stdout)
        };
        let path = row.file.as_str();
        let old = git(&["ls-tree", "--name-only", "-z", original, "--", path])?;
        let change = if old.is_empty() {
            "new file"
        } else {
            let original = git(&["cat-file", "blob", &format!("{original}:./{path}")])?;
            let frozen = git(&["cat-file", "blob", &format!("{red}:./{path}")])?;
            if original == frozen { "unchanged" }
            else if frozen.starts_with(&original) { "append-only" }
            else { "existing bytes changed" }
        };
        out.push_str(&format!("Original Git commit to RED: {path}: {change}\n"));
    }
    for row in rows {
        let proof = &cp.red_rows[&row.id];
        let origin = proof.source.as_ref().map(|source| format!("; carried from {} / {} / {}", source.unit, source.attempt, source.row)).unwrap_or_default();
        out.push_str(&format!("{}: exit {}, {} {}::{}{}\n", row.id, proof.exit_code, evidence_kind(row.kind), row.file, row.case, origin));
    }
    Ok(out)
}

fn validate_rows(store: &Path, unit: &str, attempt: &str, repo: &Path, entries: &[TestRow]) -> Res<bool> {
    if entries.is_empty() { return Ok(true); }
    let cp = matrix_cp(store, unit, attempt)?;
    if cp.red_tree.is_none() { return Ok(false); }
    let rows = evidence(store, unit)?;
    for row in entries {
        let proof = confirmed(store, &cp, row, &rows)?;
        let file = matrix_base::test_file(repo, &row.file)?;
        let bytes = fs::read(file).map_err(|_| row_error("red_tampered", row, "lost its test file"))?;
        if proof.file_sha256 != sha256_hex(&bytes) {
            return Err(row_error("red_tampered", row, "test file changed after RED"));
        }
    }
    Ok(true)
}

fn confirmed<'a>(store: &Path, cp: &'a Checkpoint, row: &TestRow, rows: &[Evidence]) -> Res<&'a RowProof> {
    let proof = cp.red_rows.get(&row.id).filter(|_| cp.original_commit.is_some())
        .ok_or_else(|| row_error("red_invalid", row, "has no original-base receipt"))?;
    if proof.obligation != obligation(row) {
        return Err(row_error("red_tampered", row, "obligation changed after RED"));
    }
    let kind = evidence_kind(row.kind);
    let output = fs::read(transcript(store, &cp.unit, &cp.attempt_id, row, kind))
        .map_err(|_| row_error("red_tampered", row, "lost its baseline output"))?;
    if sha256_hex(&output) != proof.output_sha256 {
        return Err(row_error("red_tampered", row, "output changed after RED"));
    }
    let command = format!("{}|{}|{}", cp.attempt_id, row.id, row.command);
    if proof.kind.unwrap_or(RowKind::New) != row.kind
        || !rows.iter().skip(cp.evidence_start).any(|r| r.kind == kind && r.command == command
        && r.commit == proof.tree && r.exit_code == proof.exit_code)
        || !valid_baseline(row, &String::from_utf8_lossy(&output), proof.exit_code) {
        return Err(row_error("red_invalid", row, "has no matching original-base evidence"));
    }
    if row.kind == RowKind::Existing {
        let source = proof.source.as_ref().ok_or_else(|| row_error("red_invalid", row, "has no earlier RED reference"))?;
        history::check_origin(store, cp, row, &proof.file_sha256, source)?;
    }
    Ok(proof)
}

pub(super) fn reproduction_digest(store: &Path, unit: &str, attempt: &str, row: &TestRow, rows: &[Evidence]) -> Res<String> {
    let cp = matrix_cp(store, unit, attempt)?;
    Ok(confirmed(store, &cp, row, rows)?.output_sha256.clone())
}

fn named_failure(output: &str, code: i32, row: &TestRow) -> bool {
    code != 0 && !compile_or_missing(output, code, &row.case) && failing_case(output, &row.case)
}

fn valid_baseline(row: &TestRow, output: &str, exit: i32) -> bool {
    match row.kind {
        RowKind::Pin => exit == 0 && passing_tests(output),
        RowKind::Check => !compile_or_missing(output, exit, &row.case),
        _ => named_failure(output, exit, row),
    }
}

fn baseline(store: &Path, repo: &Path, cp: &Checkpoint, row: &TestRow) -> Res<(RowProof, String)> {
    let file = fs::read(matrix_base::test_file(repo, &row.file)?)
        .map_err(|_| row_error("red_invalid", row, "test file is missing"))?;
    let file_sha256 = sha256_hex(&file);
    let earlier = if row.kind == RowKind::Existing {
        Some(history::find(store, cp, row, &file_sha256)?)
    } else { None };
    if row.kind == RowKind::Check && !row.assertion.split_once("reason:").is_some_and(|(_, why)| !why.trim().is_empty()) {
        return Err(row_error("red_invalid", row, "requires a reason for using the executable check"));
    }
    if row.kind.needs_red() {
        let candidate = matrix_command(store, &cp.unit, &cp.attempt_id, row, repo, repo, "candidate")?;
        if candidate.timed_out || !valid_baseline(row, &candidate.output, candidate.exit_code) {
            return Err(row_error("red_invalid", row, "did not fail its named assertion"));
        }
    }
    let original = earlier.as_ref().map(|(prior, _, _)| prior).unwrap_or(cp);
    let result = matrix_base::with_base(store, repo, original, |checkout| {
        if !matches!(row.kind, RowKind::Check | RowKind::Command) {
            let path = matrix_base::test_file(checkout, &row.file)?;
            let parent = path.parent().ok_or_else(|| row_error("red_invalid", row, "has no test directory"))?;
            fs::create_dir_all(parent).and_then(|_| fs::write(path, &file)).map_err(|e| Failure::new("io", e.to_string()))?;
        }
        matrix_command(store, &cp.unit, &cp.attempt_id, row, repo, checkout, "baseline")
    })?;
    if result.timed_out || !valid_baseline(row, &result.output, result.exit_code) {
        return Err(row_error("red_invalid", row, "did not produce its required evidence on the original base"));
    }
    let (output, source) = match earlier {
        Some((prior, origin, recorded)) => {
            if prior.red_rows[&origin.row].exit_code != result.exit_code {
                return Err(row_error("red_invalid", row, "earlier RED exit changed during replay"));
            }
            (recorded, Some(origin))
        }
        None => (result.output, None),
    };
    let proof = RowProof { obligation: obligation(row), file_sha256,
        tree: snapshot(repo, std::slice::from_ref(&row.file)), exit_code: result.exit_code,
        output_sha256: sha256_hex(output.as_bytes()), source, kind: Some(row.kind) };
    Ok((proof, output))
}

#[path = "matrix_history.rs"]
mod history;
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
        let (proof, output) = baseline(store, repo, &cp, row)?;
        samples.push((row, output, proof));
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
            let kind = evidence_kind(row.kind);
            save_output(store, unit, attempt, row, kind, &output)?;
            let command = format!("{attempt}|{}|{}", row.id, row.command);
            if !existing.iter().skip(current.evidence_start).any(|r| r.command == command &&
                r.kind == kind && r.exit_code == proof.exit_code && r.commit == proof.tree) {
                crate::orch::evidence::append_evidence_locked(store, unit, &Evidence {
                    kind: kind.into(), command, exit_code: proof.exit_code, commit: proof.tree.clone(), ts: base::now_iso()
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
fn matrix_fence(store: &Path, unit: &str, attempt: &str) -> Res<(reservation::Fence, Option<DiskClaim>)> {
    let row = read_units(store)?.into_iter().find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let lease = read_claims(store)?.into_iter().find(|c| c.unit == unit);
    let active = match &lease {
        Some(c) => Some(c.attempt.clone()),
        None => current_attempt(store, unit)?,
    };
    if active.as_deref().is_some_and(|id| id != attempt) {
        return Err(Failure::new("conflict", "matrix attempt no longer owns the current result"));
    }
    Ok((reservation::Fence::read(store, &row)?, lease))
}

/// Runs the brief's pin rows after VERIFY; true when any ran (and so could have changed the scope).
pub(crate) fn pins_after_verify(store: &Path, unit: &str, repo: &Path, attempt: Option<&str>) -> Res<bool> {
    let brief = unit_brief(store, unit)?;
    let pins: Vec<_> = crate::orch::brief_gate::matrix_rows(&brief).into_iter().filter(|r| r.kind == RowKind::Pin).collect();
    if pins.is_empty() { return Ok(false); }
    let current;
    let attempt = match attempt {
        Some(id) => id,
        None => {
            current = match read_claims(store)?.into_iter().find(|c| c.unit == unit) {
                Some(claim) => Some(claim.attempt),
                None => current_attempt(store, unit)?,
            };
            current.as_deref().ok_or_else(|| row_error("red_invalid", &pins[0], "has no current attempt for VERIFY"))?
        }
    };
    run_head_rows(store, unit, repo, attempt, &brief, &pins, None).map(|()| true)
}

pub fn final_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<()> {
    if check_final_matrix(store, unit, repo, attempt)? {
        hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo)?;
    }
    Ok(())
}

pub(crate) fn check_final_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<bool> {
    let brief = unit_brief(store, unit)?;
    let entries = crate::orch::brief_gate::matrix_rows(&brief);
    if entries.is_empty() {
        return Ok(false);
    }
    run_head_rows(store, unit, repo, attempt, &brief, &entries, None)?;
    proof_inputs::record(store, unit)?;
    Ok(true)
}

pub(super) fn refresh_matrix(
    store: &Path, unit: &str, repo: &Path, attempt: &str, brief: &Brief, check: &Evidence,
) -> Res<()> {
    let entries = crate::orch::brief_gate::matrix_rows(brief);
    if entries.is_empty() {
        return Err(Failure::new("proof_incomplete", "no TEST_MATRIX rows to refresh"));
    }
    run_head_rows(store, unit, repo, attempt, brief, &entries, Some(check))
}

fn run_head_rows(
    store: &Path, unit: &str, repo: &Path, attempt: &str, brief: &Brief,
    entries: &[TestRow], expected: Option<&Evidence>,
) -> Res<()> {
    let before = with_lock(store, false, || matrix_fence(store, unit, attempt))?;
    if !validate_rows(store, unit, attempt, repo, entries)? { return Err(Failure::new("red_invalid","matrix row has no engine baseline")); }
    let tree = snapshot(repo, &brief.scope);
    let mut samples = Vec::new();
    let mut failed = None;
    let prior = evidence(store, unit)?;
    let verified = prior.iter().rposition(|r| r.kind == "verify")
        .filter(|&i| prior[i].exit_code == 0 && prior[i].commit == tree);
    if expected.is_some_and(|check| verified.map(|i| &prior[i]) != Some(check)) {
        return Err(Failure::new("conflict", "VERIFY changed before matrix refresh"));
    }
    for row in entries {
        if expected.is_none() && row.kind == RowKind::Pin {
            let command = format!("{attempt}|{}|{}", row.id, row.command);
            let last = verified.and_then(|i| prior[i + 1..].iter().rfind(|r|
                matches!(r.kind.as_str(), "matrix" | "matrix-not-run") && r.command == command));
            if last.is_some_and(|r| r.kind == "matrix" && r.exit_code == 0 && r.commit == tree)
                && fs::read_to_string(transcript(store, unit, attempt, row, "matrix")).is_ok_and(|s| passing_tests(&s)) {
                continue;
            }
        }
        let mut result = matrix_command(store, unit, attempt, row, repo, repo, "matrix")?;
        if result.timed_out && result.exit_code == 0 {
            result.exit_code = 124;
        }
        let not_run = result.exit_code == 0 && !matches!(row.kind, RowKind::Command | RowKind::Check) && !passing_tests(&result.output);
        if failed.is_none() {
            if result.exit_code != 0 || result.timed_out { failed = Some(row_error("matrix_failed", row, "failed its check")); }
            else if not_run { failed = Some(row_error("matrix_not_run", row, "did not execute tests")); }
        }
        samples.push((row, result, if not_run { "matrix-not-run" } else { "matrix" }));
    }
    if tree.is_empty() || tree != snapshot(repo, &brief.scope) {
        return Err(Failure::new("conflict", "matrix scope changed during execution"));
    }
    validate_rows(store, unit, attempt, repo, entries)?;
    with_lock(store, false, || {
        if before != matrix_fence(store, unit, attempt)? {
            return Err(Failure::new("conflict", "matrix inputs changed during execution"));
        }
        let rows = evidence(store, unit)?;
        let latest = rows.iter().rposition(|r| r.kind == "verify");
        if expected.is_some_and(|check| latest.map(|i| &rows[i]) != Some(check)) {
            return Err(Failure::new("conflict", "VERIFY changed during matrix refresh"));
        }
        let start = latest.map_or(0, |i| i + 1);
        for (row, result, kind) in samples {
            let command = format!("{attempt}|{}|{}", row.id, row.command);
            save_output(store, unit, attempt, row, "matrix", &result.output)?;
            let previous = rows[start..].iter().rfind(|r| matches!(r.kind.as_str(), "matrix" | "matrix-not-run") && r.command == command);
            if expected.is_some() || !previous.is_some_and(|r| r.kind == kind && r.exit_code == result.exit_code && r.commit == tree) {
                let append = |name: &str, exit_code| crate::orch::evidence::append_evidence_locked(store, unit, &Evidence {
                    kind: name.into(), command: command.clone(), exit_code, commit: tree.clone(), ts: base::now_iso()
                });
                if kind == "matrix-not-run" {
                    append("matrix", 1)?;
                }
                append(kind, result.exit_code)?;
            }
        }
        Ok(())
    })?;
    if let Some(error) = failed { return Err(error); }
    Ok(())
}
