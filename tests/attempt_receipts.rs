use axiom::orch::{
    Evidence,
    attempts::{self, AttemptEnd, AttemptOpen, Usage},
    hooks, receipts,
};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

fn attempt(id: &str, stage: &str, model: &str) -> AttemptOpen {
    AttemptOpen {
        unit: None,
        attempt_id: id.into(),
        stage: stage.into(),
        role: "fixture".into(),
        model: model.into(),
        effort: "high".into(),
        reason: "fixture route".into(),
        claimed_ms: 100,
    }
}

fn events(store: &Path) -> Vec<Value> {
    fs::read_to_string(store.join("receipts/attempts.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect()
}

#[test]
fn receipt_child() {
    if let Some(store) = std::env::var_os("AXIOM_RECEIPT_RECONCILE_STORE") {
        attempts::reconcile(Path::new(&store)).unwrap();
        return;
    }
    if let Some(store) = std::env::var_os("AXIOM_RECEIPT_FIXTURE_STORE") {
        let id = std::env::var("AXIOM_RECEIPT_FIXTURE_ID").unwrap_or_else(|_| "lost".into());
        let mut claim = attempt(&id, "codex", "gpt-6.1-terra");
        claim.unit = std::env::var("AXIOM_RECEIPT_FIXTURE_UNIT").ok();
        hooks::on_claim(Path::new(&store), &claim).unwrap();
        std::process::exit(23);
    }
}

fn crashed(store: &Path) {
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "receipt_child"])
        .env("AXIOM_RECEIPT_FIXTURE_STORE", store)
        .status()
        .unwrap();
    assert!(
        !result.success(),
        "fixture owner must exit without settling"
    );
}

fn crashed_unit(store: &Path, id: &str, unit: &str) {
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "receipt_child"])
        .env("AXIOM_RECEIPT_FIXTURE_STORE", store)
        .env("AXIOM_RECEIPT_FIXTURE_ID", id)
        .env("AXIOM_RECEIPT_FIXTURE_UNIT", unit)
        .status()
        .unwrap();
    assert!(
        !result.success(),
        "fixture owner for {id} must exit without settling"
    );
}

#[test]
fn killed_attempt_settles_crashed_after_reconcile() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed(store);
    let rows = events(store);
    assert_eq!(
        rows.len(),
        1,
        "claim must persist an open receipt before the worker exits"
    );
    let row = &rows[0];
    for (field, value) in [
        ("v", json!(1)),
        ("kind", json!("open")),
        ("attempt_id", json!("lost")),
        ("unit", Value::Null),
        ("module", Value::Null),
        ("stage", json!("codex")),
        ("role", json!("fixture")),
        ("model", json!("gpt-6.1-terra")),
        ("effort", json!("high")),
        ("reason", json!("fixture route")),
        ("claimed_ms", json!(100)),
        ("ended_ms", Value::Null),
        ("end", Value::Null),
        ("usage", Value::Null),
    ] {
        assert_eq!(row.get(field), Some(&value), "open field {field}");
    }
    assert!(
        row["process_start"].as_str().is_some_and(|start| !start.is_empty() && start != "unknown"),
        "the open receipt must record the owner's process start"
    );
    assert_eq!(attempts::reconcile(store).unwrap(), ["lost"]);
    assert_eq!(events(store)[1]["end"], "crashed");
    assert_eq!(events(store)[1]["process_start"], row["process_start"]);
}

#[test]
fn reconcile_distinguishes_reused_pids_from_live_and_transferred_owners() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    let pid = std::process::id();
    for (id, unit) in [
        ("reused", Some("old")), ("no-claim", None), ("live", None), ("v1-live", None),
    ] {
        let mut claim = attempt(id, "codex", "gpt-6.1-terra");
        claim.unit = unit.map(str::to_owned);
        hooks::on_claim(store, &claim).unwrap();
    }
    crashed_unit(store, "transferred", "resumed");
    crashed_unit(store, "v1-dead", "gone");
    let mut journal = String::new();
    for mut row in events(store) {
        match row["attempt_id"].as_str().unwrap() {
            "reused" | "no-claim" => {
                let start = row["process_start"].as_str().unwrap_or("1");
                let earlier = start.rsplit_once(':')
                    .map_or_else(|| "1".to_owned(), |(boot, _)| format!("{boot}:1"));
                row["process_start"] = json!(earlier);
            }
            "v1-live" | "v1-dead" => {
                row.as_object_mut().unwrap().remove("process_start");
            }
            _ => {}
        }
        journal.push_str(&row.to_string());
        journal.push('\n');
    }
    fs::write(store.join("receipts/attempts.jsonl"), journal).unwrap();
    let claims = format!("unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\n\
        old\treused\tsrc\t2026-01-01\t\t\t{pid}\t\n\
        resumed\ttransferred\tsrc\t2026-01-01\t\t\t{pid}\t\n");
    fs::write(store.join("claims.tsv"), claims).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "receipt_child"])
        .env("AXIOM_RECEIPT_RECONCILE_STORE", store)
        .status().unwrap();
    assert!(status.success(), "the recovery process must finish");
    let rows = events(store);
    let ends: Vec<_> = rows.iter().filter(|r| r["kind"] == "settle")
        .map(|r| (r["attempt_id"].as_str().unwrap(), r["end"].as_str().unwrap()))
        .collect();
    assert_eq!(
        ends, [("reused", "crashed"), ("no-claim", "crashed"), ("v1-dead", "crashed")],
        "recovery must settle reused PIDs once while preserving matching, legacy-live and transferred owners"
    );
    assert!(attempts::reconcile(store).unwrap().is_empty());
    assert_eq!(events(store), rows, "replaying recovery must leave the journal unchanged");
}

#[test]
fn killed_attempt_reconciles_once_as_crashed() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed(store);
    hooks::on_claim(store, &attempt("live", "core", "claude-opus-5-5")).unwrap();
    assert_eq!(
        attempts::reconcile(store).unwrap(),
        ["lost"],
        "recovery must settle only the dead owner"
    );
    assert!(attempts::reconcile(store).unwrap().is_empty());
    assert_eq!(
        events(store)
            .iter()
            .filter(|r| r["end"] == "crashed")
            .count(),
        1
    );
}

