mod common;
#[allow(dead_code)]
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;

use axiom::{
    bridge::{call, Bridge, Config},
    orch,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[test]
fn oversized_turn_never_reaches_app_server() {
    use axiom::seams::contracts::CODEX_INPUT_LIMIT;
    let fixture = Fixture::new("GOAL fixture\nSCOPE src/mod.py\nVERIFY echo ok\n");
    let result = call(&fixture.bridge, "codex_run", &json!({
        "role":"astra", "cwd":fixture.repo, "sandbox":"read-only",
        "brief":"short", "developer_instructions":"x".repeat(CODEX_INPUT_LIMIT),
    }));
    assert_eq!(result["structuredContent"]["error"]["kind"], "input_too_large", "preflight must refuse the accumulated turn before RPC");
    assert!(result["structuredContent"]["error"]["message"].as_str().unwrap().contains("developer_instructions"));
    assert_eq!(fixture.turns(), 0);
}

#[test]
fn unavailable_sandbox_blocks_selfcheck_and_resumed_review() {
    let _sandbox = axiom::council::sandbox_guard::install_test_hook(std::sync::Arc::new(|_, _| {
        Err(axiom::base::Failure::new("sandbox_unavailable", "fixture disabled the sandbox"))
    }));
    let brief = format!("GOAL implement\nRISK trivial\nSCOPE src/mod.py tests/seed.py\nVERIFY echo verified\nCONTRACT seed must be implemented\n  FAKE_MATRIX_STUB tests/seed.py src/mod.py\nTEST_MATRIX seed | failure | tests/seed.py::test_seed_result | requires the implementation | \"{}\" tests/seed.py\nCONTEXT\nFAKE_WRITE src/mod.py\nFAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\n",common::python());
    let f = Fixture::new(&brief);
    axiom::council::sandbox_guard::set_opt_out(&f.home, true).unwrap();
    let (store, repo) = (f.store.clone(), f.repo.clone());
    let progress = axiom::base::progress::Progress::new(json!("fixture"), move |event| {
        if event["params"]["message"] == "VERIFY start" {
            let brief = orch::unit_brief(&store, "one").unwrap();
            let tree = orch::snapshot(&repo, &brief.scope);
            assert!(!tree.is_empty());
            for (kind, command) in [("types", "echo types"), ("lint", "axiom lint --code")] {
                orch::append_evidence(&store, "one", &orch::Evidence {
                    kind: kind.into(), command: command.into(), exit_code: 0,
                    commit: tree.clone(), ts: axiom::base::now_iso(),
                }).unwrap();
            }
        }
    });
    let result = axiom::base::progress::scope(Some(progress), || f.run("one", true));
    let entries: Vec<Value> = fs::read_to_string(&f.log).unwrap().lines().map(|l|serde_json::from_str(l).unwrap()).collect();
    let turns: Vec<_>=entries.iter().filter(|e|e["method"]=="turn/start").collect();
    assert!(turns.len() >= 2, "RED and implementation must run, {result}");
    let first=turns[0]["params"]["input"][0]["text"].as_str().unwrap();
    assert!(first.starts_with("TESTS-FIRST") && first.contains(&axiom::engine::pstack::skill("tdd").unwrap()));
    let rows=orch::evidence(&f.store,"one").unwrap();
    assert!(rows.iter().any(|e|e.kind=="red" && e.exit_code!=0));
    assert!(rows.iter().any(|e|e.kind=="matrix" && e.exit_code==0),"{result}");
    assert_eq!(result["error"]["kind"],"sandbox_unavailable","self-check must refuse an unavailable sandbox even with owner opt-out: {result}");
    assert_eq!(turns.len(),2,"only tests-first and implementation may start");
    assert!(orch::events::read_events(&f.store,0).unwrap().iter().any(|e|e.unit.as_deref()==Some("one") && e.data["step"]=="selfcheck" && e.data["status"]=="NOT_RUN"));
    let resumed=f.run("one",true);
    assert_eq!(resumed["error"]["kind"], "sandbox_unavailable","resuming a built unit must not bypass its required self-check: {resumed}");
    assert_eq!(f.turns(),2,"a protected resume must preserve the verified worker result");
    let spend=orch::events::read_events(&f.store,0).unwrap().into_iter().find(|e|e.kind=="role_spend").unwrap();
    assert_eq!(spend.data["output_tokens"],80,"meter tests-first and implementation together");
}

#[test]
fn absent_extreme_usage_remains_unknown() {
    use axiom::codex::{extreme, AppServer, RunRequest};
    let temp=common::temp();
    extreme::set(temp.path(),true).unwrap();
    let server=AppServer::new(common::fake("fake_codex")).with_slots_home(temp.path().into());
    let result=server.run(&RunRequest{brief:"BADMODEL".into(),cwd:temp.path().display().to_string(),model:"gpt-6.2-sol".into(),
        sandbox:"read-only".into(),effort:None,output_schema:None,developer_instructions:None,timeout_s:30,lean:false,keep_plugins:vec![],web_search:false}).unwrap();
    assert!(result["usage"].is_null());
    assert_eq!(result["extension_usage"]["status"],"unknown","an unmetered extreme turn must disclose unknown usage");
    assert!(axiom::usage::extensions::read(temp.path()).unwrap().0.is_empty(),"missing provider counts must never become a numeric zero receipt");
}

#[test]
fn indexed_worker_uses_the_native_graph_tool() {
    let f = Fixture::new("GOAL use graph\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n");
    let result = f.run("one",false);
    assert_eq!(result["verify_exit"],0,"{result}");
    let rows = fs::read_to_string(&f.log).unwrap();
    let thread = rows.lines().map(|l|serde_json::from_str::<Value>(l).unwrap()).find(|e|e["method"]=="thread/start").unwrap();
    assert!(thread["params"]["config"]["mcp_servers"].as_object().unwrap().values().any(|server|
        server["args"]==json!(["bridge"]) && server["enabled_tools"]==json!(["graph_explore"])),
        "an indexed worktree must expose the native graph_explore tool alone");
}

#[test]
fn plaza_slot_records_are_isolated_from_config_home() {
    use axiom::codex::{AppServer, RunRequest};
    let temp = common::temp();
    let home = temp.path().join("config");
    let slots = temp.path().join("coordinator");
    let server = AppServer::new(common::fake("fake_codex"))
        .with_slots_home(home.clone())
        .with_slots_root(slots.clone());
    let response = server.run(&RunRequest {
        brief: "fixture".into(), cwd: temp.path().to_string_lossy().into_owned(),
        model: "gpt-6.2-sol".into(), sandbox: "read-only".into(), effort: None,
        output_schema: None, developer_instructions: None, timeout_s: 30,
        lean: false, keep_plugins: vec![], web_search: false,
    }).unwrap();
    assert_eq!(response["status"], "completed");
    assert!(slots.join("codex-slots/0.json").is_file(), "slot model record must be under the configured coordinator");
    assert!(!home.exists(), "isolated run must not write its config home");
}

struct Fixture {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    store: PathBuf,
    log: PathBuf,
    bridge: Bridge,
    home: PathBuf,
}
impl Fixture {
    fn new(brief: &str) -> Self {
        Self::with_temp(brief, common::temp())
    }
    fn with_temp(brief: &str, temp: tempfile::TempDir) -> Self {
        let home = temp.path().to_path_buf();
        let repo = home.join("repo");
        let store = orch::store_for(&home, "demo").unwrap();
        let log = home.join("codex.log");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::write(repo.join("src/mod.py"), "fixture").unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["add", "src/mod.py"],
            vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-qm",
                "fixture",
            ],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success());
        }
        let path = store.join("one.brief");
        fs::write(&path, brief).unwrap();
        fs::write(
            store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tm\tpending\t\t\t\t{}\n",
                path.display()
            ),
        )
        .unwrap();
        let bridge = Self::bridge(&home, &log);
        Self {
            _temp: temp,
            repo,
            store,
            log,
            bridge,
            home,
        }
    }
    fn bridge(home: &Path, log: &Path) -> Bridge {
        axiom::cli::compose::compose();
        common::enable_sandbox_fixtures();
        let wrapper = home.join("logged.py");
        fs::write(&wrapper, "import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
        Bridge::new(Config {
            data_home: Some(home.into()),
            codex: Ok(vec![
                common::python(),
                wrapper.to_string_lossy().into_owned(),
                log.to_string_lossy().into_owned(),
                common::repo_root()
                    .join("tests/fakes/fake_codex.py")
                    .to_string_lossy()
                    .into_owned(),
                format!("--fake-log={}", log.display()),
            ]),
            wsl: None,
            on_windows: false,
        })
    }
    fn args(&self, unit: &str, cycle: bool) -> Value {
        json!({"project":"demo","unit":unit,"role":"terra","cwd":self.repo,"cycle":cycle})
    }
    fn run(&self, unit: &str, cycle: bool) -> Value {
        call(&self.bridge, "codex_run", &self.args(unit, cycle))["structuredContent"].clone()
    }
    fn turns(&self) -> usize {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .matches("turn/start")
            .count()
    }
    fn refresh_brief(&self, brief: String) {
        fs::write(
            self.store.join("one.brief"),
            common::brief_with_current_receipts(&self.store, brief),
        )
        .unwrap();
    }
    fn add(&self, unit: &str, brief: &str) {
        use std::io::Write;
        let path = self.store.join(format!("{unit}.brief"));
        fs::write(&path, brief).unwrap();
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .open(self.store.join("units.tsv"))
                .unwrap(),
            "{unit}\tm\tpending\t\t\t\t{}",
            path.display()
        )
        .unwrap();
    }
    fn spawn(&self, unit: &str, cycle: bool) -> thread::JoinHandle<Value> {
        let bridge = Self::bridge(&self.home, &self.log);
        let args = self.args(unit, cycle);
        thread::spawn(move || call(&bridge, "codex_run", &args)["structuredContent"].clone())
    }
    fn wait_turns(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(90);
        while self.turns() < count {
            assert!(
                Instant::now() < deadline,
                "fake codex did not start {count} turns"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn gate(&self, unit: &str) -> PathBuf {
        let gate = self.home.join(format!("{unit}.gate"));
        let brief = self.store.join(format!("{unit}.brief"));
        let text = fs::read_to_string(&brief).unwrap();
        fs::write(&brief, format!("{text}\nFAKE_GATE {}\n", gate.display())).unwrap();
        gate
    }
}

#[test]
fn tests_first_records_actual_turns_and_selfcheck_is_confined() {
    let f = Fixture::new("");
    let verify = proof_fixture::verify_with_quality(&f.store, "one", "echo verified");
    let outside = f.home.join("outside-selfcheck.txt");
    fs::write(&outside, "untouched").unwrap();
    fs::create_dir(f.repo.join("tests")).unwrap();
    fs::write(
        f.store.join("one.brief"),
        format!(
            "GOAL build\nSCOPE src/mod.py tests/\nRISK trivial\nVERIFY {verify}\nCONTRACT Implement the result\nTEST_MATRIX\ncase | behaviour | tests/matrix.py::test_seed_result | result matches | \"{}\" tests/matrix.py\nCONTEXT\nFAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\nFAKE_SELFCHECK_EXPECT_DENIED yes\nFAKE_SELFCHECK_READ src/mod.py\nFAKE_SELFCHECK_WRITE {}\nFAKE_WRITE src/mod.py\n",
            common::python(),
            outside.display()
        ),
    ).unwrap();
    let wrapper = f.home.join("logged.py");
    let source = fs::read_to_string(&wrapper).unwrap();
    fs::write(
        wrapper,
        source.replace("runpy.run_path", r#"original_stdin = sys.stdin
class Input:
    def __getattr__(self, key): return getattr(original_stdin, key)
    def __iter__(self): return self
    def __next__(self):
        line = next(original_stdin)
        if '"TESTS-FIRST' in line:
            import json
            message = json.loads(line)
            message['params']['input'][0]['text'] += '\nFAKE_MATRIX_STUB tests/matrix.py src/mod.py\n'
            return json.dumps(message)
        return line
sys.stdin = Input()
runpy.run_path"#),
    ).unwrap();

    let result = f.run("one", false);
    assert_eq!(fs::read_to_string(outside).unwrap(), "untouched", "the actual self-check process must be denied an outside write");
    assert_eq!(result["status"], "completed", "{result}");
    let turns: Vec<Value> = fs::read_to_string(&f.log).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row["method"] == "turn/start")
        .collect();
    assert_eq!(turns.len(), 3, "tests-first, implementation and self-check must run actual turns");
    assert!(turns[0]["params"]["input"][0]["text"].as_str().unwrap().starts_with("TESTS-FIRST"));
    assert!(turns[1]["params"]["input"][0]["text"].as_str().unwrap().contains("FAKE_WRITE src/mod.py"));
    assert_eq!(turns[2]["params"]["outputSchema"]["title"], "axiom.self_check.v1");
    let rows = orch::evidence(&f.store, "one").unwrap();
    assert!(rows.iter().any(|row| row.kind == "red" && row.exit_code == 1));
    assert!(rows.iter().any(|row| row.kind == "matrix" && row.exit_code == 0));
    assert!(rows.iter().any(|row| row.kind == "selfcheck" && row.exit_code == 0));
}

#[test]
fn duplicate_dispatch_names_owner() {
    let f = Fixture::new(
        "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\nFAKE_DELAY_MS 2000\nFAKE_TEMPDIR test\n",
    );
    let b = Fixture::bridge(&f.home, &f.log);
    let args = f.args("one", false);
    let handle = thread::spawn(move || call(&b, "codex_run", &args)["structuredContent"].clone());
    let deadline = Instant::now() + Duration::from_secs(90);
    while f.turns() == 0 {
        assert!(Instant::now() < deadline, "fake codex did not start");
        thread::sleep(Duration::from_millis(20));
    }
    let owner = orch::unit_owner(&f.store, "one").unwrap().unwrap();
    let refusal = f.run("one", true);
    assert_eq!(refusal["status"], "refused", "{refusal}");
    assert_eq!(refusal["error"]["kind"], "already_running");
    assert_eq!(refusal["next"], "wait");
    assert_eq!(
        refusal["owner"],
        json!({"wish":"demo","module":"m","unit":"one","attempt":owner.attempt})
    );
    assert!(refusal["error"]["message"]
        .as_str()
        .unwrap()
        .contains(&owner.attempt));
    let completed = handle.join().unwrap();
    assert_eq!(completed["state"], "built", "{completed}");
    assert_eq!(f.turns(), 1);
    assert!(!orch::scratch_dir(&f.store, &["one", &owner.attempt]).exists());
    assert!(!f.repo.join("pytest-of-fake").exists());
}

#[test]
fn verified_dispatch_is_refused() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n");
    assert_eq!(f.run("one", false)["state"], "built");
    orch::record_review(&f.store, &["one".into()], "reviewer", true, &f.repo).unwrap();
    for cycle in [false, true] {
        let refused = f.run("one", cycle);
        assert_eq!(refused["status"], "refused", "{refused}");
        assert_eq!(refused["error"]["kind"], "already_verified");
        assert_eq!(refused["state"], "verified");
        assert_eq!(
            refused["owner"],
            json!({"wish":"demo","module":"m","unit":"one","attempt":"1"})
        );
        if cycle {
            assert_eq!(refused["next"], "done");
        } else {
            assert!(refused.get("next").is_none());
        }
    }
    assert_eq!(f.turns(), 1);
}

#[test]
fn failed_unit_fix_chain_can_run() {
    let brief = "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY exit 1\n";
    let f = Fixture::new(brief);
    assert_eq!(f.run("one", false)["state"], "failed");
    f.refresh_brief(brief.into());
    let second = f.run("one", false);
    assert_eq!(second["state"], "failed", "{second}");
    assert_eq!(second["attempt"], 2);
    fs::write(
        orch::verdict_path(&f.store, "one"),
        json!({"findings":[{"class":"real_defect","message":"VERIFY reproduces the failed behavior"}]}).to_string(),
    )
    .unwrap();
    let fix = f.store.join("fix.brief");
    fs::write(&fix, "GOAL fix\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n").unwrap();
    let args: Vec<String> = [
        "unit",
        "add",
        "fix",
        "--track",
        "m",
        "--brief",
        fix.to_str().unwrap(),
        "--fixes",
        "one",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let result = orch::run(&f.store, &args, true, false);
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let fixed = f.run("fix", false);
    assert_eq!(fixed["state"], "built", "{fixed}");
    assert_eq!(fixed["attempt"], 1);
    assert_eq!(f.turns(), 3);
}

#[test]
fn attempt_and_brief_use_isolated_scratch_and_clean_up() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\nFAKE_TEMPDIR test\n");
    let script = f.home.join("verify.py");
    fs::write(&script, "import os,pathlib\np=pathlib.Path(os.environ['TMP'])\nassert p==pathlib.Path(os.environ['TEMP'])==pathlib.Path(os.environ['TMPDIR'])\nassert p.is_dir()\nprint(p)\n").unwrap();
    fs::write(
        f.store.join("one.brief"),
        format!(
        "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY \"{}\" \"{}\"\nFAKE_TEMPDIR test\nFAKE_TEMPFILE real\n",
            common::python(),
            script.display()
        ),
    )
    .unwrap();
    let result = f.run("one", false);
    assert_eq!(result["verify_exit"], 0, "{result}");
    let attempt = result["attempt_id"].as_str().unwrap();
    let attempt_dir = orch::scratch_dir(&f.store, &["one", attempt]);
    let verify_output = fs::read_to_string(f.store.join("reports/one.verify.txt")).unwrap();
    assert_eq!(
        Path::new(verify_output.trim()),
        attempt_dir.join("verify/tmp")
    );
    assert!(!attempt_dir.exists());
    let report = call(&f.bridge, "codex_run", &json!({"project":"demo", "role":"astra", "cwd":f.repo, "sandbox":"read-only", "brief":"FAKE_TEMPDIR brief"}))["structuredContent"].clone();
    assert_eq!(report["status"], "completed", "{report}");
    let log = fs::read_to_string(&f.log).unwrap();
    let starts: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| entry["method"] == "thread/start")
        .collect();
    assert_eq!(starts.len(), 2);
    assert_eq!(
        starts[0]["params"]["config"]["sandbox_workspace_write"]["writable_roots"],
        json!([attempt_dir])
    );
    assert!(starts[1]["params"]["config"]["sandbox_workspace_write"]["writable_roots"].is_null());
    for (entry, prefix) in starts
        .iter()
        .zip([attempt_dir, orch::scratch_dir(&f.store, &["astra"])])
    {
        let tmp = PathBuf::from(
            entry["params"]["config"]["shell_environment_policy"]["set"]["TMP"]
                .as_str()
                .unwrap(),
        );
        assert!(tmp.starts_with(&prefix), "{}", tmp.display());
        assert!(!tmp.exists());
    }
    assert!(!f.repo.join("pytest-of-fake").exists());
    assert!(!f.repo.join(".axiom-tmp").exists());
}

