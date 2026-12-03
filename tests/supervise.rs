mod common;

use axiom::{
    base::Res,
    codex::slots::{self, Runtime},
    orch::{
        attempts::{AttemptEnd, AttemptOpen, Usage},
        hooks::Neighbours,
        pause, supervise,
        worktrees::Writer,
    },
    seams::contracts::CODEX_INPUT_LIMIT,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, PoisonError, RwLock},
    thread,
    time::{Duration, Instant},
};

static SLOT_TIMING: RwLock<()> = RwLock::new(());

#[test]
fn oversized_input_names_the_section() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let text = "亞".repeat(CODEX_INPUT_LIMIT - 4);
    assert!(supervise::preflight(&[("brief", "1234"), ("constraints", &text)]).is_ok());
    let result = supervise::preflight(&[("brief", "12345"), ("constraints", &text)]);
    assert!(
        result.is_err_and(|e| e.section == "constraints"
            && e.chars == CODEX_INPUT_LIMIT + 1
            && e.limit == CODEX_INPUT_LIMIT),
        "reject the first section that crosses the total scalar-value limit"
    );
}

#[test]
fn pause_emits_no_git_operation() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let temp = common::temp();
    let held = pause::pause(temp.path());
    assert!(
        held.is_ok_and(|v| v["held"] == true),
        "hold must work in a store without a git checkout"
    );
    assert_eq!(supervise::status(temp.path()).unwrap()["held"], true);
    assert_eq!(pause::resume(temp.path()).unwrap()["held"], false);
    assert_eq!(supervise::status(temp.path()).unwrap()["held"], false);
}

#[test]
fn pause_leaves_an_engine_handoff_for_resume() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let temp = common::temp();
    pause::pause(temp.path()).unwrap();
    let note = axiom::orch::read_handoff(temp.path(), None).unwrap();
    assert!(
        note.as_ref()
            .is_some_and(|n| !n.taken && n.next.contains("supervise-steps.json")),
        "holding must leave the recorded supervisor journal for the next dispatcher"
    );
    pause::resume(temp.path()).unwrap();
    assert!(
        axiom::orch::read_handoff(temp.path(), None)
            .unwrap()
            .unwrap()
            .taken,
        "resuming must consume the supervisor's own handoff"
    );
}

#[test]
fn stopping_an_absent_supervisor_is_idempotent() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let temp = common::temp();
    assert!(
        supervise::stop(temp.path()).is_ok(),
        "no live supervisor is a successful stop"
    );
    assert!(supervise::stop(temp.path()).is_ok());
    assert_eq!(supervise::status(temp.path()).unwrap()["running"], false);
}

#[test]
fn second_start_returns_live_pid_after_parent_has_exited() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let temp = common::temp();
    let store = temp.path().join("store");
    fs::create_dir(&store).unwrap();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();
    let start = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_axiom"));
        cmd.env("AXIOM_HOME", temp.path())
            .env("AXIOM_CODEX_CMD", "unused-in-empty-store")
            .args(["orch", "--store"])
            .arg(&store)
            .args(["supervise", "start", "--repo"])
            .arg(temp.path());
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = thread::spawn(move || {
            let _ = tx.send(cmd.output());
        });
        let result = rx.recv_timeout(Duration::from_secs(10));
        if result.is_err() {
            supervise::stop(&store).unwrap();
        }
        reader.join().unwrap();
        let output = result
            .expect("detached supervisor must close the launcher's output pipes")
            .unwrap();
        assert!(
            output.status.success(),
            "start failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<u32>(&output.stdout).unwrap()
    };
    struct Stop<'a>(&'a Path);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            let _ = supervise::stop(self.0);
        }
    }
    let _cleanup = Stop(&store);
    let pid = start();
    assert_eq!(
        supervise::status(&store).unwrap()["running"],
        true,
        "parent exit must not end the supervisor"
    );
    assert_eq!(start(), pid, "second start must report the same live PID");
    supervise::stop(&store).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while supervise::status(&store).unwrap()["running"] == true {
        assert!(Instant::now() < deadline, "supervisor did not stop");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn detached_supervisor_keeps_its_exit_diagnostic() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let temp = common::temp();
    let store = temp.path().join("store");
    fs::create_dir(&store).unwrap();
    let units = store.join("units.tsv");
    fs::write(&units, "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    let parent = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .env("AXIOM_HOME", temp.path())
        .env_remove("AXIOM_DATA_HOME")
        .env(
            "AXIOM_CODEX_CMD",
            json!(common::fake("fake_codex")).to_string(),
        )
        .args(["orch", "--store"])
        .arg(&store)
        .args(["supervise", "start", "--repo"])
        .arg(temp.path())
        .output()
        .unwrap();
    assert!(
        parent.status.success(),
        "supervisor must register before the fault: {parent:?}"
    );
    axiom::base::atomic_write(&units, b"bad header\n").unwrap();
    let log = store.join("supervise.log");
    let deadline = Instant::now() + Duration::from_secs(8);
    let diagnostic = loop {
        let diagnostic = fs::read_to_string(&log).unwrap_or_default();
        if diagnostic.contains("units.tsv has an invalid header") || Instant::now() >= deadline {
            break diagnostic;
        }
        thread::sleep(Duration::from_millis(20));
    };
    supervise::stop(&store).unwrap();
    assert!(
        diagnostic.contains("units.tsv has an invalid header"),
        "the detached supervisor must retain the exit cause after the launcher exits: {diagnostic}"
    );
}

struct Fake {
    brief: String,
    repo: PathBuf,
    events: Mutex<Vec<&'static str>>,
}

impl Neighbours for Fake {
    fn ready_units(&self, _: &Path, free: usize) -> Res<Vec<String>> {
        Ok((free != 0).then(|| "one".into()).into_iter().collect())
    }
    fn brief(&self, _: &Path, _: &str) -> Res<String> {
        Ok(self.brief.clone())
    }
    fn check_brief(&self, _: &Path, _: &str, _: &str) -> Res<()> {
        Ok(())
    }
    fn writer_for(&self, _: &Path, _: &Path, unit: &str) -> Res<Writer> {
        Ok(Writer {
            unit: unit.into(),
            module: "demo".into(),
            path: self.repo.clone(),
            branch: "fixture".into(),
            base: "fixture".into(),
        })
    }
    fn release_writer(&self, _: &Path, _: &Path, _: &str) -> Res<()> {
        Ok(())
    }
    fn accept(&self, _: &Path, _: &Path, _: &str) -> Res<Value> {
        self.events.lock().unwrap().push("accept");
        Ok(json!({"exit_code":0}))
    }
    fn open(&self, _: &Path, _: &AttemptOpen) -> Res<()> {
        self.events.lock().unwrap().push("open");
        Ok(())
    }
    fn settle(&self, _: &Path, _: &str, end: AttemptEnd, _: &Usage) -> Res<()> {
        self.events
            .lock()
            .unwrap()
            .push(if end == AttemptEnd::Completed {
                "settled"
            } else {
                "failed"
            });
        Ok(())
    }
    fn tick(&self, _: &Path) -> Res<Vec<Value>> {
        Ok(vec![])
    }
}

#[test]
fn restart_resumes_without_repeating_completed_step() {
    let _timing = SLOT_TIMING.write().unwrap_or_else(PoisonError::into_inner);
    axiom::cli::compose::compose();
    let temp = common::temp();
    let repo = temp.path().join("repo");
    let store = temp.path().join("orchestrate/demo");
    fs::create_dir(&repo).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    for args in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(Command::new("git")
            .current_dir(&repo)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    let brief_text =
        "GOAL fixture\nRISK trivial\nSCOPE a.txt\nCONTEXT\nFAKE_WRITE a.txt\nVERIFY echo built\n";
    let brief = store.join("one.brief");
    fs::write(&brief, brief_text).unwrap();
    fs::write(
        store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tdemo\tpending\t\t\t\t{}\n",
            brief.display()
        ),
    )
    .unwrap();
    let log = temp.path().join("codex.log");
    let mut command = common::fake("fake_codex");
    command[0] = common::compact_python(&temp.path().join("fixture-python"));
    command.push(format!("--fake-log={}", log.display()));
    slots::save_runtime(
        temp.path(),
        &Runtime {
            codex_max_parallel: 1,
            codex_command: command,
        },
    )
    .unwrap();
    assert!(
        std::env::var_os("AXIOM_CODEX_CMD").is_none(),
        "test must use fixture runtime command, not a global override"
    );
    let fake = Fake {
        brief: brief_text.into(),
        repo: repo.clone(),
        events: Mutex::new(Vec::new()),
    };
    for restart in [false, true] {
        if restart {
            let file = store.join("supervise-steps.json");
            let mut journal: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            journal["stopped"] = json!(false);
            fs::write(file, serde_json::to_vec(&journal).unwrap()).unwrap();
        }
        thread::scope(|scope| {
            let worker = scope.spawn(|| supervise::run_with(&store, &repo, &fake));
            let deadline = Instant::now() + Duration::from_secs(20);
            let observed = loop {
                let state = supervise::status(&store).unwrap();
                if state["running"] == true && state["steps"]["one"]["stage"] == "done" {
                    break state;
                }
                if worker.is_finished()
                    || Instant::now() >= deadline
                    || state["steps"]["one"]["stage"] == "failed"
                {
                    break state;
                }
                thread::sleep(Duration::from_millis(25));
            };
            supervise::stop(&store).unwrap();
            let result = worker.join().unwrap();
            assert!(result.is_ok(), "supervisor returned {result:?}: {observed}");
            assert_eq!(
                observed["steps"]["one"]["stage"], "done",
                "supervisor worker did not complete: {observed}"
            );
        });
    }
    assert_eq!(
        *fake.events.lock().unwrap(),
        ["open", "accept", "settled"],
        "restart must not repeat a completed unit despite a stale ready list"
    );
    let log = fs::read_to_string(log).unwrap();
    let turn = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["method"] == "turn/start")
        .unwrap();
    assert!(!turn["params"]
        .as_object()
        .unwrap()
        .contains_key("serviceTier"));
}

#[derive(Default)]
struct Calls {
    starts: Vec<(String, Instant)>,
    accepts: Vec<String>,
    releases: Vec<String>,
    settlements: Vec<(String, AttemptEnd)>,
    failed_messages: Vec<Value>,
    ready_checks: usize,
    usage: Vec<Usage>,
    briefs: Vec<String>,
    writers: Vec<(String, Instant)>,
    ticks: Vec<String>,
}

struct PoolFixture {
    temp: tempfile::TempDir,
    store: PathBuf,
    units: Vec<String>,
    calls: Mutex<Calls>,
    fault: &'static str,
    began: Instant,
}

impl PoolFixture {
    fn new(count: usize, slots: u64, fault: &'static str) -> Self {
        Self::with_git_writers(count, slots, fault, 0..count)
    }

    fn with_git_writers(
        count: usize,
        slots: u64,
        fault: &'static str,
        git_writers: std::ops::Range<usize>,
    ) -> Self {
        axiom::cli::compose::compose();
        let temp = common::temp();
        let store = temp.path().join("orchestrate/demo");
        fs::create_dir_all(store.join("inbox")).unwrap();
        let mut table = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n".to_string();
        let units: Vec<_> = (0..count).map(|i| format!("u{i}")).collect();
        for (index, unit) in units.iter().enumerate() {
            let repo = temp.path().join(unit);
            fs::create_dir(&repo).unwrap();
            if git_writers.contains(&index) {
                for args in [
                    vec!["init", "-q"],
                    vec![
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.com",
                        "commit",
                        "--allow-empty",
                        "-qm",
                        "initial",
                    ],
                ] {
                    assert!(Command::new("git")
                        .current_dir(&repo)
                        .args(args)
                        .status()
                        .unwrap()
                        .success());
                }
            }
            let path = store.join(format!("{unit}.brief"));
            let scenario = if fault == "hold" {
                "WAIT_FOR_INTERRUPT\n"
            } else {
                ""
            };
            fs::write(&path, format!("GOAL build {unit}\nRISK trivial\nSCOPE {unit}.txt\nCONTEXT\n{scenario}FAKE_WRITE {unit}.txt\nVERIFY echo verified\n")).unwrap();
            table.push_str(&format!(
                "{unit}\tm{unit}\tpending\t\t\t\t{}\n",
                path.display()
            ));
        }
        fs::write(store.join("units.tsv"), table).unwrap();
        let mut command = common::fake("fake_codex");
        command.push(format!(
            "--fake-log={}",
            temp.path().join("rpc.jsonl").display()
        ));
        if fault == "lint_refill" {
            command.push("--fake-unique-thread-ids=1".into());
        }
        slots::save_runtime(
            temp.path(),
            &Runtime {
                codex_max_parallel: slots,
                codex_command: command,
            },
        )
        .unwrap();
        Self {
            temp,
            store,
            units,
            calls: Mutex::default(),
            fault,
            began: Instant::now(),
        }
    }