#[test]
fn reconcile_times_out_on_contended_attempts_lock() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    hooks::on_claim(store, &attempt("live", "core", "gpt-6.1-terra")).unwrap();
    let dir = store.join("receipts");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("attempts.lock"))
        .unwrap();
    lock.lock().unwrap();
    let holder = dir.join("attempts.holder");
    let owner = format!("pid={}", std::process::id());
    fs::write(
        &holder,
        format!("{owner}\nprocess_start=fixture\ncall=fixture\noperation=fixture_holder\nstarted=2026-01-02T03:04:05.000Z\n"),
    )
    .unwrap();
    let (send, receive) = mpsc::channel();
    let result = thread::scope(|scope| {
        scope.spawn(move || send.send(attempts::reconcile(store)).unwrap());
        let result = receive.recv_timeout(Duration::from_secs(10));
        drop(lock);
        result
    });
    assert!(
        matches!(&result, Ok(Err(error)) if error.kind == "lock_timeout"),
        "reconcile must return lock_timeout before the watchdog releases attempts.lock: {result:?}"
    );
    let error = result.unwrap().unwrap_err();
    assert!(error.message.contains("attempts.lock"), "{error}");
    assert!(error.message.contains("operation=reconcile"), "{error}");
    assert!(error.message.contains("waited_ms="), "{error}");
    assert!(
        error.message.contains(&format!("holder: {owner}")),
        "{error}"
    );
    assert!(
        error.message.contains("operation=fixture_holder"),
        "{error}"
    );
    assert_eq!(events(store).len(), 1);
    assert!(attempts::reconcile(store).unwrap().is_empty());
    assert!(
        !holder.exists(),
        "successful acquisition must clear its holder on release"
    );
}

#[test]
fn reconciled_attempt_cannot_be_opened_again() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed(store);
    assert_eq!(attempts::reconcile(store).unwrap(), ["lost"]);
    let result = hooks::on_claim(store, &attempt("lost", "codex", "gpt-6.1-terra"));
    assert_eq!(
        result.err().map(|error| error.kind).as_deref(),
        Some("attempt_already_settled"),
        "a reconciled attempt ID cannot open new work"
    );
    assert_eq!(events(store).len(), 2);
}

#[test]
fn settle_without_open_reports_failure() {
    let home = tempfile::tempdir().unwrap();
    let result = hooks::on_settle(home.path(), "missing", AttemptEnd::Failed, &Usage::default());
    assert_eq!(
        result.err().map(|error| error.kind).as_deref(),
        Some("attempt_not_open"),
        "settlement without an open receipt must report the missing accounting record"
    );
    assert!(events(home.path()).is_empty());
}

#[test]
fn timeout_failed_and_interrupted_settle_once() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    for (id, end) in [
        ("timeout", AttemptEnd::Timeout),
        ("failed", AttemptEnd::Failed),
        ("interrupted", AttemptEnd::Interrupted),
    ] {
        let a = attempt(id, "review", "claude-opus-5-5");
        hooks::on_claim(store, &a).unwrap();
        hooks::on_claim(store, &a).unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|s| {
            for _ in 0..4 {
                let start = &start;
                s.spawn(move || {
                    start.wait();
                    hooks::on_settle(store, id, end, &Usage::default()).unwrap();
                });
            }
        });
        let rows: Vec<_> = events(store)
            .into_iter()
            .filter(|r| r["attempt_id"] == id)
            .collect();
        assert_eq!(
            rows.len(),
            2,
            "duplicate open and parallel settles must leave exactly two events for {id}"
        );
        assert_eq!(rows[1]["end"], id);
        assert!(rows[1]["ended_ms"].as_u64().unwrap() >= 100);
    }
}

fn usage(cached: u64, uncached: u64, output: u64) -> Usage {
    Usage {
        input_cached: Some(cached),
        input_uncached: Some(uncached),
        output: Some(output),
        ..Usage::default()
    }
}

fn report(store: &Path) -> Value {
    let path = receipts::write_receipts(store, 4).unwrap();
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn receipts_fail_closed_when_attempt_module_cannot_be_read() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    let units = store.join("units.tsv");
    fs::create_dir(&units).unwrap();
    let mut open = attempt("cannot-read-module", "codex", "gpt-6.1-terra");
    open.unit = Some("unit".into());
    assert!(
        hooks::on_claim(store, &open).is_err(),
        "an unreadable units table must prevent opening a unit receipt",
    );
    assert!(!store.join("receipts/attempts.jsonl").exists());
    fs::remove_dir(&units).unwrap();
    hooks::on_claim(store, &open).unwrap();
    assert_eq!(events(store).len(), 1, "a retry must open exactly one legacy-compatible row");
}

#[test]
fn unpriced_model_reported_unknown_not_zero() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();
    for a in [
        attempt("unpriced", "codex", "gpt-unpriced"),
        attempt("other-priced", "codex", "gpt-6.1-terra"),
    ] {
        hooks::on_claim(store, &a).unwrap();
        hooks::on_settle(
            store,
            &a.attempt_id,
            AttemptEnd::Completed,
            &usage(400, 600, 100),
        )
        .unwrap();
    }
    let r = report(store);
    assert_eq!(
        r["attempt_usage"]["unknown_usage"],
        json!(["unpriced"]),
        "unpriced attempt must be listed even after a priced attempt"
    );
    assert_eq!(
        r["attempt_usage"]["by_model"]["codex"]["gpt-unpriced"]["usd"],
        Value::Null
    );
    assert_eq!(
        r["attempt_usage"]["by_model"]["codex"]["gpt-unpriced"]["output"],
        100
    );
}

#[test]
fn provider_totals_match_fixture_without_allocating_non_unit_attempts() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();
    for (id, stage, model, u) in [
        (
            "a",
            "codex",
            "gpt-6.1-terra",
            usage(100_000, 200_000, 30_000),
        ),
        (
            "b",
            "codex",
            "gpt-6.1-terra",
            usage(300_000, 400_000, 70_000),
        ),
        (
            "c",
            "council",
            "claude-opus-5-5",
            Usage {
                usd: Some(0.15),
                price_version: Some("fixture-tariff".into()),
                ..usage(50_000, 10_000, 5_000)
            },
        ),
        ("d", "core", "gpt-6.1-sol", usage(100_000, 100_000, 10_000)),
    ] {
        hooks::on_claim(store, &attempt(id, stage, model)).unwrap();
        hooks::on_settle(store, id, AttemptEnd::Completed, &u).unwrap();
    }
    let r = report(store);
    let totals = &r["attempt_usage"]["by_model"];
    assert_eq!(
        totals["codex"]["gpt-6.1-terra"]["input_cached"], 400_000,
        "Codex receipt totals must match independently known usage"
    );
    assert_eq!(totals["codex"]["gpt-6.1-terra"]["input_uncached"], 600_000);
    assert_eq!(totals["codex"]["gpt-6.1-terra"]["output"], 100_000);
    assert!((totals["codex"]["gpt-6.1-terra"]["usd"].as_f64().unwrap() - 1.12).abs() < 1e-12);
    assert_eq!(totals["claude"]["claude-opus-5-5"]["input_cached"], 50_000);
    assert!((totals["claude"]["claude-opus-5-5"]["usd"].as_f64().unwrap() - 0.15).abs() < 1e-12);
    let providers = &r["attempt_usage"]["by_provider"];
    assert_eq!(providers["codex"]["input_cached"], 500_000,
        "provider totals must include both Codex models");
    assert!((totals["codex"]["gpt-6.1-sol"]["usd"].as_f64().unwrap() - 0.31).abs() < 1e-12);
    for provider in ["codex", "claude"] {
        let models = totals[provider].as_object().unwrap();
        for field in ["input_cached", "input_uncached", "output", "unknown_count"] {
            let sum: u64 = models.values().map(|m| m[field].as_u64().unwrap()).sum();
            assert_eq!(providers[provider][field], sum, "{provider} {field} must equal the model sum");
        }
        for field in ["usd", "known_usd"] {
            let sum: f64 = models.values().map(|m| m[field].as_f64().unwrap()).sum();
            assert!((providers[provider][field].as_f64().unwrap() - sum).abs() < 1e-12,
                "{provider} {field} must equal the model sum");
        }
    }
    assert_eq!(r["attempt_usage"]["by_verified_module"], json!({}));
    assert_eq!(r["attempts"][2]["attempt_id"], "c");
    assert_eq!(r["attempts"][2]["end"], "completed");
}