#[test]
fn built_dispatch_resumes_until_brief_changes() {
    for cycle in [false, true] {
        let f = Fixture::new("");
        let verify = proof_fixture::verify_with_quality(&f.store, "one", "echo ok");
        f.refresh_brief(format!("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY {verify}\n"));
        let first = f.run("one", false);
        assert_eq!(first["state"], "built", "{first}");
        assert!(orch::resume_built(&f.store, "one", &f.repo).unwrap());
        let resumed = f.run("one", cycle);
        assert_eq!(resumed["attempt"], first["attempt"], "{resumed}");
        assert_eq!(f.turns(), 1);
        assert_eq!(orch::receipts::read_runs(&f.store).unwrap().len(), 1);

        f.refresh_brief(format!("GOAL rebuild\nRISK trivial\nSCOPE src/mod.py\nVERIFY {verify}\n"));
        assert!(!orch::resume_built(&f.store, "one", &f.repo).unwrap());
        let second = f.run("one", cycle);
        assert_eq!(second["status"], "completed", "{second}");
        assert_eq!(second["attempt"], 2, "{second}");
        assert_ne!(second["attempt_id"], first["attempt_id"]);
        assert_eq!(f.turns(), 2);
        let rows = orch::receipts::read_runs(&f.store).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].attempt, second["attempt_id"].as_str().unwrap());
        assert_eq!(rows[1].status, "completed");
    }
}

