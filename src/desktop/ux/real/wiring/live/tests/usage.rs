use super::*;

fn log_with(dir: &Path, session: &str, name: &str, events: &[Value]) {
    let text: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(&dir.join("logs").join(name), &text);
    let _ = session;
}

#[test]
fn summary_splits_cache_and_preserves_missing_and_zero() {
    let dir = tempfile::tempdir().unwrap();
    goal_file(dir.path(), "s1", base_goal("done"));
    log_with(
        dir.path(),
        "s1",
        "20261109-100000-wish.jsonl",
        &[
            json!({"type":"system","subtype":"init","session_id":"s1"}),
            json!({"type":"result","modelUsage":{
                "complete":{"inputTokens":0,"cacheReadInputTokens":3,"cacheCreationInputTokens":4,"outputTokens":5},
                "partial":{"inputTokens":0,"cacheReadInputTokens":0,"outputTokens":0}
            }}),
        ],
    );
    let run = map_one(dir.path(), None, SystemTime::now());
    let m = |name: &str| {
        run.usage
            .models
            .iter()
            .find(|m| m.model.as_ref() == name)
            .unwrap()
    };
    assert_eq!(
        (
            m("complete").input,
            m("complete").cached,
            m("complete").cache_write,
            m("complete").total
        ),
        (Some(0), Some(3), Some(4), Some(12))
    );
    assert_eq!(
        (
            m("partial").input,
            m("partial").cache_write,
            m("partial").total
        ),
        (Some(0), None, None)
    );
}

