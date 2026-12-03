use super::preflight;
use crate::{
    base::{self, Failure, Res},
    codex::{AppServer, RunRequest},
    orch::{self, hooks, lifecycle, parse::Brief, Finished},
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, OnceLock},
};

pub(crate) struct Services {
    pub worker_skills: fn(&Brief, &str, bool) -> Vec<String>,
    pub tdd_skill: fn() -> Res<String>,
    pub finish_matrix: fn(&Path, &str, &Path, &str) -> Res<()>,
    pub run_selfcheck: fn(&AppServer, &Path, &Path, &str, &str, &Path) -> Res<()>,
    pub run_review: fn(&AppServer, &Path, &Path, &str, &Path, (&str, &str)) -> Res<Option<Value>>,
    pub decision_model: fn(&Path, &Path, &str) -> Res<String>,
    pub classify_new_task: fn(&Path, &Path, &str, &str) -> Res<()>,
    pub model_settings_version: fn(&Path, &Path) -> Res<String>,
    pub worker_price: fn(&str, u64, u64, u64) -> Option<f64>,
    pub run_map_arena: fn(&Path) -> Res<Value>,
    pub close_map_arena: fn(&Path, &Path, &str, &Value) -> Res<()>,
}

static SERVICES: OnceLock<Services> = OnceLock::new();

pub(crate) fn install_services(services: Services) {
    SERVICES.get_or_init(|| services);
}

pub(super) fn services() -> Res<&'static Services> {
    SERVICES.get().ok_or_else(|| {
        Failure::new(
            "seam_not_installed",
            "supervisor services require engine composition",
        )
    })
}

pub(crate) fn progress(message: &str) {
    if let Some(progress) = base::progress::current() {
        progress.emit(message);
    }
}

pub(crate) fn observed<T>(
    store: &Path,
    unit: &str,
    attempt: Option<&str>,
    run: impl FnOnce() -> Res<T>,
) -> Res<T> {
    use base::events::{self, ProgressKind::*};
    use std::sync::{Arc, Mutex};
    let outer = base::progress::current();
    let (store, unit, attempt) = (
        store.to_owned(),
        unit.to_owned(),
        attempt.map(str::to_owned),
    );
    let failure = Arc::new(Mutex::new(None));
    let sink = failure.clone();
    let last_sample = Mutex::new(None::<std::time::Instant>);
    let sample_interval = base::locks::current_tick();
    let progress = base::progress::Progress::new(json!(unit), move |event| {
        let message = event["params"]["message"].as_str().unwrap_or_default();
        if let Some(p) = &outer {
            p.emit(message);
        }
        let kind = match message {
            "worker started" => WorkerStarted,
            "VERIFY start" => VerifyStart,
            "VERIFY end" => VerifyEnd,
            "matrix start" | "matrix RED start" => MatrixStart,
            "matrix end" | "matrix RED end" => MatrixEnd,
            "turn/started" | "turn/completed" => CodexTurn,
            s if s.starts_with("turn/") || s.starts_with("item/") || s.starts_with("thread/") => {
                // Raw notifications still reach the caller. Store readers need an
                // attempt liveness sample, not every chunk of streamed output.
                let mut last = last_sample.lock().unwrap();
                if last.is_some_and(|at| at.elapsed() < sample_interval) {
                    return;
                }
                *last = Some(std::time::Instant::now());
                CodexTurn
            }
            _ => return,
        };
        let write = (|| {
            let id = match &attempt {
                Some(id) => Some(id.clone()),
                None => orch::current_attempt(&store, &unit)?,
            };
            events::append_event(
                &store,
                kind.as_str(),
                None,
                Some(&unit),
                json!({"attempt":id,"detail":{"message":message}}),
            )
        })();
        if let Err(e) = write {
            if e.kind == "lock_timeout" {
                super::process::log_failure(&store, &e);
            } else {
                sink.lock().unwrap().get_or_insert(e);
            }
        }
    });
    let result = base::progress::scope(Some(progress), run);
    if let Some(error) = failure.lock().unwrap().take() {
        return Err(error);
    }
    result
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn provider_delta_burst_keeps_a_liveness_signal_without_flooding_history() {
        let dir = tempfile::tempdir().unwrap();
        observed(dir.path(), "u", Some("a"), || {
            progress("worker started");
            progress("turn/started");
            for _ in 0..64 {
                progress("item/commandExecution/outputDelta");
            }
            progress("turn/completed");
            progress("VERIFY start");
            Ok(())
        }).unwrap();
        let rows = base::events::read_events(dir.path(), 0).unwrap();
        let messages: Vec<_> = rows.iter().map(|e| e.data["detail"]["message"].as_str().unwrap()).collect();
        assert_eq!(messages, ["worker started", "turn/started", "item/commandExecution/outputDelta",
            "turn/completed", "VERIFY start"], "a burst must keep a single attempt liveness sample");
        assert!(rows.iter().all(|e| e.data["attempt"] == "a"));
    }
}

