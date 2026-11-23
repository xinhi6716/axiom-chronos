mod common;
use axiom::{codex::AppServer, engine::self_check, orch};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};
struct Fixture {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    store: PathBuf,
    server: AppServer,
    log: PathBuf,
}
impl Fixture {
    fn new(answer: Value, edit: &str) -> Self {
        common::enable_sandbox_fixtures();
        axiom::cli::compose::compose();
        std::env::set_var("FAKE_CODEX_MODELS", "gpt-6.2-sol,gpt-6.2-astra");
        let temp = common::temp();
        let repo = temp.path().join("repo");
        let store = orch::store_for(temp.path(), "demo").unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::write(
            repo.join("src/test.py"),
            include_str!("fixtures/self_check_dev/seed.py"),
        )
        .unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "seed",
            ],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success());
        }
        let base_tree = orch::snapshot(&repo, &["src/".into()]);
        assert!(base_tree.starts_with("tree:"), "fixture needs a scoped Git tree");
        let brief = store.join("one.brief");
        let brief_text = format!("GOAL test\nRISK trivial\nSCOPE src/\nVERIFY echo ok\nCONTRACT behavior\nTEST_MATRIX\ns1 | behaviour | src/test.py::test_case | checks behavior | echo ok\nCONTEXT\nFAKE_SELFCHECK {}\nFAKE_SELFCHECK_WRITE {}\n", answer, edit);
        fs::write(&brief, &brief_text).unwrap();
        fs::create_dir_all(store.join("checkpoints")).unwrap();
        fs::write(
            store.join("checkpoints/one.json"),
            json!({
                "unit": "one",
                "attempt": 1,
                "attempt_id": "a1",
                "red_rows": {},
                "base_tree": base_tree,
                "brief_sha256": axiom::seams::sha256_hex(brief_text.as_bytes()),
                "stage": "worker_done",
                "pid": std::process::id(),
                "updated": axiom::base::now_iso()
            }).to_string(),
        )
        .unwrap();
        fs::write(
            store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tm\tpending\t\t\t\t{}\n",
                brief.display()
            ),
        )
        .unwrap();
        let log = temp.path().join("log");
        let mut args = common::fake("fake_codex");
        args.push(format!("--fake-log={}", log.display()));
        let server = AppServer::new(args).with_slots_home(temp.path().join("slots"));
        Self {
            _temp: temp,
            repo,
            store,
            server,
            log,
        }
    }
    fn check(&self) -> axiom::base::Res<self_check::SelfCheck> {
        self_check::run_settled(
            &self.server,
            Some(self._temp.path()),
            &self.store,
            "one",
            "a1",
            &self.repo,
        )
    }
    fn run(&self) -> self_check::SelfCheck {
        self.check().unwrap()
    }
    fn report(&self) -> Value {
        serde_json::from_slice(&fs::read(self.store.join("reports/one.selfcheck.json")).unwrap())
            .unwrap()
    }
}
fn answer(kind: &str) -> Value {
    json!({"status":"fail","changed":false,"fixed":0,"findings":[{"kind":kind,"reference":"src/test.py::test_case","detail":"problem","fixed":false}]})
}
#[test]
fn self_check_asset_is_registered() {
    let a = axiom::engine::asset("roles/self-check.md").unwrap();
    for k in ["untested", "vacuous_check", "contract_mismatch"] {
        assert!(a.contains(k));
    }
}
#[test]
fn finds_vacuous_test() {
    let f = Fixture::new(answer("vacuous_check"), "");
    let x = f.run();
    assert_eq!(x.findings[0].kind, "vacuous_check");
    assert!(!x.findings[0].reference.is_empty());
    assert_eq!(f.report()["status"], "fail");
}
#[test]
fn finds_untested_row() {
    let f = Fixture::new(answer("untested"), "");
    assert_eq!(f.run().findings[0].kind, "untested");
}
#[test]
fn finds_contract_mismatch() {
    let f = Fixture::new(answer("contract_mismatch"), "");
    assert_eq!(f.run().findings[0].kind, "contract_mismatch");
}
#[test]
fn read_only_judge_edit_fails_without_reverification() {
    let f = Fixture::new(pass_answer(), "src/test.py");
    let before = fs::read(f.repo.join("src/test.py")).unwrap();
    let err = f.check().unwrap_err();
    assert_eq!(err.kind, "selfcheck");
    assert!(err.message.contains("sandbox denied write"));
    assert_eq!(fs::read(f.repo.join("src/test.py")).unwrap(), before);
    let evidence = orch::evidence(&f.store, "one").unwrap();
    assert!(evidence.is_empty(), "a denied write must not produce passing evidence or cause reverification");
}
#[test]
fn edit_outside_scope_fails() {
    let f = Fixture::new(
        json!({"status":"pass","changed":true,"fixed":1,"findings":[]}),
        "outside.txt",
    );
    let err = f.check().unwrap_err();
    assert_eq!(err.kind, "selfcheck");
    assert!(err.message.contains("sandbox denied write"));
    assert!(!f.repo.join("outside.txt").exists());
    assert!(orch::evidence(&f.store, "one").unwrap().is_empty());
}
#[test]
fn model_and_effort_applied() {
    let f = Fixture::new(
        json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
        "",
    );
    f.run();
    let log = fs::read_to_string(&f.log).unwrap();
    let rows: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(rows.iter().any(|r| r["method"] == "thread/start"
        && r["params"]["model"].as_str().unwrap_or("").contains("sol")));
    assert!(rows
        .iter()
        .any(|r| r["method"] == "turn/start" && r["params"]["effort"] == "xhigh"));
    let mut policy = axiom::engine::policy::load(&f.store).unwrap();
    let mut models = axiom::engine::policy::Models::default();
    models.self_check.tier = "astra".into();
    models.self_check.effort = "high".into();
    policy.models = Some(models);
    axiom::engine::policy::save(&f.store, &policy).unwrap();
    f.run();
    let log = fs::read_to_string(&f.log).unwrap();
    let rows: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(rows
        .iter()
        .any(|r| r["method"] == "thread/start" && r["params"]["model"] == "gpt-6.2-astra"));
    assert!(rows
        .iter()
        .any(|r| r["method"] == "turn/start" && r["params"]["effort"] == "high"));
}
#[test]
fn read_only_judge_has_no_writable_build_lane() {
    let f = Fixture::new(
        json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
        "",
    );
    fs::write(
        f.repo.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    let before = orch::snapshot(&f.repo, &["src/".into()]);
    let check = f.check();
    assert!(
        check.as_ref().is_ok_and(|c| c.status == "pass" && !c.changed && c.fixed == 0),
        "an unchanged attempt must pass its read-only self-check: {check:?}"
    );
    assert_eq!(orch::snapshot(&f.repo, &["src/".into()]), before);
    let log = fs::read_to_string(&f.log).unwrap();
    let start: Value = log
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["method"] == "thread/start")
        .unwrap();
    assert_eq!(start["params"]["sandbox"], "read-only", "the judge must request read-only access");
    let roots = &start["params"]["config"]["sandbox_workspace_write"]["writable_roots"];
    assert!(
        roots.is_null() || roots.as_array().is_some_and(Vec::is_empty),
        "the judge must not request writable roots: {roots}"
    );
}