fn codex_events(session: &str, model: &str, input: u64, cached: u64, output: u64) -> Vec<Value> {
    vec![
        json!({"type":"system","subtype":"init","session_id":session,"cwd":"E:/project"}),
        json!({"type":"assistant","message":{"id":"a","model":"claude-sonnet-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":30,"cache_creation_input_tokens":20,"output_tokens":40},"content":[{"type":"tool_use","id":"c","name":"mcp__plugin_chronos_bridge__codex_run","input":{}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c","content":json!({"status":"completed","model":model,"usage":{"inputTokens":input,"cachedInputTokens":cached,"outputTokens":output,"reasoningOutputTokens":output/2,"totalTokens":input+output}}).to_string()}]}}),
    ]
}

#[test]
fn valid_codex_log_cannot_mask_a_contradictory_log_for_the_same_model() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    let model = "gpt-6.1-terra";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let mut valid = codex_events(session, model, 100, 10, 21);
    valid[1]["message"]["id"] = json!("next");
    valid[1]["message"]["content"][0]["id"] = json!("next-tool");
    valid[2]["message"]["content"][0]["tool_use_id"] = json!("next-tool");
    let contradictory = codex_events(session, model, 5, 7, 11);
    log_with(&home, session, "20261109-100000-wish.jsonl", &contradictory);
    log_with(&home, session, "20261109-110000-wish.jsonl", &valid);
    let contents: String = contradictory
        .iter()
        .chain(&valid)
        .map(|e| format!("{e}\n"))
        .collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let mut wish = Poller::new(&home).poll().wishes.remove(0);
    assert_eq!(wish.runs.len(), 2);
    assert!(wish
        .runs
        .iter()
        .all(|run| run.scan.as_ref().is_some_and(|scan| scan.complete)));
    for fallback in [false, true] {
        if fallback {
            wish.runs[0].scan.as_mut().unwrap().complete = false;
        }
        let usage = usage_of(&wish, Some(&ledger));
        let row = usage
            .models
            .iter()
            .find(|row| row.model.as_ref() == model)
            .unwrap();
        assert_eq!(
            (row.input, row.cached, row.output, row.usd, usage.total_usd),
            (None, Some(17), Some(32), None, None),
            "a second log cannot repair contradictory Codex counts (ledger fallback: {fallback})"
        );
        assert!(
            usage
                .roles
                .iter()
                .all(|row| !row.role.starts_with("codex ")),
            "the contradictory Codex counts cannot produce a complete role row"
        );
    }
}

#[test]
fn ledger_fallback_does_not_display_an_overflowed_context_peak() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let log = json!({"type":"assistant","message":{"id":"a","model":"claude-sonnet-5-5","usage":{"input_tokens":u64::MAX,"cache_read_input_tokens":1,"cache_creation_input_tokens":0,"output_tokens":0},"content":[]}});
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &format!("{log}\n"),
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    assert!(ledger
        .instances
        .iter()
        .any(|instance| instance.tally.overflowed.contains("peak_context")));
    let wish = Poller::new(&home).poll().wishes.remove(0);
    assert!(
        usage_of(&wish, Some(&ledger)).contexts.is_empty(),
        "an overflowed ledger peak cannot appear as a measured high-water mark"
    );
}

#[test]
fn unnamed_codex_run_without_usage_keeps_the_run_price_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let mut events = codex_events(session, "unused", 0, 0, 0);
    events[2]["message"]["content"][0]["content"] =
        json!({"status":"completed"}).to_string().into();
    let contents: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    assert_eq!(ledger.codex_runs_without_usage, 1);
    assert!(ledger.codex.is_empty() && ledger.codex_missing_models.is_empty());
    assert!(ledger.totals.usd.is_some_and(|usd| usd > 0.0));
    let wish = Poller::new(&home).poll().wishes.remove(0);
    assert_eq!(
        usage_of(&wish, Some(&ledger)).total_usd,
        None,
        "the Claude subtotal cannot stand in for a run with unattributed Codex usage"
    );
}

#[test]
fn actual_ledger_splits_claude_and_prices_codex_once() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let events = codex_events(session, "gpt-6.1-terra", 1_000_000, 400_000, 200_000);
    let contents: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let wish = Poller::new(&home).poll().wishes.remove(0);
    let usage = usage_of(&wish, Some(&ledger));
    let claude = usage
        .models
        .iter()
        .find(|m| m.model.as_ref() == "claude-sonnet-5-5")
        .unwrap();
    assert_eq!(
        (
            claude.input,
            claude.cached,
            claude.cache_write,
            claude.output,
            claude.total
        ),
        (Some(10), Some(30), Some(20), Some(40), Some(100))
    );
    let codex = usage
        .models
        .iter()
        .find(|m| m.model.as_ref() == "gpt-6.1-terra")
        .unwrap();
    assert_eq!(
        (
            codex.input,
            codex.cached,
            codex.cache_write,
            codex.output,
            codex.total
        ),
        (
            Some(600_000),
            Some(400_000),
            None,
            Some(200_000),
            Some(1_200_000)
        )
    );
    assert!((codex.usd.unwrap() - 1.62).abs() < 1e-9);
    let role = usage
        .roles
        .iter()
        .find(|r| r.role.as_ref() == "codex gpt-6.1-terra")
        .unwrap();
    assert_eq!(role.usd, codex.usd);
    assert!((usage.total_usd.unwrap() - ledger.totals.usd.unwrap() - 1.62).abs() < 1e-9);
}

#[test]
fn full_terra_model_and_role_have_equal_nonzero_cost() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let contents: String = codex_events(session, "gpt-6.1-terra", 1_000_000, 400_000, 200_000)
        .iter()
        .map(|e| format!("{e}\n"))
        .collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let wish = Poller::new(&home).poll().wishes.remove(0);
    let usage = usage_of(&wish, Some(&ledger));
    let model = usage
        .models
        .iter()
        .find(|m| m.model.as_ref() == "gpt-6.1-terra")
        .unwrap()
        .usd
        .unwrap();
    let role = usage
        .roles
        .iter()
        .find(|r| r.role.as_ref() == "codex gpt-6.1-terra")
        .unwrap()
        .usd
        .unwrap();
    assert!(model > 0.0 && role > 0.0);
    assert_eq!(model, role);
}