pub(crate) fn add_skills(
    req: &mut RunRequest,
    brief: &Brief,
    role: &str,
    unattended: bool,
) -> Res<()> {
    for skill in (services()?.worker_skills)(brief, role, unattended) {
        let text = req.developer_instructions.get_or_insert_with(String::new);
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&skill);
    }
    Ok(())
}

pub(crate) fn request_preflight(req: &RunRequest) -> Res<()> {
    let schema = req
        .output_schema
        .as_ref()
        .map(Value::to_string)
        .unwrap_or_default();
    preflight(&[
        ("brief", &req.brief),
        (
            "developer_instructions",
            req.developer_instructions.as_deref().unwrap_or_default(),
        ),
        ("output_schema", &schema),
    ])?;
    Ok(())
}

pub(crate) fn tests_first(
    store: &Path,
    unit: &str,
    attempt: &str,
    repo: &Path,
    req: &mut RunRequest,
    run: impl FnOnce(&RunRequest) -> Res<Value>,
) -> Res<()> {
    let brief = orch::unit_brief(store, unit)?;
    if brief.test_matrix.is_empty() || lifecycle::validate_red(store, unit, attempt, repo)? {
        return Ok(());
    }
    let matrix: Vec<_> = orch::brief_gate::matrix_rows(&brief)
        .into_iter()
        .filter(|r| {
            matches!(
                r.kind,
                crate::seams::contracts::RowKind::New
                    | crate::seams::contracts::RowKind::Repro
                    | crate::seams::contracts::RowKind::Command
            )
        })
        .collect();
    if matrix.is_empty() {
        progress("matrix RED start");
        let result = lifecycle::record_red(store, unit, attempt, repo);
        progress("matrix RED end");
        return result;
    }
    let files = matrix
        .iter()
        .map(|r| r.file.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let rows = matrix
        .iter()
        .map(|r| {
            format!(
                "{} | {} | {}::{} | {} | {}",
                r.id, r.class, r.file, r.case, r.assertion, r.command
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let contract = brief.contract.join("\n");
    let skill = (services()?.tdd_skill)()?;
    let instruction = format!("TESTS-FIRST\n{skill}\nWrite only these matrix test files: {files}. Use stubbed signatures so tests fail on assertions, not compile errors. Do not implement production code.\nCONTRACT\n");
    let matrix_heading = "\nTEST_MATRIX\n";
    preflight(&[
        ("tests-first instructions", &instruction),
        ("CONTRACT", &contract),
        ("TEST_MATRIX", matrix_heading),
        ("TEST_MATRIX", &rows),
        (
            "developer_instructions",
            req.developer_instructions.as_deref().unwrap_or_default(),
        ),
    ])?;
    let implement_brief = std::mem::replace(
        &mut req.brief,
        format!("{instruction}{contract}{matrix_heading}{rows}"),
    );
    let schema = req.output_schema.take();
    let result = run(req);
    req.brief = implement_brief;
    req.output_schema = schema;
    let report = result?;
    orch::events::append_event(
        store,
        "tests_first_usage",
        None,
        Some(unit),
        json!({"attempt_id":attempt,"usage":report["usage"]}),
    )?;
    if report["error"]["kind"] == "codex_exited" {
        return Err(Failure::new(
            "interrupted",
            "Codex exited during the tests-first turn",
        ));
    }
    if report["status"] == "interrupted" {
        return Err(Failure::new("interrupted", "tests-first turn interrupted"));
    }
    if report["status"] != "completed" {
        let error = reported_worker_failure(&report);
        return if error.kind == "worker_failed" {
            Err(Failure::new("red_invalid", error.message))
        } else {
            Err(error)
        };
    }
    progress("matrix RED start");
    let red = lifecycle::record_red(store, unit, attempt, repo);
    progress("matrix RED end");
    red
}

pub(super) fn reported_worker_failure(report: &Value) -> Failure {
    let error = &report["error"];
    let message = error["message"]
        .as_str()
        .unwrap_or("Codex worker did not complete");
    if error["code"] == 403 || message.contains("403 Forbidden") {
        return Failure::new("security_403", message);
    }
    match error["kind"].as_str() {
        Some("transport") => Failure::new("transport", message),
        Some(kind) => Failure::new("worker_failed", format!("{kind}: {message}")),
        None => Failure::new("worker_failed", message),
    }
}

pub(crate) fn run_worker_turns(
    server: &AppServer,
    req: &RunRequest,
    store: &Path,
    stop: Option<&AtomicBool>,
    env: &[(String, String)],
    roots: &[PathBuf],
    lane: Option<&crate::storage::lane::Lane>,
    next: &mut dyn FnMut(Option<&Value>) -> Res<Option<String>>,
) -> Res<Value> {
    run_turns(server, req, store, stop, env, roots, lane, next, None)
}

fn run_turns(
    server: &AppServer,
    req: &RunRequest,
    store: &Path,
    stop: Option<&AtomicBool>,
    env: &[(String, String)],
    roots: &[PathBuf],
    lane: Option<&crate::storage::lane::Lane>,
    next: &mut dyn FnMut(Option<&Value>) -> Res<Option<String>>,
    slot_activity: Option<&dyn Fn(bool)>,
) -> Res<Value> {
    let lock_turn = |cwd: &Path| {
        lane.map(|lane| lane.hold_worker(store, cwd).map(|hold| Box::new(hold) as Box<dyn Send>))
            .transpose()
    };
    server.run_unit_turns(req, store, stop, env, roots, (&lock_turn, next, slot_activity))
}

pub(crate) fn implement(
    server: &AppServer,
    req: &RunRequest,
    store: &Path,
    unit: &str,
    repo: &Path,
    stop: Option<&AtomicBool>,
    env: &[(String, String)],
    roots: &[PathBuf],
    lane: Option<&crate::storage::lane::Lane>,
    observe: &mut dyn FnMut(&Value),
) -> Res<Value> {
    implementation_with_lint(server, req, store, stop, env, roots, lane, &mut || Ok(()), &mut || {
        orch::brief_gate::pre_review_lint(store, unit, repo)
    }, observe, None)
}

pub(super) fn implementation_with_lint(
    server: &AppServer,
    req: &RunRequest,
    store: &Path,
    stop: Option<&AtomicBool>,
    env: &[(String, String)],
    roots: &[PathBuf],
    lane: Option<&crate::storage::lane::Lane>,
    before_turn: &mut dyn FnMut() -> Res<()>,
    lint: &mut dyn FnMut() -> Res<Vec<Value>>,
    observe: &mut dyn FnMut(&Value),
    slot_activity: Option<&dyn Fn(bool)>,
) -> Res<Value> {
    request_preflight(req)?;
    progress("worker started");
    let mut previous = None;
    run_turns(server, req, store, stop, env, roots, lane, &mut |report| {
        let Some(report) = report else {
            before_turn()?;
            return Ok(None);
        };
        observe(report);
        let rows = lint()?;
        if rows.is_empty() {
            return Ok(None);
        }
        let text = rows
            .iter()
            .map(|row| {
                row["for_worker"]
                    .as_str()
                    .or_else(|| row.as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| row.to_string())
            })
            .collect::<Vec<_>>()
            .join("\n");
        if previous.as_ref() == Some(&text) {
            return Err(Failure::new("pre_review_lint", text));
        }
        preflight(&[
            ("pre_review_lint", &text),
            (
                "developer_instructions",
                req.developer_instructions.as_deref().unwrap_or_default(),
            ),
        ])?;
        previous = Some(text.clone());
        Ok(Some(text))
    }, slot_activity)
}

pub(crate) fn finish(
    store: &Path,
    unit: &str,
    attempt: &str,
    repo: &Path,
    role: &str,
    model: &str,
    report: &Value,
) -> Res<Finished> {
    progress("VERIFY start");
    let result = lifecycle::finish_checkpointed(store, unit, attempt, repo, role, model, report);
    progress("VERIFY end");
    result
}

pub(crate) fn final_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<()> {
    progress("matrix start");
    let result = (services()?.finish_matrix)(store, unit, repo, attempt);
    progress("matrix end");
    result
}

pub(super) fn worker_command(home: &Path) -> Res<Vec<String>> {
    match crate::codex::slots::load_runtime(home)? {
        Some((settings, _))
            if std::env::var_os("AXIOM_CODEX_CMD").is_none()
                && !settings.codex_command.is_empty() =>
        {
            Ok(settings.codex_command)
        }
        _ => base::resolve_command("AXIOM_CODEX_CMD", "codex"),
    }
}

pub(super) fn run_selfcheck(
    server: &AppServer, home: &Path, store: &Path, unit: &str, attempt: &str, repo: &Path,
) -> Res<()> {
    if matches!(orch::selfcheck_state(store, unit)?, orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed) {
        return Ok(());
    }
    match (services()?.run_selfcheck)(server, home, store, unit, attempt, repo) {
        Err(error) if error.kind == "sandbox_unavailable" => {
            Err(protected_unavailable(store, unit, attempt, "selfcheck", &error.message)?)
        }
        result => result,
    }
}

pub(crate) fn review_pack(store: &Path, unit: &str, repo: &Path) -> Res<orch::report::PackInfo> {
    hooks::refuse_lint(hooks::before_review(store, unit, repo)?)?;
    hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo)
}

pub(crate) fn worker_usage(store: &Path, unit: &str, attempt: &str, report: &Value) -> Res<Value> {
    let rows = orch::events::read_events(store, 0)?;
    let tests: Vec<_> = rows
        .iter()
        .filter(|r| {
            r.kind == "tests_first_usage"
                && r.unit.as_deref() == Some(unit)
                && r.data["attempt_id"] == attempt
        })
        .collect();
    if tests.is_empty() {
        return Ok(report["usage"].clone());
    }
    let mut total = json!({});
    for key in [
        "inputTokens",
        "cachedInputTokens",
        "outputTokens",
        "totalTokens",
    ] {
        total[key] = json!(report["usage"][key].as_u64().and_then(|n| tests
            .iter()
            .try_fold(n, |sum, r| sum.checked_add(r.data["usage"][key].as_u64()?))));
    }
    Ok(total)
}

pub(crate) fn require_selfcheck(store: &Path, unit: &str, attempt: &str) -> Res<()> {
    match orch::selfcheck_state(store, unit)? {
        orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed => Ok(()),
        _ => Err(protected_unavailable(
            store, unit, attempt, "selfcheck", NO_CONFINED_LAUNCHER,
        )?),
    }
}

pub(super) const NO_CONFINED_LAUNCHER: &str = "the Codex transport has no confined process launcher";

pub(crate) fn protected_unavailable(
    store: &Path,
    unit: &str,
    attempt: &str,
    step: &str,
    reason: &str,
) -> Res<Failure> {
    let data = json!({"step":step,"status":"NOT_RUN","attempt_id":attempt,"reason":reason});
    orch::events::append_event(store, "step_not_run", None, Some(unit), data)?;
    Ok(Failure::new(
        "sandbox_unavailable",
        format!("{step} for {unit} was not run: {reason}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflowing_or_missing_provider_fields_remain_unknown() {
        let temp = tempfile::tempdir().unwrap();
        orch::events::append_event(
            temp.path(),
            "tests_first_usage",
            None,
            Some("one"),
            json!({"attempt_id":"a","usage":{"outputTokens":u64::MAX,"inputTokens":4}}),
        )
        .unwrap();
        let result = worker_usage(
            temp.path(),
            "one",
            "a",
            &json!({"usage":{"outputTokens":1,"inputTokens":3,"cachedInputTokens":2}}),
        )
        .unwrap();
        assert!(
            result["outputTokens"].is_null(),
            "overflow is an unknown total"
        );
        assert!(
            result["cachedInputTokens"].is_null(),
            "missing provider fields remain unknown"
        );
        assert_eq!(result["inputTokens"], 7);
    }
}
