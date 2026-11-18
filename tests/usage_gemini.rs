use axiom::usage::{self, Locations};
use serde_json::Value;
use std::fs;

const AGY: &str = include_str!("fixtures/gemini_usage/agy.jsonl");
const GEMINI: &str = include_str!("fixtures/gemini_usage/gemini.jsonl");
const SESSION_DOC: &str = include_str!("fixtures/gemini_usage/session_doc.jsonl");
const API: &str = include_str!("fixtures/gemini_usage/api.jsonl");
const UNDATED: &str = include_str!("fixtures/gemini_usage/undated.jsonl");
const OLD: &str = include_str!("fixtures/gemini_usage/old.jsonl");
const NOW_MS: i64 = 1_794_830_400_000;
const PARTIAL: &str = include_str!("fixtures/gemini_usage/partial.jsonl");

fn fixture(logs: &[&str]) -> (tempfile::TempDir, Locations) {
    let home = tempfile::tempdir().unwrap();
    let loc = Locations {
        home: home.path().into(),
        projects: home.path().join("projects"),
    };
    fs::create_dir(loc.home.join("logs")).unwrap();
    for (i, log) in logs.iter().enumerate() {
        fs::write(
            loc.home.join("logs").join(format!("fixture-{i}.jsonl")),
            log,
        )
        .unwrap();
    }
    (home, loc)
}

fn ledger(loc: &Locations) -> Value {
    let result = usage::ledger(loc, Some("usage-test"));
    assert!(
        result.is_ok(),
        "usage scanner discovers model logs for the named run: {result:?}"
    );
    serde_json::to_value(result.unwrap()).unwrap()
}

#[test]
fn fixture_logs_give_known_counts() {
    let (_home, loc) = fixture(&[AGY, GEMINI]);
    let ledger = ledger(&loc);
    let rows = ledger["gemini"].as_array();
    assert_eq!(
        rows.map(Vec::len),
        Some(2),
        "run usage has separate agy and Gemini model totals"
    );
    let rows = rows.unwrap();
    for (row, (model, expected)) in rows.iter().zip([
        ("gemini-3-pro", [200, 70, 35, 12]),
        ("gemini-4-argon-high", [16250, 0, 1110, 1003]),
    ]) {
        assert_eq!(row["model"], model);
        for (key, count) in ["input", "cached_input", "output", "reasoning"]
            .into_iter()
            .zip(expected)
        {
            assert_eq!(row[key].as_u64(), Some(count), "{model} {key}");
        }
    }
}

#[test]
fn unpriced_model_and_unreported_counts_are_unknown() {
    let (_home, loc) = fixture(&[AGY, GEMINI, PARTIAL]);
    let ledger = ledger(&loc);
    let row = &ledger["gemini"][0];
    assert_eq!(
        row["model"], "gemini-3-pro",
        "unpriced Gemini model is retained"
    );
    assert!(row["usd"].is_null());
    assert_eq!(
        row["unknown"],
        serde_json::json!(["cached_input", "reasoning", "usd"])
    );
    assert_eq!(row["input"], 204);
    assert_eq!(row["output"], 35);
    assert!(row["cached_input"].is_null());
    assert!(row["reasoning"].is_null());
}

fn agent_row<'a>(ledger: &'a Value, model: &str) -> &'a Value {
    ledger["by_agent"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["model"] == model))
        .unwrap_or_else(|| panic!("by_agent joins a row for {model}: {}", ledger["by_agent"]))
}

#[test]
fn gemini_calls_join_the_run_totals_and_per_model_rows() {
    let (_home, loc) = fixture(&[AGY, GEMINI]);
    let ledger = ledger(&loc);
    assert_eq!(
        ledger["totals"]["calls"], 2,
        "totals.calls counts the agy and Gemini calls"
    );
    assert!(
        ledger["totals"]["usd"].is_null(),
        "unpriced Gemini calls keep the run total unknown"
    );
    assert_eq!(ledger["totals"]["unpriced_calls"], 2);
    let gemini = agent_row(&ledger, "gemini-3-pro");
    assert_eq!(gemini["calls"], 1);
    assert_eq!(gemini["input"], 200);
    assert_eq!(gemini["cache_read"], 70);
    assert_eq!(gemini["output"], 35);
    assert!(gemini["usd"].is_null());
    let agy = agent_row(&ledger, "gemini-4-argon-high");
    assert_eq!(
        (agy["input"].as_u64(), agy["output"].as_u64()),
        (Some(16250), Some(1110))
    );
    let instances = ledger["instances"].as_array().map(Vec::len);
    assert_eq!(instances, Some(2), "each Gemini log is an instance");
}

#[test]
fn missing_gemini_counts_stay_unknown_in_the_joined_rows() {
    let (_home, loc) = fixture(&[PARTIAL]);
    let ledger = ledger(&loc);
    let row = agent_row(&ledger, "gemini-3-pro");
    assert_eq!(row["unknown"], serde_json::json!(["cache_read"]));
}

#[test]
fn session_document_and_api_logs_are_read() {
    let (_home, loc) = fixture(&[SESSION_DOC, API]);
    let ledger = ledger(&loc);
    let rows = &ledger["gemini"];
    assert_eq!(rows[0]["model"], "gemini-2.5-flash");
    assert_eq!(rows[0]["input"], 50);
    assert_eq!(rows[0]["reasoning"], 3);
    assert_eq!(rows[1]["model"], "gemini-2.5-pro");
    assert_eq!(rows[1]["cached_input"], 40);
    assert_eq!(rows[1]["reasoning"], 7);
}

#[test]
fn period_window_filters_gemini_rows_and_counts_undated_calls() {
    let (_home, loc) = fixture(&[AGY, UNDATED, OLD]);
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_eq!(
        period.undated_calls, 1,
        "the undated Gemini call is counted"
    );
    let run = &period.runs[0];
    let models: Vec<_> = run
        .ledger
        .gemini
        .iter()
        .map(|row| row.model.as_str())
        .collect();
    assert_eq!(
        models,
        ["gemini-4-argon-high"],
        "only the dated in-window sample"
    );
    assert_eq!(
        period.history[0].calls, 3,
        "history keeps every Gemini call"
    );
    assert_eq!(period.history[0].unpriced_calls, 3);
}
