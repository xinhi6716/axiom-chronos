fn extension_records(ext: &usage::extensions::ExtRecord) -> Vec<usage::extensions::ExtRecord> {
    use usage::extensions::{append, read, ExtRecord};
    let home = tempfile::tempdir().unwrap();
    let record = ExtRecord {
        module: Some("module".into()),
        provider: "codex".into(),
        ..ext.clone()
    };
    append(home.path(), &record).unwrap();
    append(home.path(), &record).unwrap();
    let (records, skipped) = read(home.path()).unwrap();
    assert_eq!((records.len(), skipped), (2, 0));
    records
}

#[test]
fn extension_ledger_preserves_missing_counters_in_a_mixed_group() {
    use usage::extensions::{self, ExtRecord, Tier};
    use std::io::Write as _;

    let home = tempfile::tempdir().unwrap();
    extensions::append(
        home.path(),
        &ExtRecord {
            module: Some("module".into()),
            project: Some("project".into()),
            provider: "codex".into(),
            input_tokens: 10,
            cached_input_tokens: 0,
            output_tokens: 5,
            usd: Some(0.5),
            ..Default::default()
        },
    )
    .unwrap();

    fs::OpenOptions::new()
        .append(true)
        .open(extensions::path(home.path()))
        .unwrap()
        .write_all(concat!(
            r#"{"provider":"codex","module":"module","project":"project","tier":"extreme","turn":"missing","output_tokens":6,"cached_input_tokens":0}"#,
            "\n",
        ).as_bytes())
        .unwrap();

    let (records, skipped) = extensions::read(home.path()).unwrap();
    assert_eq!((records.len(), skipped), (2, 0));
    for totals in [
        extensions::total(&records),
        extensions::by_module(&records).remove("module").unwrap(),
        extensions::by_project(&records).remove("project").unwrap(),
    ] {
        let row = serde_json::to_value(&totals).unwrap();
        assert_eq!(
            row.get("input_tokens"),
            Some(&Value::Null),
            "L21: a missing turn input must make only that counter unknown"
        );
        assert_eq!(row["cached_input_tokens"], 0);
        assert_eq!(row["output_tokens"], 11);
        assert_eq!(row.get("usd"), Some(&Value::Null));
        assert_eq!(row["priced_usd"], 0.5);
        assert_eq!(row["unpriced_records"], 1);
        assert_eq!(row["unknown"], json!(["input_tokens"]));
    }
    let tiers = extensions::by_tier(&records);
    let extreme = serde_json::to_value(&tiers[&Tier::Extreme]).unwrap();
    assert_eq!(extreme.get("input_tokens"), Some(&Value::Null));
    assert_eq!(extreme["output_tokens"], 6);
}

#[test]
fn extension_ledger_round_trips_null_and_out_of_range_counters() {
    use usage::extensions;

    let home = tempfile::tempdir().unwrap();
    let path = extensions::path(home.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        concat!(
            r#"{"provider":"codex","tier":"extreme","turn":"overflow","input_tokens":18446744073709551616,"cached_input_tokens":null,"output_tokens":7}"#,
            "\n",
        ),
    )
    .unwrap();
    let (records, skipped) = extensions::read(home.path()).unwrap();
    assert_eq!(
        (records.len(), skipped),
        (1, 0),
        "L21: a bad counter must not discard the other measurements in its receipt"
    );

    let copy = tempfile::tempdir().unwrap();
    extensions::append(copy.path(), &records[0]).unwrap();
    let raw: Value =
        serde_json::from_slice(&fs::read(extensions::path(copy.path())).unwrap()).unwrap();
    assert_eq!(raw.get("input_tokens"), Some(&Value::Null));
    assert_eq!(raw.get("cached_input_tokens"), Some(&Value::Null));
    assert_eq!(raw["output_tokens"], 7);
    let (round_trip, skipped) = extensions::read(copy.path()).unwrap();
    assert_eq!((round_trip.len(), skipped), (1, 0));
    let row = serde_json::to_value(extensions::total(&round_trip)).unwrap();
    assert_eq!(row["unknown"], json!(["cached_input_tokens", "input_tokens"]));
    assert_eq!(row["output_tokens"], 7);
    assert_eq!(row.get("usd"), Some(&Value::Null));
}

