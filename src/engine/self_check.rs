use crate::{
    base::{Failure, Res},
    codex::{AppServer, RunRequest},
    engine::{budgets, policy},
    orch,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

/// Bytes of output the brief carries from the end of each recorded engine run.
pub const VERIFY_TAIL_BYTES: usize = 4096;
pub const MATRIX_TAIL_BYTES: usize = 2048;
pub const ACCEPT_TAIL_BYTES: usize = 4096;

/// Failing self-checks one attempt may record on one scope tree: the check after the build
/// and one re-run. Findings that stood twice on the same files are not sampled again; only
/// a fix that changes the files clears them.
pub const FAILED_CHECKS_PER_TREE: usize = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub kind: String,
    pub reference: String,
    pub detail: String,
    pub fixed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfCheck {
    pub status: String,
    pub changed: bool,
    pub fixed: u32,
    pub findings: Vec<Finding>,
    pub thread_id: String,
    pub tree: String,
}

/// What `rerun` did: the attempt it checked, whether TEST_MATRIX ran again first, the
/// self-check it ran (None when none was due), the self-check state afterwards, and the
/// block that still stands when the self-check did not pass.
#[derive(Debug, Clone)]
pub struct Rerun {
    pub attempt_id: String,
    pub matrix_rerun: bool,
    pub check: Option<SelfCheck>,
    pub state: orch::SelfCheckState,
    pub block: Option<Failure>,
}

fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

fn recorded_run(out: &mut String, label: &str, command: &str, row: &orch::Evidence, output: &Path, max: usize) {
    out.push_str(&format!("\n{label}: exit {}, command: {command}\n", row.exit_code));
    match std::fs::read_to_string(output) {
        Ok(text) => {
            if let Some(t) = orch::summary::test_counts(&text) {
                out.push_str(&format!(
                    "tests: {} passed, {} failed, {} ignored\n",
                    t.passed, t.failed, t.ignored
                ));
            }
            let shown = tail(&text, max);
            out.push_str(&format!(
                "output, last {} of {} bytes:\n<<<\n{}\n>>>\n",
                shown.len(),
                text.len(),
                shown.trim_end()
            ));
        }
        Err(e) => out.push_str(&format!("output file {} is unreadable: {e}\n", output.display())),
    }
}

/// The engine runs the self-check judges with: the unit's latest VERIFY, each TEST_MATRIX
/// row of `attempt_id` and the module ACCEPT, each only when the engine ran it on `tree`,
/// the unit's current scope tree. Outputs are bounded tails.
pub fn recorded_evidence(store: &Path, unit: &str, attempt_id: &str, tree: &str) -> Res<String> {
    let brief = orch::unit_brief(store, unit)?;
    let rows = orch::evidence(store, unit)?;
    let reports = store.join("reports");
    let current = |r: &orch::Evidence| !tree.is_empty() && r.commit == tree;
    let mut out = format!(
        "RECORDED ENGINE EVIDENCE\nThe engine ran these commands itself, outside your sandbox, on this unit's current scope tree {tree}. Each entry is a real run: its exit code, its test counts when the output reports them, and the end of its output.\n"
    );
    match rows.iter().rev().find(|r| r.kind == "verify") {
        Some(row) if current(row) => recorded_run(
            &mut out,
            "VERIFY",
            &row.command,
            row,
            &reports.join(format!("{unit}.verify.txt")),
            VERIFY_TAIL_BYTES,
        ),
        _ => out.push_str("\nVERIFY: no engine run recorded on this tree.\n"),
    }
    for entry in &brief.test_matrix {
        let label = format!("TEST_MATRIX {}", entry.id);
        let row = rows.iter().rev().find(|r| {
            let mut parts = r.command.splitn(3, '|');
            let (attempt, id, command) = (parts.next(), parts.next(), parts.next());
            r.kind == "matrix"
                && (attempt_id.is_empty() || attempt == Some(attempt_id))
                && id == Some(entry.id.as_str())
                && command == Some(entry.command.as_str())
        });
        match row {
            Some(row) if current(row) => {
                let attempt = row.command.split('|').next().unwrap_or_default();
                recorded_run(
                    &mut out,
                    &label,
                    &entry.command,
                    row,
                    &reports.join(format!("{unit}.{attempt}.matrix.{}.txt", entry.id)),
                    MATRIX_TAIL_BYTES,
                );
            }
            _ => out.push_str(&format!(
                "\n{label}: no engine run recorded for this attempt on this tree.\n"
            )),
        }
    }
    let track = orch::read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .map(|u| u.track)
        .unwrap_or_default();
    match rows.iter().rev().find(|r| r.kind == "accept") {
        Some(row) if current(row) && !track.is_empty() => recorded_run(
            &mut out,
            &format!("ACCEPT {track}"),
            &row.command,
            row,
            &orch::accept_output_path(store, &track),
            ACCEPT_TAIL_BYTES,
        ),
        _ => out.push_str("\nACCEPT: no engine run recorded on this tree.\n"),
    }
    Ok(out)
}

fn report_path(store: &Path, unit: &str) -> std::path::PathBuf {
    store.join("reports").join(format!("{unit}.selfcheck.json"))
}

/// Findings shown from a failed earlier check, and the characters shown of each.
const PREVIOUS_FINDINGS: usize = 20;
const PREVIOUS_FINDING_CHARS: usize = 400;

/// The findings of the failed self-check of `attempt_id` on `tree` this check re-runs, so
/// the re-run answers them instead of starting blind. Empty when the latest report is not
/// a failure of that attempt on that tree.
pub fn previous_findings(store: &Path, unit: &str, attempt_id: &str, tree: &str) -> String {
    let Some(report) = std::fs::read(report_path(store, unit))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return String::new();
    };
    if report["status"] != "fail" || report["attempt_id"] != attempt_id || report["tree"] != tree {
        return String::new();
    }
    let findings: Vec<Finding> =
        serde_json::from_value(report["findings"].clone()).unwrap_or_default();
    let mut out = String::from(
        "\nPREVIOUS SELF-CHECK\nA self-check of this attempt on these same files failed with the findings below. Answer each one: report it again while it stands, and drop it only when the recorded engine evidence above shows it is not a defect.\n",
    );
    for f in findings.iter().take(PREVIOUS_FINDINGS) {
        let line = format!("{} {}: {}", f.kind, f.reference, f.detail);
        let line: String = line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(PREVIOUS_FINDING_CHARS)
            .collect();
        out.push_str(&format!("- {line}\n"));
    }
    if findings.is_empty() {
        out.push_str("- no findings were listed; the check failed on its verdict or on edits outside SCOPE\n");
    }
    out
}