#[test]
fn inconsistent_codex_cache_preserves_known_fields_without_inventing_role_usage() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let contents: String = codex_events(session, "gpt-6.1-terra", 5, 7, 11)
        .iter()
        .map(|event| format!("{event}\n"))
        .collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let wish = Poller::new(&home).poll().wishes.remove(0);
    let usage = usage_of(&wish, Some(&ledger));
    let model = usage
        .models
        .iter()
        .find(|row| row.model.as_ref() == "gpt-6.1-terra")
        .unwrap();
    assert_eq!(
        (model.input, model.cached, model.output, model.usd),
        (None, Some(7), Some(11), None)
    );
    assert!(
        usage
            .roles
            .iter()
            .all(|row| row.role.as_ref() != "codex gpt-6.1-terra")
            && usage.total_usd.is_none(),
        "contradictory cache counts cannot produce a complete role row or run price: {usage:?}"
    );
}

#[test]
fn ledger_distinguishes_missing_claude_fields_from_zero() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let events = [
        json!({"type":"assistant","message":{"id":"a","model":"claude-sonnet-5-5","usage":{"input_tokens":0,"cache_read_input_tokens":3,"output_tokens":4},"content":[]}}),
    ];
    let contents: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let wish = Poller::new(&home).poll().wishes.remove(0);
    let rows = claude_models(&wish, Some(&ledger));
    let model = rows
        .iter()
        .find(|m| m.model.as_ref() == "claude-sonnet-5-5")
        .unwrap();
    assert_eq!(
        (
            model.input,
            model.cached,
            model.cache_write,
            model.output,
            model.total
        ),
        (Some(0), Some(3), None, Some(4), None)
    );
    assert!(
        usage_of(&wish, Some(&ledger)).roles.is_empty(),
        "a Claude role with a missing cache count cannot be presented as complete"
    );
}

#[test]
fn actual_scans_sum_models_across_runs_and_keep_unknown_unpriced() {
    let dir = tempfile::tempdir().unwrap();
    goal_file(dir.path(), "s1", base_goal("active"));
    log_with(
        dir.path(),
        "s1",
        "20261109-100000-wish.jsonl",
        &codex_events("s1", "gpt-6.1-terra", 100, 40, 20),
    );
    let mut second = codex_events("s1", "gpt-6.1-terra", 200, 50, 30);
    let mut unknown = codex_events("s1", "gpt-unpriced", 10, 2, 4);
    second.append(&mut unknown);
    log_with(dir.path(), "s1", "20261109-110000-wish.jsonl", &second);
    let wish = Poller::new(dir.path()).poll().wishes.remove(0);
    assert_eq!(wish.runs.len(), 2);
    assert!(wish
        .runs
        .iter()
        .all(|r| r.scan.as_ref().is_some_and(|s| s.complete)));
    let rows = usage_of(&wish, None).models;
    let priced = rows
        .iter()
        .find(|m| m.model.as_ref() == "gpt-6.1-terra")
        .unwrap();
    assert_eq!(
        (priced.input, priced.cached, priced.output, priced.total),
        (Some(210), Some(90), Some(50), Some(350))
    );
    let unknown = rows
        .iter()
        .find(|m| m.model.as_ref() == "gpt-unpriced")
        .unwrap();
    assert_eq!(unknown.usd, None);
    assert_eq!(
        Usage {
            models: rows,
            ..Default::default()
        }
        .unpriced(),
        vec![SharedString::from("gpt-unpriced")]
    );
}

