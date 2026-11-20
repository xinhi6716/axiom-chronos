use axiom::{base::events::Event, orch::watch};
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, process::Command};

const START: u64 = 10_000;
const FALLBACK: u64 = START + 120_000;

struct Store(tempfile::TempDir);
impl Store {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn event(&self, kind: &str, at: u64, data: Value) {
        self.unit_event(kind, at, "m/01", data);
    }
    fn unit_event(&self, kind: &str, at: u64, unit: &str, data: Value) {
        let path = self.path().join("events.jsonl");
        let seq = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .count() as u64
            + 1;
        let event = Event {
            seq,
            ts: format!("fixture-{at}"),
            ts_ms: at as i64,
            kind: kind.into(),
            wish: "fixture".into(),
            module: Some("m".into()),
            unit: Some(unit.into()),
            data,
        };
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(path)
                .unwrap(),
            "{}",
            json!(event)
        )
        .unwrap();
    }
    fn start(&self, site: &str) {
        self.event("wait_started", START, json!({"id":"wait-1","site":site,"attempt":"a1","pid":42,"lease_until_ms":FALLBACK + 1000}));
    }
    fn receipt(&self, kind: &str, end: Option<&str>) {
        let dir = self.path().join("receipts");
        fs::create_dir_all(&dir).unwrap();
        let row = json!({"v":1,"kind":kind,"attempt_id":"a1","unit":"m/01","module":"m","stage":"codex","role":"worker","model":"fake","effort":"default","reason":"fixture","claimed_ms":START,"ended_ms":end.map(|_| START + 1000),"end":end,"usage":null});
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(dir.join("attempts.jsonl"))
                .unwrap(),
            "{row}"
        )
        .unwrap();
    }
    fn tick(&self, at: u64, alive: bool) -> Vec<Value> {
        watch::tick_at(self.path(), at, |_| Some(alive)).unwrap()
    }
    fn status(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path().join("status.json")).unwrap_or_default())
            .unwrap_or(Value::Null)
    }
}

fn fault(s: &Store, at: u64, alive: bool, why: &str, action: &str) {
    let original = fs::read(s.path().join("events.jsonl")).unwrap();
    let rows = s.tick(at, alive);
    assert!(
        rows.iter()
            .any(|r| r["why"] == why && r["action"] == action && r["attempt"] == "a1"),
        "watch must record {why} with {action}, fenced to a1: {rows:?}"
    );
    let updated = fs::read(s.path().join("events.jsonl")).unwrap();
    assert!(updated.starts_with(&original), "fault recovery cannot overwrite source events");
    let shared = axiom::base::events::read_events(s.path(), 0).unwrap();
    for row in &rows {
        assert_eq!(
            shared.iter().filter(|e| row["kind"] == e.kind && e.data["key"] == row["key"]).count(),
            1,
            "fault recovery must append each action to the shared event log exactly once: {row}"
        );
    }
}

#[test]
fn dispatcher_killed_without_exit_event() {
    let s = Store::new();
    s.start("dispatcher");
    fault(&s, START + 1000, false, "process_gone", "restart_fresh");
}

#[test]
fn hung_codex_worker_detected_and_replaced() {
    let s = Store::new();
    s.start("codex");
    s.receipt("open", None);
    s.event("heartbeat", FALLBACK - 1, json!({"id":"wait-1"}));
    fault(&s, FALLBACK, true, "no_progress", "reclaim");
}

#[test]
fn worker_exits_without_result() {
    let s = Store::new();
    s.start("codex");
    s.event(
        "wait_exit",
        START + 1000,
        json!({"id":"wait-1","attempt":"a1","code":0}),
    );
    fault(
        &s,
        START + 2000,
        false,
        "missing_result",
        "mark_interrupted",
    );
}

#[test]
fn cargo_killed_mid_run() {
    let s = Store::new();
    s.start("build_test");
    fault(&s, START + 1000, false, "process_gone", "mark_interrupted");
}

#[test]
fn orch_call_never_returns() {
    let s = Store::new();
    s.start("orch");
    fault(&s, FALLBACK, true, "deadline_elapsed", "mark_interrupted");
}

#[test]
fn dropped_completion_notification_detected_within_2min() {
    let s = Store::new();
    s.start("codex");
    s.receipt("open", None);
    s.receipt("settle", Some("completed"));
    let file = s.path().join("receipts/attempts.jsonl");
    let before = fs::read(&file).unwrap();
    fault(&s, FALLBACK, false, "completion_recovered", "alert");
    assert_eq!(
        fs::read(file).unwrap(),
        before,
        "a settled attempt remains settled"
    );
}

#[test]
fn council_member_never_answers() {
    let s = Store::new();
    s.start("council");
    fault(&s, FALLBACK, true, "deadline_elapsed", "alert");
}

#[test]
fn http_policy_never_retries_403_and_backs_off_on_429() {
    let s = Store::new();
    s.start("bridge");
    s.event(
        "http_response",
        START + 1,
        json!({"id":"wait-1","attempt":"a1","status":429,"retry_after_ms":5000}),
    );
    assert!(
        s.tick(START + 2, true)
            .iter()
            .any(|r| r["action"] == "back_off" && r["retry_at_ms"] == START + 5001),
        "429 respects retry-after"
    );
    s.event(
        "http_response",
        START + 3,
        json!({"id":"wait-1","attempt":"a1","status":403}),
    );
    let rows = s.tick(FALLBACK, false);
    assert_eq!(
        rows.iter()
            .map(|r| r["action"].as_str().unwrap_or(""))
            .collect::<Vec<_>>(),
        ["alert"],
        "403 must produce an alert and no retry or reclaim"
    );
}

#[test]
fn running_quiet_build_is_not_a_stall_and_progress_refreshes_status() {
    let s = Store::new();
    s.start("build_test");
    s.event(
        "verify_start",
        START + 20,
        json!({"attempt":"a1","detail":{}}),
    );
    s.event("heartbeat", START + 30, json!({}));
    assert!(
        s.tick(START + 60_000, true).is_empty(),
        "a leased live build can be quiet"
    );
    let status = s.status();
    assert_eq!(
        status["latest_activity_at"], "fixture-10020",
        "only real progress advances latest activity"
    );
    assert_eq!(
        status["running"][0]["since_ms"], START,
        "status preserves the wait start"
    );
}

#[test]
fn stale_completion_cannot_close_current_attempt() {
    let s = Store::new();
    s.start("codex");
    s.event(
        "wait_finished",
        START + 1,
        json!({"id":"wait-1","attempt":"a0"}),
    );
    fault(&s, FALLBACK, true, "no_progress", "reclaim");
}

#[test]
fn no_new_patch_id_pauses_without_spend_limit() {
    let s = Store::new();
    s.start("codex");
    let at = START + 30 * 60_000;
    s.event(
        "worker_patch",
        START,
        json!({"attempt":"a1","patch_id":"same"}),
    );
    s.event(
        "worker_patch",
        at - 1,
        json!({"attempt":"a1","patch_id":"same"}),
    );
    s.event(
        "wait_lease",
        at - 1,
        json!({"id":"wait-1","attempt":"a1","lease_until_ms":at + 1000}),
    );
    fault(&s, at, true, "no_new_patch", "pause");
}

#[test]
fn same_slop_rule_three_times_pauses() {
    let s = Store::new();
    s.start("codex");
    for i in 1..=3 {
        s.event("verify_end", START + i, json!({"attempt":"a1","detail":{"check_id":i,"slop":{"rule_id":"C50","location":"src/lib.rs:9"}}}));
    }
    fault(&s, START + 4, true, "repeated_slop", "pause");
}

#[test]
fn review_round_missing_patch_source_cannot_pause() {
    let s = Store::new();
    let at = START + 30 * 60_000;
    s.event(
        "wait_started",
        START,
        json!({"id":"wait-1","attempt":"a1","site":"codex","pid":42,"lease_until_ms":at + 60_000}),
    );
    s.event(
        "wait_progress",
        at - 1,
        json!({"id":"wait-1","attempt":"a1"}),
    );
    let rows = s.tick(at, true);
    assert!(
        rows.is_empty(),
        "an active wait without patch-id observations must not pause: {rows:?}"
    );
}

#[test]
fn review_round_receipt_alone_does_not_prove_progress_is_stale() {
    let s = Store::new();
    s.receipt("open", None);
    let rows = s.tick(FALLBACK, true);
    assert!(
        rows.is_empty(),
        "an open receipt alone must not trigger a no-progress recovery: {rows:?}"
    );
    s.event(
        "worker_started",
        FALLBACK,
        json!({"attempt":"a1","detail":{"pid":42}}),
    );
    fault(&s, FALLBACK + 90_000, true, "no_progress", "reclaim");
}

#[test]
fn review_round_new_patch_resets_the_pause_window() {
    let s = Store::new();
    let at = START + 30 * 60_000;
    s.event(
        "wait_started",
        START,
        json!({"id":"wait-1","attempt":"a1","site":"codex","pid":42,"lease_until_ms":at + 60_000}),
    );
    s.event(
        "worker_patch",
        START,
        json!({"attempt":"a1","patch_id":"first"}),
    );
    s.event(
        "worker_patch",
        at - 1,
        json!({"attempt":"a1","patch_id":"second"}),
    );
    let rows = s.tick(at, true);
    assert!(
        rows.is_empty(),
        "a new patch-id must restart the pause window: {rows:?}"
    );
}