#[test]
fn unknown_provider_preserves_unrecognized_models_and_partial_totals() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    for (model, measured) in [
        ("unknown", Usage { input_cached: None, ..usage(0, 7, 0) }),
        ("sonnet", Usage { usd: Some(0.25), price_version: Some("fixture".into()), ..usage(12, 11, 0) }),
    ] {
        hooks::on_claim(store, &attempt(model, "review", model)).unwrap();
        hooks::on_settle(store, model, AttemptEnd::Completed, &measured).unwrap();
    }
    let summary = &report(store)["attempt_usage"];
    assert_eq!(summary["by_provider"], json!({"unknown": {
        "input_cached": null, "input_uncached": 18, "output": 0,
        "usd": null, "known_usd": 0.25, "unknown_count": 1
    }}), "unrecognized models must share the unknown provider and preserve partial totals");
    assert_eq!(summary["by_model"]["unknown"]["sonnet"]["usd"], 0.25);
    assert_eq!(summary["by_model"]["unknown"]["unknown"]["unknown_count"], 1);
    assert_eq!(summary["unknown_usage"], json!(["unknown"]));
}

fn module_store(store: &Path) {
    let mut modules = String::new();
    let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    for (unit, module) in [("done", "finished"), ("todo", "unfinished")] {
        let brief = store.join(format!("{unit}.brief"));
        fs::write(&brief, format!("GOAL build\nSCOPE src/{unit}.py\nVERIFY fixture\n")).unwrap();
        units.push_str(&format!(
            "{unit}\t{module}\tpending\t\t\t\t{}\n",
            brief.display()
        ));
        modules.push_str(&format!(
            "## {module}\nPURPOSE x\nPATHS src/{unit}.py\nDEPENDS none\nCONTRACT x\nACCEPT test `fixture`\n\n"
        ));
    }
    fs::write(store.join("modules.md"), modules).unwrap();
    fs::write(store.join("units.tsv"), units).unwrap();
    for (kind, command) in [
        ("run", "gpt-6.1-terra"),
        ("verify", "fixture"),
        ("accept", "fixture"),
        ("review", "claude-opus-5-5"),
    ] {
        axiom::orch::append_evidence(
            store,
            "done",
            &Evidence {
                kind: kind.into(),
                command: command.into(),
                exit_code: 0,
                commit: "fixture-tree".into(),
                ts: "2026-01-02T03:04:05.000Z".into(),
            },
        )
        .unwrap();
    }
}

#[test]
fn verified_module_totals_exclude_unverified_and_non_unit_attempts() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    module_store(store);
    for (id, unit, stage, model, u) in [
        (
            "a",
            Some("done"),
            "codex",
            "gpt-6.1-terra",
            usage(100_000, 200_000, 30_000),
        ),
        (
            "b",
            Some("done"),
            "codex",
            "gpt-6.1-terra",
            usage(300_000, 400_000, 70_000),
        ),
        ("pending", Some("todo"), "codex", "gpt-6.1-terra", usage(10, 20, 30)),
        ("core", None, "core", "gpt-6.1-terra", usage(20, 30, 40)),
        (
            "council",
            None,
            "council",
            "claude-opus-5-5",
            usage(50_000, 10_000, 5_000),
        ),
    ] {
        let mut claim = attempt(id, stage, model);
        claim.unit = unit.map(str::to_owned);
        hooks::on_claim(store, &claim).unwrap();
        hooks::on_settle(store, id, AttemptEnd::Completed, &u).unwrap();
    }
    let r = report(store);
    let usage = &r["attempt_usage"];
    let modules = &usage["by_verified_module"];
    let total = &modules["finished"]["codex"]["gpt-6.1-terra"];
    assert_eq!(
        total["input_cached"], 400_000,
        "verified module must include only its own receipts"
    );
    assert_eq!(total["input_uncached"], 600_000);
    assert_eq!(total["output"], 100_000);
    assert!((total["usd"].as_f64().unwrap() - 1.12).abs() < 1e-12);
    assert_eq!(total["unknown_count"], 0);
    assert_eq!(modules.as_object().unwrap().len(), 1);
    assert_eq!(modules["finished"].as_object().unwrap().len(), 1);
    assert_eq!(
        usage["by_model"]["codex"]["gpt-6.1-terra"]["input_cached"],
        400_030
    );
    assert_eq!(
        usage["by_model"]["claude"]["claude-opus-5-5"]["input_cached"],
        50_000
    );
}

#[test]
fn same_unit_retry_preserves_unknown_usage_in_verified_module() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    module_store(store);
    for (id, end, u) in [
        ("first", AttemptEnd::Failed, Usage::default()),
        (
            "retry",
            AttemptEnd::Completed,
            usage(400_000, 600_000, 100_000),
        ),
    ] {
        let mut claim = attempt(id, "codex", "gpt-6.1-terra");
        claim.unit = Some("done".into());
        hooks::on_claim(store, &claim).unwrap();
        hooks::on_settle(store, id, end, &u).unwrap();
    }
    let r = report(store);
    let usage = &r["attempt_usage"];
    assert_eq!(
        usage["unknown_usage"],
        json!(["first"]),
        "a priced retry must preserve the previous same-unit attempt's unknown usage"
    );
    let total = &usage["by_verified_module"]["finished"]["codex"]["gpt-6.1-terra"];
    assert_eq!(
        total["unknown_count"], 1,
        "verified module totals must count the previous same-unit attempt as unknown"
    );
    assert_eq!(total["usd"], Value::Null);
    assert!((total["known_usd"].as_f64().unwrap() - 1.12).abs() < 1e-12);
}

fn experiment(hypothesis: Value) -> Value {
    json!({"hypothesis": hypothesis, "metric":"duration_ms", "before":10.0, "after":8.0, "verdict":"kept"})
}

