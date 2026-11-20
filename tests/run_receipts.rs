mod common;

use axiom::{
    base::locks,
    codex::{AppServer, RunRequest},
    orch::receipts::{self, RoutingReceipt, RunRecord},
};
use std::{fs, sync::atomic::AtomicBool, time::Duration};

fn run_record() -> RunRecord {
    RunRecord {
        unit: "unit".into(),
        attempt: "attempt".into(),
        started_ms: 1,
        ended_ms: 2,
        status: "completed".into(),
    }
}

#[test]
fn receipts_preserve_corrupt_complete_run_rows_and_unlock_on_error() {
    let home = common::temp();
    let store = home.path();
    let dir = store.join("receipts");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("runs.jsonl");
    let record = run_record();
    let valid = serde_json::to_string(&record).unwrap();
    let corrupt = format!("{valid}\n{{bad row}}\n");
    fs::write(&path, &corrupt).unwrap();
    assert!(
        receipts::read_runs(store).is_err(),
        "a complete malformed run row must fail the read",
    );
    assert!(
        receipts::record_run(store, &record).is_err(),
        "a writer must fail closed on a complete malformed run row",
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);

    fs::write(&path, format!("{valid}\n{{torn")).unwrap();
    receipts::record_run(store, &record).unwrap();
    assert_eq!(
        receipts::read_runs(store).unwrap(),
        vec![record.clone(), record],
        "retry must release the lock and retain complete rows while repairing a torn tail",
    );
}

fn routing_record() -> RoutingReceipt {
    RoutingReceipt {
        unit: "unit".into(),
        attempt: "attempt".into(),
        tier: None,
        effort: None,
        risk: None,
        model_assigned: "gpt-6.1-terra".into(),
        model_used: None,
        rule: "fixture".into(),
        reason: "fixture".into(),
        settings_version: None,
    }
}

#[test]
fn receipts_recover_routing_rows_after_a_torn_append() {
    let home = common::temp();
    let store = home.path();
    let dir = store.join("receipts");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("routing.jsonl");
    let record = routing_record();
    let valid = serde_json::to_string(&record).unwrap();
    fs::write(&path, format!("{valid}\n{{torn")).unwrap();
    let result = receipts::read_routing(store);
    assert_eq!(
        result.ok(),
        Some(vec![record.clone()]),
        "routing reads must retain committed rows after a crash during append",
    );
    receipts::record_routing(store, &record).unwrap();
    assert_eq!(receipts::read_routing(store).unwrap(), vec![record.clone(), record.clone()]);

    fs::write(&path, &valid).unwrap();
    receipts::record_routing(store, &record).unwrap();
    assert_eq!(receipts::read_routing(store).unwrap(), vec![record.clone(), record.clone()]);

    let corrupt = format!("{valid}\n{{bad row}}\n");
    fs::write(&path, &corrupt).unwrap();
    assert!(receipts::record_routing(store, &record).is_err(), "routing writes must reject a complete malformed row");
    assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
}

#[test]
fn receipts_run_and_routing_writers_share_ranked_deadlines() {
    let home = common::temp();
    let store = home.path();
    let routing = routing_record();
    let run_guard = locks::lock_runs(store, "fixture").unwrap();
    let routing_guard = locks::lock_routing(store, "fixture").unwrap();
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::channel();
        let routing = &routing;
        let writer = scope.spawn(move || {
            let results = locks::with_test_tick(Duration::from_millis(5), || {
                let run = receipts::record_run(store, &run_record());
                let routing = receipts::record_routing(store, routing);
                (run, routing)
            });
            send.send(results).unwrap();
        });
        let result = receive.recv_timeout(Duration::from_secs(2));
        drop(routing_guard);
        drop(run_guard);
        writer.join().unwrap();
        assert!(
            result.is_ok(),
            "both writers must return while the competing locks are held",
        );
        let (run, route) = result.unwrap();
        assert!(
            matches!(run, Err(ref e) if e.kind == "lock_timeout" && e.message.contains("operation=record_run")),
            "run writer must honor the ranked lock deadline: {run:?}",
        );
        assert!(
            matches!(route, Err(ref e) if e.kind == "lock_timeout" && e.message.contains("operation=record_routing")),
            "routing writer must honor the ranked lock deadline: {route:?}",
        );
    });
    assert!(receipts::read_runs(store).unwrap().is_empty());
    assert!(receipts::read_routing(store).unwrap().is_empty());
    let record = run_record();
    receipts::record_run(store, &record).unwrap();
    receipts::record_routing(store, &routing).unwrap();
    assert_eq!(receipts::read_runs(store).unwrap(), vec![record]);
    assert_eq!(receipts::read_routing(store).unwrap(), vec![routing]);
}

fn request(cwd: &std::path::Path, brief: &str) -> RunRequest {
    RunRequest {
        brief: brief.into(),
        cwd: cwd.to_string_lossy().into_owned(),
        model: "gpt-6.1-terra".into(),
        sandbox: "workspace-write".into(),
        effort: None,
        output_schema: None,
        developer_instructions: None,
        timeout_s: 10,
        lean: true,
        keep_plugins: vec![],
        web_search: false,
    }
}

#[test]
fn reports_record_times_only_after_slot_acquisition() {
    let home = common::temp();
    let server = AppServer::new(common::fake_codex(&[])).with_slots_home(home.path().join("slots"));
    for (brief, status) in [
        ("normal", "completed"),
        ("AUTH", "failed"),
        ("CRASH", "bridge_error"),
    ] {
        let server =
            AppServer::new(common::fake_codex(&[])).with_slots_home(home.path().join("slots"));
        let r = server.run(&request(home.path(), brief)).unwrap();
        assert_eq!(r["status"], status, "{r}");
        let start = r["run_started_ms"].as_i64().unwrap();
        let end = r["run_ended_ms"].as_i64().unwrap();
        assert!(start > 0 && start <= end, "{r}");
    }
    let mut timeout = request(home.path(), "WAIT_FOR_INTERRUPT");
    timeout.timeout_s = 1;
    let timed = server.run(&timeout).unwrap();
    assert_eq!(timed["status"], "timeout", "{timed}");
    assert!(timed["run_started_ms"].as_i64().unwrap() <= timed["run_ended_ms"].as_i64().unwrap());
    let capped = server
        .run_capped(&request(home.path(), "normal"), Some(1))
        .unwrap();
    assert_eq!(capped["status"], "token_cap", "{capped}");
    assert!(capped["run_started_ms"].as_i64().unwrap() <= capped["run_ended_ms"].as_i64().unwrap());
    let cancelled = AtomicBool::new(true);
    let r = server
        .run_cancellable(&request(home.path(), "normal"), None, Some(&cancelled))
        .unwrap();
    assert_eq!(r["status"], "interrupted");
    assert!(r.get("run_started_ms").is_none());
    assert!(r.get("run_ended_ms").is_none());
}
