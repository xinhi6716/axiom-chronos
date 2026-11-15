use crate::{
    base::{Failure, Res},
    codex::{AppServer, RunRequest},
    engine::{budgets, policy},
    orch,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

/// Bytes of output the brief carries from the end of each recorded engine run.
pub const VERIFY_TAIL_BYTES: usize = 4096;
pub const MATRIX_TAIL_BYTES: usize = 2048;
pub const ACCEPT_TAIL_BYTES: usize = 4096;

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
/// self-check it ran (None when none was due), and the self-check state afterwards.
#[derive(Debug, Clone)]
pub struct Rerun {
    pub attempt_id: String,
    pub matrix_rerun: bool,
    pub check: Option<SelfCheck>,
    pub state: orch::SelfCheckState,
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

/// The complete self-check brief: the role, the unit brief, the recorded engine evidence
/// for `attempt_id` on `tree`, and the unit diff.
pub fn brief(store: &Path, unit: &str, attempt_id: &str, tree: &str, diff: &str) -> Res<String> {
    let role = super::asset("roles/self-check.md")
        .ok_or_else(|| Failure::new("selfcheck", "roles/self-check.md is not embedded"))?;
    Ok(format!(
        "{role}\n{}\n{}\nDiff:\n{diff}",
        orch::unit_brief(store, unit)?.text,
        recorded_evidence(store, unit, attempt_id, tree)?
    ))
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
    let settings = policy::effective_models(home, store)?.models.self_check;
    let model = codex.resolve_model(&settings.tier)?;
    let all = vec![".".to_string()];
    let before = orch::snapshot(repo, &all);
    if before.is_empty() {
        return Err(Failure::new("selfcheck", "cannot snapshot repository"));
    }
    let diff = crate::base::proc::cmd("git")
        .current_dir(repo)
        .args(["diff", "HEAD", &before[5..], "--"])
        .output()
        .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
    if !diff.status.success() {
        return Err(Failure::new("selfcheck", "cannot read diff"));
    }
    let schema = json!({"title":"axiom.self_check.v1","type":"object","additionalProperties":false,"required":["status","changed","fixed","findings"],"properties":{"status":{"type":"string","enum":["pass","fail"]},"changed":{"type":"boolean"},"fixed":{"type":"integer","minimum":0},"findings":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["kind","reference","detail","fixed"],"properties":{"kind":{"type":"string","enum":["untested","vacuous_check","contract_mismatch"]},"reference":{"type":"string"},"detail":{"type":"string"},"fixed":{"type":"boolean"}}}}}});
    let req = RunRequest {
        model: model.clone(),
        effort: Some(settings.effort.clone()),
        sandbox: "workspace-write".into(),
        output_schema: Some(schema),
        brief: self::brief(
            store,
            unit,
            attempt_id,
            &orch::snapshot(repo, &brief.scope),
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
    let after = orch::snapshot(repo, &all);
    if after.is_empty() {
        return Err(Failure::new(
            "selfcheck",
            "cannot snapshot final repository",
        ));
    }
    let out = crate::base::proc::cmd("git")
        .current_dir(repo)
        .args([
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "-z",
            &before[5..],
            &after[5..],
        ])
        .output()
        .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
    if !out.status.success() {
        return Err(Failure::new("selfcheck", "cannot compare trees"));
    }
    let paths: Vec<_> = out
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    let outside = paths.iter().any(|p| !orch::parse::covers(&brief.scope, p));
    let tree = orch::snapshot(repo, &brief.scope);
    if tree.is_empty() {
        return Err(Failure::new("selfcheck", "cannot snapshot scope"));
    }
    let result = SelfCheck {
        status: if outside || answer.status != "pass" || answer.findings.iter().any(|f| !f.fixed) {
            "fail".into()
        } else {
            "pass".into()
        },
        changed: answer.changed || !paths.is_empty(),
        fixed: answer.fixed,
        findings: answer.findings,
        thread_id: report["thread_id"].as_str().unwrap_or_default().into(),
        tree,
    };
    let data = json!({"unit":unit,"attempt_id":attempt_id,"tree":result.tree,"model":model,"effort":settings.effort,"thread_id":result.thread_id,"status":result.status,"changed":result.changed,"fixed":result.fixed,"findings":result.findings});
    let dir = store.join("reports");
    std::fs::create_dir_all(&dir).map_err(|e| Failure::new("io", e.to_string()))?;
    crate::base::atomic_write(
        &dir.join(format!("{unit}.selfcheck.json")),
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

/// Runs the self-check and, when it changed files, records VERIFY and the TEST_MATRIX
/// again on the changed tree.
pub fn run_settled(
    codex: &AppServer,
    home: Option<&Path>,
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
) -> Res<SelfCheck> {
    let check = run(codex, home, store, unit, attempt_id, repo)?;
    if check.changed {
        let verify = orch::record_verify(store, unit, repo)?;
        if verify.exit_code != 0 {
            return Err(Failure::new(
                "verify_failed",
                "verification after self-check failed",
            ));
        }
        orch::lifecycle::final_matrix(store, unit, repo, attempt_id)?;
    }
    Ok(check)
}

/// The block a failed self-check raises, naming the recovery before its store-relative
/// report, so a one-line cut of the message keeps the call.
pub fn failed(unit: &str) -> Failure {
    Failure::new(
        "selfcheck_required",
        format!(
            "self-check failed for {unit}: fix real findings, or re-run it with orch [\"selfcheck\", \"{unit}\", \"--repo\", <dir>]; findings in reports/{unit}.selfcheck.json"
        ),
    )
}

/// Re-runs the self-check of a built unit for its current attempt without a worker: the
/// recovery for a unit blocked by a failed, stale or missing self-check. The unit's latest
/// VERIFY must have passed on its current scope tree, with no standing review and no
/// running claim on its scope. TEST_MATRIX runs again first only when the attempt lacks a
/// passing engine run of a row on that tree. A passed self-check is not run again.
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
        return Ok(Rerun { attempt_id, matrix_rerun: false, check: None, state });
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
    budgets::check(store, budgets::Role::Dispatcher, "selfcheck")?;
    let matrix_recorded = brief.test_matrix.iter().all(|entry| {
        let command = format!("{attempt_id}|{}|{}", entry.id, entry.command);
        rows.iter()
            .rev()
            .find(|r| r.kind == "matrix" && r.command == command)
            .is_some_and(|r| r.exit_code == 0 && r.commit == tree)
    });
    if !matrix_recorded {
        orch::lifecycle::final_matrix(store, unit, repo, &attempt_id)?;
    }
    let check = run_settled(codex, home, store, unit, &attempt_id, repo)?;
    Ok(Rerun {
        attempt_id,
        matrix_rerun: !matrix_recorded,
        check: Some(check),
        state: orch::selfcheck_state(store, unit)?,
    })
}