/// The complete self-check brief: the role, the unit brief, the recorded engine evidence
/// for `attempt_id` on `tree`, the findings of a failed earlier check of that attempt on
/// that tree, and the unit diff.
pub fn brief(store: &Path, unit: &str, attempt_id: &str, tree: &str, diff: &str) -> Res<String> {
    let role = super::asset("roles/self-check.md")
        .ok_or_else(|| Failure::new("selfcheck", "roles/self-check.md is not embedded"))?;
    Ok(format!(
        "{role}\n\nJudge read-only: do not edit files. Report unresolved findings for the worker. For an untested case, give its test reference as path::case.\n{}\n{}{}\nDiff:\n{diff}",
        orch::unit_brief(store, unit)?.text,
        recorded_evidence(store, unit, attempt_id, tree)?,
        previous_findings(store, unit, attempt_id, tree)
    ))
}

/// Failing self-check rows `attempt_id` recorded on `tree`.
pub fn failed_checks(store: &Path, unit: &str, attempt_id: &str, tree: &str) -> Res<usize> {
    let prefix = format!("{attempt_id}|");
    Ok(orch::evidence(store, unit)?
        .iter()
        .filter(|r| {
            r.kind == "selfcheck" && r.exit_code != 0 && r.commit == tree && r.command.starts_with(&prefix)
        })
        .count())
}

/// Refuses a self-check of `attempt_id` on `tree` once that attempt failed
/// `FAILED_CHECKS_PER_TREE` self-checks on that tree.
pub fn refuse_spent(store: &Path, unit: &str, attempt_id: &str, tree: &str) -> Res<()> {
    if failed_checks(store, unit, attempt_id, tree)? >= FAILED_CHECKS_PER_TREE {
        return Err(spent(unit));
    }
    Ok(())
}

