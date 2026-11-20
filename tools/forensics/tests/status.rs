#[test]
fn review_round_production_pause_failure_is_an_alert() {
    let s = Store::new();
    s.event(
        "wait_started",
        START,
        json!({"id":"wait-1","attempt":"a1","site":"codex"}),
    );
    for i in 1..=3 {
        s.event("verify_end", START + i, json!({"attempt":"a1","detail":{"check_id":i,"slop":{"rule_id":"C50","location":"src/lib.rs:9"}}}));
    }
    let mut attempts = 0;
    let mut tick = || {
        watch::tick_with(
            s.path(),
            |_| {
                attempts += 1;
                if attempts <= 2 {
                    Err(axiom::base::Failure::new(
                        "pause_busy",
                        "fixture pause failure",
                    ))
                } else {
                    Ok(json!({"paused":true}))
                }
            },
            |store, _, _| Ok(store.join("fake-capture")),
            |_, _| unreachable!("CI is not armed"),
        )
        .unwrap()
    };
    let rows = tick();
    let pending = s.status();
    let retried = tick();
    let confirmed = tick();
    let unchanged = tick();
    assert_eq!(
        attempts, 3,
        "production pause must retry until confirmed and then stop retrying"
    );
    let row = rows.iter().find(|r| r["why"] == "repeated_slop");
    assert!(
        row.is_some_and(|r| r["kind"] == "alert" && r["pause_error"] == "pause_busy"),
        "a failed production pause must raise an explicit alert: {rows:?}"
    );
    assert!(
        pending["summary"]
            .as_str()
            .unwrap()
            .contains("Pause unconfirmed"),
        "plain status must disclose that the pause is unconfirmed"
    );
    assert!(
        retried.is_empty() && unchanged.is_empty(),
        "unchanged pause status must not repeat the alert"
    );
    assert!(
        confirmed
            .iter()
            .any(|row| row["pause_confirmed"] == true && row["pause_error"].is_null()),
        "a successful retry must confirm the production pause: {confirmed:?}"
    );
    assert!(
        !s.status()["summary"]
            .as_str()
            .unwrap()
            .contains("Pause unconfirmed"),
        "a confirmed pause must clear the pending status"
    );
    let shared = axiom::base::events::read_events(s.path(), 0).unwrap();
    let transitions: Vec<_> = shared.iter().filter(|e| e.data["key"] == rows[0]["key"]).collect();
    assert!(
        matches!(transitions.as_slice(), [failed, ok] if failed.kind == "alert"
            && failed.data["pause_error"] == "pause_busy" && ok.kind == "stall"
            && ok.data["pause_confirmed"] == true && failed.seq < ok.seq),
        "shared readers must see the failed pause and its confirmation exactly once in order: {transitions:?}"
    );
}

#[test]
fn review_round_actions_publish_to_shared_event_log() {
    let s = Store::new();
    s.start("orch");
    let rows = s.tick(FALLBACK, true);
    let shared = axiom::base::events::read_events(s.path(), 0).unwrap();
    assert!(
        shared.iter().any(|e| e.kind == "stall" && e.unit.as_deref() == Some("m/01")
            && e.module.as_deref() == Some("m") && e.data["key"] == rows[0]["key"]
            && e.data["action"] == rows[0]["action"]),
        "watch actions must be visible to shared event readers: {shared:?}"
    );
}