#[test]
fn codex_missing_fields_and_zero_survive_scan_and_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let mut events = codex_events(session, "gpt-6.1-terra", 0, 0, 0);
    let report = json!({"status":"completed","model":"gpt-6.1-terra","usage":{"inputTokens":0,"outputTokens":0}});
    events[2]["message"]["content"][0]["content"] = report.to_string().into();
    let contents: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(
        &home.join("logs").join("20261109-100000-wish.jsonl"),
        &contents,
    );
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let wish = Poller::new(&home).poll().wishes.remove(0);
    for rows in [
        usage_of(&wish, None).models,
        usage_of(&wish, Some(&ledger)).models,
    ] {
        let model = rows
            .iter()
            .find(|m| m.model.as_ref() == "gpt-6.1-terra")
            .unwrap();
        assert_eq!(
            (
                model.input,
                model.cached,
                model.output,
                model.total,
                model.usd
            ),
            (None, None, Some(0), Some(0), None)
        );
    }
    let usage = usage_of(&wish, Some(&ledger));
    assert!(!usage
        .unpriced()
        .iter()
        .any(|m| m.as_ref() == "gpt-6.1-terra"));
    assert!(usage
        .incomplete()
        .iter()
        .any(|m| m.as_ref() == "gpt-6.1-terra"));
    assert!(
        usage
            .roles
            .iter()
            .all(|r| r.role.as_ref() != "codex gpt-6.1-terra"),
        "missing Codex counts cannot be presented as reported role counts"
    );
    // Force the ledger path rather than the complete scan path.
    let mut incomplete = wish.clone();
    incomplete.runs[0].scan.as_mut().unwrap().complete = false;
    let rows = usage_of(&incomplete, Some(&ledger)).models;
    let model = rows
        .iter()
        .find(|m| m.model.as_ref() == "gpt-6.1-terra")
        .unwrap();
    assert_eq!(
        (
            model.input,
            model.cached,
            model.output,
            model.total,
            model.usd
        ),
        (None, None, Some(0), Some(0), None)
    );
}

#[test]
fn full_zero_codex_usage_prices_model_and_role_at_zero() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let events = codex_events(session, "gpt-6.1-terra", 0, 0, 0);
    let contents: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let wish = Poller::new(&home).poll().wishes.remove(0);
    let usage = usage_of(&wish, Some(&ledger));
    assert_eq!(
        usage
            .models
            .iter()
            .find(|m| m.model.as_ref() == "gpt-6.1-terra")
            .unwrap()
            .usd,
        Some(0.0)
    );
    assert_eq!(
        usage
            .roles
            .iter()
            .find(|r| r.role.as_ref() == "codex gpt-6.1-terra")
            .unwrap()
            .usd,
        Some(0.0)
    );
}

#[test]
fn codex_model_without_usage_is_retained_on_scan_and_ledger_paths() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let projects = dir.path().join("projects");
    let session = "11111111-2222-3333-4444-555555555555";
    goal_file(
        &home,
        session,
        json!({"wish":"w","status":"active","cwd":"E:/project"}),
    );
    let mut events = codex_events(session, "gpt-6.1-terra", 0, 0, 0);
    events[2]["message"]["content"][0]["content"] =
        json!({"model":"gpt-6.1-terra"}).to_string().into();
    let contents: String = events.iter().map(|e| format!("{e}\n")).collect();
    write(
        &home.join("logs").join("20261109-100000-wish.jsonl"),
        &contents,
    );
    write(
        &projects.join("E--project").join(format!("{session}.jsonl")),
        &contents,
    );
    let ledger = crate::usage::ledger(
        &crate::usage::Locations {
            home: home.clone(),
            projects,
        },
        Some(session),
    )
    .unwrap();
    let mut wish = Poller::new(&home).poll().wishes.remove(0);
    let rows = usage_of(&wish, None).models;
    let model = rows
        .iter()
        .find(|m| m.model.as_ref() == "gpt-6.1-terra")
        .unwrap();
    assert_eq!((model.input, model.total, model.usd), (None, None, None));
    wish.runs[0].scan.as_mut().unwrap().complete = false;
    let rows = usage_of(&wish, Some(&ledger)).models;
    let model = rows
        .iter()
        .find(|m| m.model.as_ref() == "gpt-6.1-terra")
        .unwrap();
    assert_eq!((model.input, model.total, model.usd), (None, None, None));
}

