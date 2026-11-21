use axiom::{goal, hook, orch};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const HEADER: &str = "kind\tcommand\texit_code\tcommit\tts\n";
const REVIEWED: &str = "2000-01-01T00:00:00.000Z";
const TESTED: &str = "2001-01-01T00:00:00.000Z";

struct Fixture {
    home: PathBuf,
    repo: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn new(root: &Path) -> Self {
        let home = root.join("home");
        let repo = root.join("project");
        fs::create_dir_all(repo.join("engine/registry")).unwrap();
        assert!(Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap()
            .success());
        fs::write(repo.join("unit.txt"), "candidate").unwrap();
        let goal = goal::open(&home, "s", "wish", Some(repo.to_str().unwrap())).unwrap();
        goal::set_mode(&home, "s", "change").unwrap();
        let store = orch::store_for_goal(&home, &goal).unwrap();
        fs::create_dir_all(store.join("reports")).unwrap();
        fs::create_dir_all(store.join("evidence")).unwrap();
        fs::write(
            store.join("unit.brief"),
            "GOAL test\nSCOPE unit.txt\nVERIFY echo ok\n",
        )
        .unwrap();
        units(&store, "verified");
        let scope = orch::snapshot(&repo, &["unit.txt".into()]);
        assert!(!scope.is_empty(), "fixture must have a git scope");
        fs::write(store.join("reports/unit.evidence.tsv"), format!(
            "{HEADER}run\tgpt-worker\t0\t{scope}\t{REVIEWED}\nverify\techo ok\t0\t{scope}\t{REVIEWED}\nreview\tclaude-review\t0\t{scope}\t{REVIEWED}\n"
        )).unwrap();
        let fixture = Self { home, repo, store };
        fixture.registry(json!({"release":true}));
        fixture
    }

    fn registry(&self, gate: Value) {
        fs::write(
            self.repo.join("engine/registry/gates.json"),
            json!({
                "version": 1, "ci_suites": ["cargo test"],
                "entries": [{"kind":"gate", "id":"ship", "value":gate}]
            })
            .to_string(),
        )
        .unwrap();
    }

    fn passes(&self) -> [Value; 2] {
        let tree = orch::snapshot(&self.repo, &[".".into()]);
        ["windows", "linux"].map(|platform| {
            json!({
                "tree":tree, "platform":platform, "command":"full fixture", "toolchain":"fixture",
                "provenance":"local", "exit":0, "ts":TESTED, "release_gates":["ship"]
            })
        })
    }

    fn full(&self, rows: &[Value]) {
        let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
        fs::write(self.store.join("evidence/full.jsonl"), text).unwrap();
    }

    fn legacy_pass(&self) {
        fs::write(
            self.store.join("reports/_full.evidence.tsv"),
            format!("{HEADER}full\ttest\t0\t\t{TESTED}\n"),
        )
        .unwrap();
    }

    fn stop_reason(&self) -> String {
        let goal = goal::load(&self.home, "s").unwrap().unwrap();
        hook::stop_reason_in(&self.home, "s", &goal)
    }

    fn blocked(&self, reason: &str) {
        let stop = self.stop_reason();
        let result = goal::set_status(&self.home, "s", "done", None);
        assert!(
            result.as_ref().is_err_and(|e| e.kind == "not_done" && e.message.contains(reason))
                && stop.contains("Completion blocker:") && stop.contains(reason)
                && goal::load(&self.home, "s").unwrap().unwrap().status == "active",
            "goal and stop hook must both report {reason:?} and keep the goal active: {result:?}, {stop}"
        );
    }

    fn completed(&self) {
        let stop = self.stop_reason();
        let result = goal::set_status(&self.home, "s", "done", None);
        assert!(
            !stop.contains("Completion blocker:")
                && result.as_ref().is_ok_and(|r| r["status"] == "completed"),
            "current Windows evidence must let the hook and goal complete: {result:?}, {stop}"
        );
    }
}

fn units(store: &Path, state: &str) {
    fs::write(
        store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nunit\tt\t{state}\t\t\t\t{}\n",
            store.join("unit.brief").display()
        ),
    )
    .unwrap();
}

#[test]
fn review_round_goal_refuses_full_test_without_candidate_and_platform() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = Fixture::new(temp.path());
    fixture.legacy_pass();
    let result = goal::set_status(&fixture.home, "s", "done", None);
    assert!(
        result.as_ref().is_err_and(|err| err.kind == "not_done"),
        "production completion must refuse a legacy FULL TEST without tree and platform: {result:?}"
    );
}

#[test]
fn review_round_3_change_without_a_project_cannot_bypass_completion() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    goal::open(home, "answer", "question", None).unwrap();
    goal::set_mode(home, "answer", "answer").unwrap();
    assert_eq!(
        goal::set_status(home, "answer", "done", None).unwrap()["status"],
        "completed"
    );
    assert_eq!(goal::load(home, "answer").unwrap().unwrap().status, "done");

    goal::open(home, "change", "change", None).unwrap();
    goal::set_mode(home, "change", "change").unwrap();
    let result = goal::set_status(home, "change", "done", None);
    let saved = goal::load(home, "change").unwrap().unwrap();
    assert!(
        result.as_ref().is_err_and(|e| e.kind == "not_done" && e.message.contains("project"))
            && saved.status == "active",
        "finishing a change without a project must name the missing project in not_done and keep the goal active: {result:?}, saved status {}",
        saved.status
    );
}

