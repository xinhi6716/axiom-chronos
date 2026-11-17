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
            unit: Some("m/01".into()),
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
        watch::tick_at(self.path(), at, |_| Some(alive)).unwrap_or_default()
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
    assert!(
        fs::read(s.path().join("events.jsonl"))
            .unwrap()
            .starts_with(&original),
        "fault recovery cannot overwrite source events"
    );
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
