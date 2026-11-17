mod common;

use axiom::{
    codex::AppServer,
    engine::self_check,
    orch::{self, proof},
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};

struct Fixture {
    root: tempfile::TempDir,
    store: PathBuf,
}

impl Fixture {
    fn new(scope: &str) -> Self {
        let root = common::temp();
        let store = root.path().join("orchestrate/demo");
        fs::create_dir_all(store.join("reports")).unwrap();
        let brief = store.join("one.brief");
        fs::write(
            &brief,
            format!("GOAL test\nSCOPE {scope}\nVERIFY cargo test\n"),
        )
        .unwrap();
        fs::write(
            store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tm\tbuilt\t\t\t\t{}\n",
                brief.display()
            ),
        )
        .unwrap();
        Self { root, store }
    }

    fn record_then_gate(&self, receipt: &Value) -> Option<String> {
        proof::record(&self.store, "one", receipt)
            .expect("fixture is a valid report, not necessarily passing proof");
        proof::gate(&self.store, "one").err().map(|e| e.kind)
    }

    fn rows(&self) -> Vec<Value> {
        fs::read_to_string(self.store.join("evidence/proof.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }
}

fn receipt() -> Value {
    json!({"v":1,"unit":"one","attempt_id":"a1","tree":"tree:123",
        "e01_revision":{"status":"PASS","commit":"abc123"},
        "e02_repro":{"status":"PASS","command":"cargo test --test failing_before","red_output_sha256":"a".repeat(64)},
        "e03_run":[
            {"status":"PASS","kind":"types","command":"cargo check","exit":0},
            {"status":"PASS","kind":"lint","command":"axiom lint --code","exit":0},
            {"status":"PASS","kind":"matrix","command":"cargo test","exit":0}],
        "e04_proof":{"status":"PASS","kind":"log","artifact":"reports/verify.txt"},
        "e05_limits":{"status":"PASS","not_run":[]}})
}

#[test]
fn complete_receipt_passes() {
    let f = Fixture::new("src/lib.rs");
    assert_eq!(
        f.record_then_gate(&receipt()),
        None,
        "complete C03 proof is reviewable"
    );
    assert_eq!(
        f.rows(),
        [receipt()],
        "complete proof is retained as an inspectable attempt row"
    );
    let mut next = receipt();
    next["attempt_id"] = json!("a2");
    proof::record(&f.store, "one", &next).unwrap();
    proof::record(&f.store, "one", &next).unwrap();
    assert_eq!(
        f.rows(),
        [receipt(), next],
        "retrying one receipt must preserve history without duplicating the attempt"
    );
}

#[test]
fn receipt_without_e05_refused() {
    let f = Fixture::new("src/lib.rs");
    let mut r = receipt();
    r.as_object_mut().unwrap().remove("e05_limits");
    assert_eq!(
        proof::record(&f.store, "one", &r)
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("proof_incomplete"),
        "missing limits must be refused at record time"
    );
}

#[test]
fn vacuous_check_blocks_before_review() {
    let f = Fixture::new("src/lib.rs");
    proof::record(&f.store, "one", &receipt()).unwrap();
    fs::write(
        f.store.join("reports/one.selfcheck.json"),
        json!({"findings":[
            {"kind":"vacuous_check","reference":"t1","detail":"no assertions","fixed":false},
            {"kind":"contract_mismatch","reference":"t2","detail":"wrong contract","fixed":false}
        ]})
        .to_string(),
    )
    .unwrap();
    let result =
        orch::hooks::reviewer_start(&f.store, &orch::hooks::UnitId::new("one"), f.root.path());
    let err = result.err();
    assert_eq!(
        err.as_ref().map(|e| e.kind.as_str()),
        Some("selfcheck_blocked"),
        "self-check must stop reviewer startup"
    );
    let message = err.unwrap().message;
    assert!(
        message.contains("vacuous_check") && message.contains("contract_mismatch"),
        "all unresolved findings must be named"
    );
}

#[test]
fn ui_unit_without_capture_blocked_missing_check() {
    let f = Fixture::new("src/desktop/");
    let mut r = receipt();
    r.as_object_mut().unwrap().remove("e04_proof");
    write_unvalidated(&f, &r);
    assert_eq!(
        proof::gate(&f.store, "one")
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("blocked_missing_check"),
        "missing UI proof must give a missing-check block"
    );
    assert_eq!(
        orch::read_units(&f.store).unwrap()[0].state,
        "blocked_missing_check",
        "the store must expose the blocked state"
    );
    assert!(
        orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "alert" && e.data["message"] == "missing check"),
        "a missing check raises an alert"
    );
}

fn write_unvalidated(f: &Fixture, r: &Value) {
    fs::create_dir_all(f.store.join("evidence")).unwrap();
    fs::write(f.store.join("evidence/proof.jsonl"), format!("{r}\n")).unwrap();
}

#[test]
fn ui_unit_e04_not_run_with_named_tool_blocked() {
    let f = Fixture::new("src/desktop/");
    let mut r = receipt();
    r["e04_proof"] = json!({"status":"NOT_RUN","kind":"journey","missing_tool":"capture-harness"});
    assert_eq!(
        f.record_then_gate(&r).as_deref(),
        Some("blocked_missing_check"),
        "naming the missing tool cannot waive required journey proof"
    );
    let gap = orch::events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "tool_gap")
        .map(|event| event.data);
    assert_eq!(
        gap,
        Some(
            json!({"unit":"one","class":"C01","check":"journey","missing_tool":"capture-harness"})
        ),
        "tool gap is machine-readable for supervise"
    );
}

