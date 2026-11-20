mod common;

use axiom::{
    base::Res,
    codex::slots::{self, Runtime},
    orch::{attempts::{AttemptEnd, AttemptOpen, Usage}, hooks::Neighbours, pause, supervise, worktrees::Writer},
    seams::contracts::CODEX_INPUT_LIMIT,
};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, process::Command, sync::Mutex, thread, time::{Duration, Instant}};

#[test]
fn oversized_input_names_the_section() {
    let text = "亞".repeat(CODEX_INPUT_LIMIT - 4);
    assert!(supervise::preflight(&[("brief", "1234"), ("constraints", &text)]).is_ok());
    let result = supervise::preflight(&[("brief", "12345"), ("constraints", &text)]);
    assert!(
        result.is_err_and(|e| e.section == "constraints" && e.chars == CODEX_INPUT_LIMIT + 1 && e.limit == CODEX_INPUT_LIMIT),
        "reject the first section that crosses the total scalar-value limit"
    );
}

#[test]
fn pause_emits_no_git_operation() {
    let temp = common::temp();
    let held = pause::pause(temp.path());
    assert!(held.is_ok_and(|v| v["held"] == true), "hold must work in a store without a git checkout");
    assert_eq!(supervise::status(temp.path()).unwrap()["held"], true);
    assert_eq!(pause::resume(temp.path()).unwrap()["held"], false);
    assert_eq!(supervise::status(temp.path()).unwrap()["held"], false);
}

#[test]
fn stopping_an_absent_supervisor_is_idempotent() {
    let temp = common::temp();
    assert!(supervise::stop(temp.path()).is_ok(), "no live supervisor is a successful stop");
    assert!(supervise::stop(temp.path()).is_ok());
    assert_eq!(supervise::status(temp.path()).unwrap()["running"], false);
}

#[test]
fn second_start_returns_live_pid_after_parent_has_exited() {
    let temp = common::temp();
    let store = temp.path().join("store");
    fs::create_dir(&store).unwrap();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    let start = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_axiom"));
        cmd
            .env("AXIOM_HOME", temp.path()).env("AXIOM_CODEX_CMD", "unused-in-empty-store")
            .args(["orch", "--store"]).arg(&store)
            .args(["supervise", "start", "--repo"]).arg(temp.path());
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = thread::spawn(move || { let _ = tx.send(cmd.output()); });
        let result = rx.recv_timeout(Duration::from_secs(10));
        if result.is_err() { supervise::stop(&store).unwrap(); }
        reader.join().unwrap();
        let output = result.expect("detached supervisor must close the launcher's output pipes").unwrap();
        assert!(output.status.success(), "start failed: {}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice::<u32>(&output.stdout).unwrap()
    };
    struct Stop<'a>(&'a Path);
    impl Drop for Stop<'_> { fn drop(&mut self) { let _ = supervise::stop(self.0); } }
    let _cleanup = Stop(&store);
    let pid = start();
    assert_eq!(supervise::status(&store).unwrap()["running"], true, "parent exit must not end the supervisor");
    assert_eq!(start(), pid, "second start must report the same live PID");
    supervise::stop(&store).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while supervise::status(&store).unwrap()["running"] == true {
        assert!(Instant::now() < deadline, "supervisor did not stop");
        thread::sleep(Duration::from_millis(25));
    }
}

struct Fake {
    brief: String,
    repo: PathBuf,
    events: Mutex<Vec<&'static str>>,
}

impl Neighbours for Fake {
    fn ready_units(&self, _: &Path, free: usize) -> Res<Vec<String>> { Ok((free != 0).then(|| "one".into()).into_iter().collect()) }
    fn brief(&self, _: &Path, _: &str) -> Res<String> { Ok(self.brief.clone()) }
    fn check_brief(&self, _: &Path, _: &str, _: &str) -> Res<()> { Ok(()) }
    fn writer_for(&self, _: &Path, _: &Path, unit: &str) -> Res<Writer> {
        Ok(Writer { unit: unit.into(), module: "demo".into(), path: self.repo.clone(), branch: "fixture".into(), base: "fixture".into() })
    }
    fn release_writer(&self, _: &Path, _: &Path, _: &str) -> Res<()> { Ok(()) }
    fn accept(&self, _: &Path, _: &Path, _: &str) -> Res<Value> {
        self.events.lock().unwrap().push("accept");
        Ok(json!({"exit_code":0}))
    }
    fn open(&self, _: &Path, _: &AttemptOpen) -> Res<()> { self.events.lock().unwrap().push("open"); Ok(()) }
    fn settle(&self, _: &Path, _: &str, end: AttemptEnd, _: &Usage) -> Res<()> {
        self.events.lock().unwrap().push(if end == AttemptEnd::Completed { "settled" } else { "failed" });
        Ok(())
    }
    fn tick(&self, _: &Path) -> Res<Vec<Value>> { Ok(vec![]) }
}

#[test]
fn restart_resumes_without_repeating_completed_step() {
    let temp = common::temp();
    let repo = temp.path().join("repo");
    let store = temp.path().join("orchestrate/demo");
    fs::create_dir(&repo).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    for args in [&["init", "-q"][..], &["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "--allow-empty", "-qm", "fixture"]] {
        assert!(Command::new("git").current_dir(&repo).args(args).status().unwrap().success());
    }
    let brief_text = "GOAL fixture\nRISK trivial\nSCOPE a.txt\nCONTEXT\nFAKE_WRITE a.txt\nVERIFY echo built\n";
    let brief = store.join("one.brief");
    fs::write(&brief, brief_text).unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tdemo\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    let log = temp.path().join("codex.log");
    let mut command = common::fake("fake_codex");
    command.push(format!("--fake-log={}", log.display()));
    slots::save_runtime(temp.path(), &Runtime { codex_max_parallel: 1, codex_command: command }).unwrap();
    assert!(std::env::var_os("AXIOM_CODEX_CMD").is_none(), "test must use fixture runtime command, not a global override");
    let fake = Fake { brief: brief_text.into(), repo: repo.clone(), events: Mutex::new(Vec::new()) };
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
                if state["running"] == true && state["steps"]["one"]["stage"] == "done" { break state; }
                if worker.is_finished() || Instant::now() >= deadline || state["steps"]["one"]["stage"] == "failed" { break state; }
                thread::sleep(Duration::from_millis(25));
            };
            supervise::stop(&store).unwrap();
            worker.join().unwrap().unwrap();
            assert_eq!(observed["steps"]["one"]["stage"], "done", "supervisor worker did not complete: {observed}");
        });
    }
    assert_eq!(*fake.events.lock().unwrap(), ["open", "accept", "settled"], "restart must not repeat a completed unit despite a stale ready list");
    let log = fs::read_to_string(log).unwrap();
    let turn = log.lines().map(|line| serde_json::from_str::<Value>(line).unwrap()).find(|row| row["method"] == "turn/start").unwrap();
    assert!(!turn["params"].as_object().unwrap().contains_key("serviceTier"));
}