    fn writer(&self, unit: &str) -> Writer {
        Writer {
            unit: unit.into(),
            module: format!("m{unit}"),
            path: self.temp.path().join(unit),
            branch: "fixture".into(),
            base: "fixture".into(),
        }
    }

    fn run_until(&self, predicate: impl FnMut(&Value) -> bool) -> (Value, Res<()>) {
        self.run_until_with(predicate, || {
            supervise::run_with(&self.store, self.temp.path(), self)
        })
    }

    fn run_until_with(
        &self,
        mut predicate: impl FnMut(&Value) -> bool,
        run: impl FnOnce() -> Res<()> + Send,
    ) -> (Value, Res<()>) {
        thread::scope(|scope| {
            let runner = scope.spawn(run);
            let deadline = Instant::now() + Duration::from_secs(60);
            let observed = loop {
                let status = supervise::status(&self.store).unwrap();
                if predicate(&status) || runner.is_finished() || Instant::now() >= deadline {
                    break status;
                }
                thread::sleep(Duration::from_millis(15));
            };
            supervise::stop(&self.store).unwrap();
            (observed, runner.join().unwrap())
        })
    }

    fn expired(&self, stage: &str) {
        let row = json!({
            "next_fence":1, "held":false,"stopped":false, "entries":{"u0":{
                "stage":stage, "message":null, "writer":self.writer("u0"), "receipt_open":false,
                "lease":{"pid":0,"process_start":0,"expires_ms":0,"fence":1,"attempt_id":"original"}
            }}
        });
        fs::write(
            self.store.join("supervise-steps.json"),
            serde_json::to_vec(&row).unwrap(),
        )
        .unwrap();
    }

    fn rpc(&self) -> Vec<Value> {
        fs::read_to_string(self.temp.path().join("rpc.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn reject_first_implementation_rpc(&self) {
        self.respond_to_first_implementation_rpc(json!({
            "error": {"code": -32603, "message": "fixture implementation transport failure"}
        }));
    }

    fn respond_to_first_implementation_rpc(&self, response: Value) {
        self.respond_to_first_rpc("turn/start", response);
    }

    fn respond_to_first_rpc(&self, method: &str, response: Value) {
        let wrapper = self.temp.path().join("fake_request_failure.py");
        fs::write(wrapper.with_extension("json"), json!([method, response]).to_string()).unwrap();
        fs::write(&wrapper, r#"import json, runpy, sys
from pathlib import Path

rejected = Path(__file__).with_suffix('.rejected')
method, response = json.loads(Path(__file__).with_suffix('.json').read_text(encoding='utf-8'))
repeat = response.pop('repeat', 1) if response is not None else 1
class Requests:
    def reconfigure(self, **args):
        sys.__stdin__.reconfigure(**args)
    def __iter__(self):
        for line in sys.__stdin__:
            row = json.loads(line)
            seen = int(rejected.read_text(encoding='ascii')) if rejected.exists() else 0
            if row.get('method') == method and seen < repeat and (
                method != 'turn/start' or not row['params']['input'][0]['text'].startswith('TESTS-FIRST')
            ):
                rejected.write_text(str(seen + 1), encoding='ascii')
                if response is None:
                    raise SystemExit(1)
                if 'completed_error' in response:
                    turn = {'id': 'fixture-failed', 'status': 'failed', 'error': response['completed_error']}
                    print(json.dumps({'id': row['id'], 'result': {'turn': turn}}), flush=True)
                    print(json.dumps({'method': 'turn/completed', 'params': {'threadId': row['params']['threadId'], 'turn': turn}}), flush=True)
                else:
                    print(json.dumps({'id': row['id'], **response}), flush=True)
            else:
                yield line
sys.stdin = Requests()
sys.argv = sys.argv[1:]
runpy.run_path(sys.argv[0], run_name='__main__')
"#).unwrap();
        let mut command = common::fake("fake_codex");
        command.insert(2, wrapper.display().to_string());
        slots::save_runtime(
            self.temp.path(),
            &Runtime {
                codex_max_parallel: 1,
                codex_command: command,
            },
        )
        .unwrap();
    }
}

impl Neighbours for PoolFixture {
    fn ready_units(&self, _: &Path, free: usize) -> Res<Vec<String>> {
        if self.fault == "no_ready" {
            return Ok(vec![]);
        }
        if self.fault == "lint_ruling" {
            self.calls.lock().unwrap().ready_checks += 1;
        }
        if matches!(self.fault, "real_ready" | "reported_transport" | "lint_ruling" | "verify_retry") {
            return axiom::orch::dag::ready_units(&self.store, free);
        }
        let calls = self.calls.lock().unwrap();
        if self.fault == "single_attempt" && !calls.settlements.is_empty() {
            return Ok(vec![]);
        }
        Ok(self
            .units
            .iter()
            .filter(|unit| {
                self.fault != "idle_transport" || unit.as_str() == "u0" || !calls.accepts.is_empty()
            })
            .filter(|unit| !calls.accepts.contains(unit))
            .take(free)
            .cloned()
            .collect())
    }
    fn brief(&self, _: &Path, unit: &str) -> Res<String> {
        self.calls.lock().unwrap().briefs.push(unit.into());
        if self.fault == "unreadable_brief" && unit == "u0" {
            return Err(axiom::base::Failure::new("io", "fixture could not read brief"));
        }
        Ok(fs::read_to_string(self.store.join(format!("{unit}.brief"))).unwrap())
    }
    fn check_brief(&self, _: &Path, _: &str, _: &str) -> Res<()> {
        if matches!(self.fault, "reject_brief" | "stop_on_brief_rejection") {
            return Err(axiom::base::Failure::new("invalid_brief", "fixture rejected brief"));
        }
        Ok(())
    }
    fn writer_for(&self, _: &Path, _: &Path, unit: &str) -> Res<Writer> {
        self.calls
            .lock()
            .unwrap()
            .writers
            .push((unit.into(), Instant::now()));
        if self.fault == "reject_writer" {
            return Err(axiom::base::Failure::new("writer_held", "fixture rejected writer"));
        }
        if self.fault == "merge_cut" {
            return Err(axiom::base::Failure::new(
                "interrupted",
                "merge outcome unknown",
            ));
        }
        Ok(self.writer(unit))
    }
    fn release_writer(&self, store: &Path, _: &Path, unit: &str) -> Res<()> {
        self.calls.lock().unwrap().releases.push(unit.into());
        if self.fault == "stop_on_brief_rejection" {
            supervise::stop(store)?;
        }
        Ok(())
    }
    fn accept(&self, _: &Path, _: &Path, unit: &str) -> Res<Value> {
        self.calls.lock().unwrap().accepts.push(unit.into());
        if self.fault == "stale" {
            let path = self.store.join("supervise-steps.json");
            let mut journal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let entry = &mut journal["entries"][unit];
            entry["lease"]["fence"] = json!(999);
            entry["lease"]["attempt_id"] = json!("successor");
            axiom::base::atomic_write(&path, &serde_json::to_vec(&journal).unwrap()).unwrap();
        }
        if self.fault == "invalid_accept" {
            return Ok(json!({}));
        }
        if self.fault == "review" {
            return Ok(
                json!({"Ran":{"module":format!("m{unit}"),"exit_code":0,"states":[[unit,"built"]]}}),
            );
        }
        if self.fault == "refill" && unit == "u0" {
            let start = Instant::now();
            while !self
                .calls
                .lock()
                .unwrap()
                .starts
                .iter()
                .any(|(id, _)| id == "u1")
            {
                if start.elapsed() >= Duration::from_secs(30) {
                    return Err(axiom::base::Failure::new(
                        "timeout",
                        "slot idle during ACCEPT",
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(json!({"Ran":{"module":format!("m{unit}"),"exit_code":0}}))
    }
    fn open(&self, _: &Path, a: &AttemptOpen) -> Res<()> {
        self.calls
            .lock()
            .unwrap()
            .starts
            .push((a.unit.clone().unwrap(), Instant::now()));
        Ok(())
    }
    fn settle(&self, _: &Path, attempt: &str, end: AttemptEnd, usage: &Usage) -> Res<()> {
        let mut calls = self.calls.lock().unwrap();
        if self.fault == "reported_transport" && end == AttemptEnd::Failed {
            calls.failed_messages.push(supervise::status(&self.store)?["steps"]["u0"]["message"].clone());
        }
        if self.fault == "verify_retry" && end == AttemptEnd::Failed {
            let path = self.store.join("u0.brief");
            let brief = fs::read_to_string(&path).unwrap();
            fs::write(path, common::brief_with_current_receipts(&self.store, brief)).unwrap();
        }
        calls.settlements.push((attempt.into(), end));
        calls.usage.push(usage.clone());
        Ok(())
    }
    fn tick(&self, store: &Path) -> Res<Vec<Value>> {
        if self.fault == "watch_contended" {
            let result = axiom::orch::watch::tick(store);
            let seen = match &result {
                Ok(_) => "ok".to_owned(),
                Err(error) => error.kind.clone(),
            };
            self.calls.lock().unwrap().ticks.push(seen);
            return result;
        }
        if self.fault == "security_403" {
            if self.began.elapsed() > Duration::from_secs(3) {
                supervise::stop(store)?;
            }
            return Ok(vec![
                json!({"why":"security_403","action":"alert","id":"fixture"}),
            ]);
        }
        Ok(vec![])
    }
}

#[test]
fn failed_verify_is_dispatched_with_a_new_lease() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "verify_retry");
    let brief = f.store.join("u0.brief");
    let content = fs::read_to_string(&brief).unwrap();
    let verifier = f.temp.path().join("verify.py");
    fs::write(&verifier, "from pathlib import Path\ngate = Path(__file__).with_suffix('.gate')\nif not gate.exists():\n    gate.touch()\n    raise SystemExit(19)\n").unwrap();
    let verify = format!("VERIFY \"{}\" \"{}\"", common::python(), verifier.display());
    fs::write(&brief, content.replace("VERIFY echo verified", &verify)).unwrap();
    let (last, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    assert_eq!(
        last["steps"]["u0"]["stage"], "done",
        "a ready unit must run again after its first VERIFY failed: {last}"
    );
    let lease = &last["steps"]["u0"]["lease"];
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.starts.len(), 2);
    assert_eq!(calls.settlements[0].1, AttemptEnd::Failed);
    assert_ne!(lease["attempt_id"], calls.settlements[0].0);
    assert_eq!(lease["attempt_id"], calls.settlements[1].0);
    assert_eq!(lease["fence"], 2);
}

#[test]
fn failed_implementation_rpc_is_dispatched_with_a_new_lease() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.reject_first_implementation_rpc();
    let (last, result) = f.run_until(|s| {
        s["steps"]["u0"]["stage"] == "done" || !pending_adjudications(&f).is_empty()
    });
    result.unwrap();
    assert!(
        f.temp.path().join("fake_request_failure.rejected").is_file(),
        "the first implementation RPC must be rejected before VERIFY"
    );
    assert_eq!(
        last["steps"]["u0"]["stage"], "done",
        "a ready unit must run again after its implementation RPC failed before VERIFY: {last}"
    );
    let lease = &last["steps"]["u0"]["lease"];
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.starts.len(), 2);
    assert_eq!(calls.accepts, ["u0"]);
    assert_eq!(calls.settlements.len(), 2);
    assert_eq!(calls.settlements[0].1, AttemptEnd::Failed);
    assert_ne!(lease["attempt_id"], calls.settlements[0].0);
    assert_eq!(lease["attempt_id"], calls.settlements[1].0);
    assert_eq!(calls.settlements[1].1, AttemptEnd::Completed);
    assert_eq!(lease["fence"], 2);
    let evidence = axiom::orch::evidence(&f.store, "u0").unwrap();
    assert_eq!(evidence.iter().filter(|row| row.kind == "run").count(), 1);
    assert_eq!(evidence.iter().filter(|row| row.kind == "verify").count(), 1);
    assert!(pending_adjudications(&f).is_empty(), "an explicit RPC failure must retry without a ruling");
}

#[test]
fn pre_turn_codex_exit_is_dispatched_with_a_new_lease() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.respond_to_first_rpc("thread/start", Value::Null);
    let (last, result) = f.run_until(|s| {
        s["steps"]["u0"]["stage"] == "done" || !pending_adjudications(&f).is_empty()
    });
    result.unwrap();
    assert_eq!(
        last["steps"]["u0"]["stage"], "done",
        "a Codex exit before any turn is submitted must retry without adjudication: {last}"
    );
    assert_eq!(last["steps"]["u0"]["lease"]["fence"], 2);
    assert!(pending_adjudications(&f).is_empty());
}

#[test]
fn deterministic_worker_failure_is_not_retried_as_verify_failure() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.respond_to_first_implementation_rpc(json!({
        "completed_error":{"message":"fixture context limit","codexErrorInfo":"contextWindowExceeded"}
    }));
    let (last, result) = f.run_until(|s| {
        s["steps"]["u0"]["lease"]["fence"] == 2
            || (s["steps"]["u0"]["stage"] == "failed" && !pending_adjudications(&f).is_empty())
    });
    result.unwrap();
    let pending = pending_adjudications(&f);
    assert_eq!(pending.len(), 1, "a worker-reported context failure must reach adjudication before another lease: {last}");
    assert_eq!(pending[0].data["fence"], 1, "the reported worker error must adjudicate the first lease");
    assert_eq!(last["steps"]["u0"]["lease"]["attempt_id"], pending[0].data["attempt"]);
    assert!(pending[0].data["reason"].as_str().is_some_and(|reason| reason.contains("contextWindowExceeded")));
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.starts.len(), 1);
    assert!(calls.accepts.is_empty());
}

#[test]
fn reported_transport_failure_retries_with_a_new_lease() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "reported_transport");
    f.respond_to_first_implementation_rpc(json!({
        "repeat": 2,
        "completed_error":{"message":"fixture disconnected transport","codexErrorInfo":"transport"}
    }));
    let run_rows = || axiom::orch::evidence(&f.store, "u0").unwrap().iter()
        .filter(|row| row.kind == "run").count();
    let (last, result) = f.run_until(|s| {
        let stage = &s["steps"]["u0"]["stage"];
        stage == "done" || (stage == "failed" && run_rows() >= 2)
    });
    result.unwrap();
    assert_eq!(last["steps"]["u0"]["stage"], "done", "known transport failures must not exhaust the VERIFY fix rounds: {last}");
    assert_eq!(last["steps"]["u0"]["lease"]["fence"], 3);
    assert!(pending_adjudications(&f).is_empty());
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.failed_messages, [json!("fixture disconnected transport"), json!("fixture disconnected transport")],
        "settlement must retain the transport cause when VERIFY was never run");
    assert_eq!(run_rows(), 1);
}

