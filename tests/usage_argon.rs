use axiom::usage::{self, Locations};
use serde_json::{json, Value};
use std::{fs, process::Command};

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
    claude_log_by_model(calls.iter().map(|usage| ("claude-opus-5-5", usage)))
}

fn claude_log_by_model<'a>(calls: impl IntoIterator<Item = (&'a str, &'a Value)>) -> String {
    let mut lines = vec![CLAUDE.lines().next().unwrap().to_owned()];
    for (i, (model, usage)) in calls.into_iter().enumerate() {
        lines.push(
            json!({
                "type": "assistant", "timestamp": format!("2026-11-16T0{i}:00:00Z"),
                "message": {"id": i.to_string(), "model": model,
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

fn run_usage_cli(loc: &Locations, json: bool, assertion: &str) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_axiom"));
    command
        .args(["usage", "--session", "usage-test"])
        .current_dir(&loc.home)
        .env("AXIOM_HOME", &loc.home)
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .env("CLAUDE_CONFIG_DIR", &loc.home);
    if json {
        command.arg("--json");
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{assertion}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn usage_cli_json(loc: &Locations, assertion: &str) -> Value {
    serde_json::from_str(&run_usage_cli(loc, true, assertion)).unwrap()
}

fn assert_unknown_count(row: &Value, field: &str) {
    assert_eq!(row.get(field), Some(&Value::Null), "{field} must be null");
    assert!(
        row["unknown"]
            .as_array()
            .is_some_and(|list| list.contains(&json!(field))),
        "{field} must be listed in unknown: {row}"
    );
}

fn assert_unpriced_gap_rewrite(model: &str, pricing_field: Option<(&str, &str)>) {
    let priced_model = "claude-opus-5-5";
    let first = json!({"input_tokens": 1_000_000, "cache_read_input_tokens": 0,
                       "cache_creation_input_tokens": 0, "output_tokens": 0});
    let mut unpriced = json!({"input_tokens": 1, "cache_read_input_tokens": 0,
                              "cache_creation_input_tokens": 50_000, "output_tokens": 2});
    if let Some((field, value)) = pricing_field {
        unpriced[field] = json!(value);
    }
    let last = json!({"input_tokens": 0, "cache_read_input_tokens": 0,
                      "cache_creation_input_tokens": 100_000, "output_tokens": 0});
    let log = claude_log_by_model([(priced_model, &first), (model, &unpriced), (priced_model, &last)]);
    let (_home, loc) = fixture(&[&log]);
    let run = usage_cli_json(&loc, "an unpriced gap rewrite must return a usage report");
    for (label, row, rewrites, tokens) in [
        ("totals", &run["totals"], 2, 150_000),
        ("agent", agent_row(&run, model), 1, 50_000),
        ("instance", &run["instances"][0], 2, 150_000),
    ] {
        assert_eq!(
            row.get("gap_rewrite_usd"),
            Some(&Value::Null),
            "an unpriced gap rewrite must leave {label} gap_rewrite_usd null for {model} {pricing_field:?}"
        );
        assert_unknown_count(row, "gap_rewrite_usd");
        assert_eq!(row.get("usd"), Some(&Value::Null));
        assert_eq!(row["unpriced_calls"], 1);
        assert_eq!(row["gap_rewrites"], rewrites);
        assert_eq!(row["gap_rewrite_tokens"], tokens);
    }
    assert_eq!(run["totals"]["priced_usd"], 4.5);
    let priced = agent_row(&run, priced_model);
    assert_eq!(priced["usd"], 4.5);
    assert_eq!(priced["gap_rewrite_usd"], 0.5);
    assert!(
        run["warnings"].as_array().unwrap().iter().all(|warning| {
            warning["kind"] != "cache_rewrites_after_gap"
                || warning.get("usd") == Some(&Value::Null)
        }),
        "an unpriced rewrite must never appear in a warning with a numeric total"
    );
    let text = run_usage_cli(&loc, false, "unpriced gap rewrites must render");
    assert!(
        text.lines().any(|line| line.starts_with("Large cache writes after a gap")
            && line.contains("150,000 tokens, unknown cost")),
        "the CLI must retain the rewrite count and show its cost as unknown: {text}"
    );
}

#[test]
fn usage_cost_unknown_model_keeps_gap_rewrites_unpriced() {
    assert_unpriced_gap_rewrite("claude-future-model", None);
}

#[test]
fn usage_cost_unknown_service_tier_keeps_gap_rewrites_unpriced() {
    assert_unpriced_gap_rewrite("claude-sonnet-5-5", Some(("service_tier", "future-tier")));
}

#[test]
fn usage_cost_unpriced_fast_mode_keeps_gap_rewrites_unpriced() {
    assert_unpriced_gap_rewrite("claude-sonnet-5-5", Some(("speed", "fast")));
}

#[test]
fn usage_cost_subtotal_without_priced_calls_is_unknown() {
    let (_home, loc) = fixture(&[AGY]);
    let run = usage_cli_json(&loc, "unpriced Gemini calls must return a usage report");
    for row in [
        &run["totals"],
        agent_row(&run, "gemini-4-argon-high"),
        &run["instances"][0],
    ] {
        assert_eq!(
            row.get("priced_usd"),
            Some(&Value::Null),
            "a row with no priced calls must report a null priced_usd subtotal"
        );
        assert_eq!(row.get("usd"), Some(&Value::Null));
        assert_eq!(row["calls"], 1);
        assert_eq!(row["unpriced_calls"], 1);
        assert_eq!(row["input"], 16_250);
    }
    let period = serde_json::to_value(usage::period(&loc, NOW_MS, 1).unwrap()).unwrap();
    assert_eq!(
        period["history"][0].get("priced_usd"),
        Some(&Value::Null),
        "period history must retain the unknown subtotal"
    );
    let text = run_usage_cli(&loc, false, "unpriced Gemini calls must render");
    assert!(text.contains("have no known price"));
    assert!(
        !text.contains("$0.00"),
        "unpriced calls must not render as zero dollars: {text}"
    );
}

#[test]
fn usage_arithmetic_context_overflow_preserves_counts_and_long_prompt_pricing() {
    for (cached, write) in [(1, 0), (0, 1)] {
        let log = claude_log(&[json!({
            "input_tokens": u64::MAX, "cache_read_input_tokens": cached,
            "cache_creation_input_tokens": write, "output_tokens": 2
        })])
        .replace("claude-opus-5-5", "claude-haiku-5-5");
        let (_home, loc) = fixture(&[&log]);
        let run = usage_cli_json(&loc, "context overflow must return a usage report");
        for row in [
            &run["totals"],
            agent_row(&run, "claude-haiku-5-5"),
            &run["instances"][0],
        ] {
            assert_unknown_count(row, "peak_context");
            assert_eq!(row["unknown"], json!(["peak_context"]));
            assert_eq!(row["input"], u64::MAX);
            assert_eq!(row["cache_read"], cached);
            assert_eq!(row["cache_write"], write);
            assert_eq!(row["output"], 2);
            let expected = u64::MAX as f64 * 0.50 / 1e6;
            assert!((row["usd"].as_f64().unwrap() / expected - 1.0).abs() < 1e-12);
        }
        let text = run_usage_cli(&loc, false, "usage must render the unknown context");
        let total = text
            .lines()
            .find(|line| line.starts_with("total "))
            .unwrap();
        assert_eq!(total.split_whitespace().nth(8), Some("unknown"));
    }
}

#[test]
fn usage_arithmetic_web_search_overflow_keeps_other_totals() {
    let call = |count| {
        json!({
            "input_tokens": 1, "cache_read_input_tokens": 0,
            "cache_creation_input_tokens": 0, "output_tokens": 2,
            "server_tool_use": { "web_search_requests": count }
        })
    };
    let (_home, loc) = fixture(&[&claude_log(&[call(u64::MAX), call(0)])]);
    let boundary = usage_cli_json(&loc, "the exact web search boundary must be reported");
    assert_eq!(boundary["totals"]["web_searches"], u64::MAX);
    let log = claude_log(&[call(u64::MAX), call(1), call(0)]);
    let (_home, loc) = fixture(&[&log]);
    let run = usage_cli_json(&loc, "web search overflow must return a usage report");
    for row in [
        &run["totals"],
        agent_row(&run, "claude-opus-5-5"),
        &run["instances"][0],
    ] {
        assert_unknown_count(row, "web_searches");
        assert_eq!(row["unknown"], json!(["web_searches"]));
        assert_eq!(row["input"], 3);
        assert_eq!(row["output"], 6);
        assert!(row["usd"].as_f64().is_some_and(|usd| usd.is_finite()));
    }
}

fn codex_tool_log(reports: &[Value]) -> String {
    let mut lines = vec![CLAUDE.lines().next().unwrap().to_owned()];
    for (i, report) in reports.iter().enumerate() {
        let tool = format!("codex-{i}");
        lines.push(
            json!({
                "type": "assistant", "message": {
                    "id": format!("c{i}"), "model": "claude-opus-5-5",
                    "usage": {"input_tokens": 1, "output_tokens": 1},
                    "content": [{"type": "tool_use", "id": tool, "name": "mcp__codex_run"}]
                }
            })
            .to_string(),
        );
        lines.push(json!({
            "type": "user", "message": {
                "content": [{"type": "tool_result", "tool_use_id": tool, "content": report.to_string()}]
            }
        }).to_string());
    }
    lines.join("\n")
}

#[test]
fn usage_arithmetic_codex_tool_totals_check_each_count() {
    let fields = [
        ("inputTokens", "input"),
        ("cachedInputTokens", "cached_input"),
        ("outputTokens", "output"),
        ("reasoningOutputTokens", "reasoning_output"),
        ("totalTokens", "total"),
    ];
    for (key, field) in fields {
        let mut large = json!({"inputTokens": 1, "cachedInputTokens": 1, "outputTokens": 1,
                               "reasoningOutputTokens": 1, "totalTokens": 1});
        let small = large.clone();
        large[key] = json!(u64::MAX);
        let log = codex_tool_log(&[
            json!({"model": "overflow", "usage": large}),
            json!({"model": "overflow", "usage": small}),
            json!({"model": "boundary", "usage": large}),
        ]);
        let (_home, loc) = fixture(&[&log]);
        let run = usage_cli_json(&loc, "Codex count overflow must return a usage report");
        let row = &run["codex"][1];
        assert_eq!(row["model"], "overflow");
        assert_unknown_count(row, field);
        assert_eq!(row["unknown"], json!([field]));
        for (_, other) in fields {
            if other != field {
                assert_eq!(row[other], 2, "{other} stays exact");
            }
        }
        assert_eq!(run["codex"][0]["model"], "boundary");
        assert_eq!(run["codex"][0][field], u64::MAX);
        let text = run_usage_cli(&loc, false, "usage must render the Codex rows");
        if field != "total" {
            assert!(text
                .lines()
                .any(|line| line.contains("overflow:") && line.contains("unknown")));
        }
    }
}

#[test]
fn usage_arithmetic_inconsistent_cache_tiers_are_unknown() {
    let log = claude_log(&[
        json!({"input_tokens": 1, "cache_read_input_tokens": 0,
               "cache_creation_input_tokens": 0, "output_tokens": 1}),
        json!({"input_tokens": 1, "cache_read_input_tokens": 0,
               "cache_creation_input_tokens": 50_000, "output_tokens": 1,
               "cache_creation": {"ephemeral_1h_input_tokens": 50_001}}),
    ]);
    let (_home, loc) = fixture(&[&log]);
    let run = usage_cli_json(&loc, "inconsistent cache tiers must return a usage report");
    for row in [
        &run["totals"],
        agent_row(&run, "claude-opus-5-5"),
        &run["instances"][0],
    ] {
        assert_unknown_count(row, "cache_write_5m");
        assert_unknown_count(row, "gap_rewrite_usd");
        assert_eq!(row["cache_write"], 50_000);
        assert_eq!(row["cache_write_1h"], 50_001);
        assert_eq!(row["gap_rewrite_tokens"], 50_000);
        assert_eq!(row["input"], 2);
        assert!(row["usd"].is_null());
    }
}

#[test]
fn usage_arithmetic_cache_rewrite_overflow_reaches_rendered_report() {
    let call = |write| {
        json!({"input_tokens": 0, "cache_read_input_tokens": 0,
                              "cache_creation_input_tokens": write, "output_tokens": 1})
    };
    let log = claude_log(&[call(0), call(u64::MAX), call(50_000)]);
    let (_home, loc) = fixture(&[&log]);
    let text = run_usage_cli(
        &loc,
        false,
        "cache rewrite overflow must return a usage report",
    );
    let total = text
        .lines()
        .find(|line| line.starts_with("total "))
        .unwrap();
    assert_eq!(
        total.split_whitespace().nth(3),
        Some("unknown"),
        "text must print the overflowing cache-write total as unknown"
    );
    assert!(text
        .lines()
        .any(|line| line.starts_with("Large cache writes after a gap")
            && line.contains("unknown tokens")));
    let run = usage_cli_json(&loc, "cache rewrite overflow must return JSON");
    assert_unknown_count(&run["totals"], "gap_rewrite_tokens");
    assert_eq!(run["totals"]["gap_rewrites"], 2);
    assert!(
        run["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|warning| warning["kind"] != "cache_rewrites_after_gap"
                || warning.get("tokens") == Some(&Value::Null)),
        "cache rewrite warnings must never repeat an overflowing count as exact"
    );
}

fn laya_log(loc: &Locations, records: &[Value]) {
    let dir = loc.home.join("laya");
    fs::create_dir(&dir).unwrap();
    let mut contents = String::new();
    for (i, record) in records.iter().enumerate() {
        let mut event = record.clone();
        event["id"] = json!(format!("event-{i}"));
        event["ts_ms"] = json!(1);
        event["kind"] = json!("inference");
        event["backend"] = json!("cpu");
        contents.push_str(&event.to_string());
        contents.push('\n');
    }
    fs::write(dir.join("usage.jsonl"), contents).unwrap();
}

#[test]
fn usage_arithmetic_laya_token_overflow_keeps_the_report() {
    let (_home, loc) = fixture(&[CLAUDE]);
    laya_log(
        &loc,
        &[
            json!({"model_version":"overflow", "tokens":u64::MAX, "gpu_hours":1.0, "compute_units":2.0}),
            json!({"model_version":"overflow", "tokens":1, "gpu_hours":2.0, "compute_units":3.0}),
            json!({"model_version":"boundary", "tokens":u64::MAX}),
        ],
    );
    let run = usage_cli_json(&loc, "Laya token overflow must return a usage report");
    let models = run["laya"]["models"].as_array();
    assert_eq!(
        models.map(Vec::len),
        Some(2),
        "Laya token overflow must retain the model summaries"
    );
    assert_eq!(models.unwrap()[0]["tokens"], u64::MAX);
    let row = &models.unwrap()[1];
    assert_unknown_count(row, "tokens");
    assert_eq!(row["tokens_unknown"], 0);
    assert_eq!(row["gpu_hours"], 3.0);
    assert_eq!(row["compute_units"], 5.0);
    let text = run_usage_cli(&loc, false, "usage must render the Laya token summary");
    assert!(text.contains("overflow: tokens unknown, GPU hours 3, compute units 5"));
}

#[test]
fn usage_arithmetic_laya_measurement_overflow_is_unknown_in_text_and_json() {
    for field in ["gpu_hours", "compute_units"] {
        let (_home, loc) = fixture(&[CLAUDE]);
        let mut event =
            json!({"model_version":"overflow", "tokens":2, "gpu_hours":1.0, "compute_units":2.0});
        event[field] = json!(1.0e308);
        laya_log(&loc, &[event.clone(), event]);
        let text = run_usage_cli(&loc, false, "usage must render Laya measurements");
        let fragment = if field == "gpu_hours" {
            "GPU hours unknown"
        } else {
            "compute units unknown"
        };
        assert!(
            text.contains(fragment),
            "Laya measurement overflow must be labelled unknown"
        );
        let run = usage_cli_json(&loc, "usage must return Laya measurements in JSON");
        let row = &run["laya"]["models"][0];
        assert_unknown_count(row, field);
        assert_eq!(row["tokens"], 4);
        assert_eq!(row["unknown"], json!([field]));
    }
}

include!("usage_argon/records.rs");