#[test]
fn non_class_check_not_run_naming_tool_passes_and_listed() {
    let f = Fixture::new("src/lib.rs");
    let mut r = receipt();
    let skipped = json!({"check":"optional traces","reason":"unavailable on test platform","missing_tool":"tracer"});
    r["e05_limits"]["not_run"] = json!([skipped]);
    assert_eq!(
        f.record_then_gate(&r),
        None,
        "an optional skip with a named tool is allowed"
    );
    assert_eq!(
        f.rows().first().map(|r| &r["e05_limits"]["not_run"][0]),
        Some(&skipped),
        "optional NOT_RUN stays listed verbatim"
    );
}

#[test]
fn ui_receipt_with_screenshot_but_no_journey_blocked() {
    let f = Fixture::new("src/desktop/mod.rs");
    let mut r = receipt();
    r["e04_proof"] = json!({"status":"PASS","kind":"screenshot","artifact":"reports/screen.png"});
    assert_eq!(
        f.record_then_gate(&r).as_deref(),
        Some("blocked_missing_check"),
        "a screenshot is not journey proof"
    );
}

#[test]
fn writing_journey_without_side_effect_check_blocked() {
    let f = Fixture::new("src/desktop/mod.rs");
    let mut r = receipt();
    r["e04_proof"] = json!({"status":"PASS","kind":"journey","artifact":"reports/trace.txt","feature":"save-note","end_state":"note saved","writes":true});
    assert_eq!(
        f.record_then_gate(&r).as_deref(),
        Some("blocked_missing_check"),
        "writing journey must prove its side effects"
    );
    r["e04_proof"]["side_effects"] = json!({"checked":true,"store_diff":"reports/notes.diff"});
    assert_eq!(
        f.record_then_gate(&r),
        None,
        "a writing journey with checked store effects passes"
    );
}

#[test]
fn perf_unit_with_one_profile_blocked() {
    let f = Fixture::new("tests/desktop-smoke/tests/perf_run.rs");
    let mut r = receipt();
    r["e04_proof"] = json!({"status":"PASS","kind":"profile_pair","artifact":"reports/change.json","method_sha256":"b".repeat(64),"change":"reports/change.json"});
    assert_eq!(
        f.record_then_gate(&r).as_deref(),
        Some("blocked_missing_check"),
        "one profile cannot establish a comparable pair"
    );
    r["e04_proof"]["base"] = json!("reports/base.json");
    assert_eq!(
        f.record_then_gate(&r),
        None,
        "base and change profiles under one method pass"
    );
}