#[test]
fn review_round_different_or_clean_verify_resets_the_slop_run() {
    for interruption in [
        json!({"rule_id":"C50","location":"other.rs:1"}),
        Value::Null,
    ] {
        let s = Store::new();
        s.start("codex");
        for i in 1..=6 {
            let slop = if i == 3 {
                interruption.clone()
            } else {
                json!({"rule_id":"C50","location":"src/lib.rs:9"})
            };
            s.event(
                "verify_end",
                START + i,
                json!({"attempt":"a1","detail":{"check_id":i,"slop":slop}}),
            );
        }
        let rows = s.tick(START + 5, true);
        assert!(
            rows.is_empty(),
            "a different location or clean VERIFY must break the slop streak: {rows:?}"
        );
        fault(&s, START + 6, true, "repeated_slop", "pause");
    }
}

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
fn review_round_3_each_observable_site_applies_its_progress_threshold() {
    let mut missed = Vec::new();
    for (site, threshold, recovery) in [
        ("core", 90_000, "restart_fresh"),
        ("dispatcher", 90_000, "restart_fresh"),
        ("supervisor", 90_000, "alert"),
        ("background_agent", 90_000, "alert"),
        ("build_test", 30 * 60_000, "mark_interrupted"),
        ("ci", 30 * 60_000, "alert"),
    ] {
        let s = Store::new();
        let progress = START + 5_000;
        let due = progress + threshold;
        s.event("wait_started", START, json!({"id":"x","site":site,"attempt":"a1","pid":42}));
        s.event("wait_progress", progress, json!({"id":"x","attempt":"a1"}));
        s.event("wait_lease", due - 1, json!({"id":"x","attempt":"a1","lease_until_ms":due+60_000}));
        assert!(s.tick(due - 1, true).is_empty(), "real progress must reset the {site} threshold");
        let rows = s.tick(due, true);
        if !matches!(rows.as_slice(), [r] if r["why"] == "no_progress" && r["since_ms"] == due && r["action"] == recovery) {
            missed.push(site);
        }
    }
    assert!(missed.is_empty(), "live waits must stall at their own progress thresholds: {missed:?}");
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

#[cfg(any(windows, target_os = "linux"))]
mod review_round_runtime {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Stdio},
        sync::mpsc::{self, Receiver},
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    struct FixtureChild(Child);

    impl Drop for FixtureChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn waiting_child() -> FixtureChild {
        let mut cmd = if cfg!(windows) {
            let mut cmd = axiom::base::proc::cmd("cmd.exe");
            cmd.args(["/d", "/q"]);
            cmd
        } else {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "read line"]);
            cmd
        };
        FixtureChild(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    #[test]
    fn review_round_tick_detects_a_killed_child_and_pid_reuse() {
        let mut child = waiting_child();
        let pid = child.0.id();
        let token = axiom::orch::forensics::process_start_token(pid).unwrap();
        let s = Store::new();
        s.event("wait_started", START, json!({"id":"reused","attempt":"a1","site":"dispatcher","pid":pid,"pid_start":token ^ 1}));
        let rows = watch::tick(s.path()).unwrap();
        assert!(
            rows.iter().any(|r| r["id"] == "reused"
                && r["why"] == "process_gone"
                && r["action"] == "restart_fresh"),
            "production tick must reject a live PID with the wrong creation token: {rows:?}"
        );
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "the reused PID fixture must still be running"
        );

        let s = Store::new();
        s.event(
            "wait_started",
            START,
            json!({"id":"killed","attempt":"a1","site":"dispatcher","pid":pid,"pid_start":token}),
        );
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        let rows = watch::tick(s.path()).unwrap();
        assert!(
            rows.iter().any(|r| r["id"] == "killed"
                && r["why"] == "process_gone"
                && r["action"] == "restart_fresh"),
            "production tick must detect a child killed with no exit event: {rows:?}"
        );
    }

    #[test]
    fn review_round_tick_checks_live_capture_target_and_polls_armed_ci() {
        let child = waiting_child();
        let pid = child.0.id();
        let token = axiom::orch::forensics::process_start_token(pid).unwrap();
        let s = Store::new();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        s.event(
            "wait_started",
            now - 100_000,
            json!({"id":"live","attempt":"a1","site":"orch","pid":pid,"pid_start":token}),
        );
        s.event(
            "ci_watch_started",
            now,
            json!({"repo":"owner/project","pr":9,"tree":HEAD}),
        );
        let mut target = None;
        let mut queries = 0;
        let rows = watch::tick_with(s.path(), |_| unreachable!("no pause expected"), |store, _, process| {
            target = process;
            Ok(store.join("fake-capture"))
        }, |argv, deadline| {
            assert!(matches!(argv, ["api", "graphql", ..]) && deadline > Instant::now(),
                "production CI dispatch must supply GraphQL and an unexpired deadline");
            queries += 1;
            Ok(json!({"data":{"repository":{"pullRequest":{"headRefOid":HEAD,"state":"MERGED"}}}}).to_string())
        }).unwrap();
        assert_eq!(
            target,
            Some((pid, token)),
            "production tick must send only the verified process incarnation for live capture"
        );
        assert!(
            rows.iter()
                .any(|row| row["why"] == "deadline_elapsed" && row["forensics"].is_string()),
            "the live wait must retain its capture evidence: {rows:?}"
        );
        let journal = fs::read_to_string(s.path().join("ci-watch.jsonl")).unwrap_or_default();
        assert!(
            queries == 1 && journal.contains("\"status\":\"merged\""),
            "production tick must poll armed CI and record its observed verdict: {journal}"
        );
    }

    fn follow(s: &Store) -> (FixtureChild, Receiver<String>) {
        let home = tempfile::tempdir_in(s.path()).unwrap().keep();
        let mut child = FixtureChild(
            axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"))
                .env("AXIOM_HOME", home)
                .args(["status", "--plain", "--follow", "--store"])
                .arg(s.path())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let stdout = child.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).as_deref(),
            Ok("initial summary"),
            "status --follow must print its initial snapshot"
        );
        (child, rx)
    }

    #[test]
    fn review_round_status_follow_wakes_on_atomic_replacement() {
        let s = Store::new();
        let path = s.path().join("status.json");
        fs::write(&path, r#"{"version":1,"summary":"initial summary"}"#).unwrap();
        let (_child, lines) = follow(&s);
        axiom::base::atomic_write(&path, br#"{"version":1,"summary":"native wake"}"#).unwrap();
        assert_eq!(
            lines.recv_timeout(Duration::from_secs(5)).as_deref(),
            Ok("native wake"),
            "status --follow must reprint on a file event before fallback"
        );
    }

    #[test]
    fn review_round_status_follow_reprints_without_file_notification() {
        let s = Store::new();
        let outside = Store::new();
        let alias = outside.path().join("status-alias.json");
        fs::write(&alias, r#"{"version":1,"summary":"initial summary"}"#).unwrap();
        fs::hard_link(&alias, s.path().join("status.json")).unwrap();
        let (_child, lines) = follow(&s);
        let changed = Instant::now();
        fs::write(&alias, r#"{"version":1,"summary":"fallback wake"}"#).unwrap();
        assert_eq!(
            lines
                .recv_timeout(Duration::from_millis(watch::FALLBACK_MS + 5_000))
                .as_deref(),
            Ok("fallback wake"),
            "status --follow must rescan without a file notification within the fallback interval"
        );
        assert!(
            changed.elapsed() >= Duration::from_millis(watch::FALLBACK_MS - 2_000),
            "the out-of-directory write must be observed by the fallback, after {:?}",
            changed.elapsed()
        );
    }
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
fn stall_alert_captures_artifact() {
    let s = Store::new();
    s.start("dispatcher");
    s.tick(START + 1, false);
    let artifact = s.status()["stuck"][0]["forensics"]
        .as_str()
        .map(std::path::PathBuf::from);
    assert!(
        artifact.is_some_and(|dir| dir.starts_with(s.path().join("forensics"))
            && dir.join("events.jsonl").is_file()
            && dir.join("capture.json").is_file()),
        "stall keeps a forensics manifest and store snapshot"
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

#[test]
fn continuation_watch_source_size_follows_pd8() {
    for (name, source) in [
        ("watch", include_str!("../src/orch/watch.rs")),
        ("forensics", include_str!("../src/orch/forensics.rs")),
    ] {
        assert!(
            source.lines().count() <= 800,
            "{name} exceeds the PD8 limit of 800 source lines"
        );
    }
    let entry_lines = include_str!("no_silent_waits.rs").lines().count();
    assert!(
        entry_lines < 1_000,
        "no_silent_waits test entry must stay below 1,000 lines, found {entry_lines}"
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
fn ci_failure_recorded_by_engine_without_model() {
    let s = Store::new();
    s.event(
        "ci_result",
        START,
        json!({"run_id":317,"tree":"abc","conclusion":"failure","job_log":"test calc failed"}),
    );
    s.tick(START + 1, true);
    let record = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    assert!(
        record.contains("test calc failed")
            && record.contains("fulltest --external")
            && record.contains("\"run_id\":317"),
        "CI failure preserves external provenance and job log"
    );
}

#[test]
fn infra_failure_classified_before_retrigger() {
    let s = Store::new();
    for attempt in 1..=2 {
        s.event("ci_result", START + attempt, json!({"run_id":317,"run_attempt":attempt,"tree":"abc","conclusion":"startup_failure","job_log":"failed to provision runner"}));
        s.tick(START + attempt, true);
    }
    let file = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    let records: Vec<Value> = file
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        records.len() == 2
            && records[0]["class"] == "infrastructure"
            && records[0]["retrigger"] == true
            && records[1]["retrigger"] == false,
        "only one classified infrastructure failure earns a fresh CI run"
    );
}

#[test]
fn stalled_merge_candidate_alerts() {
    let s = Store::new();
    s.start("merge_queue");
    fault(&s, FALLBACK, true, "deadline_elapsed", "alert");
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
fn forensics_summary_bounded() {
    let stacks = (0..50)
        .map(|i| format!("thread {i}\n[<00>] {i}{}", "x".repeat(300)))
        .collect::<Vec<_>>()
        .join("\n");
    let summary = axiom::orch::forensics::summarize_stacks(&stacks);
    let rows = summary["top_frames"].as_array().unwrap();
    assert_eq!(
        summary["distinct_frames"], 50,
        "the reducer counts all distinct frames"
    );
    assert!(
        rows.len() == 10
            && rows
                .iter()
                .all(|r| r["frame"].as_str().unwrap_or("").len() <= 160),
        "only bounded frame summaries are returned"
    );
}

#[test]
fn events_and_receipts_loaded_one_row_per_record() {
    let s = Store::new();
    s.start("codex");
    s.event("heartbeat", START + 1, json!({}));
    s.receipt("open", None);
    s.receipt("settle", Some("completed"));
    for name in ["events.jsonl", "receipts/attempts.jsonl"] {
        let path = s.path().join(name);
        let original = fs::read(&path).unwrap();
        let result = axiom::orch::forensics::query::inspect(&path).unwrap();
        assert_eq!(
            result["query"], "records_by_kind",
            "the query name is recorded with its rows"
        );
        assert_eq!(
            result["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["value"].as_u64().unwrap())
                .sum::<u64>(),
            2,
            "each source record contributes exactly once"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            original,
            "querying must not mutate the capture"
        );
    }
}

#[test]
fn test_format_detected_and_large_artifact_never_inlined() {
    let s = Store::new();
    let path = s.path().join("unknown.data");
    let large = "untrusted frame name".repeat(30_000);
    fs::write(
        &path,
        json!({"traceEvents":[{"ph":"X","name":large,"dur":42}]}).to_string(),
    )
    .unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["format"], "trace_json",
        "content identifies a trace despite its filename"
    );
    assert!(
        result.to_string().len() < 512,
        "large artifacts are never inlined into the report"
    );
}

#[test]
fn test_hot_path_query_recorded_with_result_rows() {
    let s = Store::new();
    let path = s.path().join("profile.cpuprofile");
    fs::write(&path, json!({"nodes":[{"id":1,"callFrame":{"functionName":"root"},"children":[2]},{"id":2,"callFrame":{"functionName":"hot","url":"app.js","lineNumber":9}}],"samples":[2,1,2],"timeDeltas":[40,2,60]}).to_string()).unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["query"], "top_self_time_us",
        "the hot-path query is named"
    );
    assert_eq!(
        result["rows"][0],
        json!({"name":"hot","value":100}),
        "sample deltas score the hottest frame"
    );
    assert_eq!(
        result["hot_path"][0]["url"], "app.js",
        "the hot frame is attributed to source"
    );
    assert_eq!(
        result["hot_path"][1]["frame"], "root",
        "the hot path walks from the leaf to its caller"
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

#[test]
fn failed_workers_get_cause_specific_fenced_recommendations() {
    for (cause, pick) in [
        ("context_limit", "smaller_scope"),
        ("transport", "same_brief"),
        ("tool_error", "change_route"),
    ] {
        let s = Store::new();
        s.start("codex");
        s.event(
            "worker_failure",
            START + 1,
            json!({"id":"wait-1", "attempt":"stale", "cause":"tool_error"}),
        );
        s.event(
            "worker_failure",
            START + 2,
            json!({"id":"wait-1", "attempt":"a1", "cause":cause}),
        );
        let rows = s.tick(START + 2, true);
        assert!(
            rows.iter()
                .any(|r| r["attempt"] == "a1" && r["why"] == cause && r["redispatch"] == pick),
            "watch must recommend {pick} for fenced {cause}: {rows:?}"
        );
        assert!(
            s.tick(START + 3, true).is_empty(),
            "do not redispatch the same incident twice"
        );
    }
}

#[test]
fn two_distinct_failed_fixes_rebrief_across_attempts() {
    let s = Store::new();
    for (i, id) in ["fix-1", "fix-1", "fix-2"].into_iter().enumerate() {
        s.event(
            "worker_fix_result",
            START - 3 + i as u64,
            json!({"fix_id":id,"outcome":"failed"}),
        );
    }
    s.start("codex");
    s.event(
        "worker_failure",
        START + 1,
        json!({"id":"wait-1", "attempt":"a1", "cause":"transport"}),
    );
    let rows = s.tick(START + 1, true);
    assert!(
        rows.iter().any(|r| r["attempt"] == "a1"
            && r["redispatch"] == "rebrief"
            && r["failed_fixes"] == 2),
        "the third blind fix must be replaced by a fenced rebrief: {rows:?}"
    );
}

#[test]
fn heap_query_finds_a_strong_shortest_retainer_chain() {
    let s = Store::new();
    let path = s.path().join("heap.heapsnapshot");
    let bytes = json!({"snapshot":{"meta":{"node_fields":["type","name","id","self_size","edge_count"],
        "edge_fields":["type","name_or_index","to_node"],"edge_types":[["property","weak"],"string_or_number","node"]}},
        "nodes":[0,0,1,0,2, 0,1,2,100,0, 0,2,3,1,1], "edges":[1,3,5, 0,4,10, 0,5,5],
        "strings":["GC roots","leak","owner","weakShortcut","global","cache"]}).to_string();
    fs::write(&path, &bytes).unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["retainer_chain"]["rows"],
        json!([
            {"id":1,"name":"GC roots","via":null}, {"id":3,"name":"owner","via":"global"}, {"id":2,"name":"leak","via":"cache"}
        ]),
        "heap query must ignore the shorter weak edge and prove the strong root path"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), bytes);
}

#[test]
fn minidump_reduces_threads_without_claiming_symbolized_frames() {
    let s = Store::new();
    let path = s.path().join("stack.dmp");
    let mut dump = vec![0; 96];
    dump[..4].copy_from_slice(b"MDMP");
    for (at, n) in [
        (4, 0xA793_u32),
        (8, 1),
        (12, 32),
        (32, 3),
        (36, 52),
        (40, 44),
        (44, 1),
        (48, 42),
        (72, 0x2000),
        (80, 0),
        (84, 96),
    ] {
        dump[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    fs::write(&path, &dump).unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["rows"][0],
        json!({"thread_id":42,"stack_start":"0x2000","stack_bytes":0,"context_bytes":0}),
        "minidump reduction must report captured thread stack metadata"
    );
    assert_eq!(result["symbolization"]["tool"], "WinDbg (cdb.exe)");
    assert_eq!(fs::read(path).unwrap(), dump);
}

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

fn ci_start(s: &Store) {
    s.event(
        "ci_watch_started",
        START,
        json!({"repo":"owner/project","pr":9,"tree":HEAD,"allow_retrigger":true}),
    );
}

#[test]
fn fake_gh_classifies_before_one_fresh_retrigger_and_records_logs() {
    let s = Store::new();
    ci_start(&s);
    let mut retriggers = 0;
    for (i, conclusion) in ["startup_failure", "startup_failure", "failure"]
        .into_iter()
        .enumerate()
    {
        let gh = |argv: &[&str]| {
            match argv {
            ["api", "graphql", ..] => Ok(json!({"data":{"repository":{"pullRequest":{
                "headRefOid":HEAD,"state":"OPEN","isDraft":false,"mergeStateStatus":"BLOCKED","reviewDecision":null,
                "reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":false}},
                "commits":{"nodes":[{"commit":{"oid":HEAD,"statusCheckRollup":{"state":"FAILURE"}}}]}
            }}}}).to_string()),
            ["api", endpoint] if endpoint.contains("/actions/runs?") => Ok(json!({"workflow_runs":[{
                "id":317,"head_sha":HEAD,"run_attempt":i + 1,"status":"completed","conclusion":conclusion
            }]}).to_string()),
            ["run", "view", "317", "--repo", "owner/project", "--attempt", _, "--log-failed"] => Ok(format!("actual log from attempt {}", i + 1)),
            ["run", "rerun", "317", "--repo", "owner/project"] => {
                let journal = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
                assert!(journal.contains("infrastructure") && journal.contains("actual log from attempt 1"), "classification and log must be durable before rerun");
                retriggers += 1;
                Ok(String::new())
            }
            _ => panic!("unexpected fake gh call: {argv:?}"),
        }
        };
        let result = watch::poll_ci_with(s.path(), START + i as u64 * watch::FALLBACK_MS, gh);
        assert!(
            result.is_ok(),
            "watch-pr must consume forge evidence through fake gh: {result:?}"
        );
    }
    assert_eq!(
        retriggers, 1,
        "only one whole-run retrigger for the immutable head"
    );
    let logs = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    assert!(logs.contains("actual log from attempt 3") && logs.contains("test_or_unknown_failure"));
}

#[test]
fn fake_gh_never_retries_forbidden_and_respects_deadline() {
    let s = Store::new();
    ci_start(&s);
    let mut calls = 0;
    for at in [START, START + watch::FALLBACK_MS, START + 3_600_000] {
        let _ = watch::poll_ci_with(s.path(), at, |_| {
            calls += 1;
            Err(axiom::base::Failure::new(
                "security_403",
                "fixture forbidden",
            ))
        });
    }
    assert_eq!(
        calls, 1,
        "403 must latch and never query or rerun the frozen target again"
    );
    let evidence = fs::read_to_string(s.path().join("ci-watch.jsonl")).unwrap_or_default();
    assert!(
        evidence.contains("security_403"),
        "403 must be durable owner-visible evidence"
    );
    let late = Store::new();
    ci_start(&late);
    let _ = watch::poll_ci_with(late.path(), START + 3_600_000, |_| {
        panic!("expired watch queried gh")
    });
    let evidence = fs::read_to_string(late.path().join("ci-watch.jsonl")).unwrap_or_default();
    assert!(
        evidence.contains("deadline_elapsed"),
        "expired watch must never masquerade as green"
    );
}

#[test]
fn continuation_ci_observes_workflows_beyond_the_first_page() {
    let s = Store::new();
    ci_start(&s);
    watch::poll_ci_with(s.path(), START, |args| match args {
        ["api","graphql",..] => Ok(json!({"data":{"repository":{"pullRequest":{
            "headRefOid":HEAD,"state":"OPEN","mergeable":"MERGEABLE","isDraft":false,"mergeStateStatus":"CLEAN","reviewDecision":"APPROVED",
            "reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":false}},"commits":{"nodes":[{"commit":{"oid":HEAD,"statusCheckRollup":{"state":"SUCCESS"}}}]}
        }}}}).to_string()),
        ["api", endpoint] if endpoint.contains("page=2") => Ok(json!({"total_count":101,"workflow_runs":[{"id":101,"head_sha":HEAD,"status":"completed","run_attempt":1,"conclusion":"success"}]}).to_string()),
        ["api", _] => Ok(json!({"total_count":101,"workflow_runs":(1..=100).map(|id| json!({"id":id,"head_sha":HEAD,"status":"completed","run_attempt":1,"conclusion":"success"})).collect::<Vec<_>>()} ).to_string()),
        _ => Err(axiom::base::Failure::new("fixture","unexpected gh operation")),
    }).unwrap();
    let records = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    assert_eq!(
        records.lines().count(),
        101,
        "every matching workflow run, including later pages, must have evidence"
    );
}

#[test]
fn fake_gh_reads_later_review_threads_before_declaring_clean() {
    let s = Store::new();
    ci_start(&s);
    let mut pages = 0;
    watch::poll_ci_with(s.path(), START, |args| match args {
        ["api", "graphql", ..] => {
            pages += 1;
            let nodes = match pages {
                1 => json!([{"isResolved":true}]),
                2 => {
                    assert!(args.contains(&"cursor=second-page"));
                    json!([{"isResolved":false}])
                }
                _ => panic!("queried past the blocked review thread"),
            };
            Ok(json!({"data":{"repository":{"pullRequest":{
                "headRefOid":HEAD,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":"APPROVED",
                "reviewThreads":{"nodes":nodes,"pageInfo":{"hasNextPage":pages == 1,"endCursor":"second-page"}},
                "commits":{"nodes":[{"commit":{"oid":HEAD,"statusCheckRollup":{"state":"SUCCESS"}}}]}
            }}}}).to_string())
        }
        ["api", endpoint] if endpoint.contains("/actions/runs?") => Ok("{\"workflow_runs\":[]}".into()),
        _ => panic!("unexpected fake gh call: {args:?}"),
    }).unwrap();
    s.tick(START + 1, true);
    assert_eq!(pages, 2, "a clean first review page is not a clean PR");
    assert_eq!(
        s.status()["ci_watch"]["status"],
        "review_threads",
        "unresolved threads outrank passing CI and are visible in status"
    );
}

#[test]
fn fake_gh_honors_retry_after_before_fallback() {
    let s = Store::new();
    ci_start(&s);
    let mut calls = Vec::new();
    for at in [
        START,
        START + watch::FALLBACK_MS,
        START + 89_999,
        START + 90_000,
    ] {
        watch::poll_ci_with(s.path(), at, |_| {
            calls.push(at);
            Err(axiom::base::Failure::new("rate_limited_429", "90000"))
        })
        .unwrap();
    }
    assert_eq!(
        calls, vec![START, START + 90_000],
        "retry-after is a lower bound on the next GitHub query"
    );
}

mod watch_pr_port_tests {
    use super::*;
    use axiom::orch::watch::pr::{
        self, Check, ChecksFastPath, CommitRollup, GhGitHubReader, GitHubReader, OpenPullRequest,
        PollingOptions, PrContext, PullRequestFacts, QueryFailure, RawReviewThread, Repository,
        ReviewComment, ReviewThreadPage, RollupPage, WatchClock,
    };
    use std::collections::BTreeMap;

    fn ctx(number: u64) -> PrContext {
        PrContext {
            owner: "owner".into(),
            repo: "repo".into(),
            number,
        }
    }

    fn http_failure(code: u16) -> (tempfile::TempDir, GhGitHubReader) {
        let dir = tempfile::tempdir().unwrap();
        let gh = dir.path().join(if cfg!(windows) { "gh.cmd" } else { "gh" });
        let script = if cfg!(windows) {
            format!("@echo off\r\necho call>>\"%~dp0calls\"\r\necho HTTP {code} 1>&2\r\necho Retry-After: 123 1>&2\r\nexit /b 1\r\n")
        } else {
            format!("#!/bin/sh\necho call >> \"$(dirname \"$0\")/calls\"\necho 'HTTP {code}' >&2\necho 'Retry-After: 123' >&2\nexit 1\n")
        };
        fs::write(&gh, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        }
        (dir, GhGitHubReader::new(gh.to_string_lossy()))
    }

    #[test]
    fn continuation_denied_fast_path_stops_before_graphql() {
        let (dir, mut gh) = http_failure(403);
        let failure = pr::resolve_checks(&mut gh, &ctx(1)).unwrap_err();
        assert!(
            !failure.retryable
                && fs::read_to_string(dir.path().join("calls"))
                    .unwrap()
                    .lines()
                    .count()
                    == 1,
            "a forbidden checks query must stop before a fallback or another poll: {failure:?}"
        );
    }

    fn file_gh(dir: &Path) -> GhGitHubReader {
        let path = dir.join(if cfg!(windows) { "gh.cmd" } else { "gh" });
        let script = if cfg!(windows) {
            "@echo off\r\necho %* | findstr /C:\"--paginate\" >nul\r\nif errorlevel 1 (type \"%~dp0first.json\") else (type \"%~dp0all.json\")\r\n"
        } else {
            "#!/bin/sh\nfolder=$(dirname \"$0\")\ncase \"$*\" in *--paginate*) cat \"$folder/all.json\";; *) cat \"$folder/first.json\";; esac\n"
        };
        fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        GhGitHubReader::new(path.to_string_lossy())
    }

    #[test]
    fn transport_discovers_the_stack_beyond_three_hundred_open_prs() {
        let dir = tempfile::tempdir().unwrap();
        let list: Vec<_> = (1..=301)
            .map(|n| {
                json!({"number":n,"isCrossRepository":false,
            "baseRefName":format!("b{}",n-1),"headRefName":format!("b{n}")})
            })
            .collect();
        fs::write(
            dir.path().join("first.json"),
            serde_json::to_vec(&list[..300]).unwrap(),
        )
        .unwrap();
        fs::write(dir.path().join("all.json"), serde_json::to_vec(&list).unwrap()).unwrap();
        let stack = pr::discover_stack(&mut file_gh(dir.path()), &ctx(1)).unwrap();
        assert_eq!(
            stack.last().map(|p| p.number),
            Some(301),
            "a fixed PR-list limit must not remove the end of a connected stack"
        );
    }

    #[test]
    fn transport_retains_the_first_byte_of_large_forge_output() {
        let dir = tempfile::tempdir().unwrap();
        let v = json!({"number":1,"url":"https://github.com/owner/repo/pull/1","extra":"x".repeat(axiom::base::proc::OUTPUT_CAP+32)});
        fs::write(dir.path().join("first.json"), serde_json::to_vec(&v).unwrap()).unwrap();
        let got = file_gh(dir.path()).current_pr(None);
        assert!(
            got.is_ok_and(|pr| pr == ctx(1)),
            "complete forge evidence must retain its leading bytes beyond the process log-tail limit"
        );
    }

    #[test]
    fn transport_cli_help_exposes_the_status_entry_and_options() {
        let dir = tempfile::tempdir().unwrap();
        let help = Command::new(env!("CARGO_BIN_EXE_axiom"))
            .args(["status", "--help"])
            .env("AXIOM_HOME", dir.path())
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&help.stdout).contains("watch-pr"),
            "status help must expose its PR watcher entry point"
        );
        let (_, text) = pr::parse_args(&["--help"]).unwrap_err();
        for flag in [
            "--pr",
            "--repo",
            "--owner",
            "--stack",
            "--queued-stack",
            "--stack-prs",
            "--interval",
            "--sweep-interval",
            "--timeout",
            "--max-query-errors",
            "--allow-draft",
            "--status-only",
            "--pretty",
        ] {
            assert!(text.contains(flag), "watch-pr help must document {flag}");
        }
    }

    #[test]
    fn continuation_retry_after_respects_the_server_and_deadline() {
        for (timeout, sleep, calls, verdict) in [(0.0, 123.0, 2, "BLOCKER"), (5.0, 5.0, 1, "TIMEOUT")] {
            let (dir, mut gh) = http_failure(429);
            let mut clock = FakeClock::stepping(None, "");
            let opts = PollingOptions {
                timeout,
                max_query_errors: 2,
                ..default_opts()
            };
            let got = pr::run_simple(
                &mut gh,
                &mut clock,
                &mut |_| {},
                &[ctx(1)],
                "single",
                false,
                &opts,
            )
            .unwrap();
            assert_eq!(
                clock.sleeps,
                vec![sleep],
                "the PR CLI must honor Retry-After even when its default backoff is shorter"
            );
            assert_eq!(got["kind"], verdict);
            assert_eq!(
                fs::read_to_string(dir.path().join("calls"))
                    .unwrap()
                    .lines()
                    .count(),
                calls,
                "an expired deadline must not send an early rate-limited request"
            );
        }
    }

    #[test]
    fn continuation_incomplete_pages_cannot_publish_ready() {
        let bad = json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":true,"endCursor":null}}}}}});
        assert!(
            pr::parse_review_thread_page(&bad).is_err(),
            "a promised review page needs a usable cursor"
        );
        let mut reader = FakeReader::new();
        reader.fast_path = ChecksFastPath::Checks(vec![]);
        reader.rollup_pages = vec![
            RollupPage {
                checks: vec![passing("ci")],
                end_cursor: Some("same".into())
            };
            2
        ];
        assert!(
            pr::resolve_checks(&mut reader, &ctx(1)).is_err(),
            "a repeated rollup cursor cannot certify readiness"
        );
        reader.thread_pages = vec![
            ReviewThreadPage {
                threads: vec![],
                end_cursor: Some("same".into())
            };
            2
        ];
        assert!(
            pr::resolve_review_threads(&mut reader, &ctx(1)).is_err(),
            "a repeated review cursor cannot certify readiness"
        );
    }

    #[test]
    fn continuation_pr_progress_reaches_stdout_before_the_wait() {
        struct Observer<'a>(&'a std::cell::Cell<bool>);
        impl WatchClock for Observer<'_> {
            fn now(&self) -> f64 {
                0.0
            }
            fn observed_at(&self) -> String {
                "2026-11-20T00:00:00Z".into()
            }
            fn sleep(&mut self, _: f64) -> Result<(), String> {
                assert!(
                    self.0.get(),
                    "the queued PR verdict must reach stdout before polling sleeps"
                );
                Err("fixture stop".into())
            }
        }
        let observed = std::cell::Cell::new(false);
        let code = pr::main_to(
            &[
                "--queued-stack",
                "--stack-prs",
                "1",
                "--owner",
                "o",
                "--repo",
                "r",
            ],
            &mut FakeReader::new(),
            &mut Observer(&observed),
            &mut |line| {
                if serde_json::from_str::<Value>(line).unwrap()["kind"] == "WAITING" {
                    observed.set(true);
                }
            },
            &mut |_| {},
        );
        assert!(
            code == 1 && observed.get(),
            "a nonterminal verdict must stream from the CLI"
        );
    }

    #[test]
    fn continuation_pretty_verdicts_identify_frontier_and_blocker_evidence() {
        let showing = |value| pr::render_pretty(&value);
        assert_eq!(
            showing(json!({"kind":"QUEUE","queue":[ctx(20),ctx(21)]})),
            "QUEUE: captured 2 PRs bottom-to-top: #20,#21\n",
            "pretty queue output must identify the frozen stack"
        );
        assert_eq!(
            showing(
                json!({"kind":"WAITING","frontier":ctx(20),"reason":{"kind":"pending-checks","pending":[{}]}})
            ),
            "WAITING: frontier=#20; 1 check pending\n"
        );
        let blocker = showing(
            json!({"kind":"BLOCKER","blocker":{"kind":"failing-checks","pr":ctx(20),"ci":{"kind":"ci-github-rejected","github":{"mergeStateStatus":"BLOCKED","headRollupState":"FAILURE"}}}}),
        );
        assert!(blocker.contains("pr=20") && blocker.contains("headRollupState=FAILURE"));
        assert_eq!(
            showing(json!({"kind":"TIMEOUT","reason":{"kind":"status-unavailable"}})),
            "TIMEOUT: GitHub status remained unavailable\n"
        );
    }

    fn check(kind: &str, name: &str, state: &str) -> Check {
        Check {
            kind: kind.into(),
            name: name.into(),
            reported_state: state.into(),
            description: String::new(),
            link: String::new(),
            workflow: String::new(),
        }
    }

    fn passing(name: &str) -> Check {
        check("passed", name, "SUCCESS")
    }
    fn pending(name: &str) -> Check {
        check("pending", name, "PENDING")
    }
    fn failed(name: &str) -> Check {
        check("failed", name, "FAILURE")
    }

    fn default_opts() -> PollingOptions {
        PollingOptions {
            interval: 10.0,
            sweep_interval: 300.0,
            timeout: 0.0,
            max_query_errors: 5,
            allow_draft: false,
        }
    }

    fn default_facts(c: &PrContext) -> PullRequestFacts {
        PullRequestFacts {
            context: c.clone(),
            mergeable: "MERGEABLE".into(),
            merge_state_status: "CLEAN".into(),
            review_decision: Some("APPROVED".into()),
            head_ref_oid: Some("head".into()),
            head_ref_name: "feature".into(),
            base_ref_name: "main".into(),
            state: "OPEN".into(),
            merged_at: None,
            is_draft: false,
        }
    }

    struct FakeReader {
        calls: Vec<String>,
        origin: Option<Repository>,
        current: PrContext,
        facts: PullRequestFacts,
        open_prs: Vec<OpenPullRequest>,
        fast_path: ChecksFastPath,
        rollup_pages: Vec<RollupPage>,
        rollup_idx: usize,
        thread_pages: Vec<ReviewThreadPage>,
        thread_idx: usize,
        commit_rollups: Vec<CommitRollup>,
    }

    impl FakeReader {
        fn new() -> Self {
            let current = ctx(1);
            Self {
                calls: Vec::new(),
                origin: Some(Repository {
                    owner: "owner".into(),
                    repo: "repo".into(),
                }),
                facts: default_facts(&current),
                current,
                open_prs: Vec::new(),
                fast_path: ChecksFastPath::Checks(vec![passing("ci")]),
                rollup_pages: Vec::new(),
                rollup_idx: 0,
                thread_pages: vec![ReviewThreadPage {
                    threads: Vec::new(),
                    end_cursor: None,
                }],
                thread_idx: 0,
                commit_rollups: vec![CommitRollup {
                    oid: "head".into(),
                    state: Some("SUCCESS".into()),
                }],
            }
        }
    }

    impl GitHubReader for FakeReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> {
            self.calls.push("originRepo".into());
            Ok(self.origin.clone())
        }
        fn current_pr(&mut self, number: Option<u64>) -> Result<PrContext, QueryFailure> {
            self.calls.push("currentPr".into());
            Ok(PrContext {
                number: number.unwrap_or(self.current.number),
                ..self.current.clone()
            })
        }
        fn pull_request(&mut self, requested: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
            self.calls.push("pullRequest".into());
            let mut f = self.facts.clone();
            f.context = requested.clone();
            Ok(f)
        }
        fn open_pull_requests(
            &mut self,
            _: &Repository,
        ) -> Result<Vec<OpenPullRequest>, QueryFailure> {
            self.calls.push("openPullRequests".into());
            Ok(self.open_prs.clone())
        }
        fn checks_fast_path(&mut self, _: &PrContext) -> Result<ChecksFastPath, QueryFailure> {
            self.calls.push("checksFastPath".into());
            Ok(self.fast_path.clone())
        }
        fn check_rollup_page(
            &mut self,
            _: &PrContext,
            after: Option<&str>,
        ) -> Result<RollupPage, QueryFailure> {
            self.calls
                .push(format!("checkRollupPage:{}", after.unwrap_or("null")));
            let page = self
                .rollup_pages
                .get(self.rollup_idx)
                .cloned()
                .unwrap_or(RollupPage {
                    checks: Vec::new(),
                    end_cursor: None,
                });
            self.rollup_idx += 1;
            Ok(page)
        }
        fn review_thread_page(
            &mut self,
            _: &PrContext,
            after: Option<&str>,
        ) -> Result<ReviewThreadPage, QueryFailure> {
            self.calls
                .push(format!("reviewThreadPage:{}", after.unwrap_or("null")));
            let page = self
                .thread_pages
                .get(self.thread_idx)
                .cloned()
                .unwrap_or(ReviewThreadPage {
                    threads: Vec::new(),
                    end_cursor: None,
                });
            self.thread_idx += 1;
            Ok(page)
        }
        fn commit_rollups(&mut self, _: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> {
            self.calls.push("commitRollups".into());
            Ok(self.commit_rollups.clone())
        }
    }

    struct FakeClock {
        now: f64,
        sleeps: Vec<f64>,
        fail_on_sleep: Option<usize>,
        stop_msg: &'static str,
        timeline: Option<Vec<String>>,
    }

    impl FakeClock {
        fn fixed() -> Self {
            Self {
                now: 0.0,
                sleeps: Vec::new(),
                fail_on_sleep: Some(1),
                stop_msg: "test unexpectedly slept",
                timeline: None,
            }
        }
        fn stepping(fail_on_sleep: Option<usize>, stop_msg: &'static str) -> Self {
            Self {
                now: 0.0,
                sleeps: Vec::new(),
                fail_on_sleep,
                stop_msg,
                timeline: None,
            }
        }
    }

    impl WatchClock for FakeClock {
        fn now(&self) -> f64 {
            self.now
        }
        fn observed_at(&self) -> String {
            "2026-07-26T00:00:00.000Z".into()
        }
        fn sleep(&mut self, seconds: f64) -> Result<(), String> {
            if let Some(t) = self.timeline.as_mut() {
                t.push("sleep".into());
            }
            self.sleeps.push(seconds);
            self.now += seconds;
            if self.fail_on_sleep == Some(self.sleeps.len()) {
                return Err(self.stop_msg.into());
            }
            Ok(())
        }
    }

    #[test]
    fn watch_pr_cli_parse_args_defaults_and_queued_stack() {
        let parsed = pr::parse_args(&[]);
        assert!(
            parsed.is_ok(),
            "watch-pr parse_args must accept empty args with defaults: {parsed:?}"
        );
        let parsed = parsed.unwrap();
        assert_eq!(parsed.mode, "single");
        assert_eq!(parsed.polling.interval, 60.0);
        assert_eq!(parsed.polling.sweep_interval, 300.0);
        assert_eq!(parsed.polling.timeout, 0.0);
        assert_eq!(parsed.polling.max_query_errors, 5);
        assert!(!parsed.polling.allow_draft);

        let queued = pr::parse_args(&[
            "--queued-stack",
            "--stack-prs",
            "#10, 11,#12",
            "--interval",
            "2.5",
            "--sweep-interval",
            "30",
            "--timeout",
            "0",
            "--max-query-errors",
            "3",
            "--allow-draft",
            "--pretty",
        ])
        .unwrap();
        assert_eq!(queued.mode, "queued-stack");
        assert_eq!(queued.stack_prs, vec![10, 11, 12]);
        assert_eq!(queued.polling.interval, 2.5);
        assert_eq!(queued.polling.sweep_interval, 30.0);
        assert_eq!(queued.polling.max_query_errors, 3);
        assert!(queued.polling.allow_draft);
        assert!(queued.pretty);

        for argv in [
            &["--unknown"][..],
            &["--interval", "0"],
            &["--sweep-interval", "-1"],
            &["--timeout", "-1"],
            &["--max-query-errors", "1.5"],
            &["--stack", "--queued-stack"],
            &["--stack-prs", "1,2"],
            &["--queued-stack", "--stack-prs", "1,1"],
        ] {
            let mut reader = FakeReader::new();
            let mut clock = FakeClock::fixed();
            let (code, stdout, stderr) = pr::main_with(argv, &mut reader, &mut clock);
            assert_eq!(
                code, 64,
                "invalid watch-pr argv must exit EX_USAGE 64: {argv:?}"
            );
            assert!(stdout.is_empty(), "usage errors must not write stdout");
            assert!(
                stderr.join("").contains("error:"),
                "usage errors must include error: on stderr for {argv:?}: {stderr:?}"
            );
        }
    }

    #[test]
    fn watch_pr_cli_rendering_and_main_behaviors() {
        let status = json!({
            "schemaVersion": 1,
            "sequence": 1,
            "observedAt": "2026-07-26T00:00:00.000Z",
            "mode": "single",
            "kind": "STATUS",
            "terminal": true,
            "exitCode": 0,
            "reason": "status-only",
            "rows": [{
                "kind": "merged",
                "context": ctx(1),
                "facts": {
                    "context": ctx(1),
                    "mergeable": "MERGEABLE",
                    "mergeStateStatus": "CLEAN",
                    "reviewDecision": "APPROVED",
                    "headRefOid": "head",
                    "headRefName": "feature",
                    "baseRefName": "main",
                    "state": "MERGED",
                    "mergedAt": "now",
                    "isDraft": false
                }
            }]
        });
        let rendered_json = pr::render_json(&status);
        assert!(
            rendered_json.ends_with('\n')
                && serde_json::from_str::<Value>(&rendered_json).ok().as_ref() == Some(&status),
            "render_json must emit compact valid JSON ending in newline"
        );
        let rendered_pretty = pr::render_pretty(&status);
        assert!(
            rendered_pretty.contains("| PR | CI | Review | Merge |")
                && rendered_pretty.contains(
                    "| [#1](https://github.com/owner/repo/pull/1) | \u{2014} | \u{2014} | \u{2705} merged |"
                ),
            "render_pretty must render the Markdown status table: {rendered_pretty}"
        );

        let mut reader = FakeReader::new();
        let mut clock = FakeClock::fixed();
        let (code, stdout, stderr) = pr::main_with(&["--interval", "0"], &mut reader, &mut clock);
        assert_eq!(code, 64);
        assert!(stdout.is_empty());
        assert!(stderr
            .join("")
            .contains("option '--interval <seconds>' argument '0' is invalid"));

        let mut reader = FakeReader::new();
        let mut clock = FakeClock::fixed();
        let (code, stdout, _) = pr::main_with(
            &[
                "--owner",
                "owner",
                "--repo",
                "repo",
                "--queued-stack",
                "--stack-prs",
                "1",
                "--status-only",
            ],
            &mut reader,
            &mut clock,
        );
        assert_eq!(code, 0, "queued-stack status-only must exit 0");
        assert_eq!(stdout.len(), 1);
        let v: Value = serde_json::from_str(&stdout[0]).unwrap();
        assert_eq!(v["kind"], "STATUS");
        assert_eq!(v["terminal"], true);
        assert_eq!(v["exitCode"], 0);
        assert_eq!(v["mode"], "queued-stack");
        assert!(!stdout[0].contains("\"kind\":\"QUEUE\""));

        let mut reader = FakeReader::new();
        reader.facts.merge_state_status = "BLOCKED".into();
        reader.commit_rollups = vec![CommitRollup {
            oid: "head".into(),
            state: Some("FAILURE".into()),
        }];
        let mut clock = FakeClock::fixed();
        let (code, stdout, _) = pr::main_with(
            &["--owner", "owner", "--repo", "repo", "--pr", "1"],
            &mut reader,
            &mut clock,
        );
        assert_eq!(code, 4, "hidden GitHub-side CI refusal must return exit 4");
        let v: Value = serde_json::from_str(&stdout[0]).unwrap();
        assert_eq!(v["kind"], "BLOCKER");
        assert_eq!(v["blocker"]["kind"], "failing-checks");
        assert_eq!(v["blocker"]["ci"]["kind"], "ci-github-rejected");

        let mut reader = FakeReader::new();
        let mut clock = FakeClock::fixed();
        let (code, stdout, _) = pr::main_with(&["--help"], &mut reader, &mut clock);
        assert_eq!(code, 0);
        assert!(stdout.join("").contains("JSON (NDJSON while polling)"));
        assert!(reader.calls.is_empty());

        let home = tempfile::tempdir().unwrap();
        let cli = Command::new(env!("CARGO_BIN_EXE_axiom"))
            .env("AXIOM_HOME", home.path())
            .args(["status", "watch-pr", "--help"])
            .output()
            .unwrap();
        assert!(
            cli.status.success()
                && String::from_utf8_lossy(&cli.stdout).contains("JSON (NDJSON while polling)"),
            "axiom status watch-pr --help must delegate to watch-pr CLI"
        );
    }

    #[test]
    fn watch_pr_github_checks_fallback_and_rollup_mapping() {
        let c = ctx(42);
        let mut reader = FakeReader::new();
        reader.fast_path = ChecksFastPath::Checks(vec![passing("fast")]);
        let read = pr::resolve_checks(&mut reader, &c);
        assert!(
            read.is_ok(),
            "resolve_checks must use non-empty fast path: {read:?}"
        );
        let read = read.unwrap();
        assert_eq!(read.source, "gh-pr-checks");
        assert_eq!(read.checks[0].name, "fast");
        assert_eq!(reader.calls, vec!["checksFastPath"]);

        let mut reader = FakeReader::new();
        reader.fast_path = ChecksFastPath::Unusable {
            exit_code: 8,
            stderr: String::new(),
        };
        reader.rollup_pages = vec![
            RollupPage {
                checks: vec![passing("first")],
                end_cursor: Some("next".into()),
            },
            RollupPage {
                checks: vec![failed("second")],
                end_cursor: None,
            },
        ];
        let read = pr::resolve_checks(&mut reader, &c).unwrap();
        assert_eq!(read.source, "graphql-rollup");
        assert_eq!(
            read.checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["first", "second"]
        );
        assert_eq!(
            reader.calls,
            vec![
                "checksFastPath",
                "checkRollupPage:null",
                "checkRollupPage:next"
            ]
        );

        let mut reader = FakeReader::new();
        reader.fast_path = ChecksFastPath::Checks(vec![]);
        reader.rollup_pages = vec![RollupPage {
            checks: vec![pending("fallback")],
            end_cursor: None,
        }];
        assert_eq!(
            pr::resolve_checks(&mut reader, &c).unwrap().checks[0].name,
            "fallback"
        );

        let mut reader = FakeReader::new();
        reader.fast_path = ChecksFastPath::Unusable {
            exit_code: 8,
            stderr: "credential cannot read checks".into(),
        };
        let err = pr::resolve_checks(&mut reader, &c).unwrap_err();
        assert_eq!(err.kind, "checks-unavailable");
        assert!(err.retryable);

        for (status, conclusion, kind, state) in [
            ("IN_PROGRESS", Value::Null, "pending", "PENDING"),
            ("COMPLETED", json!("SUCCESS"), "passed", "SUCCESS"),
            ("COMPLETED", json!("NEUTRAL"), "skipped", "NEUTRAL"),
            ("COMPLETED", json!("SKIPPED"), "skipped", "SKIPPED"),
            ("COMPLETED", json!("ACTION_REQUIRED"), "failed", "ACTION_REQUIRED"),
            ("COMPLETED", json!("TIMED_OUT"), "failed", "FAILURE"),
            ("COMPLETED", json!("FUTURE_VALUE"), "failed", "FAILURE"),
        ] {
            let mapped = pr::map_rollup_node(
                &json!({"__typename":"CheckRun","name":"ci","status":status,"conclusion":conclusion}),
            )
            .unwrap()
            .unwrap();
            assert_eq!((mapped.kind.as_str(), mapped.reported_state.as_str()), (kind, state));
        }

        assert_eq!(
            pr::map_rollup_node(&json!({"__typename":"CheckRun","name":"Code Review Gate","status":"IN_PROGRESS","conclusion":null}))
                .unwrap().unwrap().kind,
            "code-review-gate"
        );
        assert_eq!(
            pr::map_rollup_node(&json!({"__typename":"StatusContext","context":"Code Review Gate","state":"PENDING"}))
                .unwrap().unwrap().kind,
            "code-review-gate"
        );
        let gate = pr::map_rollup_node(&json!({"__typename":"CheckRun","name":"Code Review Gate","status":"COMPLETED","conclusion":"ACTION_REQUIRED","description":"1 of 2 policies"}))
            .unwrap().unwrap();
        assert_eq!((gate.kind.as_str(), gate.reported_state.as_str()), ("code-review-gate", "ACTION_REQUIRED"));
        let fast_gate = pr::parse_fast_check(&json!({"name":"Code Review Gate","state":"ACTION_REQUIRED","bucket":"fail"})).unwrap();
        assert_eq!((fast_gate.kind.as_str(), fast_gate.reported_state.as_str()), ("code-review-gate", "ACTION_REQUIRED"));
        let fast_ci = pr::parse_fast_check(&json!({"name":"ci","state":"ACTION_REQUIRED","bucket":"fail"})).unwrap();
        assert_eq!((fast_ci.kind.as_str(), fast_ci.reported_state.as_str()), ("failed", "ACTION_REQUIRED"));
        assert_eq!(
            pr::map_rollup_node(&json!({"__typename":"StatusContext","context":"ci","state":"EXPECTED"}))
                .unwrap().unwrap().kind,
            "pending"
        );
        let future = pr::map_rollup_node(&json!({"__typename":"StatusContext","context":"ci","state":"FUTURE_VALUE"}))
            .unwrap().unwrap();
        assert_eq!((future.kind.as_str(), future.reported_state.as_str()), ("failed", "FUTURE_VALUE"));
        assert!(pr::map_rollup_node(&json!({"__typename":"FutureNode"})).unwrap().is_none());
    }

    #[test]
    fn watch_pr_github_closed_enums_and_bugbot_pagination() {
        let c = ctx(42);
        let raw_pr = json!({
            "mergeable": "MERGEABLE",
            "mergeStateStatus": "CLEAN",
            "reviewDecision": "APPROVED",
            "headRefOid": "head",
            "headRefName": "feature",
            "baseRefName": "main",
            "state": "OPEN",
            "mergedAt": null,
            "isDraft": false
        });
        let mut conflicting = raw_pr.clone();
        conflicting["mergeStateStatus"] = json!("CONFLICTING");
        let parsed = pr::parse_pull_request(&conflicting, &c);
        assert!(
            parsed.is_ok() && parsed.as_ref().unwrap().merge_state_status == "CONFLICTING",
            "parse_pull_request must accept CONFLICTING: {parsed:?}"
        );
        let mut empty_dec = raw_pr.clone();
        empty_dec["reviewDecision"] = json!("");
        assert_eq!(pr::parse_pull_request(&empty_dec, &c).unwrap().review_decision, None);

        let mut bad_dec = raw_pr.clone();
        bad_dec["reviewDecision"] = json!("MAYBE");
        assert!(pr::parse_pull_request(&bad_dec, &c).is_err());

        let mut future_state = raw_pr.clone();
        future_state["mergeStateStatus"] = json!("FUTURE_STATE");
        let err = pr::parse_pull_request(&future_state, &c).unwrap_err();
        assert_eq!(err.kind, "missing-key");
        assert!(err.retryable);
        assert_eq!(err.raw_value.as_deref(), Some("\"FUTURE_STATE\""));

        let response = json!({"data":{"repository":{"pullRequest":{"reviewThreads":{
            "pageInfo":{"hasNextPage":false,"endCursor":null},
            "nodes":[
                {"id":"one","isResolved":false,"comments":{"nodes":[{"body":"RUN_ID: run-1","createdAt":"now","path":"a.ts","line":1,"author":{"login":"bugbot"}}]}},
                {"id":"two","isResolved":false,"comments":{"nodes":[{"body":"CURSOR_AUTOMATION_ID: run-2 severity high","createdAt":"now","path":null,"line":null,"author":{"login":"cursor"}}]}},
                {"id":"resolved","isResolved":true,"comments":{"nodes":[{"body":"RUN_ID: run-3","createdAt":"now","path":null,"line":null,"author":{"login":"bugbot"}}]}}
            ]
        }}}}});
        let page = pr::parse_review_thread_page(&response).unwrap();
        let threads = pr::build_review_threads(&page.threads);
        assert_eq!(threads.len(), 2);
        assert!(threads.iter().all(|t| t.is_bugbot && t.bugbot_review_passes == 3));

        let mk_thread = |id: &str, resolved: bool, author: &str, body: &str| RawReviewThread {
            id: id.into(),
            resolved,
            first_comment: Some(ReviewComment {
                author_login: Some(author.into()),
                body: body.into(),
                path: Some("a.ts".into()),
                line: Some(1),
                created_at: "now".into(),
            }),
        };
        let mut reader = FakeReader::new();
        reader.thread_pages = vec![
            ReviewThreadPage { threads: vec![mk_thread("one", false, "someone", "fix")], end_cursor: Some("next".into()) },
            ReviewThreadPage { threads: vec![mk_thread("two", false, "someone", "fix")], end_cursor: Some("last".into()) },
            ReviewThreadPage { threads: vec![mk_thread("three", false, "someone", "fix")], end_cursor: None },
        ];
        let all = pr::resolve_review_threads(&mut reader, &c).unwrap();
        assert_eq!(all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["one", "two", "three"]);
        assert_eq!(reader.calls, vec!["reviewThreadPage:null", "reviewThreadPage:next", "reviewThreadPage:last"]);

        let mut reader = FakeReader::new();
        reader.thread_pages = vec![
            ReviewThreadPage { threads: vec![mk_thread("early", true, "someone", "ok")], end_cursor: Some("next".into()) },
            ReviewThreadPage { threads: vec![mk_thread("late", false, "someone", "fix")], end_cursor: None },
        ];
        assert_eq!(pr::resolve_review_threads(&mut reader, &c).unwrap().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["late"]);

        let mut reader = FakeReader::new();
        reader.thread_pages = vec![
            ReviewThreadPage { threads: vec![mk_thread("one", false, "bugbot", "RUN_ID: run-1")], end_cursor: Some("next".into()) },
            ReviewThreadPage { threads: vec![mk_thread("two", false, "bugbot", "RUN_ID: run-2")], end_cursor: None },
        ];
        let bugbot = pr::resolve_review_threads(&mut reader, &c).unwrap();
        assert_eq!(bugbot.iter().map(|t| t.bugbot_review_passes).collect::<Vec<_>>(), vec![2, 2]);

        let missing_page_info = json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}});
        assert!(pr::parse_review_thread_page(&missing_page_info).is_err());
    }

    #[test]
    fn watch_pr_github_context_stack_and_fake_gh_fork_identity() {
        let c = ctx(42);
        let mut reader = FakeReader::new();
        let explicit = pr::resolve_context(&mut reader, Some("explicit"), Some("repo"), Some(42));
        assert!(
            explicit.is_ok()
                && explicit.as_ref().unwrap() == &PrContext { owner: "explicit".into(), repo: "repo".into(), number: 42 },
            "resolve_context must return explicit coordinates without reader calls: {explicit:?}"
        );
        assert!(reader.calls.is_empty());

        let mut reader = FakeReader::new();
        reader.origin = Some(Repository { owner: "local".into(), repo: "checkout".into() });
        let from_origin = pr::resolve_context(&mut reader, None, None, Some(42)).unwrap();
        assert_eq!(from_origin, PrContext { owner: "local".into(), repo: "checkout".into(), number: 42 });
        assert_eq!(reader.calls, vec!["originRepo"]);

        let ordered = pr::order_stack(
            &c,
            &[
                OpenPullRequest { number: 41, head_ref_name: "base-feature".into(), base_ref_name: "main".into(), is_cross_repository: false },
                OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "base-feature".into(), is_cross_repository: false },
                OpenPullRequest { number: 43, head_ref_name: "upstack".into(), base_ref_name: "feature".into(), is_cross_repository: false },
            ],
        );
        assert_eq!(ordered.iter().map(|p| p.number).collect::<Vec<_>>(), vec![41, 42, 43]);

        let fork_parent = pr::order_stack(
            &c,
            &[
                OpenPullRequest { number: 41, head_ref_name: "base-feature".into(), base_ref_name: "main".into(), is_cross_repository: true },
                OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "base-feature".into(), is_cross_repository: false },
            ],
        );
        assert_eq!(fork_parent.iter().map(|p| p.number).collect::<Vec<_>>(), vec![42]);

        let fork_child = pr::order_stack(
            &c,
            &[
                OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "main".into(), is_cross_repository: true },
                OpenPullRequest { number: 43, head_ref_name: "upstack".into(), base_ref_name: "feature".into(), is_cross_repository: false },
            ],
        );
        assert_eq!(fork_child.iter().map(|p| p.number).collect::<Vec<_>>(), vec![42]);

        let fork_loop = pr::order_stack(
            &c,
            &[
                OpenPullRequest { number: 41, head_ref_name: "main".into(), base_ref_name: "main".into(), is_cross_repository: true },
                OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "main".into(), is_cross_repository: false },
            ],
        );
        assert_eq!(fork_loop.iter().map(|p| p.number).collect::<Vec<_>>(), vec![42]);

        let dir = tempfile::tempdir().unwrap();
        let fake_gh = if cfg!(windows) {
            let p = dir.path().join("fake-gh.cmd");
            fs::write(
                &p,
                "@echo off\r\necho %* | findstr /C:\"number,headRefName,baseRefName,isCrossRepository\" >nul || exit /b 2\r\necho [{\"number\":42,\"headRefName\":\"feature\",\"baseRefName\":\"main\",\"isCrossRepository\":true}]\r\n",
            )
            .unwrap();
            p
        } else {
            let p = dir.path().join("fake-gh");
            fs::write(
                &p,
                "#!/bin/sh\ncase \"$*\" in *number,headRefName,baseRefName,isCrossRepository*) ;; *) exit 2 ;; esac\nprintf '%s\\n' '[{\"number\":42,\"headRefName\":\"feature\",\"baseRefName\":\"main\",\"isCrossRepository\":true}]'\n",
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            }
            p
        };
        let mut gh_reader = GhGitHubReader::new(fake_gh.to_string_lossy().to_string());
        let open = gh_reader
            .open_pull_requests(&Repository {
                owner: "owner".into(),
                repo: "repo".into(),
            })
            .unwrap();
        assert_eq!(
            open,
            vec![OpenPullRequest {
                number: 42,
                head_ref_name: "feature".into(),
                base_ref_name: "main".into(),
                is_cross_repository: true,
            }]
        );
    }

    #[test]
    fn watch_pr_policy_readiness_truth_table_and_snapshot_planning() {
        for (merge_state, rollup, expected) in [
            ("BLOCKED", Some("FAILURE"), "refused"),
            ("BLOCKED", Some("ERROR"), "refused"),
            ("BLOCKED", Some("PENDING"), "allowed"),
            ("UNSTABLE", Some("FAILURE"), "allowed"),
            ("UNKNOWN", Some("ERROR"), "allowed"),
            ("UNKNOWN", Some("EXPECTED"), "allowed"),
            ("UNKNOWN", Some("FAILURE"), "allowed"),
            ("UNKNOWN", Some("PENDING"), "allowed"),
            ("UNKNOWN", Some("SUCCESS"), "allowed"),
            ("UNKNOWN", None, "allowed"),
            ("CLEAN", Some("SUCCESS"), "allowed"),
        ] {
            let got = pr::assess_github_merge(merge_state, rollup);
            assert_eq!(
                got.kind, expected,
                "readiness truth table mismatch for ({merge_state}, {rollup:?}): {got:?}"
            );
        }

        let mut reader = FakeReader::new();
        reader.facts.merge_state_status = "BLOCKED".into();
        reader.commit_rollups = vec![CommitRollup { oid: "head".into(), state: Some("FAILURE".into()) }];
        let snap = pr::read_snapshot(&mut reader, &ctx(1), true, false).unwrap();
        assert_eq!(snap["kind"], "open");
        assert_eq!(snap["ci"]["kind"], "ci-github-rejected");
        let classified = pr::classify_pr(&snap, false);
        assert_eq!(classified["kind"], "blocker");
        assert_eq!(classified["blocker"]["kind"], "failing-checks");

        let mut reader = FakeReader::new();
        reader.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
        let snap = pr::read_snapshot(&mut reader, &ctx(2), false, false).unwrap();
        assert_eq!(snap["ci"]["kind"], "ci-pending");
        assert_eq!(reader.calls, vec!["pullRequest", "reviewThreadPage:null", "checksFastPath"]);

        let mut settled = FakeReader::new();
        pr::read_snapshot(&mut settled, &ctx(3), false, false).unwrap();
        assert!(settled.calls.contains(&"commitRollups".to_string()));

        let mut failed_reader = FakeReader::new();
        failed_reader.fast_path = ChecksFastPath::Checks(vec![failed("ci")]);
        pr::read_snapshot(&mut failed_reader, &ctx(4), false, false).unwrap();
        assert!(failed_reader.calls.contains(&"commitRollups".to_string()));

        let mut merged = FakeReader::new();
        merged.facts.state = "MERGED".into();
        merged.facts.merged_at = Some("2026-07-26T00:00:00Z".into());
        assert_eq!(pr::read_snapshot(&mut merged, &ctx(5), true, false).unwrap()["kind"], "merged");
        assert_eq!(merged.calls, vec!["pullRequest"]);
    }

    #[test]
    fn watch_pr_policy_tier_major_stack_and_draft_gate() {
        let mut r1 = FakeReader::new();
        r1.fast_path = ChecksFastPath::Checks(vec![failed("ci")]);
        r1.commit_rollups = vec![CommitRollup { oid: "head".into(), state: Some("FAILURE".into()) }];
        let frontier = pr::read_snapshot(&mut r1, &ctx(10), false, false);
        assert!(
            frontier.is_ok(),
            "read_snapshot must build snapshots for tier-major stack decisions: {frontier:?}"
        );
        let frontier = frontier.unwrap();

        let mut r2 = FakeReader::new();
        r2.facts.mergeable = "CONFLICTING".into();
        let upstack = pr::read_snapshot(&mut r2, &ctx(11), false, false).unwrap();
        let decision = pr::select_tier_major_stack_decision(&[frontier, upstack], false);
        assert_eq!(decision["kind"], "blocker");
        assert_eq!(decision["blocker"]["kind"], "merge-conflicts");
        assert_eq!(decision["blocker"]["pr"]["number"], 11);

        let mut r_bot = FakeReader::new();
        let ready_bottom = pr::read_snapshot(&mut r_bot, &ctx(20), false, false).unwrap();
        let mut r_up = FakeReader::new();
        r_up.fast_path = ChecksFastPath::Checks(vec![pending("upstack-build")]);
        let pending_up = pr::read_snapshot(&mut r_up, &ctx(21), false, false).unwrap();
        let wait = pr::select_tier_major_stack_decision(&[ready_bottom, pending_up], false);
        assert_eq!(wait["kind"], "waiting");
        assert_eq!(wait["frontier"]["number"], 21);
        assert_eq!(wait["pending"][0]["name"], "upstack-build");

        let mut draft_pending = FakeReader::new();
        draft_pending.facts.is_draft = true;
        draft_pending.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
        let dp = pr::read_snapshot(&mut draft_pending, &ctx(12), false, false).unwrap();
        assert_eq!(pr::classify_pr(&dp, false)["kind"], "waiting");

        let mut draft_settled = FakeReader::new();
        draft_settled.facts.is_draft = true;
        let ds = pr::read_snapshot(&mut draft_settled, &ctx(12), false, false).unwrap();
        let dc = pr::classify_pr(&ds, false);
        assert_eq!(dc["kind"], "blocker");
        assert_eq!(dc["blocker"]["kind"], "merge-gate");
        assert_eq!(dc["blocker"]["reason"], "draft-pr");
    }

    #[test]
    fn watch_pr_policy_queued_stack_cadence_and_deadlines() {
        assert_eq!(
            (
                pr::query_backoff_seconds(1.0, 1),
                pr::query_backoff_seconds(1.0, 2),
                pr::query_backoff_seconds(60.0, 4)
            ),
            (60.0, 120.0, 300.0),
            "query_backoff_seconds must enforce floor 60, doubling, cap 300"
        );

        let opts = default_opts();
        let open_snap = |n: u64| {
            let mut r = FakeReader::new();
            pr::read_snapshot(&mut r, &ctx(n), false, false).unwrap()
        };

        let q = vec![ctx(20), ctx(21), ctx(22)];
        let state = pr::create_queue_state(q.clone(), 0.0);
        let (state, _) = pr::apply_queue_snapshot(state, open_snap(20), 0.0, &opts).unwrap();
        assert_eq!(state.work, Some(pr::QueueWork::WholeStackSweep(vec![ctx(21), ctx(22)])));
        let (state, _) = pr::apply_queue_snapshot(state, open_snap(21), 60.0, &opts).unwrap();
        assert_eq!(state.work, Some(pr::QueueWork::WholeStackSweep(vec![ctx(22)])));

        let q2 = vec![ctx(30), ctx(31)];
        let state = pr::create_queue_state(q2, 0.0);
        let (state, done1) = pr::apply_queue_snapshot(state, open_snap(30), 0.0, &opts).unwrap();
        assert!(done1.is_none());
        let (state, done2) = pr::apply_queue_snapshot(state, open_snap(31), 5.0, &opts).unwrap();
        let rows = done2.unwrap();
        assert_eq!(rows.iter().map(|r| r["context"]["number"].as_u64().unwrap()).collect::<Vec<_>>(), vec![30, 31]);
        assert_eq!(state.next_sweep_at, 305.0);

        let timeline = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        struct SharedClock {
            now: f64,
            sleeps: usize,
            stop_at: usize,
            stop_msg: &'static str,
            timeline: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        }
        impl WatchClock for SharedClock {
            fn now(&self) -> f64 { self.now }
            fn observed_at(&self) -> String { "2026-07-26T00:00:00.000Z".into() }
            fn sleep(&mut self, s: f64) -> Result<(), String> {
                self.timeline.borrow_mut().push("sleep".into());
                self.now += s;
                self.sleeps += 1;
                if self.sleeps == self.stop_at { return Err(self.stop_msg.into()); }
                Ok(())
            }
        }
        struct TimelineReader {
            base: FakeReader,
            fail_pr: u64,
            fail_next: bool,
            timeline: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        }
        impl GitHubReader for TimelineReader {
            fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.base.origin_repo() }
            fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.base.current_pr(n) }
            fn pull_request(&mut self, pr: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
                if pr.number == self.fail_pr && self.fail_next {
                    self.fail_next = false;
                    self.timeline.borrow_mut().push(format!("fail:{}", pr.number));
                    return Err(QueryFailure { kind: "command-exit".into(), retryable: true, detail: "rate limited".into(), code: Some(1), raw_value: None });
                }
                self.timeline.borrow_mut().push(format!("read:{}", pr.number));
                self.base.pull_request(pr)
            }
            fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.base.open_pull_requests(r) }
            fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> { self.base.checks_fast_path(c) }
            fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.base.check_rollup_page(c, a) }
            fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.base.review_thread_page(c, a) }
            fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.base.commit_rollups(c) }
        }

        let mut tr = TimelineReader { base: FakeReader::new(), fail_pr: 21, fail_next: true, timeline: timeline.clone() };
        let mut tc = SharedClock { now: 0.0, sleeps: 0, stop_at: 2, stop_msg: "stop after resume proof", timeline: timeline.clone() };
        let tl_emit = timeline.clone();
        let res = pr::run_queued(&mut tr, &mut tc, &mut |v| {
            tl_emit.borrow_mut().push(format!("emit:{}", v["kind"].as_str().unwrap_or("")));
        }, &[ctx(20), ctx(21), ctx(22)], &opts);
        assert_eq!(res.unwrap_err(), "stop after resume proof");
        assert_eq!(
            *timeline.borrow(),
            vec!["emit:QUEUE","read:20","fail:21","emit:RETRY","sleep","read:21","read:22","emit:STATUS","emit:WAITING","sleep"]
        );

        let tl2 = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        struct AdvanceReader {
            base: FakeReader,
            reads: BTreeMap<u64, usize>,
            timeline: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        }
        impl GitHubReader for AdvanceReader {
            fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.base.origin_repo() }
            fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.base.current_pr(n) }
            fn pull_request(&mut self, pr: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
                self.timeline.borrow_mut().push(format!("read:{}", pr.number));
                let mut f = self.base.pull_request(pr)?;
                let count = self.reads.entry(pr.number).or_insert(0);
                *count += 1;
                if pr.number == 40 && *count > 1 {
                    f.state = "MERGED".into();
                    f.merged_at = Some("2026-07-26T00:00:00Z".into());
                }
                Ok(f)
            }
            fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.base.open_pull_requests(r) }
            fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> { self.base.checks_fast_path(c) }
            fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.base.check_rollup_page(c, a) }
            fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.base.review_thread_page(c, a) }
            fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.base.commit_rollups(c) }
        }
        let mut ar = AdvanceReader { base: FakeReader::new(), reads: BTreeMap::new(), timeline: tl2.clone() };
        let mut ac = SharedClock { now: 0.0, sleeps: 0, stop_at: 2, stop_msg: "stop after advance proof", timeline: tl2.clone() };
        let tl2_emit = tl2.clone();
        let res = pr::run_queued(&mut ar, &mut ac, &mut |v| {
            tl2_emit.borrow_mut().push(format!("emit:{}", v["kind"].as_str().unwrap_or("")));
        }, &[ctx(40), ctx(41)], &opts);
        assert_eq!(res.unwrap_err(), "stop after advance proof");
        let events = tl2.borrow();
        let first_sleep = events.iter().position(|e| e == "sleep").unwrap();
        assert_eq!(&events[first_sleep..first_sleep + 5], &["sleep", "read:40", "emit:ADVANCE", "read:41", "emit:WAITING"]);

        let q50 = pr::create_queue_state(vec![ctx(50)], 0.0);
        let (q50, _) = pr::apply_queue_snapshot(q50, open_snap(50), 0.0, &opts).unwrap();
        let e1 = pr::evaluate_queue(&q50, 0.0, &opts);
        assert_eq!((e1["kind"].as_str(), e1["emit"].as_bool()), (Some("waiting"), Some(true)));
        let mut q50_after = q50.clone();
        q50_after.frontier = Some(ctx(50));
        q50_after.last_wait_key = e1["lastWaitKey"].as_str().map(str::to_owned);
        let e2 = pr::evaluate_queue(&q50_after, 10.0, &opts);
        assert_eq!((e2["kind"].as_str(), e2["emit"].as_bool()), (Some("waiting"), Some(false)));
        let planned = pr::plan_queue(q50_after, 300.0);
        assert!(matches!(planned.work, Some(pr::QueueWork::WholeStackSweep(_))));

        struct AlwaysFailReader(FakeReader);
        impl GitHubReader for AlwaysFailReader {
            fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.0.origin_repo() }
            fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.0.current_pr(n) }
            fn pull_request(&mut self, _: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
                Err(QueryFailure { kind: "command-exit".into(), retryable: true, detail: "temporary failure".into(), code: Some(1), raw_value: None })
            }
            fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.0.open_pull_requests(r) }
            fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> { self.0.checks_fast_path(c) }
            fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.0.check_rollup_page(c, a) }
            fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.0.review_thread_page(c, a) }
            fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.0.commit_rollups(c) }
        }
        let capped_opts = PollingOptions { interval: 60.0, timeout: 5.0, ..opts.clone() };
        for mode in ["single", "queued-stack", "query-retry"] {
            let mut clock = FakeClock::stepping(None, "");
            let verdict = if mode == "queued-stack" {
                let mut r = FakeReader::new();
                r.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
                pr::run_queued(&mut r, &mut clock, &mut |_| {}, &[ctx(1)], &capped_opts).unwrap()
            } else if mode == "query-retry" {
                let mut r = AlwaysFailReader(FakeReader::new());
                pr::run_simple(&mut r, &mut clock, &mut |_| {}, &[ctx(1)], "single", false, &capped_opts).unwrap()
            } else {
                let mut r = FakeReader::new();
                r.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
                pr::run_simple(&mut r, &mut clock, &mut |_| {}, &[ctx(1)], "single", false, &capped_opts).unwrap()
            };
            assert_eq!(verdict["kind"], "TIMEOUT", "mode {mode} must time out at deadline");
            assert_eq!(clock.sleeps, vec![5.0], "mode {mode} must cap sleep at remaining deadline");
            assert_eq!(clock.now, 5.0);
        }

        struct PendingThenPassed {
            base: FakeReader,
            reads: usize,
        }
        impl GitHubReader for PendingThenPassed {
            fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.base.origin_repo() }
            fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.base.current_pr(n) }
            fn pull_request(&mut self, c: &PrContext) -> Result<PullRequestFacts, QueryFailure> { self.base.pull_request(c) }
            fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.base.open_pull_requests(r) }
            fn checks_fast_path(&mut self, _: &PrContext) -> Result<ChecksFastPath, QueryFailure> {
                self.reads += 1;
                Ok(ChecksFastPath::Checks(vec![if self.reads == 1 { pending("ci") } else { passing("ci") }]))
            }
            fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.base.check_rollup_page(c, a) }
            fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.base.review_thread_page(c, a) }
            fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.base.commit_rollups(c) }
        }
        let mut r = PendingThenPassed { base: FakeReader::new(), reads: 0 };
        let mut clock = FakeClock::stepping(None, "");
        let verdict = pr::run_simple(
            &mut r,
            &mut clock,
            &mut |_| {},
            &[ctx(1)],
            "single",
            false,
            &PollingOptions { interval: 60.0, timeout: 0.0, ..opts },
        )
        .unwrap();
        assert_eq!(verdict["kind"], "READY");
        assert_eq!(clock.sleeps, vec![60.0]);
    }
}