#[test]
fn unit_runs_record_receipts_even_on_failure() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n");
    let good = f.run("one", false);
    f.refresh_brief("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\nAUTH\n".into());
    let bad = f.run("one", false);
    let rows = orch::receipts::read_runs(&f.store).unwrap();
    assert!(f.store.join("receipts/runs.jsonl").is_file());
    assert_eq!(rows.len(), 2);
    for (row, reply, status) in [(&rows[0], &good, "completed"), (&rows[1], &bad, "failed")] {
        assert_eq!(row.unit, "one");
        assert_eq!(row.attempt, reply["attempt_id"].as_str().unwrap());
        assert_eq!(row.status, status);
        assert!(row.started_ms > 0 && row.started_ms <= row.ended_ms);
    }
    let starts: Vec<Value> = fs::read_to_string(&f.log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| entry["method"] == "thread/start")
        .collect();
    for (entry, row) in starts.iter().zip(&rows) {
        assert_eq!(
            entry["params"]["config"]["sandbox_workspace_write"]["writable_roots"],
            json!([orch::scratch_dir(&f.store, &["one", &row.attempt])])
        );
    }
    assert_ne!(
        starts[0]["params"]["config"]["sandbox_workspace_write"]["writable_roots"],
        starts[1]["params"]["config"]["sandbox_workspace_write"]["writable_roots"]
    );
}

