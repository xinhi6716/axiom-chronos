use axiom::orch::{
    attempts::{self, AttemptEnd, AttemptOpen, Usage},
    hooks, receipts,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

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
        attempt("retry", "codex", "gpt-6.1-terra"),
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