#[test]
fn partial_token_totals_are_null_only_for_the_incomplete_field() {
    let known = usage(0, 5, 3);
    for (missing, partial) in [
        ("input_cached", Usage { input_cached: None, ..known.clone() }),
        ("input_uncached", Usage { input_uncached: None, ..known.clone() }),
        ("output", Usage { output: None, ..known.clone() }),
    ] {
        let home = tempfile::tempdir().unwrap();
        let store = home.path();
        module_store(store);
        for (id, measured) in [("before", &known), ("partial", &partial), ("after", &known)] {
            let mut claim = attempt(id, "codex", "gpt-6.1-terra");
            claim.unit = Some("done".into());
            hooks::on_claim(store, &claim).unwrap();
            hooks::on_settle(store, id, AttemptEnd::Completed, measured).unwrap();
        }
        let summary = &report(store)["attempt_usage"];
        for total in [
            &summary["by_model"]["codex"]["gpt-6.1-terra"],
            &summary["by_verified_module"]["finished"]["codex"]["gpt-6.1-terra"],
            &summary["by_provider"]["codex"],
        ] {
            for (field, sum) in [("input_cached", 0), ("input_uncached", 15), ("output", 9)] {
                let expected = if field == missing { Value::Null } else { json!(sum) };
                assert_eq!(total.get(field), Some(&expected),
                    "a partial {missing} must leave its total null and preserve complete {field} counts");
            }
            assert_eq!(total["unknown_count"], 1);
        }
    }
}

#[test]
fn hillclimb_attempt_records_delta() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(store.join("measure.rs"), "fn duration() {}\n").unwrap();
    hooks::on_claim(store, &attempt("hill", "codex", "gpt-6.1-terra")).unwrap();
    let hypothesis = json!({"text":"shorten duration","mechanism":"measure.rs:1"});
    let evidence = experiment(hypothesis.clone());
    let result = attempts::record_experiment(store, "hill", store, &evidence);
    assert!(
        result.is_ok(),
        "grounded hillclimb evidence must be accepted: {result:?}"
    );
    hooks::on_settle(store, "hill", AttemptEnd::Completed, &Usage::default()).unwrap();
    let rows = events(store);
    assert_eq!(rows[1]["hypothesis"], hypothesis);
    assert_eq!(rows[1]["delta"], -2.0);
    assert_eq!(rows[1]["verdict"], "kept");
}

#[test]
fn perf_attempt_records_before_after() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    hooks::on_claim(store, &attempt("perf", "verify", "gpt-6.1-terra")).unwrap();
    let result = attempts::record_experiment(store, "perf", store, &experiment(Value::Null));
    assert!(
        result.is_ok(),
        "performance attempt must accept comparable before/after data: {result:?}"
    );
    hooks::on_settle(store, "perf", AttemptEnd::Completed, &Usage::default()).unwrap();
    let rows = events(store);
    assert_eq!(rows[1]["metric"], "duration_ms");
    assert_eq!(rows[1]["before"], 10.0);
    assert_eq!(rows[1]["after"], 8.0);
}

#[test]
fn hypothesis_without_grounded_mechanism_refused() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    hooks::on_claim(store, &attempt("hill", "codex", "gpt-6.1-terra")).unwrap();
    let result = attempts::record_experiment(
        store,
        "hill",
        store,
        &experiment(json!({"text":"guess","mechanism":"missing.rs:1"})),
    );
    assert_eq!(
        result.err().map(|e| e.kind),
        Some("ungrounded_mechanism".into()),
        "a missing location is not a grounded hypothesis"
    );
}

#[test]
fn settle_keeps_reported_cost_without_token_split() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    for (id, model) in [("known", "claude-sonnet-5-5"), ("unpriced", "mystery-model-9")] {
        hooks::on_claim(store, &attempt(id, "codex", model)).unwrap();
        let reported = Usage { usd: Some(0.5), price_version: Some("fixture-v1".into()), ..Usage::default() };
        hooks::on_settle(store, id, AttemptEnd::Completed, &reported).unwrap();
    }
    for row in events(store).iter().filter(|row| row["kind"] == "settle") {
        assert_eq!(row["usage"]["usd"], json!(0.5), "a reported cost must survive without a token split: {row}");
        assert_eq!(row["usage"]["price_version"], json!("fixture-v1"), "{row}");
    }
}

#[test]
fn open_row_with_corrupt_claim_pid_is_reconciled_by_its_own_owner() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed(store);
    fs::write(
        store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nlost-unit\tlost\tsrc\t2026-01-01\t\t\tnot-a-pid\t\n",
    )
    .unwrap();
    let mut rows = events(store);
    rows[0]["unit"] = json!("lost-unit");
    fs::write(
        store.join("receipts/attempts.jsonl"),
        format!("{}
", serde_json::to_string(&rows[0]).unwrap()),
    )
    .unwrap();
    assert_eq!(
        attempts::reconcile(store).unwrap(),
        ["lost"],
        "a corrupt claim pid must fall back to the dead owner recorded on the open receipt"
    );
}

#[test]
fn suspended_claim_is_not_reconciled_after_owner_exits() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed(store);
    fs::write(
        store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nsuspended-unit\tlost\tsrc\t2026-01-01\t\t\t\t\n",
    )
    .unwrap();
    let mut rows = events(store);
    rows[0]["unit"] = json!("suspended-unit");
    fs::write(
        store.join("receipts/attempts.jsonl"),
        format!("{}\n", serde_json::to_string(&rows[0]).unwrap()),
    )
    .unwrap();
    assert!(
        attempts::reconcile(store).unwrap().is_empty(),
        "a deliberately suspended claim must not be reconciled after the suspending process exits"
    );
    assert_eq!(events(store).len(), 1, "suspended attempt must remain open");
    fs::write(
        store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nsuspended-unit\tlost\tsrc\t2026-01-01\t\t\t0\t\n",
    )
    .unwrap();
    assert_eq!(
        attempts::reconcile(store).unwrap(),
        ["lost"],
        "a zero claim pid must fall back to the dead owner recorded on the open receipt"
    );
}

#[test]
fn settle_prefers_price_table_when_model_and_tokens_are_priced() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    hooks::on_claim(store, &attempt("priced-override", "codex", "gpt-6.1-terra")).unwrap();
    let incoming = Usage {
        input_cached: Some(400_000),
        input_uncached: Some(600_000),
        output: Some(100_000),
        usd: Some(99.0),
        price_version: Some("stale-caller".into()),
    };
    hooks::on_settle(store, "priced-override", AttemptEnd::Completed, &incoming).unwrap();
    let row = events(store)
        .into_iter()
        .find(|row| row["kind"] == "settle")
        .unwrap();
    assert!(
        (row["usage"]["usd"].as_f64().unwrap() - 1.12).abs() < 1e-12,
        "price table must govern when model and token split are priced: {row}"
    );
    assert_eq!(
        row["usage"]["price_version"],
        json!(axiom::usage::price::CODEX_PRICES_AS_OF),
        "price table version must govern when model and token split are priced: {row}"
    );
}

fn write_checkpoint(store: &Path, unit: &str, cp: &Value) {
    let dir = store.join("checkpoints");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{unit}.json")), serde_json::to_vec(cp).unwrap()).unwrap();
}