#[test]
fn report_schema_and_asset() {
    let f = Fixture::new(
        json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
        "",
    );
    let base_tree = orch::snapshot(&f.repo, &["src/".into()]);
    fs::write(f.repo.join("src/worker.py"), "result = 1\n").unwrap();
    let built_tree = orch::snapshot(&f.repo, &["src/".into()]);
    assert_ne!(base_tree, built_tree);
    f.run();
    let r = f.report();
    assert_eq!(r["base_tree"], base_tree, "retain the recorded attempt base");
    assert_eq!(r["tree"], built_tree, "judge the worker's current scoped tree");
    for k in [
        "unit",
        "attempt_id",
        "tree",
        "model",
        "effort",
        "thread_id",
        "status",
        "changed",
        "fixed",
        "findings",
    ] {
        assert!(r.get(k).is_some(), "{k}");
    }
    self_check_asset_is_registered();
}

#[test]
fn state_machine_states() {
    let f = Fixture::new(
        json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
        "",
    );
    assert_eq!(
        orch::selfcheck_state(&f.store, "one").unwrap(),
        orch::SelfCheckState::Missing
    );
    let add = |kind: &str, exit_code: i32, commit: &str| orch::append_evidence(&f.store, "one", &orch::Evidence {kind: kind.into(), command: "a1|engine-selfcheck:test".into(), exit_code, commit: commit.into(), ts: "1".into()}).unwrap();
    add("verify", 0, "tree:a");
    add("selfcheck", 0, "tree:a");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
    add("selfcheck", 1, "tree:a");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Failed);
    add("verify", 0, "tree:b");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Stale);
    fs::write(f.store.join("one.brief"), "GOAL test\nSCOPE src/\nVERIFY true\n").unwrap();
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::NotRequired);

}
#[test]
fn gate_through_each_entry() {
    let f = Fixture::new(
        json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
        "",
    );
    let tree = orch::snapshot(&f.repo, &["src/".into()]);
    let home = f._temp.path();
    // Bind the hook session to the same project store (without a wish-local store).
    fs::create_dir_all(home.join("goals")).unwrap();
    fs::write(home.join("goals/gate.json"), json!({
        "wish":"test", "status":"active", "cwd":f.repo, "project":"demo"
    }).to_string()).unwrap();
    fs::create_dir_all(f.store.join("agents")).unwrap();
    fs::write(f.store.join("agents/reviewer.reviewer"), "one").unwrap();
    let event = json!({"hook_event_name":"PostToolUse", "session_id":"gate",
        "tool_name":"Agent", "tool_input":{"subagent_type":"chronos:reviewer"},
        "tool_response":{"agentId":"reviewer", "status":"completed"}});
    let mut policy = axiom::engine::policy::load(&f.store).unwrap();
    policy.reviewer = axiom::engine::policy::ReviewerMode::Both;
    axiom::engine::policy::save(&f.store, &policy).unwrap();
    let add = |kind: &str, exit_code: i32, commit: &str| orch::append_evidence(&f.store, "one", &orch::Evidence {kind: kind.into(), command: "a1|engine-selfcheck:test".into(), exit_code, commit: commit.into(), ts: "1".into()}).unwrap();
    add("verify", 0, &tree);
    orch::proof::record(&f.store, "one", &json!({
        "v": 1, "unit": "one", "attempt_id": "a1", "tree": tree,
        "e01_revision": {"status":"PASS", "commit":tree},
        "e02_repro": {"status":"NOT_RUN"},
        "e03_run": [
            {"kind":"types", "status":"PASS", "command":"cargo check", "exit":0},
            {"kind":"lint", "status":"PASS", "command":"axiom lint --code", "exit":0},
            {"kind":"matrix", "status":"PASS", "command":"echo ok", "exit":0}
        ],
        "e04_proof": {"kind":"log", "status":"PASS", "artifact":"reports/one.evidence.tsv"},
        "e05_limits": {"status":"PASS", "not_run":[]}
    })).unwrap();
    let brief = f.store.join("one.brief");
    fs::write(&brief, format!("{}\nFAKE_REVIEW {{\"verdict\":\"pass\",\"findings\":[]}}\n",
        fs::read_to_string(&brief).unwrap())).unwrap();
    orch::review_pack(&f.store, "one", &f.repo).unwrap();
    fs::write(orch::verdict_path(&f.store, "one"), json!({
        "unit":"one", "tree":tree, "verdict":"pass", "findings":[]
    }).to_string()).unwrap();
    let check_entries = |state: orch::SelfCheckState, allowed: bool| {
        for entry in ["record_review", "cli", "hook", "engine"] {
            assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), state);
            let reviews = || orch::evidence(&f.store, "one").unwrap().iter()
                .filter(|r| r.kind == "review").count();
            let before = reviews();
            match entry {
                "record_review" => {
                    let result = orch::record_review(&f.store, &["one".into()], "engine-astra:test", true, &f.repo);
                    if allowed { result.unwrap(); }
                    else { assert_eq!(result.unwrap_err().kind, "selfcheck_required", "{state:?}: {entry}"); }
                }
                "cli" => {
                    let mut command = Command::new(env!("CARGO_BIN_EXE_axiom"));
                    let out = common::set_home(&mut command, home)
                        .args(["orch", "--store"]).arg(&f.store)
                        .args(["review", "one", "--reviewer", "chronos:reviewer", "--repo"])
                        .arg(&f.repo)
                        .env_remove("ORCH_STORE").output().unwrap();
                    let error = String::from_utf8_lossy(&out.stderr);
                    assert_eq!(out.status.success(), allowed, "{state:?}: {entry}: {error}");
                    // The CLI renders Failure.message, not Failure.kind.
                    if !allowed { assert_eq!(error.trim(), r#"error: self-check required for one; re-run it once with orch ["selfcheck", "one", "--repo", <dir>]"#); }
                }
                "hook" => {
                    let out = axiom::hook::handle(&event, Some(home), false).unwrap();
                    let text = out["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
                    if allowed { assert!(text.starts_with("Chronos recorded the review."), "{state:?}: {text}"); }
                    else { assert!(text.contains(r#"did not record the review of one: self-check required for one; re-run it once with orch ["selfcheck", "one", "--repo", <dir>]."#), "{state:?}: {text}"); }
                }
                "engine" => {
                    let result = axiom::review::roles::engine_review(&f.server, &f.store, "one", &f.repo);
                    if allowed {
                        let verdict = result.unwrap().expect("engine reviewer must run");
                        assert_eq!(verdict["verdict"], "pass");
                    } else { assert_eq!(result.unwrap_err().kind, "selfcheck_required", "{state:?}: {entry}"); }
                }
                _ => unreachable!(),
            }
            assert_eq!(reviews(), before + usize::from(allowed), "{state:?}: {entry}");
        }
    };
    check_entries(orch::SelfCheckState::Missing, false);
    add("selfcheck", 1, &tree);
    check_entries(orch::SelfCheckState::Failed, false);
    add("selfcheck", 0, "tree:stale");
    check_entries(orch::SelfCheckState::Stale, false);
    add("selfcheck", 0, &tree);
    check_entries(orch::SelfCheckState::Passed, true);
    fs::write(f.store.join("one.brief"), "GOAL test\nSCOPE src/\nVERIFY echo ok\n").unwrap();
    check_entries(orch::SelfCheckState::NotRequired, true);
}
#[test]
fn next_for_never_review_without_selfcheck() {
    let f = Fixture::new(
        json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
        "",
    );
    for kind in ["run", "verify"] {
        orch::append_evidence(
            &f.store,
            "one",
            &orch::Evidence {
                kind: kind.into(),
                command: "worker".into(),
                exit_code: 0,
                commit: "tree:test".into(),
                ts: "1".into(),
            },
        )
        .unwrap();
    }
    let add = |kind: &str, exit_code: i32, commit: &str| orch::append_evidence(&f.store, "one", &orch::Evidence {kind: kind.into(), command: "a1|engine-selfcheck:test".into(), exit_code, commit: commit.into(), ts: "1".into()}).unwrap();
    assert_ne!(orch::summary::next_for(&f.store, "one").unwrap(), orch::summary::Next::Review);
    add("selfcheck", 1, "tree:test");
    assert_eq!(orch::selfcheck_state(&f.store,"one").unwrap(), orch::SelfCheckState::Failed);
    assert_ne!(orch::summary::next_for(&f.store, "one").unwrap(), orch::summary::Next::Review);
    add("verify", 0, "tree:new");
    assert_eq!(orch::selfcheck_state(&f.store,"one").unwrap(), orch::SelfCheckState::Stale);
    assert_ne!(orch::summary::next_for(&f.store, "one").unwrap(), orch::summary::Next::Review);
    add("selfcheck", 0, "tree:new");
    assert_eq!(orch::summary::next_for(&f.store, "one").unwrap(), orch::summary::Next::Review);
}
#[test]
fn built_unit_resumes_only_selfcheck() {
    use axiom::bridge::{call, Bridge, Config};
    let f = Fixture::new(json!({"status":"pass","changed":false,"fixed":0,"findings":[]}), "");
    // This bridge test also passes through the engine's tests-first protocol.
    let matrix = f.repo.join("src/matrix.py");
    fs::write(&matrix, "import pathlib, unittest\nclass Matrix(unittest.TestCase):\n    def test_case(self):\n        self.assertTrue(pathlib.Path('src/implemented').exists())\nunittest.main(verbosity=2)\n").unwrap();
    let command = format!("\"{}\" src/matrix.py", common::python());
    let brief = fs::read_to_string(f.store.join("one.brief")).unwrap()
        .replace("src/test.py::test_case | checks behavior | echo ok", &format!("src/matrix.py::test_case | checks behavior | {command}"));
    install_quality_verify(&f, &brief);
    let wrapper = f._temp.path().join("wrapper.py");
    fs::write(&wrapper, "import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nos.environ['FAKE_CODEX_MODELS']='gpt-6.2-sol,gpt-6.2-astra,gpt-6-terra'\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
    let hook = format!(r#"
import json,pathlib
original_stdin = sys.stdin
class Input:
    def __getattr__(self, key): return getattr(original_stdin, key)
    def __iter__(self): return self
    def __next__(self):
        line = next(original_stdin)
        msg = json.loads(line)
        if msg.get('method') == 'turn/start':
            params = msg['params']
            text = params['input'][0]['text']
            if not params.get('outputSchema') and 'TESTS-FIRST' not in text:
                pathlib.Path({marker}).write_text('implemented')
        return line
sys.stdin = Input()
"#, marker=serde_json::to_string(&f.repo.join("src/implemented").to_string_lossy()).unwrap());
    let original = fs::read_to_string(&wrapper).unwrap();
    fs::write(&wrapper, original.replace("runpy.run_path", &(hook + "\nrunpy.run_path"))).unwrap();
    let bridge = Bridge::new(Config { data_home: Some(f._temp.path().into()), codex: Ok(vec![common::python(), wrapper.to_string_lossy().into_owned(), f.log.to_string_lossy().into_owned(), common::repo_root().join("tests/fakes/fake_codex.py").to_string_lossy().into_owned(), format!("--fake-log={}", f.log.display())]), wsl: None, on_windows: false });
    let args = json!({"project":"demo","unit":"one","role":"terra","cwd":f.repo,"cycle":false});
    let first = call(&bridge, "codex_run", &args)["structuredContent"].clone();
    assert_eq!(first["state"], "built", "{first}");
    let path = f.store.join("reports/one.evidence.tsv");
    let data = fs::read_to_string(&path).unwrap();
    fs::write(&path, data.lines().filter(|l| !l.starts_with("selfcheck\t")).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    assert_eq!(orch::selfcheck_state(&f.store,"one").unwrap(), orch::SelfCheckState::Missing);
    fs::write(&f.log, "").unwrap();
    let resumed = call(&bridge, "codex_run", &args)["structuredContent"].clone();
    assert_eq!(resumed["state"], "built", "{resumed}");
    assert_eq!(orch::selfcheck_state(&f.store,"one").unwrap(), orch::SelfCheckState::Passed);
    let log = fs::read_to_string(&f.log).unwrap();
    let rows: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let turns: Vec<_> = rows.iter().filter(|r| r["method"] == "turn/start").collect();
    assert_eq!(turns.len(), 1, "{log}");
    assert_eq!(turns[0]["params"]["outputSchema"]["title"], "axiom.self_check.v1", "{log}");
}
fn row(f: &Fixture, kind: &str, command: &str, exit_code: i32, commit: &str) {
    orch::append_evidence(&f.store, "one", &orch::Evidence {kind: kind.into(), command: command.into(), exit_code, commit: commit.into(), ts: "1".into()}).unwrap();
}
fn snapshot_attempt(f: &Fixture, attempt_id: &str) {
    use axiom::codex::routing::{write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier};
    write_snapshot(&f.store, &RoutingSnapshot {
        unit: "one".into(), attempt_id: attempt_id.into(), role: "terra".into(), tier: Some(Tier::Terra),
        effort: Some(Effort::Medium), risk: Some(Risk::Trivial), model: String::new(), rule: Rule::Brief,
        reason: String::new(), settings_version: None,
    }).unwrap();
}
#[test]
fn brief_carries_recorded_engine_evidence_and_environment_guidance() {
    let f = Fixture::new(json!({"status":"pass","changed":false,"fixed":0,"findings":[]}), "");
    let tree = orch::snapshot(&f.repo, &["src/".into()]);
    let reports = f.store.join("reports");
    fs::create_dir_all(&reports).unwrap();
    row(&f, "run", "gpt-6-terra", 0, &tree);
    row(&f, "verify", "echo ok", 0, &tree);
    row(&f, "matrix", "a1|s1|echo ok", 0, &tree);
    row(&f, "accept", "echo accepted", 0, &tree);
    let filler = "warning: unused\n".repeat(self_check::VERIFY_TAIL_BYTES / 8);
    fs::write(reports.join("one.verify.txt"), format!("VERIFY-HEAD-MARK\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured\n{filler}VERIFY-TAIL-MARK\n")).unwrap();
    fs::write(reports.join("one.a1.matrix.s1.txt"), "MATRIX-OUTPUT-MARK\n").unwrap();
    fs::write(orch::accept_output_path(&f.store, "m"), "ACCEPT-OUTPUT-MARK\n").unwrap();
    let brief = self_check::brief(&f.store, "one", "a1", &tree, "DIFF-MARK").unwrap();
    for needle in [
        "RECORDED ENGINE EVIDENCE",
        "outside your sandbox",
        "VERIFY: exit 0, command: echo ok",
        "tests: 3 passed, 0 failed, 0 ignored",
        "VERIFY-TAIL-MARK",
        "TEST_MATRIX s1: exit 0, command: echo ok",
        "MATRIX-OUTPUT-MARK",
        "ACCEPT m: exit 0, command: echo accepted",
        "ACCEPT-OUTPUT-MARK",
        "Diff:\nDIFF-MARK",
        "`untested` means no test covers the clause",
        "0xc0000142",
        "STATUS_DLL_INIT_FAILED",
        "never a finding on its own; rely on the recorded evidence",
        "Re-run a command only when recorded evidence for it is missing",
        "vacuous_check",
        "contract_mismatch",
    ] {
        assert!(brief.contains(needle), "missing {needle:?}:\n{brief}");
    }
    assert!(!brief.contains("VERIFY-HEAD-MARK"), "VERIFY output is a bounded tail");
    assert!(brief.len() < filler.len(), "brief is {} bytes", brief.len());
    // Runs of another attempt or on other files are not evidence for this check.
    let other_attempt = self_check::recorded_evidence(&f.store, "one", "a2", &tree).unwrap();
    assert!(other_attempt.contains("TEST_MATRIX s1: no engine run recorded for this attempt on this tree."), "{other_attempt}");
    assert!(!other_attempt.contains("MATRIX-OUTPUT-MARK"));
    let other_tree = self_check::recorded_evidence(&f.store, "one", "a1", "tree:other").unwrap();
    for needle in ["VERIFY: no engine run recorded on this tree.", "TEST_MATRIX s1: no engine run recorded", "ACCEPT: no engine run recorded on this tree."] {
        assert!(other_tree.contains(needle), "missing {needle:?}:\n{other_tree}");
    }
    assert!(!other_tree.contains("OUTPUT-MARK") && !other_tree.contains("VERIFY-TAIL-MARK"), "{other_tree}");
}
#[test]
fn self_check_turn_is_sent_the_recorded_evidence() {
    let f = Fixture::new(json!({"status":"pass","changed":false,"fixed":0,"findings":[]}), "");
    let tree = orch::snapshot(&f.repo, &["src/".into()]);
    fs::create_dir_all(f.store.join("reports")).unwrap();
    row(&f, "verify", "echo ok", 0, &tree);
    row(&f, "matrix", "a1|s1|echo ok", 0, &tree);
    fs::write(f.store.join("reports/one.a1.matrix.s1.txt"), "MATRIX-OUTPUT-MARK\n").unwrap();
    f.run();
    let log = fs::read_to_string(&f.log).unwrap();
    let turn = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["method"] == "turn/start").expect("self-check turn");
    let text = turn["params"]["input"][0]["text"].as_str().unwrap();
    assert!(text.contains("RECORDED ENGINE EVIDENCE") && text.contains("MATRIX-OUTPUT-MARK"), "{text}");
}
#[test]
fn aborted_attempt_leaves_the_built_attempt_current() {
    let f = Fixture::new(json!({"status":"pass","changed":false,"fixed":0,"findings":[]}), "");
    row(&f, "run", "gpt-6-terra", 0, "tree:a");
    row(&f, "verify", "echo ok", 0, "tree:a");
    row(&f, "matrix", "1-x|s1|echo ok", 0, "tree:a");
    row(&f, "selfcheck", "1-x|engine-selfcheck:test", 0, "tree:a");
    snapshot_attempt(&f, "1-x");
    assert_eq!(orch::current_attempt(&f.store, "one").unwrap().as_deref(), Some("1-x"));
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
    // Attempt 2 wrote its snapshot, then ended before its worker ran (red_invalid).
    snapshot_attempt(&f, "2-y");
    assert_eq!(orch::current_attempt(&f.store, "one").unwrap().as_deref(), Some("1-x"));
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
    // While attempt 2 still holds its claim (suspended, say), it is the current attempt.
    fs::write(f.store.join("claims.tsv"), "unit	attempt	scope	started	module	wish	pid	peers
one	2-y	src/	1	m	w		
").unwrap();
    assert_eq!(orch::current_attempt(&f.store, "one").unwrap().as_deref(), Some("2-y"));
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Stale);
    fs::remove_file(f.store.join("claims.tsv")).unwrap();
    // Once attempt 2 ran, the attempt-1 self-check no longer stands.
    row(&f, "run", "gpt-6-terra", 0, "tree:b");
    assert_eq!(orch::current_attempt(&f.store, "one").unwrap().as_deref(), Some("2-y"));
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Stale);
    row(&f, "verify", "echo ok", 0, "tree:a");
    row(&f, "selfcheck", "1-x|engine-selfcheck:test", 0, "tree:a");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Stale, "a check of the old attempt after attempt 2 ran");
    row(&f, "selfcheck", "2-y|engine-selfcheck:test", 0, "tree:a");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
}
#[test]
fn snapshot_stays_current_when_no_row_names_the_built_attempt() {
    let f = Fixture::new(json!({"status":"pass","changed":false,"fixed":0,"findings":[]}), "");
    row(&f, "run", "gpt-6-terra", 0, "tree:a");
    row(&f, "verify", "echo ok", 0, "tree:a");
    row(&f, "selfcheck", "legacy|engine-selfcheck:test", 0, "tree:a");
    // The snapshot is ahead of the runs and unclaimed, but no row names attempt 1.
    snapshot_attempt(&f, "2-y");
    assert_eq!(orch::current_attempt(&f.store, "one").unwrap().as_deref(), Some("2-y"));
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Stale, "a check of another attempt never stands");
}
#[test]
fn rerun_brief_answers_the_failed_check_of_the_same_attempt_and_files() {
    let f = Fixture::new(json!({"status":"pass","changed":false,"fixed":0,"findings":[]}), "");
    let tree = orch::snapshot(&f.repo, &["src/".into()]);
    fs::create_dir_all(f.store.join("reports")).unwrap();
    let report = |status: &str, attempt: &str, tree: &str| {
        fs::write(f.store.join("reports/one.selfcheck.json"), serde_json::to_vec(&json!({"unit":"one","attempt_id":attempt,"tree":tree,"status":status,
            "findings":[{"kind":"contract_mismatch","reference":"CONTRACT clause 2","detail":"line one\nline two","fixed":false}]})).unwrap()).unwrap();
    };
    report("fail", "a1", &tree);
    let previous = self_check::previous_findings(&f.store, "one", "a1", &tree);
    assert!(previous.contains("PREVIOUS SELF-CHECK") && previous.contains("- contract_mismatch CONTRACT clause 2: line one line two\n"), "{previous}");
    assert!(self_check::brief(&f.store, "one", "a1", &tree, "DIFF").unwrap().contains("- contract_mismatch CONTRACT clause 2"));
    // Another attempt, other files or a passed check: nothing to answer.
    assert_eq!(self_check::previous_findings(&f.store, "one", "a2", &tree), "");
    assert_eq!(self_check::previous_findings(&f.store, "one", "a1", "tree:other"), "");
    report("pass", "a1", &tree);
    assert_eq!(self_check::previous_findings(&f.store, "one", "a1", &tree), "");
}
const MATRIX_TEST: &str = "import pathlib, unittest\nclass Matrix(unittest.TestCase):\n    def test_case(self):\n        self.assertTrue(pathlib.Path('src/implemented').exists())\nunittest.main(verbosity=2)\n";

fn install_quality_verify(f: &Fixture, brief: &str) {
    let executable = std::env::current_exe().unwrap();
    let verify = format!(
        "VERIFY \"{}\" --ignored --exact quality_evidence_for_verify",
        executable.display(),
    );
    fs::write(f.store.join("one.brief"), brief.replace("VERIFY echo ok", &verify)).unwrap();
}

#[test]
#[ignore = "subprocess for the self-check VERIFY fixture"]
fn quality_evidence_for_verify() {
    if !std::env::args().any(|arg| arg == "--exact") {
        return;
    }
    let repo = std::env::current_dir().unwrap();
    let store = orch::store_for(repo.parent().unwrap(), "demo").unwrap();
    assert!(repo.join("src/implemented").is_file());
    assert!(store.join("one.brief").is_file());
    let tree = orch::snapshot(&repo, &["src/".into()]);
    for (kind, command) in [("types", "fixture type check"), ("lint", "axiom lint --code")] {
        orch::append_evidence(&store, "one", &orch::Evidence {
            kind: kind.into(),
            command: command.into(),
            exit_code: 0,
            commit: tree.clone(),
            ts: axiom::base::now_iso(),
        }).unwrap();
    }
}

fn built_through_bridge(f: &Fixture) -> (axiom::bridge::Bridge, Value) {
    built_through_bridge_with(f, MATRIX_TEST)
}
fn built_through_bridge_with(f: &Fixture, matrix_test: &str) -> (axiom::bridge::Bridge, Value) {
    use axiom::bridge::{call, Bridge, Config};
    let matrix = f.repo.join("src/matrix.py");
    let matrix_runs = serde_json::to_string(&f._temp.path().join("matrix-runs")).unwrap();
    fs::write(&matrix, format!(
        "import pathlib\nif pathlib.Path('src/implemented').exists():\n    with open({matrix_runs}, 'a') as log:\n        log.write('run\\n')\n{matrix_test}"
    )).unwrap();
    let command = format!("\"{}\" src/matrix.py", common::python());
    let brief = fs::read_to_string(f.store.join("one.brief")).unwrap()
        .replace("src/test.py::test_case | checks behavior | echo ok", &format!("src/matrix.py::test_case | checks behavior | {command}"));
    install_quality_verify(f, &brief);
    let wrapper = f._temp.path().join("wrapper.py");
    let hook = format!(r#"
import json,pathlib
original_stdin = sys.stdin
class Input:
    def __getattr__(self, key): return getattr(original_stdin, key)
    def __iter__(self): return self
    def __next__(self):
        line = next(original_stdin)
        msg = json.loads(line)
        if msg.get('method') == 'turn/start':
            params = msg['params']
            text = params['input'][0]['text']
            if not params.get('outputSchema') and 'TESTS-FIRST' not in text:
                pathlib.Path({marker}).write_text('implemented')
        return line
sys.stdin = Input()
"#, marker=serde_json::to_string(&f.repo.join("src/implemented").to_string_lossy()).unwrap());
    fs::write(&wrapper, format!("import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nos.environ['FAKE_CODEX_MODELS']='gpt-6.2-sol,gpt-6.2-astra,gpt-6-terra'\nsys.argv=sys.argv[2:]\n{hook}\nrunpy.run_path(sys.argv[0],run_name='__main__')\n")).unwrap();
    let bridge = Bridge::new(Config { data_home: Some(f._temp.path().into()), codex: Ok(vec![common::python(), wrapper.to_string_lossy().into_owned(), f.log.to_string_lossy().into_owned(), common::repo_root().join("tests/fakes/fake_codex.py").to_string_lossy().into_owned(), format!("--fake-log={}", f.log.display())]), wsl: None, on_windows: false });
    let first = call(&bridge, "codex_run", &json!({"project":"demo","unit":"one","role":"terra","cwd":f.repo,"cycle":false}))["structuredContent"].clone();
    (bridge, first)
}
fn logged_turns(f: &Fixture) -> Vec<Value> {
    fs::read_to_string(&f.log).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|r| r["method"] == "turn/start").collect()
}
fn pass_answer() -> Value {
    json!({"status":"pass","changed":false,"fixed":0,"findings":[]})
}
fn set_answer(f: &Fixture, from: &Value, to: &Value) {
    let brief = fs::read_to_string(f.store.join("one.brief")).unwrap().replace(&from.to_string(), &to.to_string());
    fs::write(f.store.join("one.brief"), brief).unwrap();
}
#[test]
fn orch_selfcheck_reruns_a_failed_selfcheck_without_a_worker() {
    use axiom::bridge::call;
    let f = Fixture::new(answer("untested"), "");
    let (bridge, first) = built_through_bridge(&f);
    // The unit is built and verified, but its self-check failed: review is blocked.
    assert_eq!(first["error"]["kind"], "selfcheck_required", "{first}");
    assert!(first["error"]["message"].as_str().unwrap().contains(r#"re-run it once with orch ["selfcheck", "one", "--repo", <dir>]"#), "{first}");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Failed);
    assert_eq!(orch::derive_state(&orch::evidence(&f.store, "one").unwrap(), false), "built");
    let attempt = orch::current_attempt(&f.store, "one").unwrap().expect("routed attempt");
    let rows = || orch::evidence(&f.store, "one").unwrap();
    let count = |kind: &str| rows().iter().filter(|r| r.kind == kind).count();
    let (runs, matrices) = (count("run"), count("matrix"));
    let matrix_runs = || fs::read_to_string(f._temp.path().join("matrix-runs")).unwrap().lines().count();
    let executions_before_rerun = matrix_runs();
    let args = json!({"project":"demo","args":["selfcheck","one","--repo",f.repo]});
    // The checker now passes the unit: one re-run records a passing self-check.
    set_answer(&f, &answer("untested"), &pass_answer());
    fs::write(&f.log, "").unwrap();
    let passed = call(&bridge, "orch", &args)["structuredContent"].clone();
    assert_eq!(passed["status"], "completed", "{passed}");
    assert_eq!(passed["selfcheck"], "pass", "{passed}");
    assert_eq!(passed["state"], "passed", "{passed}");
    assert_eq!(passed["ran"], true, "{passed}");
    assert_eq!(passed["matrix_rerun"], true, "{passed}");
    assert_eq!(passed["next"], "review", "{passed}");
    assert_eq!(passed["attempt_id"], attempt.as_str(), "{passed}");
    assert_eq!(passed["error"], Value::Null, "{passed}");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Passed);
    let last = rows().into_iter().rev().find(|r| r.kind == "selfcheck").unwrap();
    assert_eq!(last.exit_code, 0);
    assert!(last.command.starts_with(&format!("{attempt}|engine-selfcheck:")), "{}", last.command);
    // No worker ran; the matrix gate ran each row again before the check.
    assert_eq!(matrix_runs(), executions_before_rerun + 1);
    assert_eq!((count("run"), count("matrix")), (runs, matrices));
    let turns = logged_turns(&f);
    assert_eq!(turns.len(), 1, "only the self-check turn");
    assert_eq!(turns[0]["params"]["outputSchema"]["title"], "axiom.self_check.v1");
    let text = turns[0]["params"]["input"][0]["text"].as_str().unwrap();
    assert!(text.contains("RECORDED ENGINE EVIDENCE") && text.contains("TEST_MATRIX s1: exit 0"), "{text}");
    assert!(text.contains("Ran 1 test"), "matrix output reaches the checker: {text}");
    // The re-run answers the findings it re-judges, and the failed report stays on record.
    assert!(text.contains("PREVIOUS SELF-CHECK") && text.contains("- untested src/test.py::test_case: problem"), "{text}");
    let kept: Value = serde_json::from_slice(&fs::read(f.store.join("reports/one.selfcheck.1.json")).unwrap()).unwrap();
    assert_eq!((kept["status"].clone(), kept["findings"][0]["kind"].clone()), (json!("fail"), json!("untested")), "{kept}");
    assert_eq!(f.report()["status"], "pass");
    // A passed self-check is not run again.
    fs::write(&f.log, "").unwrap();
    let idle = call(&bridge, "orch", &args)["structuredContent"].clone();
    assert_eq!((idle["status"].clone(), idle["ran"].clone(), idle["state"].clone()), (json!("completed"), json!(false), json!("passed")), "{idle}");
    assert!(logged_turns(&f).is_empty());
    assert_eq!(count("selfcheck"), 2);
}
#[test]
fn orch_selfcheck_reruns_a_failed_selfcheck_once_per_attempt_and_files() {
    use axiom::bridge::call;
    let f = Fixture::new(answer("untested"), "");
    let (bridge, first) = built_through_bridge(&f);
    assert_eq!(first["error"]["kind"], "selfcheck_required", "{first}");
    let rows = || orch::evidence(&f.store, "one").unwrap();
    let count = |kind: &str| rows().iter().filter(|r| r.kind == kind).count();
    let args = json!({"project":"demo","args":["selfcheck","one","--repo",f.repo]});
    // The one re-run still fails: the block now names the fix path, not another re-run.
    fs::write(&f.log, "").unwrap();
    let again = call(&bridge, "orch", &args)["structuredContent"].clone();
    assert_eq!((again["status"].clone(), again["state"].clone(), again["ran"].clone()), (json!("failed"), json!("failed"), json!(true)), "{again}");
    assert_eq!(again["findings"][0]["kind"], "untested", "{again}");
    assert_eq!(again["error"]["kind"], "selfcheck_failed", "{again}");
    let message = again["error"]["message"].as_str().unwrap();
    assert!(message.contains(r#""--fixes", "one"]"#) && !message.contains(r#"["selfcheck""#), "{again}");
    assert_eq!(logged_turns(&f).len(), 1);
    assert_eq!(count("selfcheck"), 2);
    let kept: Value = serde_json::from_slice(&fs::read(f.store.join("reports/one.selfcheck.1.json")).unwrap()).unwrap();
    assert_eq!(kept["status"], "fail", "{kept}");
    // A third call sends no turn and records nothing, however the model would answer now.
    set_answer(&f, &answer("untested"), &pass_answer());
    let matrices = count("matrix");
    fs::write(&f.log, "").unwrap();
    let refused = call(&bridge, "orch", &args)["structuredContent"].clone();
    assert_eq!(refused["status"], "failed", "{refused}");
    assert_eq!(refused["error"]["kind"], "selfcheck_failed", "{refused}");
    assert!(logged_turns(&f).is_empty(), "no turn after the re-run failed");
    assert_eq!((count("selfcheck"), count("matrix")), (2, matrices));
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Failed);
    // Re-dispatching the built unit, its brief as built, does not sample the self-check again.
    set_answer(&f, &pass_answer(), &answer("untested"));
    let redispatch = call(&bridge, "codex_run", &json!({"project":"demo","unit":"one","role":"terra","cwd":f.repo,"cycle":false}))["structuredContent"].clone();
    assert_eq!(redispatch["error"]["kind"], "selfcheck_failed", "{redispatch}");
    assert!(logged_turns(&f).is_empty(), "no turn from the re-dispatch");
    assert_eq!(count("selfcheck"), 2);
    // The review gates still refuse the unit.
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Failed);
}
#[test]
fn orch_selfcheck_refuses_a_matrix_row_that_ran_no_test() {
    use axiom::bridge::call;
    // RED fails a named test; once implemented, the row skips its only test and exits 0.
    let vacuous = "import pathlib, unittest\nclass Matrix(unittest.TestCase):\n    def test_case(self):\n        if pathlib.Path('src/implemented').exists():\n            self.skipTest('implemented')\n        self.assertTrue(False)\nunittest.main(verbosity=2)\n";
    let f = Fixture::new(pass_answer(), "");
    let (bridge, first) = built_through_bridge_with(&f, vacuous);
    assert_eq!(first["error"]["kind"], "matrix_not_run", "{first}");
    let rows = || orch::evidence(&f.store, "one").unwrap();
    assert_eq!(orch::derive_state(&rows(), false), "built");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Missing);
    let tree = orch::snapshot(&f.repo, &["src/".into()]);
    assert!(rows().iter().any(|r| r.kind == "matrix-not-run" && r.exit_code == 0 && r.commit == tree), "the vacuous row exited 0 on the current files");
    // The recovery runs the matrix gate again, which refuses the vacuous row: no self-check.
    fs::write(&f.log, "").unwrap();
    let refused = call(&bridge, "orch", &json!({"project":"demo","args":["selfcheck","one","--repo",f.repo]}))["structuredContent"].clone();
    assert_eq!(refused["status"], "failed", "{refused}");
    assert_eq!(refused["error"]["kind"], "matrix_not_run", "{refused}");
    assert!(logged_turns(&f).is_empty(), "no self-check turn");
    assert!(!rows().iter().any(|r| r.kind == "selfcheck"), "no selfcheck row");
    assert_eq!(orch::selfcheck_state(&f.store, "one").unwrap(), orch::SelfCheckState::Missing);
}
#[test]
fn orch_selfcheck_refuses_units_it_cannot_judge() {
    use axiom::bridge::call;
    let f = Fixture::new(answer("untested"), "");
    let (bridge, first) = built_through_bridge(&f);
    assert_eq!(first["error"]["kind"], "selfcheck_required", "{first}");
    let call_orch = |args: Value| call(&bridge, "orch", &json!({"project":"demo","args":args}))["structuredContent"].clone();
    assert_eq!(call_orch(json!(["selfcheck","one"]))["error"]["kind"], "invalid_argument");
    assert_eq!(call_orch(json!(["selfcheck","ghost","--repo",f.repo]))["error"]["kind"], "not_found");
    // Files in SCOPE changed after VERIFY: the check would judge unverified files.
    fs::write(f.repo.join("src/extra.py"), "x = 1\n").unwrap();
    fs::write(&f.log, "").unwrap();
    let stale = call_orch(json!(["selfcheck","one","--repo",f.repo]));
    assert_eq!(stale["error"]["kind"], "verify_required", "{stale}");
    assert!(stale["error"]["message"].as_str().unwrap().contains(r#"orch ["verify", "one", "--repo", <dir>]"#), "{stale}");
    assert!(logged_turns(&f).is_empty());
    // The CLI has no Codex app server and points at the bridge instead.
    let mut command = Command::new(env!("CARGO_BIN_EXE_axiom"));
    let out = common::set_home(&mut command, f._temp.path())
        .args(["orch", "--store"]).arg(&f.store)
        .args(["selfcheck", "one", "--repo"]).arg(&f.repo)
        .env_remove("ORCH_STORE").output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("bridge orch tool"), "{}", String::from_utf8_lossy(&out.stderr));
}
#[test]
fn rerun_after_a_missing_selfcheck_report_finds_the_base_in_the_run_row() {
    let f = Fixture::new(answer("untested"), "");
    let (_bridge, first) = built_through_bridge(&f);
    assert_eq!(first["error"]["kind"], "selfcheck_required", "{first}");
    let attempt = orch::current_attempt(&f.store, "one").unwrap().expect("routed attempt");
    let _ = fs::remove_file(f.store.join("checkpoints/one.json"));
    for entry in fs::read_dir(f.store.join("reports")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().contains("selfcheck") {
            fs::remove_file(path).unwrap();
        }
    }
    set_answer(&f, &answer("untested"), &pass_answer());
    let rerun = self_check::rerun(&f.server, Some(f._temp.path()), &f.store, "one", &f.repo);
    let rerun = rerun.unwrap_or_else(|e| panic!("a rerun with no report and no checkpoint must recover the base from the run row: {}", e.message));
    assert_eq!(rerun.attempt_id, attempt, "the rerun judges the same attempt");
    assert_eq!(f.report()["status"], "pass");
}