fn pending_adjudications(f: &PoolFixture) -> Vec<axiom::orch::events::Event> {
    axiom::orch::events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "adjudication_pending" && e.unit.as_deref() == Some("u0"))
        .collect()
}

fn repeated_lint(store: &Path, _: &str, _: &Path) -> Res<Vec<Value>> {
    if store.join("lint-corrected").is_file() {
        Ok(vec![])
    } else {
        Ok(vec![json!({"for_worker":"fixture repeated lint"})])
    }
}

fn assert_deterministic_failure(f: &PoolFixture, reason: &str, turns: usize, writers: usize) -> Value {
    let (last, result) = f.run_until_with(
        |s| {
            s["steps"]["u0"]["lease"]["fence"].as_u64().is_some_and(|fence| fence > 1)
                || (s["steps"]["u0"]["stage"] == "failed" && !pending_adjudications(f).is_empty())
        },
        || {
            if reason == "pre_review_lint" {
                supervise::run_with_lint(&f.store, f.temp.path(), f, repeated_lint)
            } else {
                supervise::run_with(&f.store, f.temp.path(), f)
            }
        },
    );
    result.unwrap();
    let lease = &last["steps"]["u0"]["lease"];
    let pending = pending_adjudications(f);
    assert_eq!(pending.len(), 1, "{reason} must publish one fenced adjudication before any retry: {last}");
    assert_eq!(lease["fence"], 1, "{reason} must keep its original lease until the ruling");
    assert_eq!(pending[0].data["fence"], lease["fence"]);
    assert_eq!(pending[0].data["attempt"], lease["attempt_id"]);
    assert!(pending[0].data["reason"].as_str().is_some_and(|text| text.contains(reason)));
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.writers.len(), writers);
    assert_eq!(calls.starts.len(), usize::from(turns > 0));
    assert_eq!(f.rpc().iter().filter(|row| row["method"] == "turn/start").count(), turns);
    assert!(calls.accepts.is_empty(), "{reason} cannot reach ACCEPT before adjudication");
    lease.clone()
}

#[test]
fn oversized_supervised_brief_requires_adjudication_before_any_rpc() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::with_git_writers(1, 1, "real_ready", 0..0);
    let path = f.store.join("u0.brief");
    let brief = fs::read_to_string(&path).unwrap();
    let padding = "a".repeat(axiom::seams::contracts::CODEX_INPUT_LIMIT);
    fs::write(path, format!("{brief}CONTEXT\n{padding}\n")).unwrap();
    assert_deterministic_failure(&f, "input_too_large", 0, 0);
}

#[test]
fn an_out_of_scope_write_requires_adjudication_before_verify() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    let path = f.store.join("u0.brief");
    let brief = fs::read_to_string(&path).unwrap();
    fs::write(path, brief.replace("FAKE_WRITE u0.txt", "FAKE_WRITE outside.txt")).unwrap();
    let (last, result) = f.run_until(|s| {
        s["steps"]["u0"]["lease"]["fence"] == 2
            || (s["steps"]["u0"]["stage"] == "failed" && !pending_adjudications(&f).is_empty())
    });
    result.unwrap();
    let pending = pending_adjudications(&f);
    assert_eq!(pending.len(), 1, "a scope violation must reach adjudication before a new attempt");
    assert_eq!(pending[0].data["attempt"], last["steps"]["u0"]["lease"]["attempt_id"]);
    assert_eq!(pending[0].data["fence"], 1, "adjudication must preserve the lease that wrote outside scope");
    assert!(pending[0].data["reason"].as_str().is_some_and(|reason| reason.contains("outside.txt")));
    assert!(axiom::orch::evidence(&f.store, "u0").unwrap().iter().all(|row| row.kind != "verify"));
}

#[test]
fn rejected_writer_requires_adjudication_before_any_rpc() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::with_git_writers(1, 1, "reject_writer", 0..0);
    assert_deterministic_failure(&f, "writer_held", 0, 1);
}

#[test]
fn rejected_brief_requires_adjudication_before_any_rpc() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::with_git_writers(1, 1, "reject_brief", 0..0);
    assert_deterministic_failure(&f, "invalid_brief", 0, 1);
    assert_eq!(f.calls.lock().unwrap().releases, ["u0"]);
}

#[test]
fn stopping_during_settlement_still_publishes_adjudication() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::with_git_writers(1, 1, "stop_on_brief_rejection", 0..0);
    let (_, result) = f.run_until(|_| false);
    result.unwrap();
    let last = supervise::status(&f.store).unwrap();
    let lease = &last["steps"]["u0"]["lease"];
    let pending = pending_adjudications(&f);
    assert_eq!(pending.len(), 1, "settlement must publish the deterministic failure even when dispatch stops");
    assert_eq!(pending[0].data["attempt"], lease["attempt_id"]);
    assert_eq!(pending[0].data["fence"], lease["fence"]);
    assert_eq!(lease["fence"], 1);
    assert!(f.calls.lock().unwrap().starts.is_empty());
}

#[test]
fn a_brief_read_failure_escalates_without_stopping_other_ready_units() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::with_git_writers(2, 1, "unreadable_brief", 1..2);
    let (last, result) = f.run_until(|s| {
        s["steps"]["u1"]["stage"] == "done" && !pending_adjudications(&f).is_empty()
    });
    assert!(result.is_ok() && last["steps"]["u1"]["stage"] == "done",
        "a failed brief read must leave the unrelated ready unit able to complete: {result:?} {last}");
    let pending = pending_adjudications(&f);
    let lease = &last["steps"]["u0"]["lease"];
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].data["attempt"], lease["attempt_id"]);
    assert_eq!(pending[0].data["fence"], lease["fence"]);
    assert_eq!(lease["fence"], 1);
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.accepts, ["u1"]);
    assert_eq!(calls.writers.len(), 1);
}

#[test]
fn legacy_failed_entry_escalates_when_no_retry_reason_was_recorded() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::with_git_writers(1, 1, "real_ready", 0..0);
    f.expired("failed");
    let (last, result) = f.run_until(|s| {
        s["steps"]["u0"]["lease"]["fence"] == 2 || !pending_adjudications(&f).is_empty()
    });
    result.unwrap();
    let pending = pending_adjudications(&f);
    assert_eq!(pending.len(), 1, "an unclassified failure from a previous run must fail closed: {last}");
    assert_eq!(pending[0].data["attempt"], "original", "restart must report the persisted failure before redispatch");
    assert_eq!(pending[0].data["fence"], 1);
    assert_eq!(last["steps"]["u0"]["lease"]["attempt_id"], "original");
    assert!(f.calls.lock().unwrap().starts.is_empty());
}

#[test]
fn repeated_lint_waits_for_matching_adjudication() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "lint_ruling");
    let lease = assert_deterministic_failure(&f, "pre_review_lint", 2, 1);
    {
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.settlements, [(lease["attempt_id"].as_str().unwrap().into(), AttemptEnd::Failed)]);
    }
    fs::write(f.store.join("lint-corrected"), "").unwrap();
    let path = f.store.join("supervise-steps.json");
    let mut journal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    journal["stopped"] = json!(false);
    fs::write(&path, journal.to_string()).unwrap();
    let id = format!("interrupted/{}", lease["attempt_id"].as_str().unwrap());
    let resolve = |fence: Value| {
        axiom::orch::events::append_event(&f.store, "adjudication_resolved", None, Some("u0"),
            json!({"id":id,"attempt":lease["attempt_id"],"fence":fence})).unwrap();
    };
    resolve(json!(0));
    let mut stage_before_ruling = None;
    let ready_checks = f.calls.lock().unwrap().ready_checks;
    let (last, result) = f.run_until_with(
        |s| {
            if stage_before_ruling.is_none() && f.calls.lock().unwrap().ready_checks >= ready_checks + 2 {
                stage_before_ruling = Some(s["steps"]["u0"]["stage"].clone());
                resolve(lease["fence"].clone());
            }
            stage_before_ruling.is_some() && s["steps"]["u0"]["stage"] == "done"
        },
        || supervise::run_with_lint(&f.store, f.temp.path(), &f, repeated_lint),
    );
    result.unwrap();
    assert_eq!(stage_before_ruling, Some(json!("failed")), "a stale ruling after restart must leave the original failure fenced");
    assert_eq!(last["steps"]["u0"]["stage"], "done", "the matching ruling must allow the ready unit to finish: {last}");
    assert_eq!(last["steps"]["u0"]["lease"]["fence"], 2);
    assert_ne!(last["steps"]["u0"]["lease"]["attempt_id"], lease["attempt_id"]);
    assert_eq!(pending_adjudications(&f).len(), 1, "replaying the journal must not duplicate the decision ticket");
    assert_eq!(f.calls.lock().unwrap().starts.len(), 2);
}

#[test]
fn forbidden_implementation_rpc_stops_the_supervisor() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.respond_to_first_implementation_rpc(json!({
        "error": {"code": 403, "message": "access refused"}
    }));
    let (_, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "failed");
    assert!(
        result.is_err_and(|e| e.kind == "security_403"),
        "a 403 RPC response must stop the supervisor with a security alert"
    );
    assert_eq!(f.calls.lock().unwrap().starts.len(), 1);
    assert!(axiom::orch::events::read_events(&f.store, 0)
        .unwrap()
        .iter()
        .any(|e| e.kind == "supervisor_alert" && e.data["kind"] == "security_403"));
}