fn settled_row(store: &Path, id: &str) -> Value {
    events(store)
        .into_iter()
        .find(|row| row["kind"] == "settle" && row["attempt_id"] == id)
        .unwrap_or_else(|| panic!("missing settle row for {id}"))
}

fn experiment_file(store: &Path, id: &str) -> std::path::PathBuf {
    let hash = axiom::seams::sha256_hex(id.as_bytes());
    store.join("receipts/experiments").join(format!("{hash}.json"))
}

#[test]
fn reconcile_recovers_the_whole_batch_with_a_corrupt_experiment() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed_unit(store, "damaged", "first");
    crashed_unit(store, "healthy", "second");
    attempts::record_experiment(store, "healthy", store, &experiment(Value::Null)).unwrap();
    fs::write(experiment_file(store, "damaged"), b"{").unwrap();
    write_checkpoint(store, "first", &json!({
        "unit": "first", "attempt_id": "damaged", "side_effect_in_flight": true
    }));

    let recovered = attempts::reconcile(store);
    assert!(recovered.is_ok(),
        "a corrupt experiment must allow reconciliation of every dead attempt: {recovered:?}");
    assert_eq!(recovered.unwrap(), ["damaged", "healthy"]);
    let damaged = settled_row(store, "damaged");
    assert_eq!(damaged["end"], "interrupted");
    assert!(damaged["evidence_errors"]["experiment"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(damaged.get("metric").is_none());
    let healthy = settled_row(store, "healthy");
    assert_eq!(healthy["end"], "crashed");
    assert_eq!(healthy["delta"], -2.0);
    assert!(healthy.get("evidence_errors").is_none());
    assert!(attempts::reconcile(store).unwrap().is_empty());
    assert_eq!(events(store).len(), 4, "replaying recovery must keep one terminal row per attempt");
}

#[test]
fn settle_records_unreadable_optional_evidence_and_keeps_reported_usage() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::create_dir(store.join("checkpoints")).unwrap();
    for unit in ["directory", "malformed"] {
        let mut claim = attempt(unit, "codex", "gpt-6.1-terra");
        claim.unit = Some(unit.into());
        hooks::on_claim(store, &claim).unwrap();
        let path = store.join("checkpoints").join(format!("{unit}.json"));
        if unit == "directory" {
            fs::create_dir(path).unwrap();
            fs::create_dir_all(experiment_file(store, unit)).unwrap();
        } else {
            fs::write(path, b"{").unwrap();
        }
        let result = hooks::on_settle(store, unit, AttemptEnd::Failed, &usage(1, 2, 3));
        assert!(result.is_ok(), "checkpoint read errors must allow a terminal receipt: {result:?}");
        let row = settled_row(store, unit);
        assert_eq!(row["end"], "failed");
        assert_eq!(row["usage"]["output"], 3);
        let errors = &row["evidence_errors"];
        assert!(errors["checkpoint"].as_str().is_some_and(|s| !s.is_empty()),
            "unreadable checkpoints must be diagnosed on the receipt");
        if unit == "directory" {
            assert!(errors["experiment"].as_str().is_some_and(|s| !s.is_empty()),
                "both unreadable evidence files must be diagnosed");
        } else {
            assert!(errors.get("experiment").is_none());
        }
    }
}

#[test]
fn codex_worker_result_recovers_metadata_usage_and_missing_cache_policy() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();

    let mut full = attempt("codex-full", "codex", "unknown");
    full.unit = Some("u-codex".into());
    full.effort = "unknown".into();
    full.reason = "unknown".into();
    hooks::on_claim(store, &full).unwrap();
    write_checkpoint(
        store,
        "u-codex",
        &json!({
            "unit": "u-codex",
            "attempt_id": "codex-full",
            "routing": { "reason": "escalated to terra" },
            "worker_result": {
                "status": "completed",
                "resolved_model": "gpt-6.1-terra",
                "resolved_effort": "xhigh",
                "usage": {
                    "inputTokens": 1_000_000,
                    "cachedInputTokens": 400_000,
                    "outputTokens": 100_000
                }
            }
        }),
    );
    hooks::on_settle(store, "codex-full", AttemptEnd::Completed, &Usage::default()).unwrap();
    let row = settled_row(store, "codex-full");
    assert_eq!(
        row["model"], "gpt-6.1-terra",
        "settle must take resolved_model from worker_result"
    );
    assert_eq!(
        row["effort"], "xhigh",
        "settle must take resolved_effort from worker_result"
    );
    assert_eq!(
        row["reason"], "escalated to terra",
        "settle must take routing reason from checkpoint"
    );
    assert_eq!(
        row["usage"]["input_cached"], 400_000,
        "Codex settle must recover cachedInputTokens from worker_result.usage"
    );
    assert_eq!(
        row["usage"]["input_uncached"], 600_000,
        "Codex uncached input must equal inputTokens minus cachedInputTokens"
    );
    assert_eq!(row["usage"]["output"], 100_000);
    assert!(
        (row["usage"]["usd"].as_f64().unwrap() - 1.12).abs() < 1e-12,
        "Codex recovered usage must price cleanly: {row}"
    );
    assert_eq!(
        row["usage"]["price_version"],
        json!(axiom::usage::price::CODEX_PRICES_AS_OF)
    );

    let mut no_cache = attempt("codex-no-cache", "codex", "gpt-6.1-terra");
    no_cache.unit = Some("u-codex-nocache".into());
    hooks::on_claim(store, &no_cache).unwrap();
    write_checkpoint(
        store,
        "u-codex-nocache",
        &json!({
            "unit": "u-codex-nocache",
            "attempt_id": "codex-no-cache",
            "worker_result": {
                "status": "completed",
                "usage": {
                    "inputTokens": 1_000_000,
                    "outputTokens": 100_000
                }
            }
        }),
    );
    hooks::on_settle(
        store,
        "codex-no-cache",
        AttemptEnd::Completed,
        &Usage::default(),
    )
    .unwrap();
    let row = settled_row(store, "codex-no-cache");
    assert_eq!(
        row["usage"]["input_cached"],
        Value::Null,
        "Codex missing cachedInputTokens must stay null, never 0"
    );
    assert_eq!(
        row["usage"]["input_uncached"],
        Value::Null,
        "Codex missing cachedInputTokens must leave uncached input unknown"
    );
    assert_eq!(
        row["usage"]["output"], 100_000,
        "Codex missing cachedInputTokens must still keep known output tokens"
    );
    assert_eq!(row["usage"]["usd"], Value::Null);

    let mut inverted = attempt("codex-inverted", "codex", "gpt-6.1-terra");
    inverted.unit = Some("u-codex-inv".into());
    hooks::on_claim(store, &inverted).unwrap();
    write_checkpoint(
        store,
        "u-codex-inv",
        &json!({
            "unit": "u-codex-inv",
            "attempt_id": "codex-inverted",
            "worker_result": {
                "status": "completed",
                "usage": {
                    "inputTokens": 100,
                    "cachedInputTokens": 200,
                    "outputTokens": 50
                }
            }
        }),
    );
    hooks::on_settle(
        store,
        "codex-inverted",
        AttemptEnd::Completed,
        &Usage::default(),
    )
    .unwrap();
    let row = settled_row(store, "codex-inverted");
    assert_eq!(row["usage"]["input_cached"], 200);
    assert_eq!(
        row["usage"]["input_uncached"],
        Value::Null,
        "Codex cachedInputTokens exceeding inputTokens must stay unknown"
    );
    assert_eq!(row["usage"]["usd"], Value::Null);

    let r = report(store);
    assert_eq!(
        r["attempt_usage"]["unknown_usage"],
        json!(["codex-no-cache", "codex-inverted"])
    );
}

