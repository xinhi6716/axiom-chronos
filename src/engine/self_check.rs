mod delta;
pub(crate) mod waiver;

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
/// and one re-run. After that, outstanding findings need a fix unit or a coverage waiver.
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

pub(super) fn report_path(store: &Path, unit: &str) -> std::path::PathBuf {
    store.join("reports").join(format!("{unit}.selfcheck.json"))
}

/// Findings shown from a failed earlier check, and the characters shown of each.
const PREVIOUS_FINDINGS: usize = 20;
const PREVIOUS_FINDING_CHARS: usize = 400;

#[derive(Deserialize)]
struct PreviousRound {
    attempt_id: String,
    status: String,
    tree: String,
    findings: Vec<Finding>,
}

fn read_round(store: &Path, unit: &str) -> Res<Option<PreviousRound>> {
    let bytes = match std::fs::read(report_path(store, unit)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Failure::new("selfcheck", e.to_string())),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|e| Failure::new("selfcheck", e.to_string()))
}

fn previous_round(store: &Path, unit: &str, attempt_id: &str) -> Res<Option<PreviousRound>> {
    if let Some(round) = read_round(store, unit)?
        .filter(|round| round.status == "fail" && round.attempt_id == attempt_id)
    {
        return Ok(Some(round));
    }
    let Some(parent) = orch::store::fixed_unit(store, unit)? else { return Ok(None) };
    Ok(read_round(store, &parent)?.filter(|round| round.status == "fail"))
}

fn describe_previous(round: &PreviousRound) -> String {
    let mut out = String::from(
        "\nPREVIOUS SELF-CHECK\nJudge these findings again. To answer one, use reference previous:N, keep its kind, and explain your judgment in detail. Set fixed=true only for a previous finding resolved by evidence. Return an explicit judgment for every previous finding. On a re-check, new coverage ideas must name their behavior's source as path::case or path:start-end::case (1-based lines on the current tree). New untested suggestions on unchanged files become follow-ups. Regressions, vacuous checks and contract mismatches still block.\n",
    );
    for (index, f) in round.findings.iter().take(PREVIOUS_FINDINGS).enumerate() {
        let line = format!("{} {}: {}", f.kind, f.reference, f.detail);
        let line: String = line.split_whitespace().collect::<Vec<_>>().join(" ")
            .chars().take(PREVIOUS_FINDING_CHARS).collect();
        out.push_str(&format!("- {line}\n  previous:{}\n", index + 1));
    }
    if round.findings.is_empty() {
        out.push_str("- no findings were listed; the check failed on its verdict or on edits outside SCOPE\n");
    }
    out
}

/// Previous findings of this attempt on the same files.
pub fn previous_findings(store: &Path, unit: &str, attempt_id: &str, tree: &str) -> String {
    read_round(store, unit).ok().flatten()
        .filter(|round| round.status == "fail" && round.attempt_id == attempt_id && round.tree == tree)
        .map(|round| describe_previous(&round)).unwrap_or_default()
}

/// The role, unit brief, recorded engine evidence, and the unit diff.
pub fn brief(store: &Path, unit: &str, attempt_id: &str, tree: &str, diff: &str) -> Res<String> {
    build_brief(store, unit, attempt_id, tree, diff, &previous_findings(store, unit, attempt_id, tree), "")
}