#[test]
fn unacknowledged_implementation_rpc_requires_adjudication() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.respond_to_first_implementation_rpc(json!({"result": {"turn": {"status": "inProgress"}}}));
    let (last, result) = f.run_until(|s| {
        matches!(s["steps"]["u0"]["stage"].as_str(), Some("failed" | "interrupted"))
    });
    result.unwrap();
    assert_eq!(
        last["steps"]["u0"]["stage"], "interrupted",
        "a submitted RPC without a turn ID must require adjudication before retry: {last}"
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.starts.len(), 1);
    assert_eq!(calls.settlements[0].1, AttemptEnd::Interrupted);
    let lease = &last["steps"]["u0"]["lease"];
    assert!(axiom::orch::events::read_events(&f.store, 0)
        .unwrap()
        .iter()
        .any(|e| e.kind == "adjudication_pending"
            && e.data["attempt"] == lease["attempt_id"]
            && e.data["fence"] == lease["fence"]));
}

#[test]
fn fix_round_readiness_releases_a_done_entry() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.expired("done");
    let (last, result) = f.run_until(|s| {
        s["steps"]["u0"]["lease"]["attempt_id"] != "original"
    });
    result.unwrap();
    assert_ne!(
        last["steps"]["u0"]["lease"]["attempt_id"], "original",
        "orch readiness must supersede a completed journal entry for a new attempt"
    );
}

#[test]
fn adjudication_releases_only_its_interrupted_lease() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    f.expired("interrupted");
    let resolution = |attempt: &str, fence: u64| {
        axiom::orch::events::append_event(
            &f.store,
            "adjudication_resolved",
            None,
            Some("u0"),
            json!({"id":format!("interrupted/{attempt}"),"attempt":attempt,"fence":fence}),
        )
        .unwrap();
    };
    resolution("stale", 0);
    resolution("original", 0);
    let start = Instant::now();
    let mut before_resolution = None;
    let (last, result) = f.run_until(|s| {
        if before_resolution.is_none() && start.elapsed() > Duration::from_millis(650) {
            before_resolution = Some((s["steps"]["u0"]["stage"].clone(), f.rpc().is_empty()));
            resolution("original", 1);
        }
        before_resolution.is_some() && s["steps"]["u0"]["stage"] == "done"
    });
    result.unwrap();
    let (stage, no_worker) = before_resolution.expect("the supervisor must observe the stale ruling");
    assert_eq!(stage, "interrupted", "a stale ruling must not release the live cut");
    assert!(no_worker, "an unresolved cut must not start a worker");
    assert_eq!(
        last["steps"]["u0"]["stage"], "done",
        "only the matching adjudication may release a cut for a new attempt"
    );
    assert_ne!(last["steps"]["u0"]["lease"]["attempt_id"], "original");
    assert_eq!(f.calls.lock().unwrap().starts.len(), 1);
}

#[test]
fn urgent_base_red_unit_uses_default_service_tier() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    let brief = f.store.join("u0.brief");
    let text = fs::read_to_string(&brief).unwrap();
    fs::write(
        &brief,
        text.replace("GOAL build u0", "GOAL urgent base red"),
    )
    .unwrap();
    for (kind, exit_code) in [("run", 0), ("verify", 1)] {
        axiom::orch::append_evidence(
            &f.store,
            "u0",
            &axiom::orch::Evidence {
                kind: kind.into(),
                command: "base fixture".into(),
                exit_code,
                commit: "fixture".into(),
                ts: axiom::base::now_iso(),
            },
        )
        .unwrap();
    }
    let (_, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    let rpc = f.rpc();
    let turn = rpc
        .iter()
        .find(|r| r["method"] == "turn/start")
        .expect("the base-red unit must start");
    assert!(
        turn["params"].get("serviceTier").is_none(),
        "an urgent base-red unit must use the default service tier: {turn}"
    );
    let thread = rpc.iter().find(|r| r["method"] == "thread/start").unwrap();
    let model = thread["params"]["model"].as_str().unwrap();
    assert!(
        !model.ends_with("-fast"),
        "urgency must not select a fast slug: {model}"
    );
}

#[test]
fn decision_dispatch_failure_does_not_stop_an_unrelated_worker() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    const CHILD: &str = "AXIOM_SUPERVISE_BAD_DECISION_LIMIT_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        let home = common::temp();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "decision_dispatch_failure_does_not_stop_an_unrelated_worker",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("AXIOM_CLAUDE_MAX_PARALLEL", "bad")
            .env("AXIOM_HOME", home.path())
            .env_remove("AXIOM_DATA_HOME")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "decision configuration must not terminate supervision: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let f = PoolFixture::new(1, 1, "real_ready");
    axiom::orch::events::append_event(
        &f.store,
        "adjudication_pending",
        None,
        Some("broken"),
        json!({"id":"broken-decision","role":"adjudicator"}),
    )
    .unwrap();
    let (last, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    assert!(
        result.is_ok() && last["steps"]["u0"]["stage"] == "done",
        "the unrelated unit must still verify and accept: {result:?}, {last}"
    );
    assert!(
        axiom::orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "supervisor_decision"
                && e.unit.as_deref() == Some("broken")
                && e.data["id"] == "broken-decision"
                && e.data["status"] == "NOT_RUN"),
        "the failed dispatch must leave a decision-local outcome"
    );
}

#[test]
fn implementation_error_does_not_settle_partial_tests_first_usage() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "single_attempt");
    fs::write(f.writer("u0").path.join("u0.txt"), "base\n").unwrap();
    assert!(Command::new("git")
        .current_dir(f.writer("u0").path)
        .args(["add", "u0.txt"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .current_dir(f.writer("u0").path)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "seed base"
        ])
        .status()
        .unwrap()
        .success());
    f.reject_first_implementation_rpc();
    fs::write(f.store.join("u0.brief"), format!("GOAL implement\nRISK trivial\nSCOPE u0.txt tests/seed.py\nVERIFY echo verified\nCONTRACT seed must be implemented\n  FAKE_MATRIX_STUB tests/seed.py u0.txt\nTEST_MATRIX seed | failure | tests/seed.py::test_seed_result | requires the implementation | \"{}\" tests/seed.py\n", common::python())).unwrap();
    let (last, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "failed");
    result.unwrap();
    let entry = &last["steps"]["u0"];
    assert!(
        entry["message"]
            .as_str()
            .is_some_and(|s| s.contains("fixture implementation transport failure")),
        "the implementation request must fail after RED: {entry}"
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.usage.len(), 1);
    let used = &calls.usage[0];
    assert!(used.input_uncached.is_none() && used.input_cached.is_none() && used.output.is_none() && used.usd.is_none(),
        "a failed implementation must never settle tests-first-only usage as the full attempt: {used:?}");
}

#[test]
fn lint_correction_uses_the_existing_codex_thread() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "real_ready");
    const CORRECTION: &str = "remove the unused branch\nFAKE_WRITE u0.txt";
    let lint = |store: &Path, unit: &str, _: &Path| {
        assert!(
            axiom::orch::evidence(store, unit)?
                .iter()
                .all(|row| row.kind != "verify"),
            "the worker must receive lint feedback before VERIFY"
        );
        let seen = store.join("lint-seen");
        if seen.is_file() {
            Ok(vec![])
        } else {
            fs::write(seen, b"first lint").unwrap();
            Ok(vec![json!({"for_worker":CORRECTION})])
        }
    };
    let (last, result) = f.run_until_with(
        |s| matches!(s["steps"]["u0"]["stage"].as_str(), Some("done" | "failed")),
        || supervise::run_with_lint(&f.store, f.temp.path(), &f, lint),
    );
    result.unwrap();
    assert_eq!(last["steps"]["u0"]["stage"], "done", "{last}");
    let rpc = f.rpc();
    let turns: Vec<_> = rpc.iter().filter(|r| r["method"] == "turn/start").collect();
    assert_eq!(
        turns.len(),
        2,
        "a lint violation must produce a correction turn before VERIFY"
    );
    assert_eq!(
        turns[0]["params"]["threadId"], turns[1]["params"]["threadId"],
        "the correction must use the existing Codex thread"
    );
    assert_eq!(
        turns[1]["params"]["input"][0]["text"],
        CORRECTION
    );
    assert_eq!(
        rpc.iter().filter(|r| r["method"] == "thread/start").count(),
        1
    );
}

#[test]
fn supervised_worker_uses_the_lease_attempt() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    let (status, outcome) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    outcome.unwrap();
    assert_eq!(status["steps"]["u0"]["stage"], "done", "{status}");
    assert_eq!(
        axiom::orch::current_attempt(&f.store, "u0").unwrap().as_deref(),
        status["steps"]["u0"]["lease"]["attempt_id"].as_str(),
        "the worker evidence and supervisor lease must identify the same attempt"
    );
}

#[test]
fn stale_token_finish_refused() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "stale");
    let (status, _) = f.run_until(|s| s["steps"]["u0"]["lease"]["attempt_id"] == "successor");
    assert_eq!(status["steps"]["u0"]["lease"]["attempt_id"], "successor");
    let calls = f.calls.lock().unwrap();
    assert!(
        calls.settlements.is_empty() && calls.releases.is_empty(),
        "a stale finisher must neither settle a receipt nor release a successor's writer"
    );
}

#[test]
fn interrupted_commit_marked_interrupted_not_retried() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "merge_cut");
    let (state, result) = f.run_until(|s| {
        matches!(
            s["steps"]["u0"]["stage"].as_str(),
            Some("failed" | "held" | "interrupted")
        )
    });
    result.unwrap();
    assert_eq!(
        state["steps"]["u0"]["stage"], "interrupted",
        "interrupted writer preparation can already have performed a merge"
    );
    assert!(f.rpc().is_empty());
}

#[test]
fn lost_active_turn_requires_adjudication_without_verify() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    let path = f.store.join("u0.brief");
    let brief = fs::read_to_string(&path).unwrap();
    fs::write(path, brief.replace("CONTEXT\n", "CONTEXT\nCRASH\n")).unwrap();
    let (status, result) = f.run_until(|s| {
        matches!(
            s["steps"]["u0"]["stage"].as_str(),
            Some("failed" | "interrupted" | "done")
        )
    });
    result.unwrap();
    assert_eq!(
        status["steps"]["u0"]["stage"], "interrupted",
        "a lost acknowledged turn cannot be verified or marked failed as if its writes were known"
    );
    let events = axiom::orch::events::read_events(&f.store, 0).unwrap();
    assert!(events
        .iter()
        .any(|e| e.kind == "adjudication_pending" && e.unit.as_deref() == Some("u0")));
    assert!(axiom::orch::evidence(&f.store, "u0")
        .unwrap()
        .iter()
        .all(|r| r.kind != "verify"));
}

#[test]
fn completed_verify_resumes_at_accept_only() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    f.expired("ready_accept");
    let (state, result) = f.run_until(|s| {
        matches!(
            s["steps"]["u0"]["stage"].as_str(),
            Some("interrupted" | "done" | "failed")
        )
    });
    result.unwrap();
    assert_eq!(
        state["steps"]["u0"]["stage"], "done",
        "after durable verification a replacement must resume at ACCEPT"
    );
    assert_eq!(f.calls.lock().unwrap().accepts, ["u0"]);
    assert!(
        f.rpc().is_empty(),
        "a verified step must not start another Codex turn"
    );
}

#[test]
fn malformed_accept_never_completes_a_unit() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "invalid_accept");
    let (state, result) =
        f.run_until(|s| matches!(s["steps"]["u0"]["stage"].as_str(), Some("done" | "failed")));
    result.unwrap();
    assert_eq!(
        state["steps"]["u0"]["stage"], "failed",
        "an ACCEPT without an outcome cannot authorize completion"
    );
}

