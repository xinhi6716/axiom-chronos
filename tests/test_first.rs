mod common;
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;

struct RunFixture {
    _temp: tempfile::TempDir,
    repo: std::path::PathBuf,
    store: std::path::PathBuf,
    log: std::path::PathBuf,
    bridge: axiom::bridge::Bridge,
}
impl RunFixture {
    fn new(route: &str, settings: &str) -> Self {
        common::enable_sandbox_fixtures();
        use std::fs;
        proof_fixture::compose();
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(repo.join("src/mod.py"), "fixture").unwrap();
        proof_fixture::init_repo(&repo);
        proof_fixture::baseline(&repo);
        let store = axiom::orch::store_for(temp.path(), "demo").unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::write(store.join("modules.md"), format!("## m\nPURPOSE x\nPATHS src/mod.py tests/matrix.py\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n{route}\n")).unwrap();
        let path = store.join("u1.brief");
        let verify = proof_fixture::verify_with_quality(&store, "u1", "echo ok");
        let risk = if route.is_empty() { "RISK trivial\n" } else { "" };
        fs::write(
            &path,
            format!("GOAL build\n{risk}SCOPE src/mod.py\nVERIFY {verify}\n{settings}\n"),
        )
        .unwrap();
        fs::write(
            store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm\tpending\t\t\t\t{}\n",
                path.display()
            ),
        )
        .unwrap();
        let log = temp.path().join("codex.log");
        let wrapper = temp.path().join("fake.py");
        fs::write(&wrapper, "import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nos.environ['FAKE_CODEX_MODELS']='gpt-6.2-sol,gpt-6.2-astra,gpt-6-terra,gpt-6-luna'\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
        let mut config = axiom::bridge::Config::from_home(Some(temp.path().into()));
        config.codex = Ok(vec![
            common::python(),
            wrapper.to_string_lossy().into_owned(),
            log.to_string_lossy().into_owned(),
            common::repo_root()
                .join("tests/fakes/fake_codex.py")
                .to_string_lossy()
                .into_owned(),
            format!("--fake-log={}", log.display()),
        ]);
        config.wsl = None;
        config.on_windows = false;
        let bridge = axiom::bridge::Bridge::new(config);
        Self {
            _temp: temp,
            repo,
            store,
            log,
            bridge,
        }
    }
    fn run(&self, role: &str) -> serde_json::Value {
        axiom::bridge::call(
            &self.bridge,
            "codex_run",
            &serde_json::json!({"project":"demo","unit":"u1","role":role,"cwd":self.repo}),
        )["structuredContent"]
            .clone()
    }
}
#[test]
fn routed_store_requires_matrix() {
    let f = RunFixture::new("ROUTING\n  default sol/xhigh parser reason", "");
    let result = f.run("terra");
    assert_eq!(result["status"], "bridge_error", "{result}");
    assert_eq!(result["error"]["kind"], "contract_required", "{result}");
    let log = std::fs::read_to_string(&f.log).unwrap_or_default();
    assert!(log.is_empty(), "{log}");
}

#[test]
fn unrouted_store_needs_no_matrix() {
    let f = RunFixture::new("", "");
    let result = f.run("terra");
    assert_eq!(result["status"], "completed", "{result}");
    RunFixture::matrix("passing").failure("red_invalid");
}

