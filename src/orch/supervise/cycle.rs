use super::preflight;
use crate::{
    base::{self, Failure, Res},
    codex::{AppServer, RunRequest},
    engine::pstack::{self, UnitAttrs},
    orch::{self, hooks, lifecycle, parse::Brief, Finished},
};
use serde_json::Value;
use std::{path::{Path, PathBuf}, sync::atomic::AtomicBool};

pub(crate) fn progress(message: &str) {
    if let Some(progress) = base::progress::current() { progress.emit(message); }
}

pub(crate) fn add_skills(req: &mut RunRequest, brief: &Brief, role: &str, unattended: bool) {
    let selected = pstack::select(&UnitAttrs {
        risk: brief.risk.iter().cloned().collect(),
        area: None,
        scope: brief.scope.clone(),
        mode: "change".into(),
        role: role.into(),
        unattended,
    });
    for item in selected {
        let text = req.developer_instructions.get_or_insert_with(String::new);
        if !text.is_empty() { text.push_str("\n\n"); }
        text.push_str(&item.text);
    }
}

pub(crate) fn request_preflight(req: &RunRequest) -> Res<()> {
    let schema = req.output_schema.as_ref().map(Value::to_string).unwrap_or_default();
    preflight(&[("brief", &req.brief), ("developer_instructions", req.developer_instructions.as_deref().unwrap_or_default()), ("output_schema", &schema)])?;
    Ok(())
}

pub(crate) fn tests_first(
    store: &Path, unit: &str, attempt: &str, repo: &Path, req: &mut RunRequest,
    run: impl FnOnce(&RunRequest) -> Res<Value>,
) -> Res<()> {
    let brief = orch::unit_brief(store, unit)?;
    if brief.test_matrix.is_empty() || lifecycle::validate_red(store, unit, attempt, repo)? { return Ok(()); }
    let matrix: Vec<_> = orch::brief_gate::matrix_rows(&brief).into_iter().filter(|r| {
        matches!(r.kind, crate::seams::contracts::RowKind::New | crate::seams::contracts::RowKind::Repro | crate::seams::contracts::RowKind::Command)
    }).collect();
    if matrix.is_empty() { return Ok(()); }
    let files = matrix.iter().map(|r| r.file.as_str()).collect::<Vec<_>>().join(", ");
    let rows = matrix.iter().map(|r| format!("{} | {} | {}::{} | {} | {}", r.id, r.class, r.file, r.case, r.assertion, r.command)).collect::<Vec<_>>().join("\n");
    let contract = brief.contract.join("\n");
    let skill = pstack::skill("tdd").unwrap_or_default();
    let instruction = format!("TESTS-FIRST\n{skill}\nWrite only these matrix test files: {files}. Use stubbed signatures so tests fail on assertions, not compile errors. Do not implement production code.\nCONTRACT\n");
    let matrix_heading = "\nTEST_MATRIX\n";
    preflight(&[("tests-first instructions", &instruction), ("CONTRACT", &contract), ("TEST_MATRIX", matrix_heading), ("TEST_MATRIX", &rows),
        ("developer_instructions", req.developer_instructions.as_deref().unwrap_or_default())])?;
    let implement_brief = std::mem::replace(&mut req.brief, format!("{instruction}{contract}{matrix_heading}{rows}"));
    let schema = req.output_schema.take();
    let result = run(req);
    req.brief = implement_brief;
    req.output_schema = schema;
    let report = result?;
    if report["status"] == "interrupted" { return Err(Failure::new("interrupted", "tests-first turn interrupted")); }
    if report["status"] != "completed" { return Err(Failure::new("red_invalid", "matrix tests-first worker did not complete")); }
    progress("matrix RED start");
    let red = lifecycle::record_red(store, unit, attempt, repo);
    progress("matrix RED end");
    red
}

pub(crate) fn implement(
    server: &AppServer, req: &RunRequest,
    store: &Path, unit: &str, repo: &Path, stop: Option<&AtomicBool>,
    env: &[(String, String)], roots: &[PathBuf],
) -> Res<Value> {
    implementation_with_lint(server, req, store, stop, env, roots, &mut || orch::brief_gate::pre_review_lint(store, unit, repo))
}

fn implementation_with_lint(
    server: &AppServer, req: &RunRequest, store: &Path, stop: Option<&AtomicBool>,
    env: &[(String, String)], roots: &[PathBuf], lint: &mut dyn FnMut() -> Res<Vec<Value>>,
) -> Res<Value> {
    request_preflight(req)?;
    progress("worker started");
    let mut previous = None;
    server.run_unit_turns(req, store, stop, env, roots, &mut |_| {
        let rows = lint()?;
        if rows.is_empty() { return Ok(None); }
        let text = rows.iter().map(|row| {
            row["for_worker"].as_str().or_else(|| row.as_str()).map(str::to_owned).unwrap_or_else(|| row.to_string())
        }).collect::<Vec<_>>().join("\n");
        if previous.as_ref() == Some(&text) { return Err(Failure::new("pre_review_lint", text)); }
        preflight(&[("pre_review_lint", &text), ("developer_instructions", req.developer_instructions.as_deref().unwrap_or_default())])?;
        previous = Some(text.clone());
        Ok(Some(text))
    })
}

pub(crate) fn finish(store: &Path, unit: &str, attempt: &str, repo: &Path, role: &str, model: &str, report: &Value) -> Res<Finished> {
    progress("VERIFY start");
    let result = lifecycle::finish_checkpointed(store, unit, attempt, repo, role, model, report);
    progress("VERIFY end");
    result
}

pub(crate) fn final_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<()> {
    progress("matrix start");
    let result = lifecycle::final_matrix(store, unit, repo, attempt);
    progress("matrix end");
    result
}

pub(crate) fn review_pack(store: &Path, unit: &str, repo: &Path) -> Res<orch::report::PackInfo> {
    hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo)
}