#[test]
fn review_round_3_busy_events_lock_replays_after_resolution_exactly_once() {
    use axiom::base::events::{append_event, read_events};
    use std::{sync::mpsc, thread, time::Duration};

    let s = Store::new();
    s.event("wait_started", START, json!({"id":"x","site":"orch","attempt":"a1"}));
    s.event("wait_exit", START + 1, json!({"id":"x","attempt":"a1"}));
    let original = fs::read(s.path().join("events.jsonl")).unwrap();
    let lock = fs::File::create(s.path().join("events.lock")).unwrap();
    lock.lock().unwrap();
    let store = s.path().to_owned();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || tx.send(watch::tick(&store)).ok());
    let completed = rx.recv_timeout(Duration::from_secs(5));
    let during = fs::read(s.path().join("events.jsonl")).unwrap();
    drop(lock);
    let actions = completed.expect("tick must finish while events.lock is still held").unwrap();
    worker.join().unwrap();
    assert_eq!(during, original, "watch must respect the other event writer's lock");
    assert_eq!(actions.len(), 1, "the contended tick must retain the pending action");
    assert_eq!(s.status()["stuck"][0]["key"], actions[0]["key"]);

    s.event("wait_finished", START + 2, json!({"id":"x","attempt":"a1"}));
    let marker = append_event(s.path(), "other_writer", None, None, json!({})).unwrap();
    let prefix = fs::read(s.path().join("events.jsonl")).unwrap();
    for _ in 0..2 {
        assert!(watch::tick(s.path()).unwrap().is_empty(), "a resolved wait has no new action");
    }
    let shared = read_events(s.path(), marker.seq).unwrap();
    assert!(
        matches!(shared.as_slice(), [e] if e.seq == marker.seq + 1 && e.kind == "stall"
            && e.data["key"] == actions[0]["key"] && e.data["at_ms"] == actions[0]["at_ms"]),
        "the pending action must reach shared readers exactly once after unlock, even after resolution: {shared:?}"
    );
    assert!(fs::read(s.path().join("events.jsonl")).unwrap().starts_with(&prefix));
}

#[test]
fn review_round_3_publication_recovers_an_interrupted_shared_tail() {
    for tail in [b"{\"seq\":".as_slice(), b"{}\n"] {
        let s = Store::new();
        s.start("orch");
        let path = s.path().join("events.jsonl");
        let original = fs::read(&path).unwrap();
        fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(tail).unwrap();
        let actions = s.tick(FALLBACK, true);
        let bytes = fs::read(&path).unwrap();
        let published = bytes.strip_prefix(original.as_slice())
            .and_then(|suffix| serde_json::from_slice::<Event>(suffix).ok());
        assert!(
            published.is_some_and(|e| e.seq == 2 && e.kind == "stall" && e.data["key"] == actions[0]["key"]),
            "publication must replace only the interrupted shared tail with the next valid event"
        );
    }
}

#[test]
fn review_round_3_standalone_status_clears_a_settled_wait() {
    let s = Store::new();
    s.receipt("open", None);
    let actions = watch::tick(s.path()).unwrap();
    assert_eq!(actions.len(), 1, "fixture needs a previously journaled incident");
    s.receipt("settle", Some("completed"));
    watch::write_status(s.path()).unwrap();
    let status = s.status();
    assert!(
        status["stuck"] == json!([]) && status["running"] == json!([]) && status["alerts"].as_array().unwrap().len() == 1,
        "standalone status must clear a settled wait and retain its alert history: {status}"
    );
}

#[test]
fn review_round_3_standalone_status_rebuilds_an_active_incident() {
    let s = Store::new();
    s.start("bridge");
    s.event("http_response", START + 1, json!({"id":"wait-1","attempt":"a1","status":403}));
    let actions = s.tick(START + 2, true);
    let journal = s.path().join("watch-events.jsonl");
    let original = fs::read(&journal).unwrap();
    fs::remove_file(s.path().join("status.json")).unwrap();
    watch::write_status(s.path()).unwrap();
    assert_eq!(
        s.status()["stuck"], json!(actions),
        "standalone status must reconstruct the active incident and its evidence from the journal"
    );
    assert_eq!(fs::read(journal).unwrap(), original, "rendering status cannot replay actions");
}

#[test]
fn each_tick_appends_trail_row_with_predicate_state() {
    let s = Store::new();
    s.start("orch");
    s.tick(START + 1, true);
    s.tick(FALLBACK, true);
    let rows = fs::read_to_string(s.path().join("trail.jsonl")).unwrap_or_default();
    assert_eq!(rows.lines().count(), 2, "one durable checkpoint per tick");
    let last: Value = serde_json::from_str(rows.lines().last().unwrap()).unwrap();
    assert!(
        last["done_gate"]["passed"] != true && last["actions"][0]["action"] == "mark_interrupted",
        "checkpoint records the actual unfinished predicate and action"
    );
}