#[test]
fn receipt_write_failure_does_not_fail_unit() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n");
    fs::create_dir_all(f.store.join("receipts/runs.lock")).unwrap();
    let result = f.run("one", false);
    assert_eq!(result["state"], "built", "{result}");
    assert!(orch::receipts::read_runs(&f.store).unwrap().is_empty());
}

#[test]
fn interrupted_unit_records_receipt() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\nWAIT_FOR_INTERRUPT\n");
    thread::scope(|scope| {
        let run = scope.spawn(|| f.run("one", false));
        f.wait_turns(1);
        f.bridge.cancel();
        let result = run.join().unwrap();
        let rows = orch::receipts::read_runs(&f.store).unwrap();
        assert_eq!(rows.len(), 1, "{result}");
        assert_eq!(rows[0].status, "interrupted");
        assert_eq!(rows[0].attempt, result["attempt_id"].as_str().unwrap());
        assert!(rows[0].started_ms <= rows[0].ended_ms);
    });
}

#[test]
fn parallel_units_use_private_scratch() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE a.txt\nVERIFY echo ok\nFAKE_WRITE a.txt\nFAKE_TEMPDIR one\nFAKE_DELAY_MS 1200\n");
    f.add("two", "GOAL build\nRISK trivial\nSCOPE b.txt\nVERIFY echo ok\nFAKE_WRITE b.txt\nFAKE_TEMPDIR two\nFAKE_DELAY_MS 1200\n");
    let one = f.spawn("one", false);
    f.wait_turns(1);
    let two = f.spawn("two", false);
    let results = [one.join().unwrap(), two.join().unwrap()];
    for r in &results {
        assert_eq!(r["state"], "built", "{r}");
    }
    let starts: Vec<Value> = fs::read_to_string(&f.log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| entry["method"] == "thread/start")
        .collect();
    assert_eq!(starts.len(), 2);
    let temps: Vec<PathBuf> = starts
        .iter()
        .map(|e| {
            PathBuf::from(
                e["params"]["config"]["shell_environment_policy"]["set"]["TMP"]
                    .as_str()
                    .unwrap(),
            )
        })
        .collect();
    assert_ne!(temps[0], temps[1]);
    for r in &results {
        let expected = orch::scratch_dir(
            &f.store,
            &[
                r["unit"].as_str().unwrap(),
                r["attempt_id"].as_str().unwrap(),
            ],
        )
        .join("tmp");
        assert!(temps.contains(&expected));
        assert!(!expected.starts_with(&f.repo));
        assert!(!expected.exists());
    }
    orch::record_review(
        &f.store,
        &["one".into(), "two".into()],
        "reviewer",
        true,
        &f.repo,
    )
    .unwrap();
    for unit in ["one", "two"] {
        assert_eq!(
            orch::derive_state(&orch::evidence(&f.store, unit).unwrap(), false),
            "verified"
        );
    }
}

