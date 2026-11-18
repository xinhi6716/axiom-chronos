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
    if let Some(store) = std::env::var_os("AXIOM_RECEIPT_FIXTURE_STORE") {
        hooks::on_claim(
            Path::new(&store),
            &attempt("lost", "codex", "gpt-6.1-terra"),
        )
        .unwrap();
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
    assert_eq!(attempts::reconcile(store).unwrap(), ["lost"]);
    assert_eq!(events(store)[1]["end"], "crashed");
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
            usage(50_000, 10_000, 5_000),
        ),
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
    assert_eq!(r["attempt_usage"]["by_verified_module"], json!({}));
    assert_eq!(r["attempts"][2]["attempt_id"], "c");
    assert_eq!(r["attempts"][2]["end"], "completed");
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
        "unit	attempt	scope	started	module	wish	pid	peers
lost-unit	lost	src	2026-01-01			not-a-pid	
",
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
