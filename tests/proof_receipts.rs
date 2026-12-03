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
        axiom::cli::compose::compose();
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

#[path = "proof_receipts/f0_desktop.rs"]
mod f0_desktop;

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
    assert!(
        !orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "tool_gap"),
        "a wrong-kind proof names no tool, so it must not invent a tool gap"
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
    common::enable_sandbox_fixtures();
    axiom::cli::compose::compose();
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
    let start: Value = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|r| r["method"] == "thread/start")
        .expect("self-check must open a thread");
    assert_eq!(
        start["params"]["sandbox"], "read-only",
        "the judge must request a read-only sandbox"
    );
}

fn attempt_repo(f: &Fixture) -> PathBuf {
    let repo = f.root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("in.txt"), "base
").unwrap();
    git(&repo, &["add", "in.txt"]);
    git(
        &repo,
        &["-c", "user.name=T", "-c", "user.email=t@t", "commit", "-qm", "seed"],
    );
    let tree = orch::snapshot(&repo, &["in.txt".into()]);
    fs::create_dir(f.store.join("checkpoints")).unwrap();
    fs::write(
        f.store.join("checkpoints/one.json"),
        json!({"attempt_id":"a1","base_tree":tree}).to_string(),
    )
    .unwrap();
    fs::write(repo.join("in.txt"), "changed
").unwrap();
    repo
}

fn obligation_ids(f: &Fixture) -> Vec<Value> {
    orch::events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "check_obligation")
        .map(|e| e.data)
        .collect()
}