#[test]
fn unit_verify_leaves_no_axiom_tmp() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n");
    let script = f.home.join("temp_verify.py");
    // Windows sandbox tokens cannot write to Python's mode-0700 mkdtemp directory.
    fs::write(&script, "import os,pathlib,tempfile\nmkdir=os.mkdir\nif os.name == 'nt':\n    os.mkdir=lambda path, mode=0o777: mkdir(path, 0o777)\np=pathlib.Path(tempfile.mkdtemp(prefix='pytest-of-fake-'))\nos.mkdir=mkdir\n(p/'case.txt').write_text('ok')\n(pathlib.Path(os.environ['TMP'])/'direct.txt').write_text('ok')\nprint(p)\n").unwrap();
    fs::write(
        f.store.join("one.brief"),
        format!(
            "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY \"{}\" \"{}\"\n",
            common::python(),
            script.display()
        ),
    )
    .unwrap();
    let r = f.run("one", false);
    assert_eq!(r["verify_exit"], 0, "{r}");
    let scratch = orch::scratch_dir(&f.store, &["one", r["attempt_id"].as_str().unwrap()]);
    assert!(!scratch.exists());
    assert!(!f.repo.join(".axiom-tmp").exists());
    assert!(!fs::read_dir(&f.repo).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("pytest-of-")));
}