#[test]
fn stop_hook_names_the_missing_project_for_a_change_without_a_project() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let stop = |mode| {
        goal::open(home, mode, "wish", None).unwrap();
        goal::set_mode(home, mode, mode).unwrap();
        hook::handle(
            &json!({"hook_event_name": "Stop", "session_id": mode}),
            Some(home),
            false,
        )
        .expect("first Stop for an active goal must report its reason")
    };
    let answer = stop("answer");
    assert_eq!(answer["decision"], "block");
    assert!(!answer["reason"]
        .as_str()
        .unwrap()
        .contains("Completion blocker:"));

    let change = stop("change");
    assert_eq!(change["decision"], "block");
    let reason = change["reason"].as_str().unwrap();
    assert!(
        reason.contains("Completion blocker: not_done") && reason.contains("project"),
        "Stop for a change without a project must report a not_done blocker naming the missing project: {reason}"
    );
}

#[test]
fn review_round_3_hook_reports_the_missing_platform() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = Fixture::new(temp.path());
    fixture.legacy_pass();
    let [_, linux] = fixture.passes();
    fixture.full(&[linux]);
    let stop = fixture.stop_reason();
    assert!(
        stop.contains("Completion blocker:") && stop.contains("windows"),
        "the production stop hook must name the missing Windows pass: {stop}"
    );
}

#[test]
fn am122_goal_and_hook_complete_with_only_windows_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    let [windows, _] = f.passes();
    f.full(&[windows]);
    f.completed();
}

#[test]
fn am122_goal_and_hook_ignore_linux_release_gates_and_red_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    f.registry(json!({"release":true,"platform":"linux","ignored":true}));
    let [mut windows, mut linux] = f.passes();
    windows["release_gates"] = json!([]);
    linux["exit"] = json!(1);
    f.full(&[windows, linux]);
    f.completed();
}

#[test]
fn review_round_3_goal_and_hook_require_bound_release_and_platform_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    f.legacy_pass();
    let [mut windows, linux] = f.passes();
    f.full(std::slice::from_ref(&linux));
    f.blocked("windows");
    windows["tree"] = json!("tree:other");
    f.full(&[windows, linux.clone()]);
    f.blocked("windows");
    let [mut windows, _] = f.passes();
    windows["provenance"] = json!("ci");
    windows["run_id"] = json!("unattested-run");
    f.full(&[windows, linux.clone()]);
    f.blocked("windows");
    let [mut windows, _] = f.passes();
    windows["release_gates"] = json!([]);
    f.full(&[windows, linux]);
    f.blocked("ship");
    for flag in ["ignored", "waived"] {
        f.registry(json!({"release":true, flag:true}));
        f.full(&f.passes());
        f.blocked("ship");
    }
    f.registry(json!({"release":true}));
    f.full(&f.passes());
    fs::write(f.repo.join("new-file"), "new candidate").unwrap();
    f.blocked("windows");
    f.full(&f.passes());
    f.completed();
}

#[test]
fn review_round_3_goal_uses_its_own_wish_repository() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    let other = temp.path().join("other/project");
    fs::create_dir_all(&other).unwrap();
    goal::open(
        &f.home,
        "other",
        "another wish",
        Some(other.to_str().unwrap()),
    )
    .unwrap();
    let suite = "cargo test --locked --offline --no-fail-fast";
    fs::write(f.store.join("modules.md"), format!("FULL TEST {suite}\n")).unwrap();
    fs::write(
        f.repo.join("engine/registry/gates.json"),
        json!({"version":1, "ci_suites":[suite], "entries":[]}).to_string(),
    )
    .unwrap();
    let [windows, _] = f.passes();
    f.full(&[windows]);
    orch::validation::fulltest_with_linux_runner(&f.store, &f.repo, Some("linux"), &|_, _, _| {
        Ok(axiom::base::proc::ShellRun {
            exit_code: 0,
            output: "fixture toolchain and test output".into(),
            timed_out: false,
        })
    })
    .unwrap();
    f.completed();
}

#[test]
fn review_round_3_goal_and_hook_observe_regression_and_breaks() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    let passes = f.passes();
    f.legacy_pass();
    f.full(&passes);
    let regression = f.store.join("evidence/regression.jsonl");
    fs::write(
        &regression,
        json!({"classification":"base_failure", "head_tree":passes[0]["tree"], "base_exit":1})
            .to_string(),
    )
    .unwrap();
    f.blocked("base_failure");
    fs::remove_file(regression).unwrap();
    fs::write(f.store.join("modules.md"), "## pending\nPURPOSE p\nPATHS other.txt\nDEPENDS none\nCONTRACT BREAKS api UNTIL pending\nACCEPT t `echo ok`\n").unwrap();
    f.blocked("BREAKS api");
}

