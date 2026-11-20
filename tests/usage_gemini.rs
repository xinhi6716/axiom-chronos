use axiom::usage::{self, Locations};
use serde_json::{json, Value};
use std::fs;

const AGY: &str = include_str!("fixtures/gemini_usage/agy.jsonl");
const GEMINI: &str = include_str!("fixtures/gemini_usage/gemini.jsonl");
const SESSION_DOC: &str = include_str!("fixtures/gemini_usage/session_doc.jsonl");
const API: &str = include_str!("fixtures/gemini_usage/api.jsonl");
const UNDATED: &str = include_str!("fixtures/gemini_usage/undated.jsonl");
const OLD: &str = include_str!("fixtures/gemini_usage/old.jsonl");
const NOW_MS: i64 = 1_794_830_400_000;
const PARTIAL: &str = include_str!("fixtures/gemini_usage/partial.jsonl");
const CLAUDE: &str = concat!(
    r#"{"type":"system","subtype":"init","session_id":"usage-test"}"#,
    "\n",
    r#"{"type":"assistant","timestamp":"2026-11-16T00:00:00Z","message":{"id":"c1","model":"claude-opus-5-5","content":[],"usage":{"input_tokens":100,"output_tokens":20}}}"#,
);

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

fn assert_joined_reasoning(
    ledger: &Value,
    total: Option<u64>,
    models: &[(&str, Option<u64>)],
    sources: &[(&str, Option<u64>)],
) {
    assert_eq!(
        ledger["totals"].get("reasoning"),
        Some(&serde_json::json!(total)),
        "run totals report the exact reasoning sum or an explicit null"
    );
    for (collection, key, expected) in [("by_agent", "model", models), ("instances", "id", sources)]
    {
        let rows = ledger[collection].as_array().unwrap();
        assert_eq!(rows.len(), expected.len(), "{collection} row count");
        for &(id, count) in expected {
            let row = rows.iter().find(|row| row[key] == id);
            assert_eq!(
                row.and_then(|row| row.get("reasoning")),
                Some(&serde_json::json!(count)),
                "{collection} row {id} reports the exact reasoning sum or an explicit null"
            );
        }
    }
}

#[test]
fn joined_reasoning_sums_across_calls_models_and_logs() {
    let two_calls = format!("{GEMINI}\n{API}");
    let (_home, loc) = fixture(&[&two_calls, GEMINI, AGY]);
    assert_joined_reasoning(
        &ledger(&loc),
        Some(1034),
        &[
            ("gemini-3-pro", Some(24)),
            ("gemini-2.5-pro", Some(7)),
            ("gemini-4-argon-high", Some(1003)),
        ],
        &[
            ("fixture-0", Some(19)),
            ("fixture-1", Some(12)),
            ("fixture-2", Some(1003)),
        ],
    );
}

#[test]
fn joined_reasoning_preserves_reported_zero() {
    let (_home, loc) = fixture(&[OLD]);
    assert_joined_reasoning(
        &ledger(&loc),
        Some(0),
        &[("gemini-1.0-pro", Some(0))],
        &[("fixture-0", Some(0))],
    );
}

#[test]
fn joined_reasoning_keeps_a_partial_sum_unknown() {
    let partial_then_known = format!("{PARTIAL}\n{GEMINI}");
    let (_home, loc) = fixture(&[&partial_then_known, AGY]);
    assert_joined_reasoning(
        &ledger(&loc),
        None,
        &[("gemini-3-pro", None), ("gemini-4-argon-high", Some(1003))],
        &[("fixture-0", None), ("fixture-1", Some(1003))],
    );
}

#[test]
fn joined_reasoning_filters_before_summing_each_period_row() {
    let earlier_missing = PARTIAL.replace("2026-11-16", "2026-11-01");
    let mixed_dates = format!("{earlier_missing}\n{GEMINI}\n{UNDATED}");
    let (_home, loc) = fixture(&[&mixed_dates, API, OLD]);
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_eq!(period.undated_calls, 1);
    assert_eq!(period.runs.len(), 1);
    let ledger = serde_json::to_value(&period.runs[0].ledger).unwrap();
    assert_joined_reasoning(
        &ledger,
        Some(19),
        &[("gemini-3-pro", Some(12)), ("gemini-2.5-pro", Some(7))],
        &[("fixture-0", Some(12)), ("fixture-1", Some(7))],
    );
}