#[test]
fn status_only_changes_raise_alert() {
    let s = Store::new();
    s.start("orch");
    fault(&s, FALLBACK, true, "deadline_elapsed", "mark_interrupted");
    assert!(
        s.tick(FALLBACK + 1, true).is_empty(),
        "same incident must not be delivered a second time"
    );
    assert_eq!(
        s.status()["alerts"].as_array().map(Vec::len),
        Some(1),
        "status retains one alert, not a ticker"
    );
}

#[test]
fn status_json_lists_pending_calls_with_pick_evidence_risk() {
    let s = Store::new();
    s.event("approval_requested", START, json!({"id":"op","what_changes":"Run CI","evidence":"receipt-2","risk":"updates a check","pick":"approve"}));
    s.tick(START + 1, true);
    let status = s.status();
    assert_eq!(
        status["waiting_on_owner"][0],
        json!({"kind":"approval","id":"op","what_changes":"Run CI","evidence":"receipt-2","risk":"updates a check","pick":"approve"}),
        "pending decisions carry the owner's evidence, risk and pick"
    );
}

#[test]
fn inconclusive_checks_listed_in_status_and_report() {
    let s = Store::new();
    s.event(
        "check",
        START,
        json!({"id":"linux","status":"inconclusive","reason":"runner unavailable"}),
    );
    s.tick(START + 1, true);
    let status = s.status();
    assert_eq!(
        status["inconclusive_checks"][0]["reason"], "runner unavailable",
        "missing Linux outcome cannot become a pass"
    );
    assert!(
        status["summary"]
            .as_str()
            .unwrap_or("")
            .contains("inconclusive"),
        "plain status calls out inconclusive checks"
    );
}

#[test]
fn plain_summary_generated_without_model() {
    let s = Store::new();
    s.start("codex");
    let status = watch::write_status(s.path())
        .ok()
        .map(|_| s.status())
        .unwrap_or(Value::Null);
    let out = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args(["status", "--plain", "--store"])
        .arg(s.path())
        .env("AXIOM_HOME", s.path())
        .output()
        .unwrap();
    assert!(
        out.status.success()
            && status["version"] == 1
            && status["eta"].is_null()
            && status["summary"]
                .as_str()
                .is_some_and(|text| String::from_utf8_lossy(&out.stdout).trim_end() == text),
        "CLI prints its engine-generated version-1 plain summary with no invented ETA"
    );
}

fn units(s: &Store, states: &[(&str, &str, &str)]) {
    let mut rows = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    for (id, state, brief) in states {
        rows.push_str(&format!("{id}\tm\t{state}\t\t\t\t{brief}\n"));
    }
    fs::write(s.path().join("units.tsv"), rows).unwrap();
}