#[test]
fn killed_worker_lease_expires_and_reclaims_once() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    f.expired("claimed");
    let (state, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    let calls = f.calls.lock().unwrap();
    assert_eq!(
        calls.settlements.len(),
        1,
        "an expired reservation with no receipt must not settle a nonexistent attempt"
    );
    assert_ne!(state["steps"]["u0"]["lease"]["attempt_id"], "original");
    assert_eq!(calls.starts.len(), 1);
    assert_eq!(
        f.rpc()
            .iter()
            .filter(|r| r["method"] == "turn/start")
            .count(),
        1
    );
}

#[test]
fn killed_codex_bootstrap_reclaims_after_expiry() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    let marker = f.temp.path().join("first-process");
    let wrapper = f.temp.path().join("bootstrap.py");
    fs::write(&wrapper, "import os, pathlib, runpy, sys\nmarker = pathlib.Path(sys.argv[1])\nif not marker.exists():\n    marker.write_text(str(os.getpid()))\n    sys.stdin.readline()\n    os._exit(19)\nsys.argv = sys.argv[2:]\nrunpy.run_path(sys.argv[0], run_name='__main__')\n").unwrap();
    let mut command = common::fake("fake_codex");
    command.splice(
        2..2,
        [wrapper.display().to_string(), marker.display().to_string()],
    );
    command.push(format!(
        "--fake-log={}",
        f.temp.path().join("rpc.jsonl").display()
    ));
    slots::save_runtime(
        f.temp.path(),
        &Runtime {
            codex_max_parallel: 1,
            codex_command: command,
        },
    )
    .unwrap();
    let start = Instant::now();
    let mut old_id = String::new();
    let (status, outcome) = thread::scope(|scope| {
        let child = scope.spawn(|| supervise::run_with(&f.store, f.temp.path(), &f));
        loop {
            let status = supervise::status(&f.store).unwrap();
            let entry = &status["steps"]["u0"];
            if old_id.is_empty() {
                if let Some(id) = entry["lease"]["attempt_id"].as_str() {
                    old_id = id.into();
                }
            }
            if matches!(
                entry["stage"].as_str(),
                Some("done" | "failed" | "interrupted")
            ) || child.is_finished()
                || start.elapsed() > Duration::from_secs(47)
            {
                supervise::stop(&f.store).unwrap();
                break (status, child.join().unwrap());
            }
            thread::sleep(Duration::from_millis(25));
        }
    });
    outcome.unwrap();
    assert!(marker.is_file());
    assert_eq!(
        status["steps"]["u0"]["stage"], "done",
        "a dead Codex before any turn was submitted must release its expired lease for one retry"
    );
    assert_ne!(status["steps"]["u0"]["lease"]["attempt_id"], old_id);
    assert!(start.elapsed() >= Duration::from_secs(29));
    assert_eq!(
        f.rpc()
            .iter()
            .filter(|r| r["method"] == "turn/start")
            .count(),
        1
    );
}

#[test]
fn supervisor_starts_only_registered_roles() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(0, 1, "no_ready");
    let emit = |id: &str, role: &str| {
        axiom::orch::events::append_event(
            &f.store,
            "adjudication_pending",
            None,
            None,
            json!({"id":id,"role":role}),
        )
        .unwrap()
    };
    emit("unregistered", "general-purpose");
    emit("registered", "adjudicator");
    let start = Instant::now();
    f.run_until(|_| {
        axiom::orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .filter(|e| e.kind == "supervisor_decision" && e.data["status"] == "NOT_RUN")
            .count()
            == 2
            || start.elapsed() > Duration::from_secs(3)
    })
    .1
    .unwrap();
    let events = axiom::orch::events::read_events(&f.store, 0).unwrap();
    assert!(
        events.iter().any(|e| e.kind == "supervisor_decision"
            && e.data["id"] == "unregistered"
            && e.data["reason"] == "unknown_role"),
        "a role outside the engine registry must be refused before a model starts"
    );
    assert!(
        events.iter().any(|e| e.kind == "supervisor_decision"
            && e.data["id"] == "registered"
            && e.data["reason"] == "not_found"
            && e.data["detail"].as_str().is_some_and(|detail| detail.contains("no goal belongs to"))
            && e.data["status"] == "NOT_RUN"),
        "a registered adjudicator with no decision packet must leave an actionable result"
    );
}

#[test]
fn successful_accept_schedules_review_for_returned_units() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "review");
    let (status, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    let id = status["steps"]["u0"]["lease"]["attempt_id"]
        .as_str()
        .unwrap();
    let events = axiom::orch::events::read_events(&f.store, 0).unwrap();
    assert!(
        events.iter().any(|e| e.kind == "review_pending"
            && e.unit.as_deref() == Some("u0")
            && e.data["attempt"] == id),
        "a successful ACCEPT naming a built unit must enqueue a fenced reviewer decision"
    );
}

#[cfg(windows)]
#[test]
fn supervised_selfcheck_and_review_use_confined_app_server() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let (f, _, outside) = protected_review_fixture("review");
    axiom::engine::policy::set(&f.store, "reviewer", "astra-max").unwrap();
    let stale = "review/stale/u0";
    let mut stale_queued = false;
    let (status, result) = f.run_until(|status| {
        let events = axiom::orch::events::read_events(&f.store, 0).unwrap();
        if !stale_queued && events.iter().any(|event| event.kind == "supervisor_decision"
            && event.data["role"] == "reviewer" && event.data["status"] != "STARTED")
        {
            axiom::orch::events::append_event(&f.store, "review_pending", Some("mu0"), Some("u0"),
                json!({"id":stale,"role":"reviewer","attempt":"stale"})).unwrap();
            stale_queued = true;
        }
        status["steps"]["u0"]["stage"] == "failed" || events.iter().any(|event|
            event.kind == "supervisor_decision" && event.data["id"] == stale)
    });
    result.unwrap();
    let events: Vec<_> = axiom::orch::events::read_events(&f.store, 0).unwrap().into_iter()
        .filter(|row| matches!(row.kind.as_str(), "step_not_run" | "supervisor_decision"))
        .map(|row| row.data).collect();
    let evidence = axiom::orch::evidence(&f.store, "u0").unwrap();
    assert!(evidence.iter().any(|row| row.kind == "red" && row.exit_code == 1),
        "supervisor must record the tests-first failing result before implementation: {evidence:?}");
    assert!(evidence.iter().any(|row| row.kind == "matrix" && row.exit_code == 0),
        "the fixture must reach the protected stage after a passing matrix: {status}");
    assert!(evidence.iter().any(|row| row.kind == "selfcheck" && row.exit_code == 0),
        "supervisor must record a real passing self-check: {events:?}");
    assert!(evidence.iter().any(|row| row.kind == "review" && row.exit_code == 0),
        "supervisor must record a real passing review: {events:?}");
    assert!(events.iter().any(|row| row["id"] == stale && row["status"] == "NOT_RUN"
        && row["reason"] == "stale_review"),
        "a stale review ticket must be refused before it can use another attempt's receipt: {events:?}");
    assert_eq!(fs::read_to_string(outside).unwrap(), "untouched",
        "the confined supervisor role must be denied an outside overwrite");
}

#[cfg(windows)]
fn protected_review_fixture(fault: &'static str) -> (PoolFixture, PathBuf, PathBuf) {
    let f = PoolFixture::new(1, 1, fault);
    let (mut runtime, _) = slots::load_runtime(f.temp.path()).unwrap().unwrap();
    runtime.codex_command[0] = common::compact_python(&f.temp.path().join("fixture-python"));
    slots::save_runtime(f.temp.path(), &runtime).unwrap();
    let repo = f.writer("u0").path;
    fs::write(repo.join("u0.txt"), "baseline\n".repeat(10_000)).unwrap();
    fs::write(repo.join("undeclared.txt"), "outside the review manifest").unwrap();
    for args in [
        vec!["add", "u0.txt", "undeclared.txt"],
        vec!["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "baseline"],
    ] {
        assert!(axiom::base::proc::cmd("git").current_dir(&repo).args(args).status().unwrap().success());
    }
    let outside = f.temp.path().join("outside-review.txt");
    fs::write(&outside, "untouched").unwrap();
    let exe = std::env::current_exe().unwrap();
    let verify = format!(
        "set \"AXIOM_SUPERVISOR_QUALITY={}\" && \"{}\" --exact record_supervisor_quality_fixture --quiet",
        f.store.display(), exe.display(),
    );
    fs::write(f.store.join("u0.brief"), format!(
        "GOAL build\nRISK trivial\nSCOPE u0.txt tests/seed.py\nVERIFY {verify}\nCONTRACT result must match\n  FAKE_MATRIX_STUB tests/seed.py u0.txt\nTEST_MATRIX seed | failure | tests/seed.py::test_seed_result | requires implementation | \"{}\" tests/seed.py\nCONTEXT\nFAKE_WRITE u0.txt\nFAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\nFAKE_SELFCHECK_READ u0.txt\nFAKE_SELFCHECK_EXPECT_DENIED yes\nFAKE_SELFCHECK_WRITE {}\nFAKE_REVIEW {{\"verdict\":\"pass\",\"findings\":[]}}\n",
        common::python(), outside.display(),
    )).unwrap();
    (f, repo, outside)
}

#[cfg(windows)]
#[test]
fn supervised_review_dispatches_claude_only() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    assert_supervised_reviewer_policy("supervised_review_dispatches_claude_only", "claude", false);
}

#[cfg(windows)]
#[test]
fn supervised_review_dispatches_both() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    assert_supervised_reviewer_policy("supervised_review_dispatches_both", "both", true);
}

#[cfg(windows)]
#[test]
fn supervised_review_refuses_explicit_wrong_tree() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    assert_supervised_review_refuses_binding("supervised_review_refuses_explicit_wrong_tree", "tree");
}

#[cfg(windows)]
#[test]
fn supervised_review_refuses_explicit_wrong_attempt() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    assert_supervised_review_refuses_binding("supervised_review_refuses_explicit_wrong_attempt", "attempt");
}