fn attempt_base(store: &Path, unit: &str, attempt_id: &str) -> Res<String> {
    for path in [
        store.join("checkpoints").join(format!("{unit}.json")),
        report_path(store, unit),
    ] {
        let data = match std::fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Failure::new("selfcheck", e.to_string())),
        };
        let record: Value = serde_json::from_slice(&data)
            .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
        if record["attempt_id"] == attempt_id {
            if let Some(tree) = record["base_tree"].as_str().and_then(|s| s.strip_prefix("tree:")) {
                if matches!(tree.len(), 40 | 64) && tree.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Ok(tree.to_owned());
                }
            }
        }
    }
    if orch::current_attempt(store, unit)?.as_deref() == Some(attempt_id) {
        if let Some(run) = orch::evidence(store, unit)?.iter().rev().find(|r| r.kind == "run") {
            let tree = run.commit.strip_prefix("tree:").unwrap_or(&run.commit);
            if matches!(tree.len(), 40 | 64) && tree.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(tree.to_owned());
            }
        }
    }
    Err(Failure::new("selfcheck", format!("{unit}: no recorded base_tree for attempt {attempt_id}")))
}

pub fn run(
    codex: &AppServer,
    home: Option<&Path>,
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
) -> Res<SelfCheck> {
    let brief = orch::unit_brief(store, unit)?;
    if brief.scope.iter().any(|path| matches!(path.as_str(), "." | "./" | ".\\")) {
        return Err(Failure::new("selfcheck", "self-check requires a bounded SCOPE"));
    }
    let judged = orch::snapshot(repo, &brief.scope);
    let tree = judged.strip_prefix("tree:")
        .ok_or_else(|| Failure::new("selfcheck", "cannot snapshot scope"))?;
    let base = attempt_base(store, unit, attempt_id)?;
    refuse_spent(store, unit, attempt_id, &judged)?;
    let diff = crate::base::proc::cmd("git")
        .current_dir(repo)
        .args(["--literal-pathspecs", "diff", "--no-ext-diff", "--no-textconv", &base, tree, "--"])
        .args(&brief.scope)
        .output()
        .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
    if !diff.status.success() {
        return Err(Failure::new("selfcheck", "cannot read diff"));
    }
    let settings = policy::effective_models(home, store)?.models.self_check;
    let mut scope = crate::base::proc::ReadScope::new(match home {
        Some(home) => home,
        None => codex.slot_home()?,
    }, repo);
    scope.tree = orch::report::verified_files(repo, &judged)?;
    let codex = codex.confined(Box::new(move |argv, args| {
        crate::seams::launch_codex(argv, args, &scope)
    }));
    let model = codex.resolve_default_model(&settings.tier)?;
    let schema = result_schema();
    let req = RunRequest {
        model: model.clone(),
        effort: Some(settings.effort.clone()),
        sandbox: "read-only".into(),
        output_schema: Some(schema),
        brief: self::brief(
            store,
            unit,
            attempt_id,
            &judged,
            &String::from_utf8_lossy(&diff.stdout),
        )?,
        cwd: repo.to_string_lossy().into_owned(),
        lean: true,
        web_search: false,
        keep_plugins: vec![],
        developer_instructions: None,
        timeout_s: 1800,
    };
    let report = codex.run(&req)?;
    if report["status"] != "completed" {
        return Err(Failure::new("selfcheck", report["error"].to_string()));
    }
    #[derive(Deserialize)]
    struct Answer {
        status: String,
        changed: bool,
        fixed: u32,
        findings: Vec<Finding>,
    }
    let answer: Answer = serde_json::from_value(report["structured_output"].clone())
        .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
    let tree = orch::snapshot(repo, &brief.scope);
    if tree.is_empty() {
        return Err(Failure::new("selfcheck", "cannot snapshot scope"));
    }
    let changed = answer.changed || tree != judged;
    let mut routed = 0;
    let mut findings = Vec::new();
    for mut finding in answer.findings {
        if !changed && finding.kind == "untested"
            && orch::proof::route_coverage(store, unit, &brief, &finding.reference, &finding.detail)?
        {
            routed += 1;
        } else {
            finding.fixed = false;
            findings.push(finding);
        }
    }
    let result = SelfCheck {
        status: if changed || answer.fixed != 0 || !findings.is_empty()
            || !(answer.status == "pass" || (answer.status == "fail" && routed > 0)) {
            "fail".into()
        } else {
            "pass".into()
        },
        changed,
        fixed: 0,
        findings,
        thread_id: report["thread_id"].as_str().unwrap_or_default().into(),
        tree,
    };
    let data = json!({"unit":unit,"attempt_id":attempt_id,"base_tree":format!("tree:{base}"),"tree":result.tree,"model":model,"effort":settings.effort,"thread_id":result.thread_id,"status":result.status,"changed":result.changed,"fixed":result.fixed,"findings":result.findings});
    let dir = store.join("reports");
    std::fs::create_dir_all(&dir).map_err(|e| Failure::new("io", e.to_string()))?;
    let path = report_path(store, unit);
    // A failed report stays on record under the number of its selfcheck row, so a later
    // check does not erase the findings it answers.
    if let Ok(previous) = std::fs::read(&path) {
        if serde_json::from_slice::<serde_json::Value>(&previous)
            .is_ok_and(|v| v["status"] == "fail")
        {
            let n = orch::evidence(store, unit)?
                .iter()
                .filter(|r| r.kind == "selfcheck")
                .count();
            crate::base::atomic_write(&dir.join(format!("{unit}.selfcheck.{n}.json")), &previous)
                .map_err(|e| Failure::new("io", e.to_string()))?;
        }
    }
    crate::base::atomic_write(
        &path,
        &serde_json::to_vec_pretty(&data).map_err(|e| Failure::new("selfcheck", e.to_string()))?,
    )
    .map_err(|e| Failure::new("io", e.to_string()))?;
    orch::append_evidence(
        store,
        unit,
        &orch::Evidence {
            kind: "selfcheck".into(),
            command: format!("{attempt_id}|engine-selfcheck:{model}"),
            exit_code: if result.status == "pass" { 0 } else { 1 },
            commit: result.tree.clone(),
            ts: crate::base::now_iso(),
        },
    )?;
    Ok(result)
}