#[test]
fn joined_reasoning_is_unknown_for_a_mixed_run_with_unreported_calls() {
    let (_home, loc) = fixture(&[CLAUDE, GEMINI]);
    assert_joined_reasoning(
        &ledger(&loc),
        None,
        &[("claude-opus-5-5", None), ("gemini-3-pro", Some(12))],
        &[("main", None), ("fixture-1", Some(12))],
    );
}

#[test]
fn joined_reasoning_is_unknown_when_another_log_cannot_be_read() {
    let (_home, loc) = fixture(&[GEMINI]);
    fs::write(
        loc.home
            .join("logs/20261116-000000-agy-usage-test.jsonl.gz"),
        b"broken gzip",
    )
    .unwrap();
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    for summary in [
        ledger(&loc),
        serde_json::to_value(&period.runs[0].ledger).unwrap(),
    ] {
        assert_joined_reasoning(
            &summary,
            None,
            &[("gemini-3-pro", Some(12))],
            &[("fixture-0", Some(12))],
        );
    }
}

#[test]
fn joined_reasoning_excludes_an_unfinished_call_dated_outside_the_period() {
    let unfinished = r#"{"type":"init","session_id":"usage-test","model":"gemini-3-pro","timestamp":"2026-11-01T00:00:00Z"}"#;
    let (_home, loc) = fixture(&[unfinished, GEMINI]);
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_joined_reasoning(
        &serde_json::to_value(&period.runs[0].ledger).unwrap(),
        Some(12),
        &[("gemini-3-pro", Some(12))],
        &[("fixture-1", Some(12))],
    );
}

#[test]
fn joined_reasoning_keeps_a_damaged_files_partial_count_unknown() {
    let damaged = format!("{GEMINI}\n{{");
    let (_home, loc) = fixture(&[&damaged, AGY]);
    let summary = ledger(&loc);
    assert_joined_reasoning(
        &summary,
        None,
        &[
            ("gemini-3-pro", Some(12)),
            ("gemini-4-argon-high", Some(1003)),
        ],
        &[("fixture-0", None), ("fixture-1", Some(1003))],
    );
}

#[test]
fn joined_reasoning_overflow_keeps_representable_instance_counts() {
    let max = serde_json::json!({
        "conversation_id": "usage-test", "model": "gemini-3-pro",
        "usage": { "thinking_tokens": u64::MAX }
    })
    .to_string();
    let (_home, loc) = fixture(&[&max, GEMINI]);
    assert_joined_reasoning(
        &ledger(&loc),
        None,
        &[("gemini-3-pro", None)],
        &[("fixture-0", Some(u64::MAX)), ("fixture-1", Some(12))],
    );
}

fn ledger_with_overflow(loc: &Locations, field: &str) -> Value {
    let run = std::panic::catch_unwind(|| usage::ledger(loc, Some("usage-test")));
    assert!(
        run.is_ok(),
        "summing individually valid {field} counts must return a ledger"
    );
    serde_json::to_value(run.unwrap().unwrap()).unwrap()
}

#[test]
fn gemini_tally_overflow_preserves_other_fields_and_instances() {
    let fields = [
        ("input", "input_tokens", 200),
        ("cache_read", "cache_read_tokens", 70),
        ("output", "output_tokens", 35),
    ];
    for (field, key, _) in fields {
        let mut large = json!({
            "conversation_id": "usage-test", "model": "gemini-3-pro",
            "usage": {"input_tokens": 200, "cache_read_tokens": 70,
                      "output_tokens": 35, "thinking_tokens": 12}
        });
        large["usage"][key] = json!(u64::MAX);
        let (_home, loc) = fixture(&[&large.to_string(), GEMINI]);
        let run = ledger_with_overflow(&loc, field);
        for row in [&run["totals"], agent_row(&run, "gemini-3-pro")] {
            assert_eq!(row["unknown"], json!([field]), "only {field} overflowed");
            assert_eq!(row["calls"], 2);
            assert_eq!(row["reasoning"], 24);
            for (name, _, count) in fields {
                if name != field {
                    assert_eq!(row[name], 2 * count, "{name} stays exact");
                }
            }
        }
        let instances = run["instances"].as_array().unwrap();
        assert_eq!(instances.len(), 2);
        for id in ["fixture-0", "fixture-1"] {
            let row = instances.iter().find(|row| row["id"] == id).unwrap();
            assert!(row.get("unknown").is_none(), "{id} fits in u64");
            for (name, _, count) in fields {
                let expected = if id == "fixture-0" && name == field {
                    u64::MAX
                } else {
                    count
                };
                assert_eq!(row[name], expected, "{id} retains its own {name}");
            }
        }
    }
}