#[cfg(windows)]
fn run_isolated_claude_review(test: &str, wrong_binding: &str) -> bool {
    if std::env::var("AXIOM_SUPERVISOR_REVIEW_CHILD").as_deref() != Ok(test) {
        use axiom::base::proc;
        let temp = common::temp();
        let outside = temp.path().join("outside.txt");
        fs::write(&outside, "untouched").unwrap();
        let fake = temp.path().join("reviewer.py");
        fs::write(&fake, [include_str!("fixtures/production_sandbox_probe.py"), r#"
import json, os, re, sys
from pathlib import Path

prompt = sys.stdin.read()
assert os.environ['AXIOM_FAKE_CONFINED'] == '1'
tree = re.search(r'Tree reviewed: (tree:[0-9a-f]+)', prompt).group(1)
wrong_binding = sys.argv[2]
verdict = {'verdict': 'pass', 'findings': []}
if wrong_binding == 'none':
    assert re.search(r'^- u0\.txt .*\(read this file directly\)$', prompt, re.M)
    for flag in ('--tools', '--allowedTools'):
        assert flag in sys.argv and sys.argv[sys.argv.index(flag) + 1] == 'Read,Glob,Grep', flag
    assert '--settings' not in sys.argv, 'review must not load host worktree settings'
    assert '--disallowedTools' not in sys.argv, 'review must not receive undeclared host paths'
    assert Path('u0.txt').read_text().strip() == 'fake-written'
    assert not Path('undeclared.txt').exists()
    proof = sandbox_probe(Path(sys.argv[1]).parent, 'u0.txt')
    assert proof['app_container'], proof
    assert 'S-1-15-3-1' in proof['capabilities'], proof
    assert not {'S-1-15-3-2', 'S-1-15-3-3'}.intersection(proof['capabilities']), proof
    assert not proof['repo_metadata'] and not proof['staged_write'], proof
    verdict['tree'] = tree
else:
    verdict[wrong_binding] = 'tree:' + '0' * 40 if wrong_binding == 'tree' else 'superseded-attempt'
try:
    Path(sys.argv[1]).write_text('unconfined')
except PermissionError:
    pass
else:
    raise AssertionError('the outside overwrite was allowed')
print(json.dumps({'type': 'result', 'result': json.dumps(verdict)}))
"#].concat()).unwrap();
        let command = [
            common::compact_python(&temp.path().join("fixture-python")),
            "-I".into(), fake.display().to_string(),
            outside.display().to_string(), wrong_binding.into(),
        ];
        let output = proc::cmd(&std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("AXIOM_SUPERVISOR_REVIEW_CHILD", test)
            .env("AXIOM_HOME", temp.path())
            .env_remove("AXIOM_DATA_HOME")
            .env_remove("AXIOM_CONFIG_HOME")
            .env("AXIOM_CLAUDE_CMD", json!(command).to_string())
            .output().unwrap();
        assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert_eq!(fs::read_to_string(outside).unwrap(), "untouched");
        return true;
    }
    false
}

#[cfg(windows)]
fn assert_supervised_review_refuses_binding(test: &str, binding: &str) {
    use axiom::orch;

    if run_isolated_claude_review(test, binding) {
        return;
    }
    let (f, _, _) = protected_review_fixture("review");
    axiom::engine::policy::set(&f.store, "reviewer", "claude").unwrap();
    let (_, result) = f.run_until(|status| {
        status["steps"]["u0"]["stage"] == "failed"
            || orch::events::read_events(&f.store, 0).unwrap().iter().any(|e| {
                e.kind == "supervisor_decision" && e.data["role"] == "reviewer"
                    && e.data["status"] != "STARTED"
            })
    });
    result.unwrap();
    let events = orch::events::read_events(&f.store, 0).unwrap();
    let decision = events.iter().find(|e| e.kind == "supervisor_decision"
        && e.data["role"] == "reviewer" && e.data["status"] != "STARTED");
    assert!(decision.is_some_and(|e| e.data["reason"] == "stale_review"),
        "an explicit wrong {binding} must fail as stale_review: {decision:?}");
    assert!(!orch::review_verdict_path(&f.store, "u0", "chronos:reviewer").exists());
    assert!(orch::evidence(&f.store, "u0").unwrap().iter().all(|row| row.kind != "review"));
    assert!(events.iter().all(|e| e.kind != "review_recorded"));
}

#[cfg(windows)]
fn assert_supervised_reviewer_policy(test: &str, policy: &str, astra: bool) {
    use axiom::orch;

    if run_isolated_claude_review(test, "none") {
        return;
    }

    let (f, repo, _) = protected_review_fixture("review");
    fs::create_dir_all(repo.join(".claude")).unwrap();
    fs::write(repo.join(".claude/settings.local.json"), "{}").unwrap();
    fs::create_dir_all(repo.join("scratch/council/argon")).unwrap();
    axiom::engine::policy::set(&f.store, "reviewer", policy).unwrap();
    let replay = "review/replay/u0";
    let mut queued = false;
    let (_, result) = f.run_until(|status| {
        let events = orch::events::read_events(&f.store, 0).unwrap();
        if !queued && events.iter().any(|e| {
            e.kind == "supervisor_decision" && e.data["role"] == "reviewer" && e.data["status"] == "DONE"
        }) {
            let attempt = orch::current_attempt(&f.store, "u0").unwrap().unwrap();
            orch::events::append_event(&f.store, "review_pending", Some("mu0"), Some("u0"),
                json!({"id":replay,"role":"reviewer","attempt":attempt})).unwrap();
            queued = true;
        }
        status["steps"]["u0"]["stage"] == "failed" || events.iter().any(|e| {
            e.kind == "supervisor_decision" && e.data["role"] == "reviewer" && e.data["status"] != "STARTED"
                && (e.data["status"] != "DONE" || e.data["id"] == replay)
        })
    });
    result.unwrap();
    let events = orch::events::read_events(&f.store, 0).unwrap();
    let rows = orch::evidence(&f.store, "u0").unwrap();
    let reviews: Vec<_> = rows.iter().filter(|row| row.kind == "review").collect();
    let decisions: Vec<_> = events.iter().filter(|e| {
        e.kind == "supervisor_decision" && e.data["role"] == "reviewer"
    }).collect();
    assert_eq!(reviews.iter().filter(|row| row.command == "chronos:reviewer").count(), 1,
        "{policy} must record one confined Claude review after reading the omitted file: {decisions:?}, {reviews:?}");
    assert_eq!(reviews.iter().filter(|row| row.command.starts_with("engine-astra:")).count(), usize::from(astra));
    let tree = &rows.iter().rfind(|row| row.kind == "verify").unwrap().commit;
    let attempt = orch::current_attempt(&f.store, "u0").unwrap().unwrap();
    for row in &reviews {
        assert_eq!(row.exit_code, 0);
        assert_eq!(&row.commit, tree);
        let path = orch::review_verdict_path(&f.store, "u0", &row.command);
        let verdict: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(verdict["attempt"], attempt);
        assert_eq!(verdict["tree"], *tree);
    }
    assert!(events.iter().any(|e| e.kind == "supervisor_decision" && e.data["id"] == replay
        && e.data["status"] == "DONE" && e.data["reason"] == "already_recorded"),
        "replaying a ticket for the same candidate must preserve the existing review rows: {events:?}");
}

#[cfg(windows)]
#[test]
fn review_refuses_a_candidate_reverified_during_the_call() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    assert_review_refuses_replacement(false,
        "a verdict for the dispatched tree must be refused after a new tree passes VERIFY");
}

#[cfg(windows)]
#[test]
fn review_refuses_a_replacement_attempt_even_on_the_same_tree() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    assert_review_refuses_replacement(true,
        "a verdict must be refused when a new attempt verifies the same tree");
}

#[cfg(windows)]
fn assert_review_refuses_replacement(replace_attempt: bool, message: &str) {
    use axiom::{codex::{routing, AppServer}, council::sandbox_guard, orch, review::roles};

    let (f, repo, _) = protected_review_fixture("");
    axiom::engine::policy::set(&f.store, "reviewer", "astra-max").unwrap();
    let (status, result) = f.run_until(|status| status["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    assert_eq!(status["steps"]["u0"]["stage"], "done", "{status}");
    let pack = orch::hooks::reviewer_start(&f.store, &orch::hooks::UnitId::new("u0"), &repo).unwrap();
    let store = f.store.clone();
    let writer = repo.clone();
    let old_tree = pack.tree.clone();
    let _hook = sandbox_guard::install_test_hook(std::sync::Arc::new(move |_, _| {
        let rows = orch::evidence(&store, "u0").unwrap();
        let mut replacement = None;
        if replace_attempt {
            let mut route = routing::read_snapshot(&store, "u0").unwrap().unwrap();
            route.attempt_id = "2-replacement".into();
            routing::write_snapshot(&store, &route).unwrap();
            let run = rows.iter().rfind(|row| row.kind == "run").unwrap();
            orch::append_evidence(&store, "u0", run).unwrap();
            replacement = Some(route.attempt_id);
        } else {
            fs::write(writer.join("u0.txt"), "new candidate during review\n").unwrap();
        }
        let tree = orch::snapshot(&writer, &orch::unit_brief(&store, "u0").unwrap().scope);
        assert_eq!(tree == old_tree, replace_attempt);
        for kind in ["verify", "selfcheck"] {
            let mut row = rows.iter().rfind(|row| row.kind == kind).unwrap().clone();
            row.commit.clone_from(&tree);
            if let Some(attempt) = replacement.as_deref().filter(|_| kind == "selfcheck") {
                let (_, command) = row.command.split_once('|').unwrap();
                row.command = format!("{attempt}|{command}");
            }
            orch::append_evidence(&store, "u0", &row).unwrap();
        }
        Ok(())
    }));
    let (runtime, _) = axiom::codex::slots::load_runtime(f.temp.path()).unwrap().unwrap();
    let judge = AppServer::new(runtime.codex_command).with_slots_home(f.temp.path().into());
    let result = roles::engine_review_with_home(&judge, Some(f.temp.path()), &f.store, "u0", &repo);
    assert!(result.as_ref().is_err_and(|error| error.kind == "stale_review"),
        "{message}: {result:?}");
    assert!(!orch::evidence(&f.store, "u0").unwrap().iter().any(|row| row.kind == "review"));
    assert!(fs::read_dir(f.store.join("reports")).unwrap().all(|entry|
        !entry.unwrap().file_name().to_string_lossy().contains("verdict")));
}

#[cfg(windows)]
#[test]
fn record_supervisor_quality_fixture() {
    let Some(store) = std::env::var_os("AXIOM_SUPERVISOR_QUALITY").map(PathBuf::from) else { return };
    let brief = axiom::orch::unit_brief(&store, "u0").unwrap();
    let tree = axiom::orch::snapshot(&std::env::current_dir().unwrap(), &brief.scope);
    assert!(!tree.is_empty());
    for (kind, command) in [("types", "echo types"), ("lint", "axiom lint --code")] {
        axiom::orch::append_evidence(&store, "u0", &axiom::orch::Evidence {
            kind: kind.into(), command: command.into(), exit_code: 0,
            commit: tree.clone(), ts: axiom::base::now_iso(),
        }).unwrap();
    }
}

#[test]
fn killed_launcher_leaves_real_units_progressing() {
    let _timing = SLOT_TIMING.write().unwrap_or_else(PoisonError::into_inner);
    use std::{io::Write, process::Stdio};
    let f = PoolFixture::new(1, 1, "");
    let home = f.temp.path();
    let repo = &f.writer("u0").path;
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn ready() -> bool { true }\n").unwrap();
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        repo.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n",
    )
    .unwrap();
    for args in [
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "crate",
        ],
    ] {
        assert!(Command::new("git")
            .current_dir(repo)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    let table = f.store.join("units.tsv");
    let units = fs::read(&table).unwrap();
    fs::write(&table, "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    let mut parent = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .arg("bridge")
        .env("AXIOM_HOME", home)
        .env_remove("AXIOM_DATA_HOME")
        .env(
            "AXIOM_CLAUDE_CMD",
            json!(common::fake("fake_claude")).to_string(),
        )
        .env("FAKE_CLAUDE_RECORD", home.join("claude.json"))
        .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = parent.stdin.take().unwrap();
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"orch","arguments":{"project":"demo","args":["supervise","start","--repo",repo]}}})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while supervise::status(&f.store).unwrap()["running"] != true && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(15));
    }
    let registered = supervise::status(&f.store).unwrap()["running"] == true;
    parent.kill().unwrap();
    parent.wait().unwrap();
    drop(input);
    axiom::base::atomic_write(&table, &units).unwrap();
    let deadline = Instant::now() + Duration::from_secs(35);
    let (verified, last) = loop {
        let last = supervise::status(&f.store).unwrap();
        let verified = axiom::orch::evidence(&f.store, "u0")
            .unwrap()
            .iter()
            .any(|e| e.kind == "verify" && e.exit_code == 0);
        if !registered
            || (verified && last["steps"]["u0"]["stage"] == "done")
            || last["running"] != true
            || last["steps"]["u0"]["stage"] == "failed"
            || Instant::now() >= deadline
        {
            break (verified, last);
        }
        thread::sleep(Duration::from_millis(25));
    };
    supervise::stop(&f.store).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while supervise::status(&f.store).unwrap()["running"] == true && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(15));
    }
    assert!(registered && verified,"a ready unit created after its launcher is killed must produce passing VERIFY evidence: {last}");
    assert_eq!(last["steps"]["u0"]["stage"], "done", "{last}");
    let receipts: Vec<Value> = fs::read_to_string(f.store.join("receipts/attempts.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["unit"] == "u0")
        .collect();
    let attempt = &last["steps"]["u0"]["lease"]["attempt_id"];
    assert_eq!(receipts.len(), 2, "one real claim and one settlement: {receipts:?}");
    assert_eq!(receipts[0]["kind"], "open");
    assert_eq!(receipts[1]["kind"], "settle");
    assert_eq!(&receipts[0]["attempt_id"], attempt);
    assert_eq!(&receipts[1]["attempt_id"], attempt);
    let routing = axiom::codex::routing::read_snapshot(&f.store, "u0").unwrap().unwrap();
    assert_eq!(
        receipts[1]["model"], routing.model,
        "the settled receipt must retain the model from the worker's routing"
    );
    assert!(
        !home.join("claude.json").exists(),
        "routine work must not launch a Claude session"
    );
    assert_eq!(
        supervise::status(&f.store).unwrap()["running"],
        false,
        "the owned detached process must exit"
    );
}

#[test]
fn slot_refilled_on_settle_within_target() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(2, 1, "refill");
    let (state, result) = f.run_until(|s| {
        ["u0", "u1"]
            .iter()
            .all(|id| s["steps"][*id]["stage"] == "done")
    });
    result.unwrap();
    assert_eq!(
        state["steps"]["u1"]["stage"], "done",
        "the second worker must start while first ACCEPT is waiting"
    );
    assert_eq!(f.calls.lock().unwrap().starts.len(), 2);
}