#[test]
fn done_without_rewrite_row() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    assert!(!f.store.join("reports/_stages.evidence.tsv").exists());
    let passes = f.passes();
    f.full(&passes);
    units(&f.store, "pending");
    f.blocked("unit=pending");
    units(&f.store, "verified");
    let claims = f.store.join("claims.tsv");
    fs::write(
        &claims,
        "unit\tattempt\tscope\tstarted\nunit\t1-claim\tunit.txt\t1000\n",
    )
    .unwrap();
    f.blocked("running attempt");
    fs::remove_file(claims).unwrap();
    let [mut windows, linux] = passes;
    windows["exit"] = json!(1);
    f.full(&[windows.clone(), linux.clone()]);
    f.blocked("windows");
    windows["exit"] = json!(0);
    windows["ts"] = json!(REVIEWED);
    f.full(&[windows, linux]);
    f.blocked("windows");
    f.full(&f.passes());
    f.completed();

    let missing = f.home.join("missing");
    assert!(orch::done_gate(&missing, false).is_ok());
    let error = orch::done_gate(&missing, true).unwrap_err();
    assert_eq!(
        (error.kind.as_str(), error.message.as_str()),
        ("not_done", "no verified units")
    );
}

#[test]
fn external_failure_keeps_the_goal_open_until_a_later_pass() {
    let temp = tempfile::tempdir().unwrap();
    let f = Fixture::new(temp.path());
    let mut passes = f.passes();
    f.full(&passes);
    let log = f.home.join("ci.log");
    fs::write(&log, "failing job").unwrap();
    orch::record_external_full(&f.store, &f.repo, "ci-run-1", 1, &log).unwrap();
    f.blocked("full test");
    orch::record_full(&f.store, &f.repo, Some("echo ok")).unwrap();
    f.blocked("full test");
    for row in &mut passes {
        row["ts"] = json!("9999-01-01T00:00:00.000Z");
    }
    f.full(&passes);
    f.completed();
}

#[test]
fn rewrite_stage_is_refused_second_review_kept() {
    let temp = tempfile::tempdir().unwrap();
    let store = Fixture::new(temp.path()).store;
    for kind in ["rewrite", "unknown"] {
        let error = orch::record_stage(&store, kind, "model", true).unwrap_err();
        assert_eq!(
            (error.kind.as_str(), error.message.as_str()),
            ("invalid_argument", "invalid stage")
        );
        assert!(!store.join("reports/_stages.evidence.tsv").exists());
    }
    orch::record_stage(&store, "astra", "gpt-6-astra", true).unwrap();
    orch::record_stage(&store, "second_review", "claude-critic", true).unwrap();
    let stages = fs::read_to_string(store.join("reports/_stages.evidence.tsv")).unwrap();
    assert_eq!(stages.lines().count(), 3);
    assert!(stages.contains("astra\tgpt-6-astra\t0\t"));
    assert!(stages.contains("second_review\tclaude-critic\t0\t"));
}

#[test]
fn legacy_stage_rows_stay_readable() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = Fixture::new(temp.path());
    fixture.full(&fixture.passes());
    let store = fixture.store;
    let path = store.join("reports/_stages.evidence.tsv");
    let legacy = "kind\tcommand\texit_code\tcommit\tts\r\nsecond_review\tclaude-critic\t0\t\t1000\r\nrewrite\tmodel\t0\t\t1000\r\n";
    fs::write(&path, legacy).unwrap();
    assert_eq!(orch::astra_gate(&store).unwrap_err().kind, "astra_gate");
    orch::record_stage(&store, "astra", "gpt-6-astra", true).unwrap();
    fs::create_dir_all(store.join("astra")).unwrap();
    for file in ["plan.json", "review.json", "ruling.md", "plan-final.md"] {
        fs::write(store.join("astra").join(file), "ok").unwrap();
    }
    use axiom::{
        base::{Failure, Res},
        seams::domain::{self, DomainHost, DomainProgram},
    };
    use serde_json::Value;
    struct Domain;
    impl DomainProgram for Domain {
        fn id(&self) -> &'static str {
            "research_program"
        }
        fn tools(&self) -> Vec<String> {
            vec![]
        }
        fn call(&self, _: &str, _: &Value, _: &dyn DomainHost) -> Res<Value> {
            Err(Failure::new("unsupported", "fixture"))
        }
        fn gate(&self, store: &Path) -> Res<()> {
            if store.join("incomplete").exists() {
                Err(Failure::new("incomplete", "missing stage"))
            } else {
                Ok(())
            }
        }
    }
    assert_eq!(
        orch::astra_gate(&store).unwrap_err().kind,
        "seam_not_installed"
    );
    domain::install(std::sync::Arc::new(Domain));
    fs::write(store.join("incomplete"), "").unwrap();
    assert_eq!(
        orch::astra_gate(&store).unwrap_err().message,
        "missing stage"
    );
    fs::remove_file(store.join("incomplete")).unwrap();
    assert!(orch::astra_gate(&store).is_ok());
    assert!(orch::done_gate(&store, true).is_ok());
    assert!(fs::read(&path).unwrap().starts_with(legacy.as_bytes()));
}