fn build_brief(store: &Path, unit: &str, attempt_id: &str, tree: &str, diff: &str, previous: &str, red: &str) -> Res<String> {
    let role = super::asset("roles/self-check.md")
        .ok_or_else(|| Failure::new("selfcheck", "roles/self-check.md is not embedded"))?;
    Ok(format!(
        "{role}\n\nJudge read-only: do not edit files. Report unresolved findings for the worker.\n{}\n{}{red}{previous}\nDiff:\n{diff}",
        orch::unit_brief(store, unit)?.text,
        recorded_evidence(store, unit, attempt_id, tree)?,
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
    let judged_oid = judged.strip_prefix("tree:")
        .ok_or_else(|| Failure::new("selfcheck", "cannot snapshot scope"))?;
    let base = attempt_base(store, unit, attempt_id)?;
    refuse_spent(store, unit, attempt_id, &judged)?;
    let previous = previous_round(store, unit, attempt_id)?;
    let files = orch::report::verified_files(repo, &judged)?;
    let before = previous.as_ref().map(|round| orch::report::verified_files(repo, &round.tree)).transpose()?;
    let previous_tree = previous.as_ref().and_then(|round| round.tree.strip_prefix("tree:"));
    let diff = match previous_tree {
        Some(prior) if prior == judged_oid => "Previous judged tree to current tree: no changes.".to_owned(),
        Some(prior) => format!("Previous judged tree to current tree:\n{}", delta::diff(repo, prior, judged_oid, &brief.scope, false)?),
        None => format!("Attempt's starting worktree (may include earlier attempts) to current tree:\n{}",
            delta::diff(repo, &base, judged_oid, &brief.scope, false)?),
    };
    let red = orch::lifecycle::recorded_red_for_selfcheck(store, unit, attempt_id, repo, &brief)?;
    let settings = policy::effective_models(home, store)?.models.self_check;
    let mut scope = crate::base::proc::ReadScope::new(match home {
        Some(home) => home,
        None => codex.slot_home()?,
    }, repo);
    scope.tree = files.clone();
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
        brief: build_brief(
            store,
            unit,
            attempt_id,
            &judged,
            &diff,
            &previous.as_ref().map(describe_previous).unwrap_or_default(),
            &red,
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
    let mut routed = false;
    let mut findings = Vec::new();
    let mut follow_ups = Vec::new();
    let mut resolved = Vec::new();
    let mut outstanding = previous.as_ref().map(|round| round.findings.iter().cloned().map(Some).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut touched = std::collections::BTreeMap::new();
    for mut finding in answer.findings {
        let prior = finding.reference.strip_prefix("previous:")
            .and_then(|index| index.parse::<usize>().ok())
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| outstanding.get_mut(index))
            .filter(|prior| prior.as_ref().is_some_and(|prior| prior.kind == finding.kind));
        if let Some(prior) = prior.and_then(Option::take) {
            if finding.fixed && !finding.detail.trim().is_empty() {
                resolved.push(json!({"finding":prior,"reason":finding.detail}));
                routed = true;
            } else {
                findings.push(prior);
            }
            continue;
        }
        let is_coverage = !changed && !finding.fixed && finding.kind == "untested";
        let unchanged = if is_coverage {
            match (&before, previous_tree) {
                (Some(before), Some(prior)) => delta::unchanged(
                    repo, prior, judged_oid, before, &files, &mut touched, &finding,
                )?,
                _ => false,
            }
        } else {
            false
        };
        if unchanged {
            follow_ups.push(finding);
            routed = true;
        } else if is_coverage
            && orch::proof::route_coverage(store, unit, &brief, &finding.reference, &finding.detail)?
        {
            routed = true;
        } else {
            finding.fixed = false;
            findings.push(finding);
        }
    }
    findings.extend(outstanding.into_iter().flatten());
    let result = SelfCheck {
        status: if changed || answer.fixed != 0 || !findings.is_empty()
            || !(answer.status == "pass" || (answer.status == "fail" && routed)) {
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
    let data = json!({"unit":unit,"attempt_id":attempt_id,"base_tree":format!("tree:{base}"),"tree":result.tree,"model":model,"effort":settings.effort,"thread_id":result.thread_id,"status":result.status,"changed":result.changed,"fixed":result.fixed,"findings":result.findings,"follow_ups":follow_ups,"resolved_findings":resolved});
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
/// one scope tree. Remaining coverage can use the premise-bound FixRounds waiver.
pub fn spent(unit: &str) -> Failure {
    Failure::new(
        "selfcheck_failed",
        format!(
            "self-check of {unit} failed again on the same files; fix its findings with orch [\"unit\", \"add\", <new>, \"--track\", <module>, \"--brief\", <path>, \"--fixes\", \"{unit}\"]; findings in reports/{unit}.selfcheck.json. For only supplemental untested findings, record a passing premise and request --waive-coverage."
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
    let derived = orch::derive_unit_state(store, unit, &rows, orch::needs_accept(store, unit)?);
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