#[test]
fn continuation_eta_uses_verified_throughput_and_journals_revisions_once() {
    let s = Store::new();
    let minute = 60_000;
    let latest = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let at = |minute_of_run| latest - 12 * minute + minute_of_run * minute;
    let mut rows = vec![
        ("a", "verified", ""),
        ("b", "verified", ""),
        ("c", "verified", ""),
        ("d", "built", ""),
        ("e", "built", ""),
    ];
    units(&s, &rows);
    for (id, end) in [("a", 1), ("b", 3), ("c", 7)] {
        s.unit_event("unit_state", at(end), id, json!({"state":"verified"}));
    }
    for (id, stage, start, end) in [
        ("build", "codex", 1, 2),
        ("quota", "quota", 2, 4),
        ("fix", "rework", 4, 5),
        ("review", "review", 5, 7),
    ] {
        let fields = json!({"id":id,"attempt":"a1","site":stage});
        s.event("wait_started", at(start), fields.clone());
        s.event("wait_finished", at(end), fields);
    }
    s.tick(at(7), true);
    let status = s.status();
    assert_eq!(
        status["eta"],
        json!({"low_min":4,"high_min":8}),
        "two remaining units must use the observed 2–4 minute completion cadence"
    );
    let basis = &status["eta_basis"];
    assert_eq!(basis["samples"], 2);
    assert_eq!(
        basis["observed_ms"],
        json!({"work":minute,"quota":2*minute,"rework":minute,"review":2*minute,"unattributed":0})
    );
    assert!(status["summary"].as_str().unwrap_or("").contains("4–8 min"));
    for part in ["work 1 min", "quota wait 2 min", "rework 1 min", "review 2 min"] {
        assert!(
            status["summary"].as_str().unwrap_or("").contains(part),
            "plain ETA must expose its measured time breakdown: {part}"
        );
    }
    s.tick(at(8), true);
    rows[3].1 = "verified";
    units(&s, &rows);
    s.unit_event("unit_state", at(12), "d", json!({"state":"verified"}));
    s.tick(at(12), true);
    let revised = s.status();
    watch::write_status(s.path()).unwrap();
    let revisions: Vec<Value> = fs::read_to_string(s.path().join("eta-revisions.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        revisions.len(),
        2,
        "unchanged refreshes must not duplicate an ETA revision"
    );
    assert_eq!(revisions[1]["previous"], status["eta"]);
    assert_eq!(revisions[1]["eta"], json!({"low_min":2,"high_min":5}));
    assert!(revisions[1]["reason"]
        .as_str()
        .is_some_and(|reason| reason.contains("remaining") && reason.contains("cadence")));
    assert!(
        revised["summary"].as_str().is_some_and(|t| t.contains("4–8 min")
            && t.contains("2–5 min")
            && t.contains("remaining unit count changed")),
        "plain ETA must keep the previous range and the reason for the latest revision"
    );
}

#[test]
fn eta_supervisor_lease_alone_is_unattributed_time() {
    let s = Store::new();
    units(
        &s,
        &[
            ("a", "verified", ""),
            ("b", "verified", ""),
            ("c", "verified", ""),
            ("d", "built", ""),
        ],
    );
    let lease = json!({"id":"scheduler","attempt":"a1","site":"supervisor"});
    s.event("wait_started", 60_000, lease.clone());
    for (id, end) in [("a", 1), ("b", 3), ("c", 7)] {
        s.unit_event("unit_state", end * 60_000, id, json!({"state":"verified"}));
    }
    s.event("wait_finished", 7 * 60_000, lease);
    s.tick(7 * 60_000, true);
    assert_eq!(
        s.status()["eta_basis"]["observed_ms"]["unattributed"],
        6 * 60_000,
        "a supervisor lease does not prove six minutes of active work"
    );
}

#[test]
fn eta_countdown_expires_without_silently_moving_the_finish() {
    let s = Store::new();
    units(
        &s,
        &[
            ("a", "verified", ""),
            ("b", "verified", ""),
            ("c", "verified", ""),
            ("d", "built", ""),
            ("e", "built", ""),
        ],
    );
    for (id, end) in [("a", 1), ("b", 3), ("c", 7)] {
        s.unit_event("unit_state", end * 60_000, id, json!({"state":"verified"}));
    }
    s.tick(7 * 60_000, true);
    s.tick(8 * 60_000, true);
    assert_eq!(
        s.status()["eta"],
        json!({"low_min":3,"high_min":7}),
        "a minute without progress must count down against the same finish window"
    );
    s.tick(16 * 60_000, true);
    assert!(
        s.status()["eta"].is_null(),
        "an elapsed upper estimate needs fresh measurements"
    );
    s.tick(17 * 60_000, true);
    let journal = fs::read_to_string(s.path().join("eta-revisions.jsonl")).unwrap();
    assert_eq!(
        journal.lines().count(),
        2,
        "the countdown is not a revision and expiry is recorded once"
    );
    let revision: Value = serde_json::from_str(journal.lines().last().unwrap()).unwrap();
    assert!(revision["reason"]
        .as_str()
        .unwrap_or("")
        .contains("without a new verified unit"));
}

#[test]
fn continuation_eta_excludes_reopened_future_and_duplicate_completions() {
    let s = Store::new();
    units(
        &s,
        &[
            ("a", "verified", ""),
            ("b", "verified", ""),
            ("c", "verified", ""),
            ("d", "built", ""),
        ],
    );
    for (id, minute, state) in [
        ("a", 1, "verified"),
        ("a", 2, "verified"),
        ("b", 3, "verified"),
        ("b", 4, "built"),
        ("b", 5, "verified"),
        ("c", 7, "verified"),
        ("d", 100, "verified"),
    ] {
        s.unit_event("unit_state", minute * 60_000, id, json!({"state":state}));
    }
    s.tick(4 * 60_000, true);
    assert!(
        s.status()["eta"].is_null(),
        "unknown or reopened work cannot support a measured range"
    );
    s.tick(7 * 60_000, true);
    assert_eq!(
        s.status()["eta"],
        json!({"low_min":2,"high_min":4}),
        "reopening replaces the old completion and a duplicate cannot reset its clock"
    );
}

#[test]
fn status_lists_visible_surface_and_captures() {
    let s = Store::new();
    let brief = s.path().join("brief.md");
    fs::write(
        &brief,
        "GOAL status\nSCOPE src/cli/status.rs\nVERIFY cargo test\n",
    )
    .unwrap();
    units(&s, &[("m/01", "built", brief.to_str().unwrap())]);
    fs::create_dir(s.path().join("captures")).unwrap();
    fs::write(s.path().join("captures/status.png"), b"fixture").unwrap();
    s.event("capture_recorded", START, json!({"path":"captures/status.png"}));
    s.event("capture_recorded", START, json!({"path":"captures/missing.png"}));
    s.tick(START, true);
    assert_eq!(
        s.status()["units"][0]["visible_surface"],
        true,
        "a CLI or desktop scope must be visible in the catch-up"
    );
    assert_eq!(
        s.status()["units"][0]["captures"],
        json!(["captures/status.png"]),
        "only present, unit-attributed capture artifacts belong in status"
    );
}

#[test]
fn status_lists_every_pending_approval_and_person_request() {
    let s = Store::new();
    s.event(
        "approval_requested",
        START,
        json!({"id":"ap-1","reason":"publish release","digest":"signed-1"}),
    );
    s.event(
        "approval_requested",
        START,
        json!({"id":"ap-2","reason":"apply update"}),
    );
    s.event("approval_denied", START, json!({"id":"ap-2"}));
    s.event(
        "person_request",
        START,
        json!({"case":"review","reason":"choose a target"}),
    );
    s.tick(START, true);
    let state = s.status();
    let items = state["waiting_on_owner"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0]["evidence"], "signed-1",
        "a real approval's stored action digest must survive in pending evidence"
    );
    assert_eq!(
        items[1]["evidence"], "events.jsonl#4",
        "a person request without a separate evidence link must cite its own event"
    );
    let summary = state["summary"].as_str().unwrap_or("");
    assert!(
        summary.contains("publish release") && summary.contains("choose a target"),
        "plain catch-up must name every outstanding owner decision"
    );
}