#[test]
fn claude_worker_result_usage_keeps_uncached_input_and_missing_cache_unknown() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();

    let mut read_key = attempt("claude-read-key", "review", "unknown");
    read_key.unit = Some("u-claude-1".into());
    read_key.effort = "unknown".into();
    read_key.reason = "unknown".into();
    hooks::on_claim(store, &read_key).unwrap();
    write_checkpoint(
        store,
        "u-claude-1",
        &json!({
            "unit": "u-claude-1",
            "attempt_id": "claude-read-key",
            "routing": { "reason": "cross-family review" },
            "worker_result": {
                "status": "completed",
                "resolved_model": "claude-opus-5-5",
                "resolved_effort": "high",
                "usage": {
                    "inputTokens": 10_000,
                    "cacheReadInputTokens": 50_000,
                    "cacheCreationInputTokens": 0,
                    "outputTokens": 5_000
                }
            }
        }),
    );
    hooks::on_settle(
        store,
        "claude-read-key",
        AttemptEnd::Completed,
        &Usage::default(),
    )
    .unwrap();
    let row = settled_row(store, "claude-read-key");
    assert_eq!(row["model"], "claude-opus-5-5");
    assert_eq!(row["effort"], "high");
    assert_eq!(row["reason"], "cross-family review");
    assert_eq!(
        row["usage"]["input_cached"], 50_000,
        "Claude cacheReadInputTokens must populate input_cached"
    );
    assert_eq!(
        row["usage"]["input_uncached"], 10_000,
        "Claude inputTokens excludes cache and must not subtract cached tokens"
    );
    assert_eq!(row["usage"]["output"], 5_000);
    assert!(
        (row["usage"]["usd"].as_f64().unwrap() - 0.15).abs() < 1e-12,
        "Claude recovered usage must price without double-subtracting cache: {row}"
    );
    assert_eq!(
        row["usage"]["price_version"],
        json!(axiom::usage::price::PRICES_AS_OF)
    );

    let mut cached_key = attempt("claude-cached-key", "review", "claude-opus-5-5");
    cached_key.unit = Some("u-claude-2".into());
    hooks::on_claim(store, &cached_key).unwrap();
    write_checkpoint(
        store,
        "u-claude-2",
        &json!({
            "unit": "u-claude-2",
            "attempt_id": "claude-cached-key",
            "worker_result": {
                "status": "completed",
                "usage": {
                    "inputTokens": 100_000,
                    "cachedInputTokens": 50_000,
                    "cache_creation_input_tokens": 0,
                    "outputTokens": 5_000
                }
            }
        }),
    );
    hooks::on_settle(
        store,
        "claude-cached-key",
        AttemptEnd::Completed,
        &Usage::default(),
    )
    .unwrap();
    let row = settled_row(store, "claude-cached-key");
    assert_eq!(row["usage"]["input_cached"], 50_000);
    assert_eq!(
        row["usage"]["input_uncached"], 100_000,
        "Claude inputTokens must stay uncached even when cachedInputTokens is smaller"
    );
    assert!(
        (row["usage"]["usd"].as_f64().unwrap() - 0.51).abs() < 1e-12,
        "Claude pricing must use uncached input directly: {row}"
    );

    let mut no_cache = attempt("claude-no-cache", "review", "claude-opus-5-5");
    no_cache.unit = Some("u-claude-3".into());
    hooks::on_claim(store, &no_cache).unwrap();
    write_checkpoint(
        store,
        "u-claude-3",
        &json!({
            "unit": "u-claude-3",
            "attempt_id": "claude-no-cache",
            "worker_result": {
                "status": "completed",
                "usage": {
                    "inputTokens": 10_000,
                    "outputTokens": 5_000
                }
            }
        }),
    );
    hooks::on_settle(
        store,
        "claude-no-cache",
        AttemptEnd::Completed,
        &Usage::default(),
    )
    .unwrap();
    let row = settled_row(store, "claude-no-cache");
    assert_eq!(
        row["usage"]["input_uncached"], 10_000,
        "Claude missing cache count must still keep known uncached input"
    );
    assert_eq!(
        row["usage"]["input_cached"],
        Value::Null,
        "Claude missing cache count must stay null, never 0"
    );
    assert_eq!(row["usage"]["output"], 5_000);
    assert_eq!(row["usage"]["usd"], Value::Null);

    let r = report(store);
    assert_eq!(
        r["attempt_usage"]["unknown_usage"],
        json!(["claude-no-cache"])
    );
}

#[test]
fn claude_cache_write_uses_reported_tariff_and_preserves_token_counts() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();

    for (id, tokens, one_hour, expected_usd) in [
        (
            "mixed-ttl",
            json!({
                "inputTokens": 10_000,
                "cacheReadInputTokens": 50_000,
                "cacheCreationInputTokens": 20_000,
                "cacheCreation": { "ephemeral1hInputTokens": 10_000 },
                "outputTokens": 5_000
            }),
            json!(10_000),
            0.28,
        ),
        (
            "default-ttl",
            json!({
                "input_tokens": 10_000,
                "cache_read_input_tokens": 50_000,
                "cache_creation_input_tokens": 20_000,
                "output_tokens": 5_000
            }),
            Value::Null,
            0.25,
        ),
    ] {
        let mut claim = attempt(id, "review", "claude-opus-5-5");
        claim.unit = Some(id.into());
        hooks::on_claim(store, &claim).unwrap();
        write_checkpoint(
            store,
            id,
            &json!({"unit": id, "attempt_id": id, "worker_result": {"usage": tokens}}),
        );
        hooks::on_settle(store, id, AttemptEnd::Completed, &Usage::default()).unwrap();
        let row = settled_row(store, id);
        let usage = &row["usage"];
        assert!(
            usage["usd"].as_f64().is_some_and(|usd| (usd - expected_usd).abs() < 1e-12),
            "Claude tariff must include reported cache-write tokens at their TTL rates for {id}: {row}"
        );
        assert_eq!(usage["cache_write"], 20_000, "{id}");
        assert_eq!(usage["cache_write_1h"], one_hour, "{id}");
        assert_eq!(usage["input_uncached"], 10_000, "{id}");
        assert_eq!(usage["price_version"], axiom::usage::price::PRICES_AS_OF, "{id}");
    }

    let report = report(store);
    let summary = &report["attempt_usage"];
    assert_eq!(summary["unknown_usage"], json!([]));
    let total = &summary["by_model"]["claude"]["claude-opus-5-5"]["usd"];
    assert!((total.as_f64().unwrap() - 0.53).abs() < 1e-12);
    assert_eq!(report["attempts"][0]["usage"]["cache_write"], 20_000);
}