fn claude_log(calls: &[Value]) -> String {
    let mut lines = vec![CLAUDE.lines().next().unwrap().to_owned()];
    for (i, usage) in calls.iter().enumerate() {
        lines.push(
            json!({
                "type": "assistant", "timestamp": format!("2026-11-16T0{i}:00:00Z"),
                "message": {"id": i.to_string(), "model": "claude-opus-5-5",
                            "content": [], "usage": usage}
            })
            .to_string(),
        );
    }
    lines.join("\n")
}

#[test]
fn claude_tally_overflow_marks_only_the_unrepresentable_count() {
    let fields = [
        ("input", "input_tokens", 3),
        ("cache_read", "cache_read_input_tokens", 0),
        ("cache_write", "cache_creation_input_tokens", 0),
        ("output", "output_tokens", 7),
    ];
    let half = u64::MAX / 2 + 1;
    for (field, key, _) in fields {
        let mut first = json!({"input_tokens": 3, "cache_creation_input_tokens": 0,
                               "cache_read_input_tokens": 0, "output_tokens": 7});
        first[key] = json!(half);
        let second = first.clone();
        if field == "cache_write" {
            first["cache_creation"] = json!({"ephemeral_1h_input_tokens": half});
        }
        let (_home, loc) = fixture(&[&claude_log(&[first, second])]);
        let run = ledger_with_overflow(&loc, field);
        for row in [
            &run["totals"],
            agent_row(&run, "claude-opus-5-5"),
            &run["instances"][0],
        ] {
            assert_eq!(row["unknown"], json!([field]), "only {field} overflowed");
            assert_eq!(row["calls"], 2);
            for (name, _, count) in fields {
                if name != field {
                    assert_eq!(row[name], 2 * count, "{name} stays exact");
                }
            }
            if field == "cache_write" {
                assert_eq!(row["cache_write_5m"], half);
                assert_eq!(row["cache_write_1h"], half);
            }
        }
    }
}

