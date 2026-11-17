use axiom::usage::{self, Locations};
use serde_json::Value;
use std::fs;

const AGY: &str = include_str!("fixtures/gemini_usage/agy.jsonl");
const GEMINI: &str = include_str!("fixtures/gemini_usage/gemini.jsonl");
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