#[test]
fn claude_cache_write_missing_keeps_other_tokens_and_marks_cost_unknown() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();
    let id = "no-cache-write";
    let mut claim = attempt(id, "review", "claude-opus-5-5");
    claim.unit = Some(id.into());
    hooks::on_claim(store, &claim).unwrap();
    write_checkpoint(
        store,
        id,
        &json!({
            "unit": id,
            "attempt_id": id,
            "worker_result": {
                "usage": {
                    "inputTokens": 10_000,
                    "cacheReadInputTokens": 50_000,
                    "outputTokens": 5_000
                }
            }
        }),
    );
    hooks::on_settle(store, id, AttemptEnd::Completed, &Usage::default()).unwrap();

    let row = settled_row(store, id);
    let usage = &row["usage"];
    assert_eq!(
        usage["usd"],
        Value::Null,
        "missing Claude cache-write counts must leave computed USD unknown"
    );
    assert_eq!(usage["price_version"], Value::Null);
    assert_eq!(usage["cache_write"], Value::Null);
    assert_eq!(usage["input_uncached"], 10_000);
    assert_eq!(usage["input_cached"], 50_000);
    assert_eq!(usage["output"], 5_000);

    let report = report(store);
    let summary = &report["attempt_usage"];
    assert_eq!(summary["unknown_usage"], json!([id]));
    let totals = &summary["by_model"]["claude"]["claude-opus-5-5"];
    assert_eq!(totals["unknown_count"], 1);
    assert_eq!(totals["usd"], Value::Null);
}

#[test]
fn settle_maps_worker_result_timeout_and_interrupted_from_failed() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    for (id, unit, worker_status, settle_end, expected) in [
        ("map-timeout", "u-to", "timeout", AttemptEnd::Failed, "timeout"),
        (
            "map-interrupted",
            "u-int",
            "interrupted",
            AttemptEnd::Failed,
            "interrupted",
        ),
        (
            "keep-completed",
            "u-comp",
            "timeout",
            AttemptEnd::Completed,
            "completed",
        ),
        ("keep-failed", "u-fail", "failed", AttemptEnd::Failed, "failed"),
    ] {
        let mut claim = attempt(id, "codex", "gpt-6.1-terra");
        claim.unit = Some(unit.into());
        hooks::on_claim(store, &claim).unwrap();
        write_checkpoint(
            store,
            unit,
            &json!({
                "unit": unit,
                "attempt_id": id,
                "worker_result": { "status": worker_status }
            }),
        );
        hooks::on_settle(store, id, settle_end, &Usage::default()).unwrap();
        let row = settled_row(store, id);
        assert_eq!(
            row["end"], expected,
            "settle({settle_end:?}) with worker_result.status={worker_status} must record {expected}"
        );
    }
}

#[test]
fn reconcile_classifies_side_effect_in_flight_and_interrupted_as_interrupted() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    crashed_unit(store, "se-dead", "u-se");
    crashed_unit(store, "int-dead", "u-int");
    crashed_unit(store, "plain-dead", "u-plain");

    write_checkpoint(
        store,
        "u-se",
        &json!({
            "unit": "u-se",
            "attempt_id": "se-dead",
            "side_effect_in_flight": true,
            "worker_result": {
                "resolved_model": "gpt-6.1-terra",
                "resolved_effort": "xhigh",
                "usage": {
                    "inputTokens": 500_000,
                    "cachedInputTokens": 100_000,
                    "outputTokens": 10_000
                }
            }
        }),
    );
    write_checkpoint(
        store,
        "u-int",
        &json!({
            "unit": "u-int",
            "attempt_id": "int-dead",
            "worker_result": { "status": "interrupted" }
        }),
    );
    write_checkpoint(
        store,
        "u-plain",
        &json!({
            "unit": "u-plain",
            "attempt_id": "plain-dead",
            "side_effect_in_flight": false,
            "worker_result": { "status": "running" }
        }),
    );

    let reconciled = attempts::reconcile(store).unwrap();
    assert_eq!(reconciled, ["se-dead", "int-dead", "plain-dead"]);
    let se = settled_row(store, "se-dead");
    assert_eq!(
        se["end"], "interrupted",
        "reconcile must classify side_effect_in_flight as interrupted"
    );
    assert_eq!(se["effort"], "xhigh");
    assert_eq!(se["usage"]["input_cached"], 100_000);
    assert_eq!(se["usage"]["input_uncached"], 400_000);
    assert_eq!(
        settled_row(store, "int-dead")["end"],
        "interrupted",
        "reconcile must classify interrupted worker_result as interrupted"
    );
    assert_eq!(
        settled_row(store, "plain-dead")["end"],
        "crashed",
        "reconcile must classify dead attempt without interruption marker as crashed"
    );
    assert!(attempts::reconcile(store).unwrap().is_empty());
}