#[test]
fn cache_write_tally_overflow_identifies_the_affected_subtotals() {
    let half = u64::MAX / 2 + 1;
    let initial = json!({"input_tokens": 0, "cache_read_input_tokens": 0,
                         "cache_creation_input_tokens": 0, "output_tokens": 1});
    for (hour, overflow, exact) in [
        (0, "cache_write_5m", "cache_write_1h"),
        (half, "cache_write_1h", "cache_write_5m"),
    ] {
        let mut large = initial.clone();
        large["cache_creation_input_tokens"] = json!(half);
        large["cache_creation"] = json!({"ephemeral_1h_input_tokens": hour});
        let log = claude_log(&[initial.clone(), large.clone(), large]);
        let (_home, loc) = fixture(&[&log]);
        let run = ledger_with_overflow(&loc, overflow);
        for row in [
            &run["totals"],
            agent_row(&run, "claude-opus-5-5"),
            &run["instances"][0],
        ] {
            let unknown = row["unknown"].as_array().unwrap();
            assert_eq!(unknown.len(), 3);
            for field in ["cache_write", overflow, "gap_rewrite_tokens"] {
                assert!(unknown.contains(&json!(field)), "{field} overflowed");
            }
            assert_eq!(row[exact], 0);
            assert_eq!(row["output"], 3);
            assert_eq!(row["gap_rewrites"], 2);
        }
    }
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

#[test]
fn corrupt_result_and_unclosed_init_surface_as_unknown_in_ledger() {
    let corrupt_cli = concat!(
        r#"{"type":"init","session_id":"usage-test","model":"gemini-3-pro","timestamp":"2026-11-16T00:00:00Z"}"#,
        "\n",
        r#"{"type":"result","status":"success","stats":{"input_tokens":200"#,
        "\n"
    );
    let unclosed_agy = concat!(
        r#"{"type":"system","subtype":"init","session_id":"usage-test"}"#,
        "\n",
        r#"{"event":"init","conversation_id":"agy-unclosed","init":{"model":"gemini-4-argon-high"}}"#,
        "\n"
    );
    let (_home, loc) = fixture(&[corrupt_cli, unclosed_agy]);
    let raw = usage::ledger(&loc, Some("usage-test")).unwrap();
    let rendered = usage::render(&raw);
    let ledger = serde_json::to_value(&raw).unwrap();

    let rows = ledger["gemini"].as_array().map(Vec::len);
    assert_eq!(
        rows,
        Some(2),
        "corrupt Gemini result and unclosed agy init emit explicit unknown rows instead of zero samples"
    );
    for (row, model) in ledger["gemini"]
        .as_array()
        .unwrap()
        .iter()
        .zip(["gemini-3-pro", "gemini-4-argon-high"])
    {
        assert_eq!(row["model"], model);
        assert_eq!(row["calls"], 1);
        for key in ["input", "cached_input", "output", "reasoning", "usd"] {
            assert!(row[key].is_null(), "{model} {key} must be unknown (null)");
        }
        assert_eq!(
            row["unknown"],
            serde_json::json!(["input", "cached_input", "output", "reasoning", "usd"])
        );
    }
    assert_eq!(
        ledger["totals"]["calls"], 2,
        "unknown Gemini calls still join run totals"
    );
    assert!(
        ledger["totals"]["usd"].is_null(),
        "corrupt Gemini calls keep total USD unknown"
    );
    assert_eq!(
        ledger["totals"]["unknown"],
        serde_json::json!(["input", "cache_read", "output"])
    );
    for model in ["gemini-3-pro", "gemini-4-argon-high"] {
        let row = agent_row(&ledger, model);
        assert_eq!(row["calls"], 1);
        assert!(row["usd"].is_null());
        assert_eq!(
            row["unknown"],
            serde_json::json!(["input", "cache_read", "output"])
        );
    }
    assert_eq!(
        raw.gemini_unreadable.len(),
        2,
        "both corrupt/unclosed Gemini logs are recorded in gemini_unreadable"
    );
    assert!(
        rendered.contains("Gemini usage log unreadable, usage unknown:"),
        "rendered report surfaces unreadable/corrupt Gemini logs: {rendered}"
    );
}

#[test]
fn corrupt_gemini_log_with_transcript_surfaces_unknown_and_skipped_lines() {
    let corrupt_cli = concat!(
        r#"{"type":"init","session_id":"usage-test","model":"gemini-3-pro","timestamp":"2026-11-16T00:00:00Z"}"#,
        "\n",
        r#"{"type":"result","status":"success","stats":{"input_tokens":200"#,
        "\n"
    );
    let (_home, loc) = fixture(&[corrupt_cli]);
    let cwd = "/tmp/project";
    let dir = loc.projects.join(usage::transcript_dir_name(cwd));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("usage-test.jsonl"),
        format!(
            "{}\n",
            serde_json::json!({
                "type": "assistant",
                "timestamp": "2026-11-16T00:00:00Z",
                "cwd": cwd,
                "message": {
                    "id": "call-1",
                    "model": "claude-opus-5-5",
                    "content": [],
                    "usage": { "input_tokens": 100, "output_tokens": 20 }
                }
            })
        ),
    )
    .unwrap();

    let raw = usage::ledger(&loc, Some("usage-test")).unwrap();
    assert_eq!(raw.source, "transcript");
    assert!(
        raw.skipped_lines >= 1,
        "corrupt Gemini JSON line increments skipped_lines even when transcript is preferred"
    );
    assert_eq!(
        raw.gemini_unreadable.len(),
        1,
        "corrupt Gemini log is listed in gemini_unreadable alongside a Claude transcript"
    );
    assert!(
        raw.totals.usd.is_none(),
        "corrupt Gemini log keeps total USD unknown despite priced Claude call"
    );
    assert_eq!(raw.gemini.len(), 1);
    assert_eq!(raw.gemini[0].model, "gemini-3-pro");
    assert!(raw.gemini[0].input.is_none());
}

#[test]
fn unreadable_archived_log_reaches_ledger_and_period_as_unknown() {
    let home = tempfile::tempdir().unwrap();
    let loc = Locations {
        home: home.path().into(),
        projects: home.path().join("projects"),
    };
    let logs = loc.home.join("logs");
    fs::create_dir(&logs).unwrap();
    fs::write(
        logs.join("20261116-000000-gemini-usage-test.jsonl.gz"),
        b"not-a-valid-gzip-archive",
    )
    .unwrap();

    let raw = usage::ledger(&loc, Some("usage-test"));
    assert!(
        raw.is_ok(),
        "unreadable archived log is discovered for its session instead of silently dropped: {raw:?}"
    );
    let raw = raw.unwrap();
    let rendered = usage::render(&raw);
    let ledger = serde_json::to_value(&raw).unwrap();
    assert_eq!(
        raw.gemini_unreadable.len(),
        1,
        "unreadable archived log reaches Ledger.gemini_unreadable through usage::ledger"
    );
    assert!(
        raw.gemini_unreadable[0].ends_with("20261116-000000-gemini-usage-test.jsonl"),
        "logical log path is reported: {:?}",
        raw.gemini_unreadable
    );
    assert!(
        raw.totals.usd.is_none(),
        "unreadable log keeps total USD unknown, never 0.0"
    );
    assert_eq!(
        ledger["totals"]["unknown"],
        serde_json::json!(["input", "cache_read", "output"])
    );
    assert!(
        rendered.contains("Gemini usage log unreadable, usage unknown:"),
        "rendered report names the unreadable archive: {rendered}"
    );

    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_eq!(
        period.runs.len(),
        1,
        "period includes runs whose log is unreadable"
    );
    assert_eq!(period.runs[0].ledger.gemini_unreadable.len(), 1);
    assert!(
        period.history[0].usd.is_none(),
        "period history keeps USD unknown for an unreadable log"
    );
}