#[test]
fn quality_unit_without_lint_run_proof_incomplete() {
    let f = Fixture::new("src/lib.rs");
    let mut r = receipt();
    r["e03_run"].as_array_mut().unwrap().remove(1);
    assert_eq!(
        f.record_then_gate(&r).as_deref(),
        Some("proof_incomplete"),
        "passing tests and build cannot replace lint"
    );
}

fn git(repo: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fixture git: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn self_check_uses_attempt_base_and_read_only_scoped_diff() {
    let f = Fixture::new("in.txt");
    let repo = f.root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("in.txt"), "HEAD marker\n").unwrap();
    git(&repo, &["add", "in.txt"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "seed",
        ],
    );
    fs::write(repo.join("in.txt"), "attempt base marker\n").unwrap();
    let tree = orch::snapshot(&repo, &["in.txt".into()]);
    fs::create_dir(f.store.join("checkpoints")).unwrap();
    fs::write(
        f.store.join("checkpoints/one.json"),
        json!({"attempt_id":"a1","base_tree":tree}).to_string(),
    )
    .unwrap();
    fs::write(repo.join("in.txt"), "new marker\n").unwrap();
    fs::write(repo.join("out.txt"), "peer marker\n").unwrap();
    fs::write(f.store.join("one.brief"), "GOAL test\nSCOPE in.txt\nVERIFY echo ok\nCONTEXT\nFAKE_SELFCHECK {\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}\n").unwrap();
    let log = f.root.path().join("fake.log");
    let flag = format!("--fake-log={}", log.display());
    let codex =
        AppServer::new(common::fake_codex(&[&flag])).with_slots_home(f.root.path().join("slots"));
    let result = self_check::run(&codex, Some(f.root.path()), &f.store, "one", "a1", &repo);
    let log = fs::read_to_string(log).unwrap_or_default();
    assert!(
        result.is_ok(),
        "self-check fixture must complete: {result:?}"
    );
    assert!(
        log.contains("-attempt base marker")
            && log.contains("+new marker")
            && !log.contains("HEAD marker")
            && !log.contains("peer marker"),
        "self-check must see only the scoped delta from the recorded attempt base"
    );
    assert!(
        log.contains("read-only") && !log.contains("workspace-write"),
        "the judge must run read-only"
    );
}

#[test]
fn coverage_outside_scope_emits_open_check_until_follow_on_verified() {
    let f = Fixture::new("src/lib.rs");
    let report = f.store.join("reports/one.selfcheck.json");
    fs::write(&report, json!({"findings":[{"kind":"untested","reference":"tests/external.rs::regression","detail":"assert the returned value","fixed":false}]}).to_string()).unwrap();
    proof::record(&f.store, "one", &receipt()).unwrap();
    assert_eq!(
        proof::gate(&f.store, "one")
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("selfcheck_blocked"),
        "out-of-scope gaps still block the first review"
    );
    let row = orch::events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "check_obligation")
        .map(|event| event.data);
    assert!(row.as_ref().is_some_and(|r| r["row"]["kind"] == "check" && r["row"]["file"] == "tests/external.rs"), "coverage gap must become a follow-on check row");
    let _ = proof::gate(&f.store, "one");
    assert_eq!(
        orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .filter(|e| e.kind == "check_obligation")
            .count(),
        1,
        "rechecking must not duplicate follow-on work"
    );
    fs::remove_file(report).unwrap();
    assert_eq!(
        proof::done_gate(&f.store, "m")
            .err()
            .map(|e| e.kind)
            .as_deref(),
        Some("selfcheck_blocked"),
        "deleting the finding cannot close a module with an open obligation"
    );
}