#[test]
fn checkpoint_filter_ignores_mismatched_attempt_id_and_unit() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();

    let mut wrong_id = attempt("att-actual", "codex", "gpt-6.1-terra");
    wrong_id.unit = Some("u-filter".into());
    hooks::on_claim(store, &wrong_id).unwrap();
    write_checkpoint(
        store,
        "u-filter",
        &json!({
            "unit": "u-filter",
            "attempt_id": "att-other",
            "worker_result": {
                "status": "timeout",
                "resolved_model": "gpt-6-astra",
                "resolved_effort": "xhigh",
                "usage": {
                    "inputTokens": 1000,
                    "cachedInputTokens": 200,
                    "outputTokens": 50
                }
            }
        }),
    );
    hooks::on_settle(store, "att-actual", AttemptEnd::Failed, &Usage::default()).unwrap();
    let row = settled_row(store, "att-actual");
    assert_eq!(
        row["end"], "failed",
        "checkpoint with mismatched attempt_id must be ignored"
    );
    assert_eq!(row["model"], "gpt-6.1-terra");
    assert_eq!(row["effort"], "high");
    assert_eq!(row["usage"], Value::Null);

    let mut wrong_unit = attempt("att-unit", "codex", "gpt-6.1-terra");
    wrong_unit.unit = Some("u-filter-2".into());
    hooks::on_claim(store, &wrong_unit).unwrap();
    write_checkpoint(
        store,
        "u-filter-2",
        &json!({
            "unit": "different-unit",
            "attempt_id": "att-unit",
            "worker_result": {
                "status": "timeout",
                "resolved_model": "gpt-6-astra"
            }
        }),
    );
    hooks::on_settle(store, "att-unit", AttemptEnd::Failed, &Usage::default()).unwrap();
    let row = settled_row(store, "att-unit");
    assert_eq!(
        row["end"], "failed",
        "checkpoint with mismatched unit must be ignored"
    );
    assert_eq!(row["model"], "gpt-6.1-terra");

    fs::create_dir_all(store.join("checkpoints")).unwrap();
    fs::write(
        store.join("escape.json"),
        serde_json::to_vec(&json!({
            "unit": "../escape",
            "attempt_id": "att-trav",
            "worker_result": { "status": "timeout", "resolved_model": "gpt-6-astra" }
        }))
        .unwrap(),
    )
    .unwrap();
    let mut traversal = attempt("att-trav", "codex", "gpt-6.1-terra");
    traversal.unit = Some("../escape".into());
    hooks::on_claim(store, &traversal).unwrap();
    hooks::on_settle(store, "att-trav", AttemptEnd::Failed, &Usage::default()).unwrap();
    let row = settled_row(store, "att-trav");
    assert_eq!(
        row["end"], "failed",
        "checkpoint lookup must reject path traversal unit names"
    );
    assert_eq!(row["model"], "gpt-6.1-terra");

    crashed_unit(store, "dead-mm", "u-dead-mm");
    write_checkpoint(
        store,
        "u-dead-mm",
        &json!({
            "unit": "u-dead-mm",
            "attempt_id": "other-attempt",
            "side_effect_in_flight": true
        }),
    );
    assert_eq!(attempts::reconcile(store).unwrap(), ["dead-mm"]);
    assert_eq!(
        settled_row(store, "dead-mm")["end"],
        "crashed",
        "reconcile must ignore side_effect_in_flight from a different attempt checkpoint"
    );
}

#[test]
fn journal_recovers_torn_tail_and_unterminated_final_line() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    let journal = store.join("receipts/attempts.jsonl");
    hooks::on_claim(store, &attempt("first", "codex", "gpt-6.1-terra")).unwrap();
    hooks::on_settle(store, "first", AttemptEnd::Completed, &Usage::default()).unwrap();
    hooks::on_claim(store, &attempt("second", "codex", "gpt-6.1-terra")).unwrap();

    let mut torn = fs::read(&journal).unwrap();
    torn.extend_from_slice(br#"{"v":1,"kind":"open","attempt_id":"torn"#);
    fs::write(&journal, torn).unwrap();

    hooks::on_claim(store, &attempt("third", "codex", "gpt-6.1-terra")).expect(
        "open must recover by truncating a torn final line without losing committed rows",
    );
    hooks::on_settle(store, "second", AttemptEnd::Completed, &Usage::default())
        .expect("settle must succeed after torn tail recovery");
    let raw = fs::read_to_string(&journal).unwrap();
    assert!(
        !raw.contains("\"torn"),
        "set_len(committed) must truncate the torn tail from attempts.jsonl: {raw}"
    );
    let parsed: Vec<Value> = raw
        .lines()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("journal line must parse after torn recovery: {e}: {line}"))
        })
        .collect();
    assert_eq!(
        parsed.len(),
        5,
        "torn tail recovery must preserve all committed rows and append new ones"
    );
    assert_eq!(parsed[0]["attempt_id"], "first");
    assert_eq!(parsed[1]["attempt_id"], "first");
    assert_eq!(parsed[2]["attempt_id"], "second");
    assert_eq!(parsed[3]["attempt_id"], "third");
    assert_eq!(parsed[4]["attempt_id"], "second");

    let unterminated = raw.trim_end_matches('\n');
    fs::write(&journal, unterminated).unwrap();
    hooks::on_settle(store, "third", AttemptEnd::Completed, &Usage::default())
        .expect("settle must insert a newline after a complete unterminated final line");
    let raw_after = fs::read_to_string(&journal).unwrap();
    let rows_after: Vec<Value> = raw_after
        .lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| {
                panic!("complete final line without newline must get a separator before append: {e}: {line}")
            })
        })
        .collect();
    assert_eq!(
        rows_after.len(),
        6,
        "unterminated final line recovery must preserve every row"
    );
    assert_eq!(rows_after[5]["attempt_id"], "third");
    assert_eq!(rows_after[5]["kind"], "settle");
}

#[test]
fn journal_rejects_corrupt_middle_line_and_unsupported_version() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path();
    let journal = store.join("receipts/attempts.jsonl");
    hooks::on_claim(store, &attempt("ok1", "codex", "gpt-6.1-terra")).unwrap();
    hooks::on_claim(store, &attempt("ok2", "codex", "gpt-6.1-terra")).unwrap();
    let lines: Vec<String> = fs::read_to_string(&journal)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(lines.len(), 2);
    fs::write(
        &journal,
        format!("{}\n{{corrupt-middle-line\n{}\n", lines[0], lines[1]),
    )
    .unwrap();
    let err = hooks::on_settle(store, "ok1", AttemptEnd::Completed, &Usage::default())
        .expect_err("corrupt middle line must fail with invalid_attempt_receipt");
    assert_eq!(
        err.kind, "invalid_attempt_receipt",
        "corrupt middle line must return invalid_attempt_receipt: {err}"
    );
    assert!(
        err.message.contains("attempts.jsonl:2:"),
        "corrupt middle line error must name line 2: {err}"
    );

    let ver_home = tempfile::tempdir().unwrap();
    let ver_store = ver_home.path();
    let ver_journal = ver_store.join("receipts/attempts.jsonl");
    hooks::on_claim(ver_store, &attempt("ver", "codex", "gpt-6.1-terra")).unwrap();
    let mut row: Value = serde_json::from_str(
        fs::read_to_string(&ver_journal)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    row["v"] = json!(2);
    fs::write(
        &ver_journal,
        format!("{}\n", serde_json::to_string(&row).unwrap()),
    )
    .unwrap();
    let err = hooks::on_settle(ver_store, "ver", AttemptEnd::Completed, &Usage::default())
        .expect_err("unsupported receipt version must fail with invalid_attempt_receipt");
    assert_eq!(
        err.kind, "invalid_attempt_receipt",
        "unsupported receipt version must return invalid_attempt_receipt: {err}"
    );
    assert!(
        err.message.contains("unsupported receipt version 2"),
        "unsupported version error must name version 2: {err}"
    );
}

#[test]
fn receipts_pstack_map_installs_with_the_engine() {
    let home = tempfile::tempdir().unwrap();
    let installed = axiom::engine::plugin_dir(home.path()).unwrap();
    let map = fs::read(installed.join("pstack-map/receipts.toml"));
    assert!(map.is_ok(), "the installed engine must contain the receipts Pstack map: {map:?}");
    assert_eq!(map.unwrap(), include_bytes!("../engine/pstack-map/receipts.toml").as_slice());
}