#[test]
fn scope_records_ignored_paths() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\nFAKE_SHELL_WRITE ignored.txt\nFAKE_SHELL_WRITE pytest-of-fake/pytest-0/x/case.txt\nFAKE_SHELL_WRITE sub/pytest-of-x/pytest-0/f\nFAKE_SHELL_WRITE pytest-of-x/other/f\nFAKE_SHELL_WRITE .axiom-tmpx/f\n");
    let ignore = "ignored.txt\n";
    fs::write(f.repo.join(".gitignore"), ignore).unwrap();
    let r = f.run("one", false);
    assert_eq!(r["error"]["kind"], "outside_scope", "{r}");
    assert_eq!(
        r["outside_scope"],
        json!([
            ".axiom-tmpx/f",
            "pytest-of-x/other/f",
            "sub/pytest-of-x/pytest-0/f"
        ])
    );
    let ignored = json!([{ "path":"ignored.txt", "reason":"git-ignored" }, { "path":"pytest-of-fake/pytest-0/x/case.txt", "reason":"test-scratch" }]);
    assert_eq!(r["scope_ignored"], ignored);
    assert_eq!(r["scope_ignored_count"], 2);
    let scope: Value =
        serde_json::from_slice(&fs::read(f.store.join("reports/one.scope.json")).unwrap()).unwrap();
    assert_eq!(scope["outside"], r["outside_scope"]);
    assert_eq!(scope["ignored"], ignored);
    assert_eq!(scope["unattributed"], json!([]));
    let rows = orch::evidence(&f.store, "one").unwrap();
    let row = rows.iter().find(|row| row.kind == "scope-ignored").unwrap();
    assert_eq!(
        row.command,
        "ignored.txt (git-ignored); pytest-of-fake/pytest-0/x/case.txt (test-scratch)"
    );
    assert_eq!(row.exit_code, 0);
    assert_eq!(
        fs::read_to_string(f.repo.join(".gitignore")).unwrap(),
        ignore
    );

    let mut brief = String::from("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n");
    for n in 0..22 {
        brief.push_str(&format!("FAKE_WRITE .axiom-tmp/{n:02}.txt\n"));
    }
    brief.push_str("FAKE_WRITE pytest-of-fake/pytest-current/x.txt\n");
    let bounded = Fixture::with_temp(
        &brief,
        tempfile::Builder::new()
            // Keep the absolute path long without doubling an already-long TEMP path.
            .prefix(&"d".repeat(130_usize.saturating_sub(std::env::temp_dir().as_os_str().len())))
            .tempdir()
            .unwrap(),
    );
    let first = bounded.run("one", false);
    assert_eq!(first["state"], "built", "{first}");
    assert_eq!(first["scope_ignored_count"], 23);
    let first_ignored = first["scope_ignored"].as_array().unwrap();
    assert!(!first_ignored.is_empty());
    assert!(first_ignored.len() <= orch::summary::MAX_PATH_SAMPLE);
    let saved: Value =
        serde_json::from_slice(&fs::read(bounded.store.join("reports/one.scope.json")).unwrap())
            .unwrap();
    assert_eq!(saved["ignored"].as_array().unwrap().len(), 23);
    assert_eq!(
        saved["ignored"][22],
        json!({"path":"pytest-of-fake/pytest-current/x.txt", "reason":"test-scratch"})
    );
    let replay = bounded.run("one", true);
    let replay_ignored = replay["scope_ignored"].as_array().unwrap();
    let shared_len = replay_ignored.len().min(first_ignored.len());
    assert_eq!(
        replay_ignored[..shared_len],
        first_ignored[..shared_len],
        "{replay}"
    );
    let saved_ignored = saved["ignored"].as_array().unwrap();
    assert!(saved_ignored.starts_with(first_ignored));
    assert!(saved_ignored.starts_with(replay_ignored));
    // A truncated replay may omit the count, but any reported count must be complete.
    if replay["truncated"] != true || replay.get("scope_ignored_count").is_some() {
        assert_eq!(replay["scope_ignored_count"], 23, "{replay}");
    }
}