/// Runs the read-only self-check. A worktree change fails the check rather than verifying it.
pub fn run_settled(
    codex: &AppServer,
    home: Option<&Path>,
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
) -> Res<SelfCheck> {
    run(codex, home, store, unit, attempt_id, repo)
}

/// The block a failed self-check raises while its re-run is left, naming the recovery
/// before its store-relative report, so a one-line cut of the message keeps the call.
pub fn failed(unit: &str) -> Failure {
    Failure::new(
        "selfcheck_required",
        format!(
            "self-check failed for {unit}: fix real findings, or re-run it once with orch [\"selfcheck\", \"{unit}\", \"--repo\", <dir>]; findings in reports/{unit}.selfcheck.json"
        ),
    )
}

/// The block once the self-check failed `FAILED_CHECKS_PER_TREE` times for one attempt on
/// one scope tree: a fix unit, which changes the files, is the only way past it.
pub fn spent(unit: &str) -> Failure {
    Failure::new(
        "selfcheck_failed",
        format!(
            "self-check of {unit} failed again on the same files; fix its findings with orch [\"unit\", \"add\", <new>, \"--track\", <module>, \"--brief\", <path>, \"--fixes\", \"{unit}\"]; findings in reports/{unit}.selfcheck.json"
        ),
    )
}

/// The block a failed self-check of `attempt_id` on `tree` leaves: `failed` while a re-run
/// is left, `spent` after.
pub fn block(store: &Path, unit: &str, attempt_id: &str, tree: &str) -> Res<Failure> {
    Ok(
        if failed_checks(store, unit, attempt_id, tree)? >= FAILED_CHECKS_PER_TREE {
            spent(unit)
        } else {
            failed(unit)
        },
    )
}