#[test]
fn unhinted_archives_do_not_create_sessions_or_period_runs() {
    let (_home, loc) = fixture(&[]);
    let logs = loc.home.join("logs");
    for name in [
        "20261116-000000-claude-phantom",
        "20261116-000001-wish-gemini-in-session-name",
        "unidentified",
    ] {
        fs::write(logs.join(format!("{name}.jsonl.gz")), b"broken gzip").unwrap();
    }
    let sessions = usage::chronos_sessions(&loc.home).unwrap();
    assert!(
        sessions.is_empty(),
        "unhinted archives invented sessions: {sessions:?}"
    );
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert!(
        period.runs.is_empty() && period.history.is_empty(),
        "unhinted archives invented period usage"
    );
    assert_eq!(
        usage::ledger(&loc, None).unwrap_err().kind,
        "not_found",
        "an unidentifiable archive cannot select a latest run"
    );
}

#[test]
fn unhinted_archive_does_not_change_a_priced_claude_run() {
    let (_home, loc) = fixture(&[CLAUDE]);
    let known = usage::ledger(&loc, Some("usage-test")).unwrap().totals.usd;
    assert!(
        known.is_some_and(|usd| usd > 0.0),
        "the Claude fixture has a measured price"
    );
    fs::write(
        loc.home
            .join("logs/20261116-000000-wish-usage-test.jsonl.gz"),
        b"broken gzip",
    )
    .unwrap();

    let run = usage::ledger(&loc, Some("usage-test")).unwrap();
    assert!(
        run.gemini_unreadable.is_empty(),
        "a matching session suffix does not identify the archive as Gemini"
    );
    assert_eq!(
        run.totals.usd, known,
        "unattributed usage cannot overwrite the measured price"
    );
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_eq!(
        period.history[0].usd, known,
        "period history keeps the measured price"
    );
}

#[test]
fn generic_event_fields_do_not_identify_corrupt_claude_as_gemini() {
    let broken =
        r#"{"event":"result","conversation_id":"external","model":"claude-opus-5-5","usage":{"#;
    let (_home, loc) = fixture(&[broken]);
    assert!(
        usage::chronos_sessions(&loc.home).unwrap().is_empty(),
        "generic event fields invented a Gemini session"
    );
    assert!(
        usage::period(&loc, NOW_MS, 1).unwrap().history.is_empty(),
        "a truncated foreign event has no attributable usage"
    );
}

#[test]
fn session_metadata_needs_a_gemini_marker() {
    let complete = r#"{"sessionId":"foreign","startTime":"2026-11-16T00:00:00Z","messages":[{"type":"assistant","model":"claude-opus-5-5"}]}"#;
    let truncated =
        r#"{"sessionId":"foreign-partial","startTime":"2026-11-16T00:00:00Z","messages":["#;
    let gemini = r#"{"sessionId":"gemini-partial","messages":[{"type" : "gemini","tokens":{"#;
    let (_home, loc) = fixture(&[complete, truncated, gemini]);
    let sessions: Vec<_> = usage::chronos_sessions(&loc.home)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(
        sessions,
        ["gemini-partial"],
        "shared session metadata needs an explicit Gemini marker"
    );
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_eq!(period.history.len(), 1);
    assert_eq!(period.history[0].session, "gemini-partial");
    assert!(period.history[0].usd.is_none());
}