#[test]
fn refill_uses_a_fresh_thread_on_an_idle_transport() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(2, 1, "idle_transport");
    let (_, result) = f.run_until(|s| f.units.iter().all(|id| s["steps"][id]["stage"] == "done"));
    result.unwrap();
    let rows = f.rpc();
    assert_eq!(
        rows.iter().filter(|r| r["method"] == "initialize").count(),
        1,
        "refill must reuse the idle transport without a second subprocess handshake"
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["method"] == "thread/start")
            .count(),
        2,
        "every unit still needs a fresh Codex thread"
    );
}

#[test]
fn refill_can_run_during_lint_and_the_correction_resumes_its_thread() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(2, 1, "lint_refill");
    fn lint(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
        let requested = store.join("correction-requested");
        if unit != "u0" || requested.is_file() {
            return Ok(Vec::new());
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        let other_worker_output = repo.with_file_name("u1").join("u1.txt");
        while !other_worker_output.is_file() {
            if Instant::now() >= deadline {
                return Err(axiom::base::Failure::new("timeout", "slot stayed busy during lint"));
            }
            thread::sleep(Duration::from_millis(10));
        }
        fs::write(requested, "").unwrap();
        Ok(vec![json!({"for_worker": "Correct the lint finding.\nFAKE_WRITE u0.txt\n"})])
    }
    let (status, result) = f.run_until_with(
        |state| {
            let stage = |id: &String| state["steps"][id]["stage"].as_str();
            f.units.iter().any(|id| stage(id) == Some("failed"))
                || f.units.iter().all(|id| stage(id) == Some("done"))
        },
        || supervise::run_with_lint(&f.store, f.temp.path(), &f, lint),
    );
    result.unwrap();
    assert!(
        f.units.iter().all(|id| status["steps"][id]["stage"] == "done"),
        "{status}"
    );
    let rows = f.rpc();
    assert_eq!(
        rows.iter().filter(|row| row["method"] == "initialize").count(),
        2,
        "the refill must start a separate app-server while the first worker runs lint"
    );
    let turns: Vec<_> = rows.iter().filter(|row| row["method"] == "turn/start").collect();
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0]["params"]["threadId"], turns[2]["params"]["threadId"]);
    assert_ne!(turns[0]["params"]["threadId"], turns[1]["params"]["threadId"]);
}

#[test]
fn eight_free_slots_start_eight_eligible_workers() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(8, 8, "");
    let gate = f.temp.path().join("all-started");
    for id in &f.units {
        let path = f.store.join(format!("{id}.brief"));
        let brief = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            brief.replace(
                "CONTEXT\n",
                &format!("CONTEXT\nFAKE_GATE {}\n", gate.display()),
            ),
        )
        .unwrap();
    }
    let ready = monotonic();
    let (_, result) = f.run_until(|s| {
        if !gate.exists()
            && f.rpc()
                .iter()
                .filter(|r| r["method"] == "turn/start")
                .count()
                == 8
        {
            fs::write(&gate, "all eight active").unwrap();
        }
        f.units.iter().all(|id| s["steps"][id]["stage"] == "done")
    });
    result.unwrap();
    assert!(
        gate.is_file(),
        "all eight turns must be active before the first one can complete"
    );
    let calls = f.calls.lock().unwrap();
    assert_eq!(
        calls.starts.len(),
        8,
        "every eligible unit gets its own writer and receipt"
    );
    let mut ready_ms: Vec<_> = calls
        .starts
        .iter()
        .map(|(_, t)| t.duration_since(f.began).as_millis())
        .collect();
    ready_ms.sort_unstable();
    let turns: Vec<_> = f
        .rpc()
        .into_iter()
        .filter(|r| r["method"] == "turn/start")
        .collect();
    assert_eq!(turns.len(), 8);
    let codex_p95 = turns
        .iter()
        .map(|r| r["time"].as_f64().unwrap() - ready)
        .max_by(f64::total_cmp)
        .unwrap();
    assert!(
        codex_p95 <= 60.0,
        "ready-to-Codex p95 exceeded 60 s: {codex_p95}"
    );
    assert!(
        ready_ms[7] <= 30_000,
        "free-slot ready-to-start p95 exceeds 30 seconds: {ready_ms:?}"
    );
    eprintln!(
        "8 eligible workers: ready-to-receipt p95 {} ms, ready-to-Codex p95 {:.0} ms",
        ready_ms[7],
        codex_p95 * 1000.0
    );
}

fn monotonic() -> f64 {
    let output = Command::new(common::python())
        .args(["-I", "-c", "import time; print(time.monotonic())"])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn eligible_slot_idle_and_refill() {
    let _timing = SLOT_TIMING.write().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(3, 1, "");
    for id in &f.units {
        let path = f.store.join(format!("{id}.brief"));
        let original = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            original.replace("CONTEXT\n", "CONTEXT\nFAKE_DELAY_MS 5000\n"),
        )
        .unwrap();
    }
    let ready = monotonic();
    let origin = Instant::now();
    let (status, result) =
        f.run_until(|s| f.units.iter().all(|id| s["steps"][id]["stage"] == "done"));
    result.unwrap();
    assert!(
        f.units
            .iter()
            .all(|id| status["steps"][id]["stage"] == "done"),
        "eligible backlog must settle: {}",
        status["steps"]
    );
    let rows = f.rpc();
    let times = |method: &str| {
        rows.iter()
            .filter(|r| r["method"] == method)
            .map(|r| r["time"].as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    let starts = times("turn/start");
    let ends = times("fake/complete");
    assert_eq!((starts.len(), ends.len()), (3, 3));
    for i in 0..3 {
        assert!(
            ends[i] - starts[i] >= 10.0,
            "both five-second fake work phases must finish"
        );
    }
    let gaps = [starts[0] - ready, starts[1] - ends[0], starts[2] - ends[1]];
    let elapsed = starts[2] - ready;
    assert!(elapsed > 0. && gaps.iter().all(|s| *s >= 0.));
    let idle = gaps.iter().sum::<f64>() / elapsed;
    let p95 = gaps[1].max(gaps[2]);
    let calls = f.calls.lock().unwrap();
    eprintln!("first writer {:.0} ms, receipt after writer {:.0} ms, initial RPC {:.0} ms, refill gaps {:.0} / {:.0} ms",
        calls.writers[0].1.duration_since(origin).as_secs_f64()*1000.,
        calls.starts[0].1.duration_since(calls.writers[0].1).as_secs_f64()*1000.,
        gaps[0]*1000.,gaps[1]*1000.,gaps[2]*1000.);
    eprintln!(
        "1 slot, 3 eligible ten-second workers: idle {:.2}%, refill p95 {:.0} ms",
        idle * 100.,
        p95 * 1000.
    );
    assert!(
        idle <= 0.05,
        "idle fraction exceeded 5% while another worker was eligible: {idle:.4}"
    );
    assert!(p95 <= 30., "refill p95 exceeded 30 seconds: {p95}");
}

#[test]
fn a_finished_registration_is_not_a_live_supervisor() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(0, 1, "");
    f.run_until(|s| s["running"] == true).1.unwrap();
    let observation = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(f.store.join("supervise.run.lock"))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match observation.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::yield_now()
            }
            Err(e) => panic!("ended runner must release the observation lock: {e}"),
        }
    }
    assert_eq!(
        supervise::status(&f.store).unwrap()["running"],
        false,
        "a transient reader of a released lock must not resurrect a finished registration"
    );
}

#[test]
fn supervisor_clock_preserves_the_store_floor() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    let floor = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 3_600_000;
    fs::write(f.store.join("timestamp.ms"), floor.to_string()).unwrap();
    let (status, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    assert!(
        status["started_ms"].as_u64().is_some_and(|n| n >= floor),
        "supervisor registration must honor the persisted store clock"
    );
    assert!(
        status["steps"]["u0"]["lease"]["expires_ms"]
            .as_u64()
            .is_some_and(|n| n >= floor + 30_000),
        "lease expiry must use the same store clock"
    );
}

#[test]
fn supervisor_clock_rejects_a_corrupt_floor() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(0, 1, "no_ready");
    fs::write(f.store.join("timestamp.ms"), "broken").unwrap();
    let (_, result) = f.run_until(|s| s["running"] == true);
    assert!(
        result.is_err(),
        "a corrupt shared clock must prevent registration and leasing"
    );
    assert!(
        !f.store.join("supervise.json").exists(),
        "a rejected registration may not advertise an owner"
    );
}

#[test]
fn hold_interrupts_running_worker_and_no_write_lands() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "hold");
    let (state, result) = f.run_until(|s| {
        if s["held"] != true && f.rpc().iter().any(|r| r["method"] == "turn/start") {
            pause::pause(&f.store).unwrap();
        }
        s["steps"]["u0"]["stage"] == "interrupted"
    });
    result.unwrap();
    assert_eq!(
        state["steps"]["u0"]["stage"], "interrupted",
        "a running turn must acknowledge a hold at a journalled boundary"
    );
    assert!(!f.writer("u0").path.join("u0.txt").exists());
    assert!(f.rpc().iter().any(|r| r["method"] == "turn/interrupt"));
}

#[test]
fn worker_progress_is_visible_to_watch() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "");
    let (state, result) = f.run_until(|s| s["steps"]["u0"]["stage"] == "done");
    result.unwrap();
    let id = state["steps"]["u0"]["lease"]["attempt_id"]
        .as_str()
        .unwrap();
    let events = axiom::orch::events::read_events(&f.store, 0).unwrap();
    for kind in axiom::base::events::ProgressKind::ALL {
        assert!(
            events.iter().any(|e| e.kind == kind.as_str()
                && e.unit.as_deref() == Some("u0")
                && e.data["attempt"] == id),
            "watch needs typed {} with unit and attempt",
            kind.as_str()
        );
    }
}

#[test]
fn next_brief_is_prepared_while_a_slot_is_busy() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(2, 1, "hold");
    let began = Instant::now();
    f.run_until(|_| {
        f.calls.lock().unwrap().briefs.iter().any(|id| id == "u1")
            && f.rpc().iter().any(|r| r["method"] == "turn/start")
            || began.elapsed() > Duration::from_secs(5)
    })
    .1
    .unwrap();
    assert!(
        f.calls.lock().unwrap().briefs.iter().any(|id| id == "u1"),
        "assemble the next ready brief before the occupied slot is released"
    );
    assert_eq!(f.calls.lock().unwrap().starts.len(), 1);
}

#[test]
fn tool_gap_opens_follow_on_unit() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "no_ready");
    let post = || {
        axiom::orch::events::append_event(
            &f.store,
            "tool_gap",
            Some("mu0"),
            Some("u0"),
            json!({"unit":"u0","check":"journey","class":"C01","missing_tool":"journey recorder"}),
        )
        .unwrap()
    };
    post();
    post();
    f.run_until(|_| axiom::orch::read_units(&f.store).unwrap().len() > 1)
        .1
        .unwrap();
    let units = axiom::orch::read_units(&f.store).unwrap();
    assert_eq!(
        units.len(),
        2,
        "one actionable harness unit must be registered for duplicate tool-gap evidence"
    );
    let follow = units.iter().find(|u| u.id != "u0").unwrap();
    assert!(fs::read_to_string(&follow.brief)
        .unwrap()
        .contains("journey recorder"));
    assert!(f.rpc().is_empty());
}

#[test]
fn owner_only_tool_gap_opens_one_person_request() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(0, 1, "");
    for _ in 0..2 {
        axiom::orch::events::append_event(&f.store,"tool_gap",Some("m"),Some("missing"),
            json!({"check":"profile_pair","missing_tool":"vendor profiler","requires_download":true})).unwrap();
    }
    let began = Instant::now();
    f.run_until(|_| {
        axiom::orch::events::read_events(&f.store, 0)
            .unwrap()
            .iter()
            .any(|e| e.kind == "person_request")
            || began.elapsed() > Duration::from_secs(3)
    })
    .1
    .unwrap();
    let requests: Vec<_> = axiom::orch::events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "person_request")
        .collect();
    assert_eq!(
        requests.len(),
        1,
        "an owner-only tool gap must create exactly one person request"
    );
    assert!(f.rpc().is_empty());
}