#[test]
fn parallel_unit_scope_survives_peer_completion() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE a.txt\nVERIFY echo ok\nFAKE_WRITE a.txt\n");
    let verify = proof_fixture::verify_with_quality(&f.store, "two", "echo ok");
    f.add(
        "two",
        &format!("GOAL build\nRISK trivial\nSCOPE b.txt\nVERIFY {verify}\nFAKE_WRITE b.txt\n"),
    );
    let one_gate = f.gate("one");
    let two_gate = f.gate("two");
    let one = f.spawn("one", false);
    f.wait_turns(1);
    let two = f.spawn("two", false);
    f.wait_turns(2);
    // Both baselines and peer scopes exist before either unit can write.
    fs::write(one_gate, "").unwrap();
    let a = one.join().unwrap();
    assert_eq!(a["state"], "built", "{a}");
    assert!(orch::unit_owner(&f.store, "one").unwrap().is_none());
    fs::write(two_gate, "").unwrap();
    let b = two.join().unwrap();
    assert_eq!(b["state"], "built", "{b}");
    assert_eq!(b["outside_scope"], json!([]));
    assert_eq!(b["unattributed"], json!(["a.txt"]));
    assert_eq!(b["unattributed_count"], 1);
    let rows = orch::evidence(&f.store, "two").unwrap();
    let row = rows
        .iter()
        .find(|row| row.kind == "scope-unattributed")
        .unwrap();
    assert_eq!(row.command, "a.txt");
    assert_eq!(row.exit_code, 0);
    let scope: Value =
        serde_json::from_slice(&fs::read(f.store.join("reports/two.scope.json")).unwrap()).unwrap();
    assert_eq!(scope["unattributed"], json!(["a.txt"]));
    let replay = f.run("two", true);
    assert_eq!(replay["unattributed"], json!(["a.txt"]), "{replay}");
}