#[test]
fn forensics_captures_live_stacks_via_debugger_and_summarizes_windbg_frames() {
    let s = Store::new();
    let dir = tempfile::tempdir().unwrap();
    let fake_dbg = if cfg!(windows) {
        let p = dir.path().join("fake-cdb.cmd");
        fs::write(
            &p,
            "@echo off\r\necho Microsoft (R) Windows Debugger Version 10.0\r\necho    0  Id: 1.2 Suspend: 1 Unfrozen\r\necho Child-SP          RetAddr               Call Site\r\necho 00000039`8c6ff9e8 00007ffa`655b4d0e     ntdll!NtWaitForWorkViaWorkerFactory+0x14\r\necho 00000039`8c6ffd50 00007ffa`65659c5c     KERNEL32!BaseThreadInitThunk+0x17\r\necho quit:\r\n",
        )
        .unwrap();
        p
    } else {
        let p = dir.path().join("fake-cdb");
        fs::write(
            &p,
            "#!/bin/sh\nprintf 'Microsoft (R) Windows Debugger Version 10.0\\n   0  Id: 1.2 Suspend: 1 Unfrozen\\nChild-SP          RetAddr               Call Site\\n00000039`8c6ff9e8 00007ffa`655b4d0e     ntdll!NtWaitForWorkViaWorkerFactory+0x14\\n00000039`8c6ffd50 00007ffa`65659c5c     KERNEL32!BaseThreadInitThunk+0x17\\nquit:\\n'\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    };
    let pid = std::process::id();
    let token = axiom::orch::forensics::process_start_token(pid).unwrap();
    let out = axiom::orch::forensics::capture_with_debugger(
        s.path(),
        &json!({"why":"no_progress"}),
        Some((pid, token)),
        Some(&fake_dbg),
    )
    .unwrap();
    let manifest: Value =
        serde_json::from_slice(&fs::read(out.join("capture.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["stacks"]["status"], "captured",
        "debugger capture must record captured stacks: {manifest}"
    );
    assert_eq!(
        manifest["stacks"]["file"], "debugger-stacks.txt",
        "debugger capture must persist debugger-stacks.txt: {manifest}"
    );
    let frames = manifest["stacks"]["summary"]["top_frames"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        frames
            .iter()
            .any(|f| f["frame"] == "ntdll!NtWaitForWorkViaWorkerFactory+0x14"),
        "WinDbg stack summary must extract normalized Call Site frames: {frames:?}"
    );

    let bad = axiom::orch::forensics::capture_with_debugger(
        s.path(),
        &json!({"why":"no_progress"}),
        Some((pid, token.wrapping_add(1))),
        Some(&fake_dbg),
    )
    .unwrap();
    let bad_manifest: Value =
        serde_json::from_slice(&fs::read(bad.join("capture.json")).unwrap()).unwrap();
    assert_eq!(
        bad_manifest["stacks"]["status"], "not_run",
        "mismatched process start token must refuse debugger attach"
    );

    #[cfg(windows)]
    {
        let fixture_cdb = dir.path().join("cdb.exe");
        fs::write(&fixture_cdb, b"debugger discovery fixture").unwrap();
        let cdb = axiom::orch::forensics::find_windows_debugger();
        if std::env::var("AXIOM_TEST_LIVE_CDB").as_deref() != Ok("1") {
            assert_eq!(
                cdb.as_deref(),
                Some(fixture_cdb.as_path()),
                "default debugger discovery must select cdb.exe from the temporary search root"
            );
        }
        assert!(
            cdb.is_some(),
            "installed approved WinDbg (cdbX64.exe / cdb.exe) must be discovered on Windows (PD7 / PO-67)"
        );
        let mut child = axiom::base::proc::cmd("cmd.exe")
            .args(["/d", "/q"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let cpid = child.id();
        let ctoken = axiom::orch::forensics::process_start_token(cpid).unwrap();
        let debugger = if std::env::var("AXIOM_TEST_LIVE_CDB").as_deref() == Ok("1") {
            cdb.as_deref()
        } else {
            Some(fake_dbg.as_path())
        };
        let live = axiom::orch::forensics::capture_with_debugger(
            s.path(),
            &json!({"why":"live_windows_check"}),
            Some((cpid, ctoken)),
            debugger,
        );
        let _ = child.kill();
        let _ = child.wait();
        let live_dir = live.unwrap();
        let live_manifest: Value =
            serde_json::from_slice(&fs::read(live_dir.join("capture.json")).unwrap()).unwrap();
        assert_eq!(
            live_manifest["stacks"]["status"], "captured",
            "debugger must capture the owned Windows child's stack evidence: {live_manifest}"
        );
        assert!(
            !live_manifest["stacks"]["summary"]["top_frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .is_empty(),
            "live Windows stack capture must yield summarized frames: {live_manifest}"
        );
    }
}

#[test]
fn continuation_debugger_banner_alone_is_inconclusive() {
    let s = Store::new();
    let dbg = s.path().join(if cfg!(windows) {
        "empty-cdb.cmd"
    } else {
        "empty-cdb"
    });
    fs::write(
        &dbg,
        if cfg!(windows) {
            "@echo off\r\necho Windows Debugger\r\n"
        } else {
            "#!/bin/sh\necho 'Windows Debugger'\n"
        },
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dbg, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let pid = std::process::id();
    let token = axiom::orch::forensics::process_start_token(pid).unwrap();
    let dir =
        axiom::orch::forensics::capture_with_debugger(s.path(), &Value::Null, Some((pid, token)), Some(&dbg))
            .unwrap();
    let readout: Value = serde_json::from_slice(&fs::read(dir.join("capture.json")).unwrap()).unwrap();
    assert_ne!(
        readout["stacks"]["status"], "captured",
        "a successful debugger exit without a stack frame must stay inconclusive"
    );
    let mut header = [0u8; 32];
    header[..4].copy_from_slice(b"MDMP");
    header[4..8].copy_from_slice(&0xa793_u32.to_le_bytes());
    let dump = s.path().join("empty.dmp");
    fs::write(&dump, header).unwrap();
    let inspected = axiom::orch::forensics::query::inspect_with_debugger(&dump, &dbg).unwrap();
    assert_ne!(
        inspected["symbolization"]["status"], "captured",
        "an empty debugger stream cannot prove dump symbolization"
    );
}

#[test]
fn minidump_query_with_debugger_records_symbolized_stacks_without_mutating_dump() {
    let s = Store::new();
    let path = s.path().join("stack.dmp");
    let mut dump = vec![0; 96];
    dump[..4].copy_from_slice(b"MDMP");
    for (at, n) in [
        (4, 0xA793_u32),
        (8, 1),
        (12, 32),
        (32, 3),
        (36, 52),
        (40, 44),
        (44, 1),
        (48, 42),
        (72, 0x2000),
        (80, 0),
        (84, 96),
    ] {
        dump[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    fs::write(&path, &dump).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let fake_dbg = if cfg!(windows) {
        let p = dir.path().join("fake-cdb-dump.cmd");
        fs::write(
            &p,
            "@echo off\r\necho 00000039`8c6ff9e8 00007ffa`655b4d0e     axiom!orch::watch::tick+0x42\r\necho quit:\r\n",
        )
        .unwrap();
        p
    } else {
        let p = dir.path().join("fake-cdb-dump");
        fs::write(
            &p,
            "#!/bin/sh\nprintf '00000039`8c6ff9e8 00007ffa`655b4d0e     axiom!orch::watch::tick+0x42\\nquit:\\n'\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    };
    let result = axiom::orch::forensics::query::inspect_with_debugger(&path, &fake_dbg).unwrap();
    assert_eq!(
        result["symbolization"]["status"], "captured",
        "minidump debugger query must record captured symbolization: {result}"
    );
    assert!(
        result["symbolization"]["summary"]["top_frames"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .any(|f| f["frame"] == "axiom!orch::watch::tick+0x42"),
        "minidump debugger query must summarize unwound frames: {result}"
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        dump,
        "minidump debugger query must never mutate the captured dump"
    );
}