fn extension_ledger_fixture(rows: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let path = usage::extensions::path(home.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, rows).unwrap();
    home
}

fn module_extension_usage(home: &std::path::Path) -> Value {
    use axiom::workshop::{
        api::Api,
        host::{ModuleCtx, RequestHandler},
        services::{FakeBackend, FakeRouter, FakeSlots, NoNetwork, Services},
        DataDirs, Grants, Manifest, Panel,
    };
    use std::sync::{atomic::AtomicBool, Arc};

    let backend = Arc::new(FakeBackend::default());
    let api = Api::new(Services {
        engine_home: home.into(),
        slots: Arc::new(FakeSlots::default()),
        claude: backend.clone(),
        codex: backend,
        router: Arc::new(FakeRouter::default()),
        network: Arc::new(NoNetwork),
    });
    let manifest = Manifest {
        name: "module".into(),
        version: "1".into(),
        entry: vec!["fake".into()],
        permissions: Vec::new(),
        max_parallel: 1,
        panel: Panel { title: "Test".into(), description: "Ledger test".into() },
    };
    let ctx = ModuleCtx {
        name: manifest.name.clone(),
        dirs: DataDirs::new(home, &manifest.name),
        grants: Grants::from_manifest(&manifest).unwrap(),
        manifest,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let reply = api.handle(&ctx, json!({"v":1,"id":1,"method":"usage.get","params":{}}));
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"].clone()
}

#[test]
fn extension_ledger_keeps_valid_meters_beside_unrepresentable_numbers() {
    let home = extension_ledger_fixture(concat!(
        r#"{"provider":"codex","module":"module","input_tokens":1e309,"cached_input_tokens":0,"output_tokens":7,"gpu_seconds":-1e309,"compute_units":4.5,"usd":2.5}"#, "\r\n",
        r#"{"provider":"codex","module":"module","output_tokens":2,"usd":1e1000}"#, "\n",
        r#"{"provider":"codex","module":"module","input_tokens":1e+,"output_tokens":99}"#, "\n",
    ));
    let row = module_extension_usage(home.path());
    assert_eq!(
        row["records"], 2,
        "L21: exponent overflow must keep its receipt and malformed JSON must still be skipped"
    );
    assert_eq!(row["output_tokens"], 9);
    assert_eq!(row["cached_input_tokens"], 0);
    assert_eq!(row["compute_units"], 4.5);
    for field in ["input_tokens", "gpu_seconds", "usd"] {
        assert_eq!(row.get(field), Some(&Value::Null), "{field}");
    }
    assert_eq!(row["priced_usd"], 2.5);
    assert_eq!(usage::extensions::read(home.path()).unwrap().1, 1);
}

#[test]
fn extension_ledger_keeps_duplicate_meters_unknown() {
    let home = extension_ledger_fixture(concat!(
        r#"{"provider":"codex","module":"module","input_tokens":null,"input_\u0074okens":0,"cached_input_tokens":0,"output_tokens":7,"gpu_seconds":3,"gpu_seconds":3,"usd":2.5,"usd":0,"other":{"output_tokens":5,"output_tokens":6}}"#, "\n",
    ));
    let row = module_extension_usage(home.path());
    assert_eq!(
        row.get("input_tokens"), Some(&Value::Null),
        "L21: a repeated meter must not turn unknown input into measured zero"
    );
    assert_eq!(row["records"], 1);
    assert_eq!(row["cached_input_tokens"], 0);
    assert_eq!(row["output_tokens"], 7);
    assert_eq!(row.get("gpu_seconds"), Some(&Value::Null));
    assert_eq!(row.get("usd"), Some(&Value::Null));
}

#[test]
fn extension_ledger_preserves_the_first_append_after_an_unterminated_tail() {
    use usage::extensions::{self, ExtRecord};

    let prefix = "{\"provider\":\"codex\",\"module\":\"module\",\"output_tokens\":3}\r\n";
    let complete = r#"{"provider":"codex","module":"module","output_tokens":5}"#;
    let partial = r#"{"provider":"codex","module":"module","output_tokens":"#;
    for (tail, prior_output, prior_rows, skipped) in [(partial, 3, 1, 1), (complete, 8, 2, 0)] {
        let before = format!("{prefix}{tail}");
        let home = extension_ledger_fixture(&before);
        for output_tokens in [7, 11] {
            extensions::append(
                home.path(),
                &ExtRecord {
                    provider: "codex".into(),
                    module: Some("module".into()),
                    output_tokens,
                    ..ExtRecord::default()
                },
            )
            .unwrap();
        }
        let row = module_extension_usage(home.path());
        assert_eq!(
            row["output_tokens"], prior_output + 18,
            "L21: restarting after an unterminated tail must keep the first new receipt"
        );
        assert_eq!(row["records"], prior_rows + 2);
        assert_eq!(extensions::read(home.path()).unwrap().1, skipped);
        assert!(fs::read(extensions::path(home.path())).unwrap().starts_with(before.as_bytes()));
    }
}

#[test]
fn usage_cost_extension_totals_keep_unpriced_records_unknown() {
    use usage::extensions::{self, ExtRecord, Tier};
    use usage::price::CodexUsage;

    let usd = extensions::codex_usd("gpt-6.1-sol", Tier::Extreme, &CodexUsage::default());
    let mut records = extension_records(&ExtRecord {
        tier: Tier::Extreme,
        input_tokens: 3,
        usd,
        ..ExtRecord::default()
    });
    let unpriced = serde_json::to_value(&extensions::by_module(&records)["module"]).unwrap();
    assert_eq!(
        unpriced.get("priced_usd"),
        Some(&Value::Null),
        "extension rows without priced records must report a null priced_usd subtotal"
    );
    assert_eq!(unpriced.get("usd"), Some(&Value::Null));
    assert_eq!(unpriced["input_tokens"], 6);
    assert_eq!(unpriced["unpriced_records"], 2);

    records[0].usd = Some(0.0);
    let mixed = serde_json::to_value(extensions::total(&records)).unwrap();
    assert_eq!(mixed.get("usd"), Some(&Value::Null));
    assert_eq!(mixed["priced_usd"], 0.0, "an explicitly recorded zero is known");
    assert_eq!(mixed["unpriced_records"], 1);
    let priced = serde_json::to_value(extensions::total(&records[..1])).unwrap();
    assert_eq!(priced["usd"], 0.0);
}

#[test]
fn usage_arithmetic_extension_token_overflow_is_field_local() {
    use usage::extensions::{self, ExtRecord};
    for field in ["input_tokens", "cached_input_tokens", "output_tokens"] {
        let mut counts = json!({"input_tokens": 4, "cached_input_tokens": 5, "output_tokens": 6});
        counts[field] = json!(u64::MAX);
        counts["provider"] = json!("codex");
        let records = extension_records(&serde_json::from_value::<ExtRecord>(counts).unwrap());
        let result = std::panic::catch_unwind(|| extensions::by_module(&records));
        assert!(
            result.is_ok(),
            "extension token overflow must return grouped totals"
        );
        let row = serde_json::to_value(&result.unwrap()["module"]).unwrap();
        assert_unknown_count(&row, field);
        assert_eq!(row["unknown"], json!([field]));
        for (other, total) in [
            ("input_tokens", 8),
            ("cached_input_tokens", 10),
            ("output_tokens", 12),
        ] {
            if field != other {
                assert_eq!(row[other], total);
            }
        }
    }
}

#[test]
fn usage_arithmetic_extension_measurement_overflow_keeps_finite_totals() {
    use usage::extensions::{self, ExtRecord};
    for (field, key) in [
        ("gpu_seconds", "gpu_seconds"),
        ("compute_units", "compute_units"),
        ("usd", "priced_usd"),
    ] {
        let mut record = json!({"provider":"codex", "input_tokens": 3,
                                "gpu_seconds": 1.0, "compute_units": 2.0, "usd": 0.5});
        record[field] = json!(1.0e308);
        let records = extension_records(&serde_json::from_value::<ExtRecord>(record).unwrap());
        let row = serde_json::to_value(&extensions::by_module(&records)["module"]).unwrap();
        assert_unknown_count(&row, key);
        assert_eq!(row["unknown"], json!([key]));
        assert_eq!(row["input_tokens"], 6);
        for (other, total) in [
            ("gpu_seconds", 2.0),
            ("compute_units", 4.0),
            ("priced_usd", 1.0),
        ] {
            if key != other {
                assert_eq!(row[other], total);
            }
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