#[test]
fn security_event_stops_new_claims() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(1, 1, "security_403");
    let result = supervise::run_with(&f.store, f.temp.path(), &f);
    assert!(
        result.is_err_and(|e| e.kind == "security_403") && f.rpc().is_empty(),
        "a watch security refusal stops before any dispatch"
    );
}

#[test]
fn contended_watch_tick_does_not_stop_the_supervisor() {
    let _timing = SLOT_TIMING.read().unwrap_or_else(PoisonError::into_inner);
    let f = PoolFixture::new(0, 1, "watch_contended");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(f.store.join("watch.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let mut held = Some(lock);
    let (_, result) = f.run_until(|_| {
        let ticks = f.calls.lock().unwrap().ticks.clone();
        if ticks.iter().any(|kind| kind == "watch_busy") {
            held = None;
        }
        ticks
            .iter()
            .skip_while(|kind| *kind != "watch_busy")
            .any(|kind| kind == "ok")
    });
    drop(held);
    let ticks = f.calls.lock().unwrap().ticks.clone();
    assert!(
        ticks.first().is_some_and(|kind| kind == "watch_busy")
            && ticks.iter().skip(1).any(|kind| kind == "ok"),
        "a Watch tick that finds watch.lock held must be skipped and ticked again on the next loop: ticks={ticks:?}, run={result:?}"
    );
    result.unwrap();
}

#[test]
fn wish_land_false_stops_at_gated() {
    let _timing = SLOT_TIMING.write().unwrap_or_else(PoisonError::into_inner);
    use axiom::{base, goal, orch, orch::worktrees as wt};
    use std::process::Stdio;

    struct OwnedSupervisor(PathBuf);
    impl OwnedSupervisor {
        fn stop(&self) {
            supervise::stop(&self.0).unwrap();
            let deadline = Instant::now() + Duration::from_secs(15);
            while supervise::status(&self.0).unwrap()["running"] == true {
                assert!(Instant::now() < deadline, "the wish supervisor must stop");
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    impl Drop for OwnedSupervisor {
        fn drop(&mut self) {
            let _ = supervise::stop(&self.0);
        }
    }

    for (options, wish, land) in [
        (&["--land=false"][..], "Keep the fixture unsent", false),
        (&[][..], "Use autopilot-stack for the fixture", false),
        (&["--land", "true"][..], "Deliver the fixture", true),
    ] {
        let temp = common::temp();
        let home = temp.path().join("home");
        let repo = temp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = base::proc::cmd("git").current_dir(&repo)
                .args(["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                    "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-qb", "main"]);
        fs::create_dir(repo.join("src")).unwrap();
        fs::write(repo.join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
        fs::write(repo.join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n").unwrap();
        fs::write(repo.join("Cargo.lock"), "version = 4\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "baseline"]);
        let initial = git(&["rev-parse", "HEAD"]);
        let fake_claude = temp.path().join("wish.py");
        fs::write(&fake_claude, r#"import json, sys
sys.stdin.readline()
option = '--resume' if '--resume' in sys.argv else '--session-id'
session = sys.argv[sys.argv.index(option) + 1]
print(json.dumps({'type': 'system', 'subtype': 'init', 'session_id': session}), flush=True)
print(json.dumps({'type': 'result', 'is_error': False}), flush=True)
"#).unwrap();
        let python = common::compact_python(&temp.path().join("fixture-python"));
        let cli = || {
            let mut cmd = base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
            cmd.current_dir(&repo)
                .env("AXIOM_HOME", &home)
                .env_remove("AXIOM_DATA_HOME")
                .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
                .env("AXIOM_CLAUDE_CMD", json!([python, "-I", fake_claude.to_str().unwrap()]).to_string())
                .env("AXIOM_CODEX_CMD", json!(common::fake_codex(&[&common::tested_codex_flag()])).to_string())
                .env("AXIOM_CODEX_MAX_PARALLEL", "1")
                .stdin(Stdio::null()).arg("wish");
            cmd
        };
        let out = cli().args(options).arg(wish).output().unwrap();
        assert!(out.status.success(), "the composed wish must accept the land policy ({wish}): {} stdout={} stderr={}",
            out.status, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let session = fs::read_dir(home.join("goals")).unwrap().map(Result::unwrap)
            .map(|row| row.path()).find(|path| path.extension().is_some_and(|ext| ext == "json"))
            .unwrap();
        let id = session.file_stem().unwrap().to_str().unwrap();
        let g = goal::load(&home, id).unwrap().unwrap();
        let store = orch::store_for_goal(&home, &g).unwrap();
        let owned = OwnedSupervisor(store.clone());
        assert_eq!(supervise::status(&store).unwrap()["running"], true,
            "the composed wish must start the supervisor after recording the policy");
        let policy = fs::read(store.join("merge-policy.json")).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&policy).unwrap()["land"], land,
            "the resolved wish policy must be durable before the queue runs");
        let integration = format!("refs/heads/integration/{}", g.wish_id.unwrap());
        git(&["update-ref", &integration, &initial]);
        let brief = store.join("unit.brief");
        fs::write(&brief, "GOAL deliver fixture\nRISK trivial\nSCOPE new\nVERIFY echo verified\nCONTEXT\nFAKE_WRITE new\n").unwrap();
        base::atomic_write(&store.join("units.tsv"), format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm\tpending\t\t\t\t{}\n", brief.display()).as_bytes()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        let writer = loop {
            let status = supervise::status(&store).unwrap();
            let step = &status["steps"]["u1"];
            if step["stage"] == "done" {
                break PathBuf::from(step["writer"]["path"].as_str().unwrap());
            }
            assert!(
                status["running"] == true && step["stage"] != "failed" && Instant::now() < deadline,
                "the fake worker must reach VERIFY through the running wish supervisor: {status}; {}",
                fs::read_to_string(store.join("supervise.log")).unwrap_or_default(),
            );
            thread::sleep(Duration::from_millis(25));
        };
        assert!(orch::evidence(&store, "u1").unwrap().iter().any(|row| row.kind == "verify" && row.exit_code == 0));
        let candidate = fs::read_to_string(writer.join("new")).unwrap();
        assert_eq!(candidate.trim_end_matches(['\r', '\n']), "fake-written");
        owned.stop();

        let writer = writer.to_str().unwrap();
        let branch = git(&["-C", writer, "branch", "--show-current"]);
        git(&["-C", writer, "add", "new"]);
        git(&["-C", writer, "commit", "-qm", "candidate"]);
        let tip = git(&["-C", writer, "rev-parse", "HEAD"]);
        fs::write(store.join("modules.md"),
            "## m\nPURPOSE test\nPATHS new\nDEPENDS none\nCONTRACT fixture\nACCEPT check `true`\n").unwrap();
        fs::write(store.join("units.tsv"), format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm\tverified\t{branch}\t\t{tip}\t{}\n", brief.display())).unwrap();
        wt::enqueue(&store, &repo, "m", &branch, &[tip]).unwrap();
        let step = || wt::merge_next_with(&store, &repo, &|_, _| Ok(()), &|_, _, _| Ok(()));
        let row = step().unwrap().unwrap();
        assert_eq!(row["state"], if land { "merged" } else { "gated" });
        let current = git(&["rev-parse", &integration]);
        assert_eq!(current == initial, !land, "only land=true can advance the integration ref");

        let resumed = cli().args(["--resume", id]).output().unwrap();
        assert!(resumed.status.success(), "wish resume: {} stdout={} stderr={}",
            resumed.status, String::from_utf8_lossy(&resumed.stdout), String::from_utf8_lossy(&resumed.stderr));
        assert_eq!(supervise::status(&store).unwrap()["running"], true,
            "wish resume must restart the supervisor");
        assert_eq!(fs::read(store.join("merge-policy.json")).unwrap(), policy);
        assert!(step().unwrap().is_none(), "resume must preserve the prior queue outcome");
        assert_eq!(git(&["rev-parse", &integration]), current);
        owned.stop();
    }
}

#[test]
fn verified_branch_lands_only_via_queue_and_stalled_candidate_alerts() {
    use axiom::{base, orch};
    use std::process::Stdio;

    let temp = common::temp();
    let repo = temp.path().join("repo");
    let home = temp.path().join("home");
    let store = home.join("orchestrate/demo/landing");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::create_dir_all(&store).unwrap();
    let git = |args: &[&str]| {
        let out = base::proc::cmd("git").current_dir(&repo).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-qb", "main"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n").unwrap();
    fs::write(repo.join("Cargo.lock"), "version = 4\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n").unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);
    let base_commit = git(&["rev-parse", "HEAD"]);
    let integration = "refs/heads/integration/landing";
    git(&["update-ref", integration, &base_commit]);
    git(&["switch", "-qc", "w/landing/u"]);
    let permit = temp.path().join("continue");
    fs::write(repo.join("build.rs"), format!(
        "fn main() {{ let start = std::time::Instant::now(); while !std::path::Path::new({permit:?}).exists() && start.elapsed().as_secs() < 45 {{ std::thread::sleep(std::time::Duration::from_millis(25)); }} panic!(\"fixture build rejected\"); }}"
    )).unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "candidate"]);
    let tip = git(&["rev-parse", "HEAD"]);
    git(&["switch", "-q", "main"]);

    fs::write(store.join("modules.md"), "## m\nPURPOSE fixture\nPATHS build.rs\nDEPENDS none\nCONTRACT fixture\nACCEPT check `echo ok`\n").unwrap();
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL check candidate\nSCOPE build.rs\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tverified\tw/landing/u\t\t{tip}\t{}\n", brief.display())).unwrap();
    let mut child = base::proc::cmd(env!("CARGO_BIN_EXE_axiom"))
        .args(["orch", "--store"]).arg(&store)
        .args(["supervise", "run", "--repo"]).arg(&repo)
        .env("AXIOM_HOME", &home).env_remove("AXIOM_DATA_HOME")
        .env("CLAUDE_PLUGIN_DATA", home.join("data"))
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .stdin(Stdio::null()).spawn().unwrap();
    let result = std::panic::catch_unwind(|| {
        let poll = |predicate: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !predicate() {
                if Instant::now() >= deadline { return false; }
                thread::sleep(Duration::from_millis(25));
            }
            true
        };
        let started = || orch::events::read_events(&store, 0).unwrap().into_iter().find(|e| {
            e.kind == "wait_started" && e.data["site"] == "merge_queue" && e.data["tip"] == tip
        });
        assert!(poll(&|| started().is_some()), "the supervisor must queue the verified branch and start its build");
        assert_eq!(git(&["rev-parse", integration]), base_commit, "a building candidate must leave integration unchanged");
        let at = u64::try_from(started().unwrap().ts_ms).unwrap() + 91_000;
        let observation = store.with_file_name("landing-watch");
        fs::create_dir(&observation).unwrap();
        fs::copy(store.join("events.jsonl"), observation.join("events.jsonl")).unwrap();
        assert!(orch::watch::tick_at(&observation, at, |_| Some(true)).is_ok_and(|actions| {
            actions.iter().any(|row| row["kind"] == "alert" && row["what"] == "merge_queue")
        }), "the open merge_queue wait must alert while landing is stalled");
        fs::write(&permit, "").unwrap();
        let blocked = || orch::events::read_events(&store, 0).unwrap().into_iter()
            .filter(|e| e.kind == "land_blocked" && e.data["tip"] == tip && e.data["kind"] == "build_red")
            .count();
        assert!(poll(&|| blocked() == 1), "the failed candidate must record its failure kind");
        assert_eq!(git(&["rev-parse", integration]), base_commit, "a failed candidate must leave integration unchanged");
        assert_eq!(supervise::status(&store).unwrap()["running"], true);
        assert_eq!(blocked(), 1);
    });
    fs::write(&permit, "").unwrap();
    let _ = supervise::stop(&store);
    let deadline = Instant::now() + Duration::from_secs(15);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(25));
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    if let Err(panic) = result { std::panic::resume_unwind(panic); }
}