pub(crate) fn finish_matrix(store: &Path, unit: &str, repo: &Path, attempt_id: &str) -> Res<()> {
    if orch::selfcheck_state(store, unit)? == orch::SelfCheckState::Failed {
        let brief = orch::unit_brief(store, unit)?;
        let tree = orch::snapshot(repo, &brief.scope);
        return Err(block(store, unit, attempt_id, &tree)?);
    }
    orch::lifecycle::final_matrix(store, unit, repo, attempt_id)
}

/// Re-runs the self-check of a built unit for its current attempt without a worker: the
/// recovery for a unit blocked by a failed, stale or missing self-check. The unit's latest
/// VERIFY must have passed on its current scope tree, with no standing review and no
/// running claim on its scope. TEST_MATRIX always runs again first through the engine's
/// matrix gate, so a row that exits 0 without running a test, or a RED that no longer
/// holds, refuses the check. A failed self-check re-runs once per attempt and tree; a
/// passed self-check is not run again.
pub fn rerun(
    codex: &AppServer,
    home: Option<&Path>,
    store: &Path,
    unit: &str,
    repo: &Path,
) -> Res<Rerun> {
    let units = orch::read_units(store)?;
    units
        .iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?
        .refuse_superseded()?;
    let attempt_id = orch::current_attempt(store, unit)?.unwrap_or_default();
    let state = orch::selfcheck_state(store, unit)?;
    if matches!(state, orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed) {
        return Ok(Rerun { attempt_id, matrix_rerun: false, check: None, state, block: None });
    }
    let brief = orch::unit_brief(store, unit)?;
    if let Some(claim) = orch::read_claims(store)?
        .iter()
        .find(|c| c.unit == unit || orch::parse::overlaps(&brief.scope, &c.scope))
    {
        return Err(Failure::new(
            "busy",
            format!("scope busy: {} is running attempt {}", claim.unit, claim.attempt),
        ));
    }
    let rows = orch::evidence(store, unit)?;
    let derived = orch::derive_state(&rows, orch::needs_accept(store, unit)?);
    let run = rows.iter().rposition(|r| r.kind == "run");
    if !matches!(derived.as_str(), "built" | "accept-failed")
        || !run.is_some_and(|i| rows[i].exit_code == 0)
    {
        return Err(Failure::new(
            "not_built",
            format!("a self-check re-runs only for a built unit without a standing review; {unit} is {derived}"),
        ));
    }
    let tree = orch::snapshot(repo, &brief.scope);
    let verified = run
        .and_then(|i| rows[i..].iter().rev().find(|r| r.kind == "verify"))
        .is_some_and(|v| v.exit_code == 0 && !v.commit.is_empty() && v.commit == tree);
    if !verified {
        return Err(Failure::new(
            "verify_required",
            format!("{unit} has no passing VERIFY of its current files; call orch [\"verify\", \"{unit}\", \"--repo\", <dir>] first"),
        ));
    }
    refuse_spent(store, unit, &attempt_id, &tree)?;
    budgets::check(store, budgets::Role::Dispatcher, "selfcheck")?;
    let matrix_rerun = orch::lifecycle::check_final_matrix(store, unit, repo, &attempt_id)?;
    let check = run_settled(codex, home, store, unit, &attempt_id, repo)?;
    let state = orch::selfcheck_state(store, unit)?;
    let block = if matches!(state, orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed) {
        if matrix_rerun {
            orch::hooks::reviewer_start(store, &orch::hooks::UnitId::new(unit), repo)?;
        }
        None
    } else {
        Some(block(store, unit, &attempt_id, &check.tree)?)
    };
    Ok(Rerun {
        attempt_id,
        matrix_rerun,
        check: Some(check),
        state,
        block,
    })
}

pub(crate) fn result_schema() -> Value {
    json!({"title":"axiom.self_check.v1","type":"object","additionalProperties":false,"required":["status","changed","fixed","findings"],"properties":{"status":{"type":"string","enum":["pass","fail"]},"changed":{"type":"boolean"},"fixed":{"type":"integer","minimum":0},"findings":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["kind","reference","detail","fixed"],"properties":{"kind":{"type":"string","enum":["untested","vacuous_check","contract_mismatch"]},"reference":{"type":"string"},"detail":{"type":"string"},"fixed":{"type":"boolean"}}}}}})
}