#[test]
fn own_outside_write_is_not_excused_by_peer_scope() {
    let f = Fixture::new("GOAL build\nRISK trivial\nSCOPE a.txt\nVERIFY echo ok\nFAKE_WRITE a.txt\n");
    f.add(
        "two",
        "GOAL build\nRISK trivial\nSCOPE b.txt\nVERIFY echo ok\nFAKE_WRITE a.txt\n",
    );
    let one_gate = f.gate("one");
    let one = f.spawn("one", false);
    f.wait_turns(1);
    let b = f.run("two", false);
    assert_eq!(b["error"]["kind"], "outside_scope", "{b}");
    assert_eq!(b["outside_scope"], json!(["a.txt"]));
    fs::write(one_gate, "").unwrap();
    assert_eq!(one.join().unwrap()["state"], "built");
}

#[path = "common/arena.rs"]
mod arena_fixture;

#[test]
fn arena_base_and_grafts_reach_worker_brief() {
    for stale in [false, true] {
        let brief = "GOAL build
RISK trivial
SCOPE src/mod.py
VERIFY echo ok
";
        let fixture = Fixture::new(brief);
        let result = arena_fixture::open_arena(&fixture.store, "one", "one", "design",
            &[("opus", "base-artifact-fixture"), ("claude-fable-5-2", "second candidate")], &[]);
        assert!(result.status.success(), "open arena through CLI: {result:?}");
        let scores: Vec<_> = ["candidate-0", "candidate-1"].iter().flat_map(|candidate| {
            ["correctness", "clarity", "depth"].map(|criterion| {
                json!({"candidate":candidate,"criterion":criterion,"score":2,"reason":"fixture check"})
            })
        }).collect();
        let synthesis = fixture.home.join("synthesis.json");
        fs::write(&synthesis, json!({
            "base": "candidate-0", "scores": scores, "reason": "independent comparison",
            "grafts": [{"source":"candidate-1","change":"graft-detail-fixture"}],
            "rejections": [], "convergence":"compared candidates",
            "verify": {"passed":true,"result":"fixture check"}
        }).to_string()).unwrap();
        axiom::engine::arena::close(&fixture.store, "one", &synthesis).unwrap();
        if stale {
            fs::write(fixture.store.join("one.brief"), format!("{brief}CONTEXT
revised scope notes
")).unwrap();
        }
        let result = fixture.run("one", false);
        assert_eq!(result["status"], "completed", "{result}");
        let log = fs::read_to_string(&fixture.log).unwrap();
        assert_eq!(log.contains("base-artifact-fixture"), !stale, "worker base must come from a current record");
        assert_eq!(log.contains("graft-detail-fixture"), !stale, "worker grafts must come from a current record");
    }
}