#[test]
fn interrupted_trail_append_is_repaired_without_losing_checkpoint() {
    let s = Store::new();
    s.start("orch");
    s.tick(START + 1, true);
    let path = s.path().join("trail.jsonl");
    let original = fs::read(&path).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"{\"tick\":")
        .unwrap();
    fault(&s, FALLBACK, true, "deadline_elapsed", "mark_interrupted");
    let repaired = fs::read(path).unwrap();
    assert!(
        repaired.starts_with(&original),
        "repair preserves committed checkpoints"
    );
    let suffix = &repaired[original.len()..];
    let row = serde_json::from_slice::<Value>(suffix).ok();
    assert_eq!(
        row.as_ref().and_then(|v| v["tick"].as_u64()),
        Some(FALLBACK),
        "partial tail is replaced by one valid checkpoint"
    );
}

#[test]
fn since_lists_only_the_published_items_after_the_cursor() {
    let s = Store::new();
    s.event("unit_state", START, json!({"state":"old state"}));
    s.event("unit_state", START + 1, json!({"state":"verified"}));
    s.event(
        "person_request",
        START + 2,
        json!({"id":"ship", "what_changes":"Ship the candidate"}),
    );
    s.tick(START + 2, true);
    s.event("unit_state", START + 3, json!({"state":"not published"}));
    let out = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args(["status", "--plain", "--since", "1", "--store"])
        .arg(s.path())
        .env("AXIOM_HOME", s.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success()
            && stdout.contains("#2 m/01: Unit state: verified")
            && stdout.contains("#3 m/01: Owner decision: Ship the candidate")
            && !stdout.contains("old state")
            && !stdout.contains("not published"),
        "status --since must itemize the published event window, got {stdout:?}"
    );
}
