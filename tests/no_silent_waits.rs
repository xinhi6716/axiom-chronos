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

#[test]
fn stalled_merge_candidate_alerts() {
    let s = Store::new();
    s.start("merge_queue");
    fault(&s, FALLBACK, true, "deadline_elapsed", "alert");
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

include!("../tools/forensics/tests/capture.rs");
include!("../tools/forensics/tests/ci.rs");
include!("../tools/forensics/tests/status.rs");

#[path = "../tools/forensics/tests/watch_pr.rs"]
mod watch_pr_port_tests;