#[test]
fn named_agy_log_with_unparseable_contents_keeps_usage_unknown() {
    let (_home, loc) = fixture(&[]);
    fs::write(
        loc.home.join("logs/20261116-000000-agy-usage-test.jsonl"),
        b"{truncated",
    )
    .unwrap();
    let run = usage::ledger(&loc, Some("usage-test"));
    assert!(
        run.is_ok(),
        "the agy filename identifies its unreadable log: {run:?}"
    );
    let run = run.unwrap();
    assert_eq!(
        run.gemini_unreadable.len(),
        1,
        "invalid agy contents are recorded as unreadable"
    );
    assert!(
        run.totals.usd.is_none() && run.gemini.is_empty(),
        "an unreadable agy log supplies no price or model"
    );
    let period = usage::period(&loc, NOW_MS, 1).unwrap();
    assert_eq!(period.runs.len(), 1);
    assert!(period.history[0].usd.is_none());
}

#[test]
fn named_log_without_usage_evidence_keeps_cost_unknown() {
    let (_home, loc) = fixture(&[]);
    let path = loc.home.join("logs/20261116-000000-agy-usage-test.jsonl");
    for contents in ["", "{}", r#"{"conversation_id":"usage-test","usage":{}}"#] {
        fs::write(&path, contents).unwrap();
        let run = usage::ledger(&loc, Some("usage-test")).unwrap();
        assert!(
            run.totals.usd.is_none(),
            "a named log with no interpretable usage must keep cost unknown: {contents:?}"
        );
        assert_eq!(run.gemini_unreadable.len(), 1);
        let period = usage::period(&loc, NOW_MS, 1).unwrap();
        assert!(period.history[0].usd.is_none());
        assert_eq!(period.runs.len(), 1);
    }
    fs::write(&path, r#"{"sessionId":"usage-test","messages":[]}"#).unwrap();
    let empty_session = usage::ledger(&loc, Some("usage-test")).unwrap();
    assert!(empty_session.gemini_unreadable.is_empty());
    assert_eq!(
        empty_session.totals.usd,
        Some(0.0),
        "a complete empty session records no calls"
    );
}

#[test]
fn corrupt_gemini_log_without_init_still_surfaces_unknown() {
    let broken_agy_result = concat!(
        r#"{"type":"system","subtype":"init","session_id":"usage-test"}"#,
        "\n",
        r#"{"event":"result","result":{"model":"gemini-4-argon-high","usage":{"input_tokens":100"#,
        "\n"
    );
    let (_home, loc) = fixture(&[broken_agy_result]);
    let raw = usage::ledger(&loc, Some("usage-test")).unwrap();
    let ledger = serde_json::to_value(&raw).unwrap();
    assert_eq!(
        raw.gemini_unreadable.len(),
        1,
        "corrupt Gemini result line without init is still reported in gemini_unreadable"
    );
    assert!(
        raw.totals.usd.is_none(),
        "corrupt Gemini result line keeps total USD unknown"
    );
    assert_eq!(
        ledger["totals"]["unknown"],
        serde_json::json!(["input", "cache_read", "output"])
    );

    let broken_session_doc = r#"{"sessionId":"usage-test","startTime":"2026-11-16T00:00:00Z","messages":[{"type":"gemini","model":"gemini-2.5-flash","tokens":{"input":50"#;
    let (_home2, loc2) = fixture(&[broken_session_doc]);
    let raw2 = usage::ledger(&loc2, Some("usage-test"));
    assert!(
        raw2.is_ok(),
        "corrupt Gemini session document is discovered instead of skipped: {raw2:?}"
    );
    let raw2 = raw2.unwrap();
    assert_eq!(
        raw2.gemini_unreadable.len(),
        1,
        "corrupt Gemini session document is recorded in gemini_unreadable"
    );
    assert!(raw2.totals.usd.is_none());
}

#[test]
fn agy_single_document_is_discovered_by_ledger_and_chronos_sessions() {
    let single_doc = r#"{"conversation_id":"usage-test","model":"gemini-4-argon-high","timestamp":"2026-11-16T00:00:00Z","usage":{"input_tokens":7,"cache_read_tokens":2,"output_tokens":3,"thinking_tokens":1}}"#;
    let (_home, loc) = fixture(&[single_doc]);
    let sessions = usage::chronos_sessions(&loc.home).unwrap();
    assert!(
        sessions.contains("usage-test"),
        "chronos_sessions discovers Gemini/agy logs: {sessions:?}"
    );
    let raw = usage::ledger(&loc, Some("usage-test")).unwrap();
    assert_eq!(raw.gemini.len(), 1);
    assert_eq!(raw.gemini[0].model, "gemini-4-argon-high");
    assert_eq!(raw.gemini[0].input, Some(7));
}