#[test]
fn scoped_candidate_lint_resolves_unchanged_crate_modules() {
    use axiom::{base, orch};
    use std::fs;
    let f = RunFixture::new("", "");
    let git = |args: &[&str]| {
        let out = base::proc::cmd("git").current_dir(&f.repo).args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    fs::write(f.repo.join("src/lib.rs"), "pub mod base; pub mod worker;\n").unwrap();
    fs::write(f.repo.join("src/base.rs"), "pub fn report() {}\n").unwrap();
    fs::write(f.repo.join("src/worker.rs"), "pub fn work() {}\n").unwrap();
    git(&["add", "src"]);
    git(&["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "root"]);
    let scope = ["src/worker.rs".to_owned()];
    fs::write(f.store.join("u1.brief"), "GOAL check scope\nSCOPE src/worker.rs\nVERIFY echo ok\n").unwrap();
    let map = f.store.join("modules.md");
    fs::write(&map, fs::read_to_string(&map).unwrap().replace("src/mod.py", "src/worker.rs")).unwrap();
    orch::append_evidence(&f.store, "u1", &orch::Evidence {
        kind: "run".into(), command: "fixture".into(), exit_code: 0,
        commit: orch::snapshot(&f.repo, &scope), ts: base::now_iso(),
    }).unwrap();
    fs::write(f.store.join("reports/u1.changed.json"), "[\"src/worker.rs\"]").unwrap();
    let council = f.repo.join("docs/investigation/council");
    fs::create_dir_all(&council).unwrap();
    fs::write(council.join("record.json"), r#"{"structure":{"layers":[{"layer":0,"modules":["base","worker"]}]}}"#).unwrap();
    let worker = f.repo.join("src/worker.rs");
    fs::write(&worker, "pub fn work() { crate::base::report(); }\n").unwrap();
    let answer = orch::brief_gate::pre_review_lint(&f.store, "u1", &f.repo);
    assert!(answer.is_ok(), "a frozen unit scope must resolve unchanged crate modules: {answer:?}");
    fs::write(&worker, "pub fn work() { crate::misspelled::report(); }\n").unwrap();
    assert!(orch::brief_gate::pre_review_lint(&f.store, "u1", &f.repo)
        .is_err_and(|e| e.kind == "unresolved_path" && e.message.contains("misspelled")));
}

#[test]
fn invalid_red_reports_the_tests_first_turn_usage() {
    let f = RunFixture::matrix("passing");
    let reply = f.run("terra");
    assert_eq!(reply["status"], "bridge_error", "{reply}");
    assert_eq!(reply["error"]["kind"], "red_invalid", "{reply}");
    let event = axiom::orch::events::read_events(&f.store, 0).unwrap()
        .into_iter().find(|event| event.kind == "tests_first_usage").unwrap();
    assert!(event.data["usage"]["inputTokens"].as_u64().is_some(), "{event:?}");
    assert_eq!(reply["usage"], event.data["usage"], "the refusal must report the completed tests-first turn's usage");
    assert_eq!(reply["attempt_id"], event.data["attempt_id"], "{reply}");
    assert!(reply["model"].as_str().is_some_and(|model| !model.is_empty()), "{reply}");
}

#[test]
fn checkpointed_worker_keeps_its_lease_through_automatic_accept() {
    let f = RunFixture::new("", "");
    let result = f.run("terra");
    assert_eq!(result["status"], "completed", "checkpointed finish must keep the lease through VERIFY and ACCEPT: {result}");
    assert_eq!(result["accept"]["ran"], true, "the normal cycle must execute its automatic ACCEPT: {result}");
    assert_eq!(f.rows().iter().filter(|r| r.kind == "accept").count(), 1);
}

#[test]
fn pb48_verify_records_engine_observations_before_automatic_accept() {
    let f = RunFixture::new("", "");
    let result = f.run("terra");
    assert_eq!(result["accept"]["ran"], true, "{result}");
    let report: serde_json::Value = serde_json::from_slice(&std::fs::read(f.store.join("reports/u1.json")).unwrap()).unwrap();
    assert!(report.get("engine_verify").is_none(), "engine observations must preserve the public worker report shape");
    let saved = std::fs::read(f.store.join("reports/u1.engine-verify.json")).ok();
    assert!(saved.is_some(), "automatic ACCEPT needs a separately persisted engine VERIFY observation");
    let observation: serde_json::Value = serde_json::from_slice(&saved.unwrap()).unwrap();
    assert_eq!(observation["attempt_id"], result["attempt_id"], "automatic ACCEPT needs the engine's attempt-bound VERIFY observation");
    let rows = f.rows();
    let verify = rows.iter().find(|r| r.kind == "verify").unwrap();
    assert_eq!(observation["tree"], verify.commit);
    assert_eq!(observation["command"], verify.command);
    assert_eq!(observation["exit"], verify.exit_code);
    let head = std::process::Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&f.repo).output().unwrap();
    assert_eq!(observation["revision"], String::from_utf8(head.stdout).unwrap().trim());
    let bytes = std::fs::read(f.store.join("reports/u1.verify.txt")).unwrap();
    assert_eq!(observation["output_sha256"], axiom::seams::sha256_hex(&bytes));
}

fn claim_matrix(f: &RunFixture) -> String {
    let axiom::orch::Begin::Run { attempt_id, .. } =
        axiom::orch::begin_unit(&f.store, "u1", "terra", &f.repo, false).unwrap()
    else { panic!("fixture must claim its unit") };
    std::fs::copy(f._temp.path().join("test-template"), f.repo.join("tests/matrix.py")).unwrap();
    attempt_id
}

#[test]
fn new_row_must_fail_on_the_original_base() {
    let f = RunFixture::matrix("normal");
    let git = |args: &[&str]| assert!(std::process::Command::new("git")
        .args(args).current_dir(&f.repo).status().unwrap().success());
    std::fs::write(f.repo.join("src/mod.py"), "implemented").unwrap();
    std::fs::write(f.repo.join("verified.txt"), "present").unwrap();
    git(&["add", "src/mod.py", "verified.txt"]);
    git(&["-c","user.name=Test","-c","user.email=test@example.com","commit","-qm","working original"]);
    let attempt = claim_matrix(&f);
    std::fs::write(f.repo.join("src/mod.py"), "later break").unwrap();
    git(&["-c","user.name=Test","-c","user.email=test@example.com","commit","-qam","different head"]);
    let result = axiom::orch::lifecycle::record_red(&f.store, "u1", &attempt, &f.repo);
    assert!(result.is_err_and(|e| e.kind == "red_invalid" && e.message.contains("row a")),
        "a failure introduced after the claim must not count as original-base RED");
    assert_eq!(std::fs::read_to_string(f.repo.join("src/mod.py")).unwrap(), "later break");
}

#[test]
fn recorded_red_output_is_bound_to_its_row() {
    let f = RunFixture::matrix("normal");
    let attempt = claim_matrix(&f);
    axiom::orch::lifecycle::record_red(&f.store, "u1", &attempt, &f.repo).unwrap();
    let path = f.store.join(format!("reports/u1.{attempt}.red.b.txt"));
    std::fs::write(&path, "FAIL: test_case\nchanged transcript\n").unwrap();
    let result = axiom::orch::lifecycle::validate_red(&f.store, "u1", &attempt, &f.repo);
    assert!(result.is_err_and(|e| e.kind == "red_tampered" && e.message.contains("row b")),
        "a replacement transcript containing the same failure name must be refused for row b");
}

#[test]
fn rerun_does_not_wedge_red() {
    let f = RunFixture::matrix("normal");
    let attempt = claim_matrix(&f);
    axiom::orch::lifecycle::record_red(&f.store, "u1", &attempt, &f.repo).unwrap();
    let count = f.rows().len();
    axiom::orch::lifecycle::record_red(&f.store, "u1", &attempt, &f.repo).unwrap();
    assert_eq!(f.rows().len(), count, "retrying unchanged RED must reuse its row evidence");
}

#[test]
fn rerun_does_not_trigger_red_tampered_when_content_unchanged() {
    let f = RunFixture::matrix("normal");
    let attempt = claim_matrix(&f);
    axiom::orch::lifecycle::record_red(&f.store, "u1", &attempt, &f.repo).unwrap();
    let path = f.store.join("checkpoints/u1.json");
    let mut cp: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    cp["red_tree"] = serde_json::json!("tree:historical-aggregate");
    std::fs::write(path, serde_json::to_vec(&cp).unwrap()).unwrap();
    let result = axiom::orch::lifecycle::validate_red(&f.store, "u1", &attempt, &f.repo);
    assert!(matches!(result, Ok(true)), "unchanged per-row test bytes and evidence must survive aggregate tree drift: {result:?}");
}

#[test]
fn stale_matrix_cannot_publish_after_the_disk_lease_changes() {
    use std::{fs, time::{Duration, Instant}};
    let f = RunFixture::matrix("lease");
    let attempt = claim_matrix(&f);
    axiom::orch::lifecycle::record_red(&f.store, "u1", &attempt, &f.repo).unwrap();
    fs::write(f.repo.join("src/mod.py"), "implemented").unwrap();
    fs::write(f.repo.join("verified.txt"), "yes").unwrap();
    let store = &f.store;
    let repo = &f.repo;
    let result = std::thread::scope(|scope| {
        let worker = scope.spawn(|| axiom::orch::lifecycle::final_matrix(store, "u1", repo, &attempt));
        let until = Instant::now() + Duration::from_secs(5);
        while !repo.join(".git/matrix-entered").is_file() {
            assert!(Instant::now() < until, "fixture matrix command must enter");
            std::thread::sleep(Duration::from_millis(5));
        }
        axiom::orch::with_lock(store, false, || {
            let path = store.join("claims.tsv");
            fs::write(&path, fs::read_to_string(&path).unwrap().replace(&attempt, "2-successor")).unwrap();
            Ok(())
        }).unwrap();
        fs::write(repo.join(".git/matrix-proceed"), "").unwrap();
        worker.join().unwrap()
    });
    assert!(result.is_err_and(|e| e.kind == "conflict") && !f.rows().iter().any(|r| r.kind == "matrix")
        && !store.join(format!("reports/u1.{attempt}.matrix.a.txt")).exists(),
        "a changed disk lease must refuse matrix output and evidence before either is published");
}

#[test]
fn zero_executed_tests_cannot_be_published_as_passing_matrix_proof() {
    let f = RunFixture::matrix("zero");
    f.failure("matrix_not_run");
    let rows = f.rows();
    assert!(!rows.iter().any(|r| r.kind == "matrix" && r.exit_code == 0)
        && rows.iter().any(|r| r.kind == "matrix-not-run" && r.exit_code == 0),
        "zero executed tests must retain their real exit without providing passing matrix evidence");
}


impl RunFixture {
    fn matrix(mode: &str) -> Self {
        let f = Self::new("", "");
        std::fs::create_dir_all(f.repo.join("tests")).unwrap();
        let test = r#"import pathlib,sys,unittest
mode = sys.argv.pop() if len(sys.argv)>1 else 'normal'
green = pathlib.Path('src/mod.py').read_text() == 'implemented'
if mode == 'lease' and green:
    import time
    pathlib.Path('.git/matrix-entered').touch()
    until = time.monotonic() + 8
    while not pathlib.Path('.git/matrix-proceed').exists() and time.monotonic() < until: time.sleep(.01)
if mode == 'compile':
    print('error[E0425]: could not compile'); sys.exit(1)
if mode == 'missing': sys.exit(127)
if mode == 'bare': sys.exit(1)
if mode == 'wrong':
    print('FAIL: unrelated_case'); sys.exit(1)
if mode == 'passing': green=True
if mode == 'zero' and green:
    print('Ran 0 tests\nOK'); sys.exit(0)
class Matrix(unittest.TestCase):
    def test_case(self):
        self.assertTrue(green and mode != 'finalfail', 'key not found\nerror: assertion detail' if mode == 'notfound' else '')
        self.assertTrue(mode == 'passing' or pathlib.Path('verified.txt').exists())
unittest.main(verbosity=2)
"#;
        std::fs::write(f._temp.path().join("test-template"), test).unwrap();
        let command = format!("\"{}\" tests/matrix.py {mode}", common::python());
        let verify = proof_fixture::verify_with_quality(&f.store, "u1", "echo verified > verified.txt");
        std::fs::write(f.store.join("u1.brief"), format!("GOAL build\nRISK trivial\nSCOPE src/ tests/\nVERIFY {verify}\nCONTRACT matrix behavior is protected\nTEST_MATRIX\na | behaviour | tests/matrix.py::test_case | checks implementation | {command}\nb | edge | tests/matrix.py::test_case | checks again | {command}\nCONTEXT\nFAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\n")).unwrap();
        let wrapper = f._temp.path().join("fake.py");
        let original = std::fs::read_to_string(&wrapper).unwrap();
        let hook = format!(r#"
import json,pathlib
repo = pathlib.Path({repo})
template = pathlib.Path({template})
mode = {mode}
original_stdin = sys.stdin
class Input:
    def __getattr__(self,k): return getattr(original_stdin,k)
    def __iter__(self): return self
    def __next__(self):
        line = next(original_stdin)
        msg = json.loads(line)
        if msg.get('method') == 'turn/start':
            params=msg['params']; text=params['input'][0]['text']
            if 'TESTS-FIRST' in text:
                (repo/'tests/matrix.py').write_text(template.read_text())
            elif not params.get('outputSchema'):
                (repo/'src/mod.py').write_text('implemented')
                if mode == 'tamper':
                    with (repo/'tests/matrix.py').open('a') as out: out.write('\n# tampered\n')
        return line
sys.stdin = Input()
"#, repo=serde_json::to_string(&f.repo.to_string_lossy()).unwrap(), template=serde_json::to_string(&f._temp.path().join("test-template").to_string_lossy()).unwrap(), mode=serde_json::to_string(mode).unwrap());
        std::fs::write(wrapper, original.replace("runpy.run_path", &(hook + "\nrunpy.run_path"))).unwrap();
        f
    }
    fn rows(&self) -> Vec<axiom::orch::Evidence> { axiom::orch::evidence(&self.store,"u1").unwrap() }
    fn failure(&self, kind: &str) {
        let r=self.run("terra");
        assert_eq!(r["error"]["kind"],kind,"{r}");
        assert!(r["error"]["message"].as_str().unwrap().contains("row a"),"{r}");
    }
}
#[test]
fn verified_unit_never_refused() {
    let f=RunFixture::new("ROUTING\n  default sol/xhigh parser reason", "");
    axiom::orch::append_evidence(&f.store,"u1",&axiom::orch::Evidence{kind:"run".into(),command:"gpt-6-terra".into(),exit_code:0,commit:String::new(),ts:"now".into()}).unwrap();
    assert_eq!(axiom::orch::record_verify(&f.store,"u1",&f.repo).unwrap().exit_code, 0);
    axiom::orch::append_evidence(&f.store,"u1",&axiom::orch::Evidence{kind:"accept".into(),command:"echo ok".into(),exit_code:0,commit:axiom::orch::snapshot(&f.repo,&["src/mod.py".into()]),ts:"now".into()}).unwrap();
    assert!(matches!(axiom::orch::begin_unit(&f.store,"u1","sol",&f.repo,true).unwrap(),axiom::orch::Begin::Reused));
    axiom::orch::append_evidence(&f.store,"u1",&axiom::orch::Evidence{kind:"review".into(),command:"engine-astra:gpt-6-astra".into(),exit_code:0,commit:axiom::orch::snapshot(&f.repo,&["src/mod.py".into()]),ts:"now".into()}).unwrap();
    assert_eq!(axiom::orch::derive_state(&f.rows(),true),"verified","{:?}",f.rows());
    let r=f.run("terra");
    assert_ne!(r["error"]["kind"],"contract_required","{r}");
    assert_eq!(r["state"],"verified","{r}");
    assert!(std::fs::read_to_string(&f.log).unwrap_or_default().is_empty());
}
#[test]
fn red_then_implement_order() {
    let f=RunFixture::matrix("normal"); let r=f.run("terra");
    assert_eq!(r["status"],"completed","{r}");
    let log=std::fs::read_to_string(&f.log).unwrap();
    let turns:Vec<serde_json::Value>=log.lines().map(|s|serde_json::from_str(s).unwrap()).filter(|v:&serde_json::Value|v["method"]=="turn/start").collect();
    assert!(turns.len()>=2,"{log}");
    let red_prompt=turns[0]["params"]["input"][0]["text"].as_str().unwrap();
    for expected in ["TESTS-FIRST", "Write only these matrix test files: tests/matrix.py", "CONTRACT\nmatrix behavior is protected", "tests/matrix.py::test_case"] {
        assert!(red_prompt.contains(expected),"missing {expected}: {red_prompt}");
    }
    assert!(!turns[1]["params"]["input"][0]["text"].as_str().unwrap().contains("TESTS-FIRST"));
    let rows=f.rows(); let red:Vec<_>=rows.iter().filter(|r|r.kind=="red").collect();
    assert_eq!(red.len(),2); for (row,id) in red.iter().zip(["a","b"]) {
        assert_eq!(row.exit_code,1); assert!(row.commit.starts_with("tree:"));
        let brief=axiom::orch::unit_brief(&f.store,"u1").unwrap();
        let command=&brief.test_matrix.iter().find(|r|r.id==id).unwrap().command;
        assert_eq!(row.command,format!("{}|{id}|{command}",r["attempt_id"].as_str().unwrap()));
        assert_eq!(row.commit,axiom::orch::snapshot(&f.repo,&["tests/matrix.py".into()]));
    }
}
#[test]
fn red_compile_error_invalid() { for m in ["compile","missing"] { RunFixture::matrix(m).failure("red_invalid"); } }
#[test]
fn red_assertion_not_found_valid() {
    let f=RunFixture::matrix("notfound"); let r=f.run("terra");
    assert_eq!(r["status"],"completed","{r}");
    let attempt=r["attempt_id"].as_str().unwrap();
    for id in ["a","b"] {
        let output=std::fs::read_to_string(f.store.join(format!("reports/u1.{attempt}.red.{id}.txt"))).unwrap();
        assert!(output.contains("FAIL: test_case"),"{output}");
        assert!(output.replace("\r\n","\n").contains("key not found\nerror: assertion detail"),"{output}");
    }
    assert!(axiom::orch::lifecycle::validate_red(&f.store,"u1",attempt,&f.repo).unwrap());
}
#[test]
fn red_bare_nonzero_invalid() { for m in ["bare","wrong","passing"] { RunFixture::matrix(m).failure("red_invalid"); } }
#[test]
fn red_tampered() { RunFixture::matrix("tamper").failure("red_tampered"); }
#[test]
fn matrix_runs_after_verify() {
    let f=RunFixture::matrix("normal"); let r=f.run("terra");
    assert_eq!(r["status"],"completed","{r}");
    let rows=f.rows(); let v=rows.iter().position(|r|r.kind=="verify").unwrap();
    let matrix:Vec<_>=rows.iter().enumerate().filter(|(_,r)|r.kind=="matrix").collect();
    assert_eq!(matrix.len(),2); for (i,row) in matrix { assert!(i>v); assert_eq!(row.exit_code,0); }
    let path=f.store.join("reports/u1.evidence.tsv");
    let text=std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path,text.lines().filter(|l|!l.starts_with("selfcheck\t")).collect::<Vec<_>>().join("\n")+"\n").unwrap();
    std::fs::write(&f.log,"").unwrap();
    let resumed=f.run("terra");
    assert_eq!(resumed["status"],"completed","{resumed}");
    let log=std::fs::read_to_string(&f.log).unwrap();
    let turns:Vec<serde_json::Value>=log.lines().map(|s|serde_json::from_str(s).unwrap()).filter(|v:&serde_json::Value|v["method"]=="turn/start").collect();
    assert_eq!(turns.len(),1,"{log}");
    assert_eq!(turns[0]["params"]["outputSchema"]["title"],"axiom.self_check.v1");
}
#[test]
fn writing_turns_build_in_the_module_lane_and_selfcheck_is_read_only() {
    let f = RunFixture::matrix("normal");
    std::fs::write(f.repo.join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\n\n[lib]\npath='lib.rs'\n").unwrap();
    // A project that builds: the engine's VERIFY runner type-checks a Cargo project for the proof gate.
    std::fs::write(f.repo.join("lib.rs"), "").unwrap();
    std::fs::write(f.repo.join("Cargo.lock"), "version = 4\n\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n").unwrap();
    for args in [
        vec!["add", "Cargo.toml", "lib.rs", "Cargo.lock"],
        vec!["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "cargo"],
    ] {
        assert!(std::process::Command::new("git").args(args).current_dir(&f.repo).status().unwrap().success());
    }
    let r = f.run("terra");
    assert_eq!(r["status"], "completed", "{r}");
    let log = std::fs::read_to_string(&f.log).unwrap();
    let starts: Vec<serde_json::Value> = log
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .filter(|v: &serde_json::Value| v["method"] == "thread/start")
        .collect();
    assert_eq!(starts.len(), 3, "tests-first worker, worker and self-check: {log}");
    let (workers, selfcheck) = starts.split_at(2);
    let targets: Vec<&str> = workers
        .iter()
        .map(|s| s["params"]["config"]["shell_environment_policy"]["set"]["CARGO_TARGET_DIR"].as_str().unwrap_or("missing"))
        .collect();
    assert!(targets.iter().all(|t| *t == targets[0]), "{targets:?}");
    assert!(std::path::Path::new(targets[0]).ends_with(std::path::Path::new("lanes").join("m")), "{targets:?}");
    for s in workers {
        let roots = s["params"]["config"]["sandbox_workspace_write"]["writable_roots"].as_array().unwrap();
        assert!(roots.iter().any(|root| root == targets[0]), "{s}");
    }
    let review = &selfcheck[0]["params"];
    assert_eq!(review["sandbox"], "read-only", "{review}");
    assert!(review["config"]["shell_environment_policy"]["set"]["CARGO_TARGET_DIR"].is_null(), "{review}");
    assert!(review["config"]["sandbox_workspace_write"].is_null(), "{review}");
}
#[test]
fn matrix_failed_and_not_run() {
    for (mode,kind) in [("finalfail","matrix_failed"),("zero","matrix_not_run")] {
        let f=RunFixture::matrix(mode);
        f.failure(kind);
        assert_eq!(f.rows().iter().filter(|r|r.kind=="matrix").count(),2);
        // A passing VERIFY alone cannot let a later call bypass this matrix.
        f.failure(kind);
    }
}
#[test]
fn red_from_other_attempt_rejected() {
    for corrupt in ["attempt", "tree"] {
        let f=RunFixture::matrix("normal"); let r=f.run("terra");
        assert_eq!(r["status"],"completed","{r}");
        let attempt=r["attempt_id"].as_str().unwrap();
        // Successful completion removes the checkpoint. Restore its RED binding
        // to exercise the same validation used before a resumed implement turn.
        let tree=f.rows().into_iter().find(|r|r.kind=="red").unwrap().commit;
        std::fs::create_dir_all(f.store.join("checkpoints")).unwrap();
        std::fs::write(f.store.join("checkpoints/u1.json"),serde_json::to_vec(&serde_json::json!({"unit":"u1","attempt":1,"attempt_id":attempt,"base_tree":"","brief_sha256":"","routing":null,"stage":"claimed","pid":0,"updated":"now","evidence_start":0,"red_tree":tree})).unwrap()).unwrap();
        assert!(axiom::orch::lifecycle::validate_red(&f.store,"u1",attempt,&f.repo).unwrap());
        let path=f.store.join("reports/u1.evidence.tsv");
        let original=std::fs::read_to_string(&path).unwrap();
        let text=original.lines().map(|l| {
            if !l.starts_with("red\t") { return l.to_owned(); }
            let mut fields:Vec<String>=l.split('\t').map(str::to_owned).collect();
            if corrupt=="attempt" { fields[1]=fields[1].replacen(attempt,"another-attempt",1); } else { fields[3]="tree:another".into(); }
            fields.join("\t")
        }).collect::<Vec<_>>().join("\n")+"\n";
        std::fs::write(&path,text).unwrap();
        let err=axiom::orch::lifecycle::validate_red(&f.store,"u1",attempt,&f.repo).unwrap_err();
        assert_eq!(err.kind,"red_invalid","{corrupt}");
        std::fs::write(&path,original).unwrap();
        assert!(axiom::orch::lifecycle::validate_red(&f.store,"u1",attempt,&f.repo).unwrap());
    }
}
#[test]
fn review_pack_shows_matrix() {
    let f=RunFixture::matrix("normal"); let r=f.run("terra");
    assert_eq!(r["status"],"completed","{r}");
    let text=std::fs::read_to_string(r["pack"].as_str().unwrap()).unwrap();
    for expected in ["## CONTRACT", "matrix behavior is protected", "## TEST_MATRIX", "tests/matrix.py::test_case", "red |", "matrix |"] { assert!(text.contains(expected),"missing {expected}: {text}"); }
}