#[test]
fn figures_nobody_reported_stay_unknown() {
    let dir = tempfile::tempdir().unwrap();
    goal_file(dir.path(), "s1", base_goal("done"));
    log_with(
        dir.path(),
        "s1",
        "20261109-100000-wish.jsonl",
        &[
            json!({"type":"system","subtype":"init","session_id":"s1","cwd":"E:\\codex\\proj"}),
            json!({"type":"result","is_error":false,"result":"all done","modelUsage":{"claude-opus-5-5":{"costUSD":1.5,"inputTokens":98},"claude-haiku-5-5":{}}}),
        ],
    );
    let run = map_one(dir.path(), None, SystemTime::now());
    assert_eq!(run.usage.total_usd, None, "the result carried no total");
    let model = |name: &str| {
        run.usage
            .models
            .iter()
            .find(|m| m.model.as_ref() == name)
            .unwrap()
    };
    let opus = model("claude-opus-5-5");
    assert_eq!(
        (opus.usd, opus.input, opus.cached, opus.output),
        (Some(1.5), Some(98), None, None)
    );
    let haiku = model("claude-haiku-5-5");
    assert_eq!((haiku.usd, haiku.input), (None, None));
    assert!(run.usage.roles.is_empty(), "no ledger, so no roles");
    assert!(run.usage.contexts.is_empty());
    assert_eq!(run.started.as_ref(), "Nov 9, 10:00");
    assert_eq!(run.report, Some(TextSource::Inline("all done".into())));
}

#[test]
fn a_run_without_a_result_has_no_cost_or_elapsed_guess() {
    let dir = tempfile::tempdir().unwrap();
    goal_file(dir.path(), "s1", base_goal("blocked"));
    let run = map_one(dir.path(), None, SystemTime::now());
    assert_eq!(run.usage, Usage::default());
    assert_eq!(run.elapsed, None);
    assert_eq!(run.started.as_ref(), "");
}

fn view<'a>(running: bool, limit: Option<i64>, ended: Option<&'a str>) -> HostedView<'a> {
    HostedView {
        running,
        limit_until: limit,
        ended_at: ended,
        log: &[],
    }
}

fn wish_active(dir: &Path) -> app::Wish {
    goal_file(dir, "s1", base_goal("active"));
    Poller::new(dir).poll().wishes.remove(0)
}

#[test]
fn an_open_goal_is_active_only_while_something_can_be_working() {
    let dir = tempfile::tempdir().unwrap();
    let wish = wish_active(dir.path());
    let now = SystemTime::now();
    assert_eq!(status_of(&wish, None, now), (RunStatus::Active, false));
    let later = now + QUIET_LIMIT + Duration::from_secs(60);
    assert_eq!(
        status_of(&wish, None, later),
        (RunStatus::Interrupted, false)
    );
    assert_eq!(
        status_of(&wish, Some(view(true, None, None)), later),
        (RunStatus::Active, true)
    );
    assert_eq!(
        status_of(&wish, Some(view(true, Some(99), None)), later),
        (RunStatus::LimitWait, true)
    );
    let ended = app::iso(now + Duration::from_secs(5));
    assert_eq!(
        status_of(&wish, Some(view(false, None, Some(&ended))), now),
        (RunStatus::Interrupted, true)
    );
    let before = app::iso(now - Duration::from_secs(3600));
    assert_eq!(
        status_of(&wish, Some(view(false, None, Some(&before))), now),
        (RunStatus::Active, false),
        "activity after our process ended means someone else picked it up"
    );
}

#[test]
fn closed_goals_keep_their_status_even_while_a_process_is_ending() {
    let dir = tempfile::tempdir().unwrap();
    goal_file(dir.path(), "s1", base_goal("done"));
    let wish = Poller::new(dir.path()).poll().wishes.remove(0);
    assert_eq!(
        status_of(&wish, Some(view(true, None, None)), SystemTime::now()),
        (RunStatus::Done, true)
    );
}
