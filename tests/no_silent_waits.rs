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
    let mut calls = 0;
    for at in [
        START,
        START + watch::FALLBACK_MS,
        START + 89_999,
        START + 90_000,
    ] {
        watch::poll_ci_with(s.path(), at, |_| {
            calls += 1;
            Err(axiom::base::Failure::new("rate_limited_429", "90000"))
        })
        .unwrap();
    }
    assert_eq!(
        calls, 2,
        "retry-after is a lower bound on the next GitHub query"
    );
}