#[test]
fn routed_coverage_gap_leaves_review_open_and_blocks_module_done() {
    let f = Fixture::new("in.txt");
    let repo = attempt_repo(&f);
    let answer = r#"{"status":"fail","changed":false,"fixed":0,"findings":[{"kind":"untested","reference":"tests/external.rs::regression","detail":"assert the returned value","fixed":false}]}"#;
    fs::write(
        f.store.join("one.brief"),
        format!("GOAL test
SCOPE in.txt
VERIFY echo ok
CONTEXT
FAKE_SELFCHECK {answer}
"),
    )
    .unwrap();
    common::enable_sandbox_fixtures();
    axiom::cli::compose::compose();
    let codex = AppServer::new(common::fake_codex(&[])).with_slots_home(f.root.path().join("slots"));
    let check = self_check::run(&codex, Some(f.root.path()), &f.store, "one", "a1", &repo)
        .expect("self-check completes");
    assert_eq!(
        (check.status.as_str(), check.findings.len()),
        ("pass", 0),
        "a routed out-of-scope gap is a follow-on obligation, not a first-review finding"
    );
    proof::record(&f.store, "one", &receipt()).unwrap();
    assert_eq!(
        proof::gate(&f.store, "one").err().map(|e| e.kind),
        None,
        "the real self-check report must not block the first review"
    );
    let rows = obligation_ids(&f);
    assert_eq!(rows.len(), 1, "one follow-on obligation is emitted");
    assert!(
        rows[0]["row"]["kind"] == "check" && rows[0]["row"]["file"] == "tests/external.rs",
        "coverage gap must become a follow-on check row"
    );
    let legacy = f.store.join("reports/one.selfcheck.json");
    fs::write(&legacy, json!({"findings":[{"kind":"untested","reference":"tests/external.rs::regression","detail":"assert the returned value","fixed":false}]}).to_string()).unwrap();
    assert_eq!(
        proof::gate(&f.store, "one").err().map(|e| e.kind),
        None,
        "a report that keeps a routable finding agrees with the real report: review stays open"
    );
    assert_eq!(obligation_ids(&f).len(), 1, "rechecking must not duplicate follow-on work");
    fs::remove_file(legacy).unwrap();
    assert_eq!(
        proof::done_gate(&f.store, "m").err().map(|e| e.kind).as_deref(),
        Some("selfcheck_blocked"),
        "deleting the finding cannot close a module with an open obligation"
    );
}

#[test]
fn follow_on_closes_obligation_only_with_matching_passing_matrix_on_verify_tree() {
    let f = Fixture::new("in.txt");
    let id = "check-0123456789abcdef";
    let obligation = json!({"id":id,"kind":"check","file":"tests/external.rs","case":"regression","assertion":"assert the returned value","command":null});
    let row = |command: &str| orch::parse::MatrixRow {
        id: id.into(),
        kind: orch::parse::MatrixKind::Check,
        file: "tests/external.rs".into(),
        case: "regression".into(),
        assertion: "assert the returned value".into(),
        command: command.into(),
    };
    fs::write(
        f.store.join("units.tsv"),
        format!("id	track	state	branch	pr	sha	brief
{id}	m	verified				{}
", f.store.join("one.brief").display()),
    )
    .unwrap();
    axiom::codex::routing::write_snapshot(&f.store, &axiom::codex::routing::RoutingSnapshot {
        unit: id.into(), attempt_id: "1-aaaa".into(), role: "terra".into(),
        tier: Some(axiom::codex::routing::Tier::Terra), effort: Some(axiom::codex::routing::Effort::Medium),
        risk: Some(axiom::codex::routing::Risk::Trivial), model: String::new(),
        rule: axiom::codex::routing::Rule::Brief, reason: String::new(), settings_version: None,
    })
    .unwrap();
    let ev = |kind: &str, command: &str, exit_code: i32, commit: &str| {
        orch::append_evidence(&f.store, id, &orch::Evidence {
            kind: kind.into(), command: command.into(), exit_code, commit: commit.into(), ts: "1".into(),
        })
        .unwrap();
    };
    let closes = |rows: &[orch::parse::MatrixRow]| proof::closes_obligation(&f.store, id, rows, &obligation).unwrap();
    assert!(!closes(&[row("cargo test")]), "no VERIFY or matrix evidence yet");
    ev("verify", "cargo test", 0, "tree:t1");
    ev("matrix", &format!("1-aaaa|{id}|cargo test"), 0, "tree:t1");
    assert!(closes(&[row("cargo test")]), "a passing matrix row on the VERIFY tree closes the obligation");
    assert!(!closes(&[row("cargo test --all")]), "a matrix row for another command does not close it");
    assert!(!closes(&[]), "without the check row in the follow-on brief it stays open");
    ev("matrix", &format!("1-aaaa|{id}|cargo test"), 1, "tree:t1");
    assert!(!closes(&[row("cargo test")]), "the latest matrix run failing reopens it");
    ev("matrix", &format!("1-aaaa|{id}|cargo test"), 0, "tree:t0");
    assert!(!closes(&[row("cargo test")]), "a pass on another tree than the VERIFY tree does not close it");
}

/// The toolchain of a `QualityCycle` repository.
#[derive(Clone, Copy)]
enum Project {
    Cargo { lockfile: bool },
    Python,
    Go,
    WritingTypes,
    /// No toolchain manifest at all.
    Plain,
}

/// A repository with one unit of module `module` whose VERIFY and matrix test are a Python seed.
struct QualityCycle {
    _root: tempfile::TempDir,
    store: PathBuf,
    reply: Value,
    rows: Vec<orch::Evidence>,
}

impl QualityCycle {
    fn run(project: Project, module: &str) -> Self {
        use axiom::bridge::{call, Bridge, Config};
        axiom::cli::compose::compose();
        common::enable_sandbox_fixtures();
        let root = common::temp();
        let repo = root.path().join("repo");
        fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join("src/restart.txt"), "base\n").unwrap();
        fs::write(repo.join(".gitignore"), "/target\n__pycache__/\n").unwrap();
        match project {
            Project::Cargo { lockfile } => {
                fs::write(
                    repo.join("Cargo.toml"),
                    "[package]\nname = \"quality-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n",
                )
                .unwrap();
                fs::write(repo.join("src/lib.rs"), "pub fn answer() -> u32 {\n    42\n}\n").unwrap();
                if lockfile {
                    let lock = axiom::base::proc::cmd("cargo")
                        .args(["generate-lockfile", "--offline"])
                        .current_dir(&repo)
                        .output()
                        .unwrap();
                    assert!(lock.status.success(), "fixture lockfile: {}", String::from_utf8_lossy(&lock.stderr));
                }
            }
            Project::Python => {
                fs::write(repo.join("pyproject.toml"), "[project]\nname = \"quality-fixture\"\nversion = \"0.1.0\"\n").unwrap();
                fs::write(repo.join("src/answer.py"), "def answer():\n    return 42\n").unwrap();
            }
            Project::Go => {
                fs::write(repo.join("go.mod"), "module example.com/quality\n\ngo 1.22\n\nrequire example.com/uncached v1.0.0\n").unwrap();
                fs::write(repo.join("main.go"), "package main\nimport _ \"example.com/uncached\"\nfunc main() {}\n").unwrap();
                fs::write(repo.join("go.sum"), "example.com/uncached v1.0.0 h1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\n").unwrap();
            }
            Project::WritingTypes => {
                fs::write(repo.join("package.json"), json!({"scripts":{"typecheck": "node -e \"require('fs').writeFileSync('src/restart.txt', 'changed by types')\""}}).to_string()).unwrap();
            }
            Project::Plain => {}
        }
        git(&repo, &["add", "-A"]);
        git(&repo, &["-c", "user.name=T", "-c", "user.email=t@t", "commit", "-qm", "seed"]);
        let store = orch::store_for(root.path(), "demo").unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::write(
            store.join("modules.md"),
            format!("## {module}\nPURPOSE x\nPATHS src/ tests/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo accepted`\n"),
        )
        .unwrap();
        let python = common::python();
        let brief = store.join("one.brief");
        fs::write(
            &brief,
            format!(
                "GOAL implement\nRISK trivial\nSCOPE src/restart.txt tests/seed.py\nVERIFY \"{python}\" tests/seed.py\n\
                 CONTRACT seed must be implemented\n  FAKE_MATRIX_STUB tests/seed.py src/restart.txt\n\
                 TEST_MATRIX seed | failure | tests/seed.py::test_seed_result | requires the implementation | \"{python}\" tests/seed.py\n\
                 CONTEXT\nFAKE_WRITE src/restart.txt\n\
                 FAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\n"
            ),
        )
        .unwrap();
        fs::write(
            store.join("units.tsv"),
            format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\t{module}\tpending\t\t\t\t{}\n", brief.display()),
        )
        .unwrap();
        let mut config = Config::from_home(Some(root.path().into()));
        config.codex = Ok(common::fake("fake_codex"));
        config.wsl = None;
        config.on_windows = false;
        let reply = call(
            &Bridge::new(config),
            "codex_run",
            &json!({"project":"demo","unit":"one","role":"terra","cwd":repo,"cycle":true}),
        )["structuredContent"]
            .clone();
        let rows = orch::evidence(&store, "one").unwrap();
        Self { _root: root, store, reply, rows }
    }

    fn verify(&self) -> &orch::Evidence {
        let verify = self.rows.iter().rfind(|row| row.kind == "verify")
            .unwrap_or_else(|| panic!("the real cycle must run VERIFY: {}", self.reply));
        assert_eq!(verify.exit_code, 0, "{}", self.reply);
        verify
    }

    fn receipt(&self) -> Value {
        fs::read_to_string(self.store.join("evidence/proof.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .rfind(|row| row["unit"] == "one")
            .unwrap_or_else(|| panic!("orch-core must record a proof receipt: {}", self.reply))
    }

    fn check(&self, kind: &str) -> (Value, Value) {
        let receipt = self.receipt();
        let row = receipt["e03_run"].as_array().unwrap().iter()
            .find(|row| row["kind"] == kind).cloned().unwrap_or(Value::Null);
        (row["status"].clone(), row["command"].clone())
    }
}

#[test]
fn types_that_change_the_tree_fail_and_keep_passing_verify() {
    let cycle = QualityCycle::run(Project::WritingTypes, "m");
    let types = cycle.rows.iter().rfind(|r| r.kind == "types");
    assert!(types.is_some_and(|r| r.exit_code != 0) && cycle.rows.iter().any(|r| r.kind == "verify" && r.exit_code == 0),
        "a type check that changes the tree must record FAIL types and keep passing VERIFY: {:?} {}", cycle.rows, cycle.reply);
    let log = fs::read_to_string(cycle.store.join("reports/one.types.txt")).unwrap();
    assert!(log.contains("changed"), "the types report explains the tree change: {log}");
}

#[test]
fn go_quality_types_fails_for_an_uncached_module_without_contacting_the_proxy() {
    use std::{io::Write, net::TcpListener, sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}}, time::Duration};
    if !common::in_isolated_member_home() {
        return;
    }
    let cache = common::temp();
    let proxy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    proxy.set_nonblocking(true).unwrap();
    std::env::set_var("GOPROXY", format!("http://{}", proxy.local_addr().unwrap()));
    std::env::set_var("GONOPROXY", "none");
    std::env::set_var("GOSUMDB", "off");
    std::env::set_var("GOTOOLCHAIN", "local");
    std::env::set_var("GOMODCACHE", cache.path());
    let stopping = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(AtomicUsize::new(0));
    let server = std::thread::spawn({
        let requests = Arc::clone(&requests);
        let stopping = Arc::clone(&stopping);
        move || {
            while !stopping.load(Ordering::Acquire) {
                match proxy.accept() {
                    Ok((mut socket, _)) => {
                        requests.fetch_add(1, Ordering::Relaxed);
                        let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => panic!("loopback module proxy: {error}"),
                }
            }
        }
    });
    let cycle = QualityCycle::run(Project::Go, "m");
    stopping.store(true, Ordering::Release);
    server.join().unwrap();
    let log = fs::read_to_string(cycle.store.join("reports/one.types.txt")).unwrap();
    assert!(requests.load(Ordering::Relaxed) == 0 && log.contains("module lookup disabled by GOPROXY=off"),
        "Go TYPES must reject an uncached module without attempting a proxy request: requests={}, output={log}",
        requests.load(Ordering::Relaxed));
    cycle.verify();
    assert_eq!(cycle.check("types").0, json!("FAIL"), "an uncached module must record FAIL types: {}", cycle.reply);
}

#[test]
fn quality_unit_passes_the_gate_through_codex_run_with_engine_types_and_lint() {
    let cycle = QualityCycle::run(Project::Cargo { lockfile: true }, "m");
    let verify = cycle.verify();
    let receipt = cycle.receipt();
    assert_eq!(receipt["producer"], "orch-core");
    assert_eq!(receipt["tree"], verify.commit.as_str());
    assert_eq!(
        cycle.check("types"),
        (json!("PASS"), json!("cargo check --locked --offline")),
        "the engine's VERIFY runner must record the project's type check on the VERIFY tree: {receipt}; reply {}",
        cycle.reply
    );
    assert_eq!(
        cycle.check("lint"),
        (json!("PASS"), json!("axiom lint --code")),
        "the engine's VERIFY runner must record axiom lint --code on the VERIFY tree: {receipt}"
    );
    for kind in ["types", "lint"] {
        assert_eq!(
            cycle.rows.iter().filter(|row| row.kind == kind && row.commit == verify.commit).count(),
            1,
            "one engine {kind} evidence row on the VERIFY tree: {:?}",
            cycle.rows
        );
    }
    assert_eq!(
        proof::gate(&cycle.store, "one").err().map(|e| e.message),
        None,
        "a default-class Quality unit must pass the unchanged proof gate in production"
    );
    assert_eq!(cycle.reply["next"], "review", "the unit must reach review: {}", cycle.reply);
    assert!(
        cycle.reply["pack"].as_str().is_some_and(|pack| PathBuf::from(pack).is_file()),
        "the review pack must exist: {}",
        cycle.reply
    );
}

#[test]
fn quality_unit_whose_project_build_fails_is_refused_at_review() {
    let cycle = QualityCycle::run(Project::Cargo { lockfile: false }, "m");
    cycle.verify();
    assert_eq!(
        cycle.check("types"),
        (json!("FAIL"), json!("cargo check --locked --offline")),
        "a project whose locked build cannot run records a failing types check: {}",
        cycle.reply
    );
    assert_eq!(cycle.check("lint").0, json!("PASS"));
    let output = fs::read_to_string(cycle.store.join("reports/one.types.txt")).unwrap();
    assert!(output.contains("--locked"), "the types output is kept for the worker: {output}");
    let refused = proof::gate(&cycle.store, "one").unwrap_err();
    assert_eq!(
        (refused.kind.as_str(), refused.message.as_str()),
        ("proof_incomplete", "missing or invalid passing E03 RUN (failed: types; see reports/one.types.txt)"),
        "the unchanged gate refuses a failing project build and points at its output"
    );
    assert_ne!(cycle.reply["next"], "review", "{}", cycle.reply);
}

#[test]
fn python_quality_unit_passes_the_gate_through_codex_run() {
    let cycle = QualityCycle::run(Project::Python, "m");
    let verify = cycle.verify();
    let receipt = cycle.receipt();
    let (status, command) = cycle.check("types");
    assert_eq!(
        (status, command.as_str().is_some_and(|c| c.contains("-m compileall"))),
        (json!("PASS"), true),
        "the engine's VERIFY runner must record a Python project's build check on the VERIFY tree: {receipt}; reply {}",
        cycle.reply
    );
    assert_eq!(cycle.check("lint"), (json!("PASS"), json!("axiom lint --code")), "{receipt}");
    assert_eq!(
        cycle.rows.iter().filter(|row| row.kind == "types" && row.commit == verify.commit).count(),
        1,
        "{:?}",
        cycle.rows
    );
    assert_eq!(
        proof::gate(&cycle.store, "one").err().map(|e| e.message),
        None,
        "a Quality unit of a Python project must pass the unchanged proof gate in production"
    );
    assert_eq!(cycle.reply["next"], "review", "the unit must reach review: {}", cycle.reply);
}

#[test]
fn quality_unit_without_a_known_toolchain_is_told_why_it_is_refused() {
    let cycle = QualityCycle::run(Project::Plain, "m");
    cycle.verify();
    let output = fs::read_to_string(cycle.store.join("reports/one.types.txt")).unwrap_or_default();
    assert!(
        output.contains("Cargo.toml") && output.contains("pyproject.toml"),
        "the worker must be told which toolchain manifests were looked for: {output:?}"
    );
    let receipt = cycle.receipt();
    assert_eq!(cycle.check("types").0, Value::Null, "no build ran, so none is claimed: {receipt}");
    assert!(
        receipt["e05_limits"]["not_run"].as_array().unwrap().iter()
            .any(|limit| limit["check"] == "types" && limit["missing_tool"] == "project build"),
        "{receipt}"
    );
    let refused = proof::gate(&cycle.store, "one").unwrap_err();
    assert!(
        refused.message.contains("E03 types") && refused.message.contains("reports/one.types.txt"),
        "the refusal points at the types output: {}",
        refused.message
    );
    assert_ne!(cycle.reply["next"], "review", "{}", cycle.reply);
}

#[test]
fn perf_unit_is_not_held_to_the_quality_type_check() {
    let cycle = QualityCycle::run(Project::Cargo { lockfile: false }, "perf");
    cycle.verify();
    let kinds: Vec<_> = cycle.rows.iter().map(|row| row.kind.as_str()).collect();
    assert!(
        !kinds.contains(&"types") && !kinds.contains(&"lint"),
        "a perf unit's VERIFY must not run the Quality class's types and lint checks, whose failure would refuse its proof: {kinds:?}"
    );
    let receipt = cycle.receipt();
    assert!(
        receipt["e03_run"].as_array().unwrap().iter().all(|row| row["status"] != "FAIL"),
        "{receipt}"
    );
}

#[cfg(test)]
#[path = "proof_receipts/f0_refresh.rs"]
mod f0_refresh;
