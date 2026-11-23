#[path = "common/race.rs"]
mod race;
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod completion_fixture;

use axiom::{
    base,
    orch::{self, Begin, Evidence},
};
use race::{child, children, LiveProcess};

mod p3 {
    use super::*;
    use std::{path::PathBuf, sync::mpsc, thread};

    fn fixture(root: &Path) -> (PathBuf, PathBuf, Vec<String>) {
        let store = root.join("home/orchestrate/p3");
        let repo = root.join("repo");
        fs::create_dir_all(store.join("reports")).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::create_dir(&repo).unwrap();
        assert!(Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
        fs::write(store.join("modules.md"), "## fixes\nPURPOSE fix\nPATHS f12 f13 f14 f15 f16\nDEPENDS none\nCONTRACT fix\nACCEPT test `echo ok`\nROUTING\n  default terra/medium trivial reason\n").unwrap();
        let mut units = HEADER.to_owned();
        for n in 0..17 {
            let brief = store.join(format!("u{n}.md"));
            fs::write(&brief, format!("GOAL test\nRISK trivial\nSCOPE f{n}\nCONTRACT c\nTEST_MATRIX\nx | behaviour | f{n}::c | ok | cargo test\nVERIFY echo ok\n")).unwrap();
            let track = if n >= 12 { "fixes".into() } else { format!("m{n}") };
            let state = if (6..11).contains(&n) { "failed" } else { "pending" };
            units.push_str(&format!("u{n}\t{track}\t{state}\t\t\t\t{}\n", brief.display()));
        }
        fs::write(store.join("units.tsv"), units).unwrap();
        let attempts = (6..12).map(|n| match orch::begin_unit(&store, &format!("u{n}"), "sol", &repo, false).unwrap() {
            Begin::Run { attempt_id, .. } => attempt_id,
            Begin::Reused => panic!("fixture reused"),
        }).collect();
        fs::write(store.join("reports/u11.evidence.tsv"), format!("{EVIDENCE}run\tworker\t0\t\t1\nverify\techo ok\t0\ttree:p3\t2\nreview\tclaude-review\t0\ttree:p3\t3\n")).unwrap();
        (store, repo, attempts)
    }

    fn peers(store: &Path, repo: &Path, attempts: &[String]) -> Vec<(usize, Result<(), String>)> {
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(2);
        for i in 1..16 {
            let (tx, store, repo, attempts) = (tx.clone(), store.to_owned(), repo.to_owned(), attempts.to_vec());
            thread::spawn(move || {
                let unit = format!("u{i}");
                let r = match i {
                    1..=5 => orch::begin_unit(&store, &unit, "sol", &repo, false).map(|_| ()).map_err(|e| e.to_string()),
                    6..=10 => orch::finish_unit(&store, &unit, &attempts[i-6], &repo, "sol", "fake", &serde_json::json!({"status":"failed"})).map(|_| ()).map_err(|e| e.to_string()),
                    _ => {
                        let old = format!("u{}", i + 1);
                        let brief = store.join(format!("{old}.md"));
                        let args = ["unit", "add", &format!("fix{i}"), "--track", "fixes", "--brief", brief.to_str().unwrap(), "--fixes", &old].map(str::to_owned);
                        let r = orch::run(&store, &args, true, false);
                        if r.exit_code == 0 { Ok(()) } else { Err(r.stderr) }
                    }
                };
                let _ = tx.send((i, r));
            });
        }
        (0..15).map_while(|_| rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()).collect()
    }

    fn wait_for(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !path.exists() {
            assert!(Instant::now() < deadline, "fixture fault not reached: {}", path.display());
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub(super) fn slow_begin(change_evidence: bool) {
        let t = tempfile::tempdir().unwrap();
        let (store, repo, attempts) = fixture(t.path());
        let slow = t.path().join("slow");
        fs::create_dir(&slow).unwrap();
        for args in [vec!["init", "-q"], vec!["config", "core.fsmonitor", ".git/slow-monitor"]] {
            assert!(Command::new("git").args(args).current_dir(&slow).status().unwrap().success());
        }
        let hook = slow.join(".git/slow-monitor");
        let stall = if change_evidence { "while ! test -f .git/proceed; do sleep .05; done" } else { "sleep 20" };
        fs::write(&hook, format!("#!/bin/sh\nif mkdir .git/entered 2>/dev/null; then {stall}; fi\nexit 1\n")).unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn({ let store = store.clone(); let slow = slow.clone(); move || {
            let _ = tx.send(orch::begin_unit(&store, "u0", "sol", &slow, false).map(|_| ()));
        }});
        let deadline = Instant::now() + Duration::from_secs(5);
        while !slow.join(".git/entered").exists() {
            let ended = rx.try_recv();
            assert!(matches!(ended, Err(mpsc::TryRecvError::Empty)) && Instant::now() < deadline,
                "T1 begin must enter the slow git child outside the store guard: {ended:?}");
            thread::sleep(Duration::from_millis(5));
        }
        if change_evidence {
            let reserved = fs::read_to_string(store.join("claims.tsv")).unwrap().lines().any(|l| l.starts_with("u0\t"));
            orch::append_evidence(&store, "u0", &row("note", "arrived during git")).unwrap();
            fs::write(slow.join(".git/proceed"), "ok").unwrap();
            let result = rx.recv_timeout(Duration::from_secs(3));
            assert!(reserved && matches!(result, Ok(Err(ref e)) if e.kind == "conflict"), "begin must reserve before git and reject a changed evidence fence: reserved={reserved} result={result:?}");
            assert!(!fs::read_to_string(store.join("claims.tsv")).unwrap().lines().any(|l|l.starts_with("u0\t")));
            assert!(!store.join("checkpoints/u0.json").exists());
            assert_eq!(orch::evidence(&store,"u0").unwrap()[0].command,"arrived during git");
            return;
        }
        let held = store.join(".orch.lock").exists();
        let results = peers(&store, &repo, &attempts);
        let still_held = rx.try_recv().is_err();
        let ended = rx.recv_timeout(Duration::from_secs(25));
        assert!(!held && still_held && results.len() == 15 && results.iter().all(|(_, r)| r.is_ok()), "slow git in begin must leave store free and all 15 peers finished before watchdog: held={held}, {results:?}");
        assert!(matches!(ended, Ok(Ok(()))), "T1 contended begin must complete its unlocked dirty sample: {ended:?}");
    }

    pub(super) fn events() {
        const HOLDER: &str = "P3_TEST_EVENTS_DIR";
        if let Some(root) = std::env::var_os(HOLDER) {
            let root = PathBuf::from(root);
            let f = fs::OpenOptions::new().create(true).read(true).write(true).open(root.join("events.lock")).unwrap();
            f.lock().unwrap();
            fs::write(root.join("events.holder"), format!("pid={}\ncall=p3-foreign\n", std::process::id())).unwrap();
            std::io::stdin().read_line(&mut String::new()).unwrap();
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let (store, repo, attempts) = fixture(t.path());
        let cp = store.join("checkpoints/u11.json");
        let before = fs::read(&cp).unwrap();
        let mut holder = Command::new(std::env::current_exe().unwrap()).args(["--exact", "p3_foreign_events_lock_bounds_release_claim"]).env(HOLDER, &store).stdin(std::process::Stdio::piped()).spawn().unwrap();
        wait_for(&store.join("events.holder"));
        let (tx, rx) = mpsc::channel();
        let start = Instant::now();
        thread::spawn({ let store = store.clone(); let attempt = attempts[5].clone(); move || {
            let _ = tx.send(orch::release_claim(&store, "u11", &attempt));
        }});
        thread::sleep(Duration::from_millis(50));
        let results = peers(&store, &repo, &attempts);
        let result = rx.recv_timeout(Duration::from_secs(11).saturating_sub(start.elapsed()));
        let owned = format!("u11\t{}\t", attempts[5]);
        let intact = fs::read(&cp).ok() == Some(before) && fs::read_to_string(store.join("claims.tsv")).unwrap().lines().any(|s| s.starts_with(&owned));
        let pid = holder.id();
        drop(holder.stdin.take());
        assert!(holder.wait().unwrap().success());
        assert!(matches!(result, Ok(Err(ref e)) if e.kind == "lock_timeout" && e.message.contains(&pid.to_string()) && e.message.contains("p3-foreign")) && intact, "release must time out naming the holder and preserve its claim/checkpoint before the fault lifts: {result:?}, intact={intact}");
        assert!(results.len() == 15 && results.iter().all(|(_,r)|r.is_ok()), "all 15 peers finish during foreign events lock: {results:?}");
        orch::release_claim(&store, "u11", &attempts[5]).unwrap();
        assert_eq!(orch::events::read_events(&store,0).unwrap().iter().filter(|e| e.kind == orch::events::MODULE_VERIFIED && e.data["attempt"] == attempts[5]).count(), 1, "retry must publish exactly one verified event for the attempt");
    }

    pub(super) fn recover() {
        let t = tempfile::tempdir().unwrap();
        let (store, _, attempts) = fixture(t.path());
        let path = store.join("checkpoints/u11.json");
        let mut cp: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        cp["stage"] = serde_json::json!("releasing");
        cp["release_module"] = serde_json::json!("m11");
        cp["release_end"] = serde_json::json!("interrupted");
        let bytes = serde_json::to_vec(&cp).unwrap();
        let claims = fs::read_to_string(store.join("claims.tsv")).unwrap().lines().filter(|l| !l.starts_with("u11\t")).collect::<Vec<_>>().join("\n")+"\n";
        fs::write(store.join("claims.tsv"),claims).unwrap();
        for _ in 0..2 {
            fs::write(&path,&bytes).unwrap();
            let result = orch::release_claim(&store,"u11",&attempts[5]);
            assert!(result.is_ok(), "a durable release intent must reconcile after claims.tsv changes: {result:?}");
            assert!(!path.exists());
            let events = orch::events::read_events(&store,0).unwrap();
            assert_eq!(events.iter().filter(|e| e.kind == orch::events::MODULE_VERIFIED && e.data["attempt"] == attempts[5]).count(),1);
        }
    }
}

#[test]
fn p3_slow_git_under_begin_does_not_block_peers() { p3::slow_begin(false) }

#[test]
fn begin_conflicts_on_changed_evidence_after_reserving() { p3::slow_begin(true) }

#[test]
fn p3_foreign_events_lock_bounds_release_claim() { p3::events() }

#[test]
fn release_replays_missing_event_exactly_once() { p3::recover() }
use std::{
    collections::HashSet,
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn row(kind: &str, command: &str) -> Evidence {
    Evidence {
        kind: kind.into(),
        command: command.into(),
        exit_code: 0,
        commit: String::new(),
        ts: base::now_iso(),
    }
}
fn empty_store(root: &Path) -> std::path::PathBuf {
    let store = root.join("store");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    store
}

#[test]
fn a_live_holder_is_waited_for() {
    let t = tempfile::tempdir().unwrap();
    let holder = LiveProcess::start();
    let lock = t.path().join(".orch.lock");
    fs::write(&lock, format!("{}\n", holder.pid())).unwrap();
    let release = std::thread::spawn({
        let lock = lock.clone();
        move || {
            std::thread::sleep(Duration::from_millis(300));
            fs::remove_file(lock).unwrap();
        }
    });
    let started = Instant::now();
    let entered = orch::with_lock(t.path(), false, || Ok(started.elapsed()));
    release.join().unwrap();
    let waited = entered.expect("the store lock must be waited for, not refused");
    assert!(waited >= Duration::from_millis(250), "{waited:?}");
    assert!(!lock.exists());
}

#[test]
fn foreign_events_holder_times_out_naming_holder() {
    const HOLDER: &str = "AXIOM_TEST_EVENTS_HOLDER";
    if let Some(root) = std::env::var_os(HOLDER) {
        let root = std::path::PathBuf::from(root);
        let lock = fs::OpenOptions::new().create_new(true).write(true).read(true).open(root.join("events.lock")).unwrap();
        lock.lock().unwrap();
        fs::write(root.join("events.holder"), format!("pid={}\n", std::process::id())).unwrap();
        assert_eq!(std::io::stdin().read_line(&mut String::new()).unwrap(), 0);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "foreign_events_holder_times_out_naming_holder"])
        .env(HOLDER, &root)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !root.join("events.holder").is_file() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let ready = root.join("events.holder").is_file();
    let pid = holder.id();
    let (send, recv) = std::sync::mpsc::channel();
    let call = std::thread::spawn(move || {
        let result = axiom::base::events::append_event(&root, "test", None, None, serde_json::Value::Null);
        let _ = send.send(result);
    });
    let bounded = recv.recv_timeout(Duration::from_secs(35));
    drop(holder.stdin.take());
    assert!(holder.wait().unwrap().success());
    call.join().unwrap();
    assert!(ready, "fixture holder must acquire and record the lock");
    assert!(matches!(bounded, Ok(Err(ref e)) if e.kind == "lock_timeout" && e.message.contains(&format!("pid={pid}"))), "blocked event append must time out naming its foreign holder: {bounded:?}");
    assert!(axiom::base::events::append_event(dir.path(), "after", None, None, serde_json::Value::Null).is_ok());
}

#[test]
fn evidence_appended_by_many_processes_is_all_kept() {
    const WRITERS: usize = 8;
    const ROWS: usize = 20;
    if let Some((dir, i)) = child() {
        for n in 0..ROWS {
            orch::append_evidence(
                &dir.join("store"),
                "u",
                &row("run", &format!("writer-{i}-{n}")),
            )
            .unwrap();
        }
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    children(
        "evidence_appended_by_many_processes_is_all_kept",
        t.path(),
        WRITERS,
    );
    let rows = orch::evidence(&store, "u").unwrap();
    assert_eq!(rows.len(), WRITERS * ROWS);
    let distinct: HashSet<_> = rows.iter().map(|r| r.command.as_str()).collect();
    assert_eq!(distinct.len(), WRITERS * ROWS, "a row was written twice");
    assert!(!store.join(".orch.lock").exists());
}

#[test]
fn units_added_through_the_cli_by_many_processes_all_land() {
    const WRITERS: usize = 16;
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_axiom"))
            .env_remove("ORCH_STORE")
            .arg("orch")
            .arg("--store")
            .arg(&store)
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    assert!(cli(&["init"]).wait_with_output().unwrap().status.success());
    let running: Vec<_> = (0..WRITERS)
        .map(|i| cli(&["unit", "add", &format!("u{i}"), "--track", "t"]))
        .collect();
    let refused: Vec<_> = running
        .into_iter()
        .map(|c| c.wait_with_output().unwrap())
        .filter(|o| !o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(orch::read_units(&store).unwrap().len(), WRITERS);
}

#[test]
fn distinct_units_claimed_by_many_processes_all_hold() {
    const WORKERS: usize = 6;
    if let Some((dir, i)) = child() {
        let begun = orch::begin_unit(
            &dir.join("store"),
            &format!("u{i}"),
            "worker",
            &dir.join("repo"),
            false,
        );
        assert!(
            matches!(begun, Ok(Begin::Run { .. })),
            "each competing worker must claim its unit with a Git baseline: {:?}",
            begun.err()
        );
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    let repo = t.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    for i in 0..WORKERS {
        let brief = store.join(format!("u{i}.brief"));
        fs::write(&brief, format!("GOAL g\nSCOPE f{i}.txt\nVERIFY echo ok\n")).unwrap();
        units.push_str(&format!("u{i}\tm\tpending\t\t\t\t{}\n", brief.display()));
    }
    fs::write(store.join("units.tsv"), units).unwrap();
    children(
        "distinct_units_claimed_by_many_processes_all_hold",
        t.path(),
        WORKERS,
    );
    let claims = fs::read_to_string(store.join("claims.tsv")).unwrap();
    let held: HashSet<_> = claims
        .lines()
        .skip(1)
        .map(|l| l.split('\t').next().unwrap().to_owned())
        .collect();
    assert_eq!(held.len(), WORKERS, "{claims}");
}

#[test]
fn a_dead_holders_lock_is_replaced_by_one_process_at_a_time() {
    const PROCESSES: usize = 8;
    const ROUNDS: usize = 8;
    if let Some((dir, _)) = child() {
        orch::with_lock(&dir, false, || {
            let count = dir.join("count");
            let seen: usize = fs::read_to_string(&count).unwrap().trim().parse().unwrap();
            std::thread::sleep(Duration::from_millis(3));
            fs::write(&count, (seen + 1).to_string()).unwrap();
            Ok(())
        })
        .unwrap();
        return;
    }
    for _ in 0..ROUNDS {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("count"), "0").unwrap();
        fs::write(t.path().join(".orch.lock"), "4294967295\n").unwrap();
        children(
            "a_dead_holders_lock_is_replaced_by_one_process_at_a_time",
            t.path(),
            PROCESSES,
        );
        assert_eq!(
            fs::read_to_string(t.path().join("count")).unwrap(),
            PROCESSES.to_string(),
            "two processes were inside the lock at once"
        );
        let left: Vec<_> = fs::read_dir(t.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().contains(".orch.lock"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

#[cfg(windows)]
#[test]
fn atomic_write_outlasts_a_reader_that_blocks_replacement() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let t = tempfile::tempdir().unwrap();
    let target = t.path().join("state.json");
    fs::write(&target, "old").unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&target)
        .unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
    });
    let result = base::atomic_write(&target, b"new");
    release.join().unwrap();
    result.expect("a reader closing the file soon must not fail the write");
    assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "temp file left");
}

const HEADER: &str = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
const EVIDENCE: &str = "kind\tcommand\texit_code\tcommit\tts\n";

/// A store holding unit `u` over `f.txt` in a git repository, padded so reading units takes a moment.
fn unit_in_repo(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let store = empty_store(&root.join("home/orchestrate"));
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("f.txt"), "one").unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL g\nSCOPE f.txt\nVERIFY echo ok\n").unwrap();
    let mut units = format!("{HEADER}u\tm\tpending\t\t\t\t{}\n", brief.display());
    for i in 0..20_000 {
        units.push_str(&format!("padding{i}\tother\tpending\t\t\t\t\n"));
    }
    fs::write(store.join("units.tsv"), units).unwrap();
    (store, repo)
}
fn cached_state(store: &Path) -> String {
    orch::read_units(store)
        .unwrap()
        .into_iter()
        .find(|u| u.id == "u")
        .unwrap()
        .state
}
fn evidence_state(store: &Path) -> String {
    orch::derive_state(&orch::evidence(store, "u").unwrap(), false)
}
fn save_state_by_hand(store: &Path, state: &str) {
    let text = fs::read_to_string(store.join("units.tsv")).unwrap();
    let mut lines = text.lines();
    let mut out = format!("{}\n", lines.next().unwrap());
    for line in lines {
        let mut cells: Vec<_> = line.split('\t').collect();
        if cells[0] == "u" {
            cells[2] = state;
        }
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    fs::write(store.join("units.tsv"), out).unwrap();
}

/// Another process appends a failing review and saves the state it derives, inside the
/// gap after `racer` wrote the row named by `marker` and before `racer` saves its state.
fn failing_review_lands_during(store: &Path, marker: &str, racer: impl FnOnce() + Send) {
    let file = store.join("reports/u.evidence.tsv");
    std::thread::scope(|scope| {
        let racer = scope.spawn(racer);
        while !racer.is_finished()
            && !fs::read_to_string(&file).is_ok_and(|t| t.contains(marker))
        {
            std::hint::spin_loop();
        }
        orch::with_lock(store, false, || {
            std::thread::sleep(Duration::from_millis(150));
            let mut text = fs::read_to_string(&file).unwrap();
            text.push_str("review\tclaude-review\t1\tnewer\t9\n");
            base::atomic_write(&file, text.as_bytes()).unwrap();
            save_state_by_hand(store, &evidence_state(store));
            Ok(())
        })
        .unwrap();
        racer.join().unwrap();
    });
}

#[test]
fn a_stale_state_cannot_hide_a_newer_failing_review() {
    for _ in 0..3 {
        let t = tempfile::tempdir().unwrap();
        let (store, repo) = unit_in_repo(t.path());
        let tree = orch::snapshot(&repo, &["f.txt".into()]);
        fs::write(
            store.join("reports/u.evidence.tsv"),
            format!("{EVIDENCE}run\tgpt-worker\t0\t\t1\nverify\ttest\t0\t{tree}\t2\n"),
        )
        .unwrap();
        failing_review_lands_during(&store, "\nreview\t", || {
            orch::record_review(&store, &["u".into()], "claude-review", true, &repo).unwrap();
        });
        assert_eq!(cached_state(&store), "review-failed");
        assert_eq!(cached_state(&store), evidence_state(&store));
    }
}

#[test]
fn a_stale_state_from_a_finished_unit_cannot_hide_a_newer_failing_review() {
    for _ in 0..3 {
        let t = tempfile::tempdir().unwrap();
        let (store, repo) = unit_in_repo(t.path());
        let attempt = match orch::begin_unit(&store, "u", "worker", &repo, false).unwrap() {
            Begin::Run { attempt_id, .. } => attempt_id,
            Begin::Reused => panic!("nothing to reuse"),
        };
        failing_review_lands_during(&store, "\nverify\t", || {
            orch::finish_unit(
                &store,
                "u",
                &attempt,
                &repo,
                "worker",
                "gpt-worker",
                &serde_json::json!({"status":"completed"}),
            )
            .unwrap();
        });
        assert_eq!(cached_state(&store), "review-failed");
        assert_eq!(cached_state(&store), evidence_state(&store));
    }
}

#[test]
fn the_goal_cannot_close_while_a_unit_attempt_is_running() {
    let t = tempfile::tempdir().unwrap();
    let (store, repo) = completion_fixture::goal_repo(t.path());
    fs::create_dir_all(store.join("reports")).unwrap();
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL x\nSCOPE f.txt\nVERIFY echo ok\n").unwrap();
    fs::write(repo.join("f.txt"), "verified content").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("{HEADER}u\tm\tverified\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    fs::write(store.join("modules.md"), "## m\nPURPOSE x\nPATHS f.txt\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
    let tree = orch::snapshot(&repo, &["f.txt".into()]);
    let ts = base::now_iso();
    fs::write(
        store.join("reports/u.evidence.tsv"),
        format!("{EVIDENCE}run\tworker\t0\t{tree}\t{ts}\nverify\techo ok\t0\t{tree}\t{ts}\naccept\techo ok\t0\t{tree}\t{ts}\nreview\tclaude-review\t0\t{tree}\t{ts}\n"),
    )
    .unwrap();
    completion_fixture::full_passes(&store, &repo, base::now_iso);
    completion_fixture::assert_current_evidence(&store, &repo);
    orch::done_gate(&store, true).unwrap();
    fs::write(
        store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\nu\t2-running\tf.txt\t2026-01-01T00:00:00Z\n",
    )
    .unwrap();
    let refused = orch::done_gate(&store, true).unwrap_err();
    assert_eq!(refused.kind, "not_done");
    assert!(refused.message.contains('u'), "{}", refused.message);
    fs::write(store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\n").unwrap();
    orch::done_gate(&store, true).unwrap();
}

#[test]
fn a_verified_unit_cannot_be_set_back_by_hand() {
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    fs::write(
        store.join("units.tsv"),
        format!("{HEADER}done\tm\tverified\t\t\t\t\nopen\tm\tpending\t\t\t\t\n"),
    )
    .unwrap();
    let set = |unit: &str, state: &str| {
        orch::run(
            &store,
            &["unit", "set", unit, "--state", state].map(String::from),
            false,
            false,
        )
    };
    let refused = set("done", "pending");
    assert_eq!(refused.exit_code, 1);
    assert!(refused.stderr.contains("verified"), "{}", refused.stderr);
    let states: Vec<_> = orch::read_units(&store)
        .unwrap()
        .into_iter()
        .map(|u| u.state)
        .collect();
    assert_eq!(states, ["verified", "pending"]);
    assert_eq!(set("open", "review-failed").exit_code, 0);
}

fn inbox(store: &Path, args: &[&str]) -> orch::Output {
    let mut command = vec!["inbox".to_string()];
    command.extend(args.iter().map(|a| a.to_string()));
    orch::run(store, &command, true, false)
}

#[test]
fn inbox_readers_survive_a_concurrent_drain() {
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    fs::write(store.join("units.tsv"), HEADER).unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let failures = std::thread::scope(|s| {
        let mut jobs = vec![];
        for _ in 0..2 {
            jobs.push(s.spawn(|| {
                let mut failures = vec![];
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    for args in [&["drain", "--peek"][..], &["count"]] {
                        let out = inbox(&store, args);
                        if out.exit_code != 0 {
                            failures.push(out.stderr);
                        }
                    }
                }
                failures
            }));
        }
        let mut failures = vec![];
        for n in 0..150 {
            let unit = format!("u{n}");
            for args in [&["push", "worker", &unit, "done"][..], &["drain"]] {
                let out = inbox(&store, args);
                if out.exit_code != 0 {
                    failures.push(out.stderr);
                }
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        failures.extend(jobs.into_iter().flat_map(|j| j.join().unwrap()));
        failures
    });
    assert!(failures.is_empty(), "{} failed: {:?}", failures.len(), failures[0]);
}

#[test]
fn no_inbox_pointer_is_lost_between_processes_and_a_drain() {
    const PUSHERS: usize = 6;
    const EACH: usize = 25;
    if let Some((dir, i)) = child() {
        for n in 0..EACH {
            let pushed = inbox(
                &dir.join("store"),
                &["push", "worker", &format!("u{i}-{n}"), "done"],
            );
            assert_eq!(pushed.exit_code, 0, "{}", pushed.stderr);
        }
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    let seen = std::sync::Mutex::new(Vec::new());
    let finished = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut last_pass = false;
            loop {
                let drained = inbox(&store, &["drain"]);
                assert_eq!(drained.exit_code, 0, "{}", drained.stderr);
                let rows: serde_json::Value = serde_json::from_str(&drained.stdout).unwrap();
                seen.lock().unwrap().extend(
                    rows.as_array()
                        .unwrap()
                        .iter()
                        .map(|r| r["unit"].as_str().unwrap().to_owned()),
                );
                if last_pass {
                    break;
                }
                last_pass = finished.load(std::sync::atomic::Ordering::SeqCst);
            }
        });
        children(
            "no_inbox_pointer_is_lost_between_processes_and_a_drain",
            t.path(),
            PUSHERS,
        );
        finished.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let seen = seen.into_inner().unwrap();
    let distinct: HashSet<_> = seen.iter().collect();
    assert_eq!(seen.len(), PUSHERS * EACH, "pointers lost or duplicated");
    assert_eq!(distinct.len(), PUSHERS * EACH);
}

#[cfg(windows)]
#[test]
fn a_pointer_held_open_does_not_fail_a_drain() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    assert_eq!(inbox(&store, &["push", "worker", "u", "done"]).exit_code, 0);
    let pointer = fs::read_dir(store.join("inbox")).unwrap().next().unwrap().unwrap().path();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&pointer)
        .unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
    });
    let drained = inbox(&store, &["drain"]);
    release.join().unwrap();
    assert_eq!(drained.exit_code, 0, "{}", drained.stderr);
    let left: serde_json::Value =
        serde_json::from_str(&inbox(&store, &["count"]).stdout).unwrap();
    assert_eq!(left["count"], 0);
}


#[test]
fn t4_foreign_runs_and_routing_holders_time_out_naming_holder() {
    const KIND: &str = "T4_LOCK_KIND";
    const DIR: &str = "T4_LOCK_DIR";
    if let (Some(kind), Some(dir)) = (std::env::var_os(KIND), std::env::var_os(DIR)) {
        let dir = std::path::PathBuf::from(dir);
        let kind = kind.to_string_lossy();
        let receipts = dir.join("receipts");
        fs::create_dir_all(&receipts).unwrap();
        let lock_file = receipts.join(format!("{kind}.lock"));
        let f = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&lock_file)
            .unwrap();
        f.lock().unwrap();
        fs::write(
            receipts.join(format!("{kind}.holder")),
            format!(
                "pid={}\nprocess_start={}\ncall=t4-foreign-{kind}\noperation=hold-{kind}\nstarted=2026-11-19T00:00:00.000Z\n",
                std::process::id(),
                base::locks::process_start_id()
            ),
        )
        .unwrap();
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    for kind in ["runs", "routing"] {
        let t = tempfile::tempdir().unwrap();
        let store = t.path().join("store");
        fs::create_dir_all(store.join("receipts")).unwrap();
        let mut holder = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "t4_foreign_runs_and_routing_holders_time_out_naming_holder",
            ])
            .env(KIND, kind)
            .env(DIR, &store)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let marker = store.join("receipts").join(format!("{kind}.holder"));
        let wait_start = Instant::now();
        while !marker.is_file() && wait_start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(marker.is_file(), "foreign {kind} holder must start");
        let pid = holder.id().to_string();
        let started = Instant::now();
        let err = base::locks::with_test_tick(Duration::from_millis(20), || {
            if kind == "runs" {
                base::locks::lock_runs(&store, "record_run").err()
            } else {
                base::locks::lock_routing(&store, "record_routing").err()
            }
        });
        let elapsed = started.elapsed();
        drop(holder.stdin.take());
        assert!(holder.wait().unwrap().success());
        let err = err.expect("contended receipt lock must time out");
        assert_eq!(
            err.kind, "lock_timeout",
            "{kind}.lock contention must return lock_timeout naming the foreign holder: {err:?}"
        );
        for token in [
            pid.as_str(),
            "process_start=",
            &format!("t4-foreign-{kind}"),
            "operation=",
            "started=",
            "waited_ms=",
        ] {
            assert!(
                err.message.contains(token),
                "{kind}.lock timeout must include {token}: {}",
                err.message
            );
        }
        assert!(
            !err.message.contains('\n'),
            "{kind}.lock timeout message must be single-line: {:?}",
            err.message
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "{kind}.lock wait must respect scaled deadline: {elapsed:?}"
        );
        assert!(
            base::locks::child_allowed().is_ok(),
            "no lock rank may remain held after {kind}.lock timeout"
        );
        let acquired = if kind == "runs" {
            base::locks::lock_runs(&store, "after_release")
        } else {
            base::locks::lock_routing(&store, "after_release")
        };
        assert!(
            acquired.is_ok(),
            "{kind}.lock must succeed once the foreign holder exits: {:?}",
            acquired.err()
        );
    }
}

#[test]
fn t5_store_lock_same_and_foreign_process_time_out_without_patient_scope() {
    const HOLD: &str = "T5_HOLD_STORE";
    if let Some(dir) = std::env::var_os(HOLD) {
        let dir = std::path::PathBuf::from(dir);
        let _call = orch::call_scope("t5-foreign-store");
        let _lock = orch::lock_store(&dir).unwrap();
        fs::write(dir.join("ready"), "ok").unwrap();
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    for src in [
        include_str!("../src/orch/store.rs"),
        include_str!("../src/orch/store/locking.rs"),
    ] {
        assert!(
            !src.contains("PatientScope") && !src.contains("PATIENT"),
            "PatientScope must be deleted from store locking"
        );
    }
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("same-proc");
    fs::create_dir_all(&store).unwrap();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (rel_tx, rel_rx) = std::sync::mpsc::channel();
    let t1 = std::thread::spawn({
        let store = store.clone();
        move || {
            let _call = orch::call_scope("t5-same-proc");
            let _lock = orch::lock_store(&store).unwrap();
            held_tx.send(()).unwrap();
            let _ = rel_rx.recv();
        }
    });
    held_rx.recv().unwrap();
    let started = Instant::now();
    let err = base::locks::with_test_tick(Duration::from_millis(8), || {
        orch::lock_store(&store).err()
    })
    .expect("same-process store contention must fail");
    let elapsed = started.elapsed();
    let _ = rel_tx.send(());
    t1.join().unwrap();
    assert_eq!(err.kind, "lock_timeout", "same-process store timeout kind: {err:?}");
    assert!(elapsed < Duration::from_secs(2), "must honor scaled deadline: {elapsed:?}");
    for token in [
        std::process::id().to_string().as_str(),
        "process_start=",
        "t5-same-proc",
        "operation=",
        "started=",
        "waited_ms=",
    ] {
        assert!(
            err.message.contains(token),
            "store lock timeout must include {token}: {}",
            err.message
        );
    }
    assert!(!err.message.contains('\n'), "single-line timeout: {:?}", err.message);

    let foreign_store = t.path().join("foreign-proc");
    fs::create_dir_all(&foreign_store).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t5_store_lock_same_and_foreign_process_time_out_without_patient_scope",
        ])
        .env(HOLD, &foreign_store)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let wait_start = Instant::now();
    while !foreign_store.join("ready").is_file() && wait_start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(foreign_store.join("ready").is_file());
    let fpid = child.id().to_string();
    let started = Instant::now();
    let err = base::locks::with_test_tick(Duration::from_millis(8), || {
        orch::lock_store(&foreign_store).err()
    })
    .expect("foreign-process store contention must fail");
    let elapsed = started.elapsed();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert_eq!(err.kind, "lock_timeout", "foreign store timeout kind: {err:?}");
    assert!(elapsed < Duration::from_secs(2), "must honor scaled deadline: {elapsed:?}");
    for token in [
        fpid.as_str(),
        "process_start=",
        "t5-foreign-store",
        "operation=",
        "started=",
        "waited_ms=",
    ] {
        assert!(
            err.message.contains(token),
            "foreign store lock timeout must include {token}: {}",
            err.message
        );
    }
    assert!(!err.message.contains('\n'), "single-line timeout: {:?}", err.message);
}

#[test]
fn t6_holder_death_reports_holder_unknown_with_stale_pid_then_reclaims() {
    const HOLD: &str = "T6_STALE_EVENTS";
    if let Some(dir) = std::env::var_os(HOLD) {
        let dir = std::path::PathBuf::from(dir);
        let f = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(dir.join("events.lock"))
            .unwrap();
        f.lock().unwrap();
        fs::write(dir.join("events.holder"), "pid=4294967295\ncall=dead-owner\n").unwrap();
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("events-stale");
    fs::create_dir_all(&store).unwrap();
    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t6_holder_death_reports_holder_unknown_with_stale_pid_then_reclaims",
        ])
        .env(HOLD, &store)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let wait_start = Instant::now();
    while !store.join("events.holder").is_file() && wait_start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let err = base::locks::with_test_tick(Duration::from_millis(10), || {
        base::events::append_event(&store, "probe", None, None, serde_json::Value::Null).err()
    })
    .expect("events.lock contention must time out");
    assert_eq!(err.kind, "lock_timeout");
    assert!(
        err.message.contains("holder unknown") && err.message.contains("4294967295"),
        "stale/dead sidecar must report holder unknown with stale pid: {}",
        err.message
    );
    assert!(!err.message.contains('\n'), "single-line message: {:?}", err.message);
    let _ = holder.kill();
    let _ = holder.wait();
    assert!(
        base::events::append_event(&store, "after-death", None, None, serde_json::Value::Null)
            .is_ok(),
        "next acquisition must succeed after holder death"
    );

    let legacy_store = t.path().join("legacy-store");
    fs::create_dir_all(&legacy_store).unwrap();
    let live = LiveProcess::start();
    fs::write(legacy_store.join(".orch.lock"), format!("{}\n", live.pid())).unwrap();
    let err = base::locks::with_test_tick(Duration::from_millis(8), || {
        orch::lock_store(&legacy_store).err()
    })
    .expect("legacy live store lock must not be stolen");
    assert_eq!(err.kind, "lock_timeout");
    assert!(
        err.message.contains("holder unknown") && err.message.contains(&live.pid().to_string()),
        "legacy/stale lock holder must report holder unknown naming the stale PID without stealing a live lock: {}",
        err.message
    );
    assert!(legacy_store.join(".orch.lock").is_file(), "live lock must stay intact");
    drop(live);
    assert!(
        orch::lock_store(&legacy_store).is_ok(),
        "dead legacy store lock must be reclaimed once holder exits"
    );
}

#[test]
fn t10_nested_deadlines_propagate_and_clean_up_guards_on_error() {
    const HOLD: &str = "T10_HOLD_DIR";
    if let Some(dir) = std::env::var_os(HOLD) {
        let dir = std::path::PathBuf::from(dir);
        fs::create_dir_all(dir.join("receipts")).unwrap();
        let e = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(dir.join("events.lock"))
            .unwrap();
        e.lock().unwrap();
        let r = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(dir.join("receipts/runs.lock"))
            .unwrap();
        r.lock().unwrap();
        fs::write(dir.join("ready"), "ok").unwrap();
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("store");
    fs::create_dir_all(&store).unwrap();
    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t10_nested_deadlines_propagate_and_clean_up_guards_on_error",
        ])
        .env(HOLD, &store)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let wait_start = Instant::now();
    while !store.join("ready").is_file() && wait_start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    let outer = base::locks::Held::enter(
        base::locks::Rank::Store,
        Instant::now() + Duration::from_millis(150),
    )
    .unwrap();
    let nested = base::events::append_event(&store, "nested", None, None, serde_json::Value::Null)
        .err()
        .expect("nested events append must time out on outer deadline");
    let elapsed = started.elapsed();
    assert_eq!(nested.kind, "lock_timeout");
    assert!(
        elapsed < Duration::from_secs(2),
        "nested Events lock must inherit 150ms outer Store deadline instead of 10s cap: {elapsed:?}"
    );
    drop(outer);
    assert!(
        base::locks::child_allowed().is_ok(),
        "rank stack must be clean after nested timeout and outer drop"
    );

    let err = base::locks::with_test_tick(Duration::from_millis(15), || {
        orch::with_lock(&store, false, || {
            base::locks::lock_runs(&store, "nested_runs").map(|_| ())
        })
        .err()
    })
    .expect("nested runs.lock failure must propagate out of with_lock");
    assert_eq!(
        err.kind, "lock_timeout",
        "nested runs.lock inside with_lock must return lock_timeout: {err:?}"
    );
    assert!(
        !store.join(".orch.lock").exists(),
        "outer store lock file must be cleaned up after inner lock error"
    );
    assert!(
        base::locks::child_allowed().is_ok(),
        "rank stack must be completely empty after with_lock error return"
    );
    drop(holder.stdin.take());
    assert!(holder.wait().unwrap().success());
    assert!(orch::lock_store(&store).is_ok());
}


fn python_exe() -> String {
    if let Ok(p) = std::env::var("AXIOM_TEST_PYTHON") {
        return p;
    }
    let names = if cfg!(windows) { ["python", "python3"] } else { ["python3", "python"] };
    names
        .into_iter()
        .find(|p| Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success()))
        .expect("Python not found")
        .into()
}

fn write_stall_script(path: &Path, entered: &Path, proceed: &Path) {
    let script = format!(
        "import pathlib, time\npathlib.Path({:?}).write_text('in')\nfor _ in range(400):\n    if pathlib.Path({:?}).exists():\n        break\n    time.sleep(0.05)\n",
        entered.to_string_lossy(),
        proceed.to_string_lossy()
    );
    fs::write(path, script).unwrap();
}

#[test]
fn t3_slow_git_during_resumed_begin_and_accept_never_blocks_readers_or_second_accept() {
    const DEAD_OWNER: &str = "T3_DEAD_OWNER_STORE";
    const DEAD_REPO: &str = "T3_DEAD_OWNER_REPO";
    if let (Some(store), Some(repo)) = (std::env::var_os(DEAD_OWNER), std::env::var_os(DEAD_REPO)) {
        assert!(matches!(
            orch::begin_unit(Path::new(&store), "u0", "sol", Path::new(&repo), false),
            Ok(Begin::Run { .. })
        ));
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("home/orchestrate/t3");
    let fast_repo = t.path().join("fast");
    let slow_repo = t.path().join("slow");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&fast_repo).unwrap();
    fs::create_dir_all(&slow_repo).unwrap();
    for repo in [&fast_repo, &slow_repo] {
        assert!(Command::new("git").args(["init", "-q"]).current_dir(repo).status().unwrap().success());
    }
    let revision = completion_fixture::revision(&fast_repo);
    assert!(Command::new("git")
        .args(["config", "core.fsmonitor", ".git/slow-monitor"])
        .current_dir(&slow_repo)
        .status()
        .unwrap()
        .success());
    let hook = slow_repo.join(".git/slow-monitor");
    fs::write(
        &hook,
        "#!/bin/sh\nif mkdir .git/entered 2>/dev/null; then while ! test -f .git/proceed; do sleep .05; done; fi\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(orch::run(&store, &["init".into()], false, false).exit_code, 0);
    let accept_entered = t.path().join("accept.entered");
    let accept_proceed = t.path().join("accept.proceed");
    let accept_script = t.path().join("accept_stall.py");
    write_stall_script(&accept_script, &accept_entered, &accept_proceed);
    let accept_cmd = format!(
        "\"{}\" \"{}\"",
        python_exe().replace('\\', "/"),
        accept_script.to_string_lossy().replace('\\', "/")
    );
    fs::write(
        store.join("modules.md"),
        format!(
            "## m0\nPURPOSE p\nPATHS a.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `{accept_cmd}`\n\n## m1\nPURPOSE p\nPATHS b.txt c.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `echo ok`\n"
        ),
    )
    .unwrap();
    let b0 = store.join("u0.brief");
    let b1 = store.join("u1.brief");
    let b2 = store.join("u2.brief");
    fs::write(&b0, "GOAL g\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    fs::write(&b1, "GOAL g\nSCOPE b.txt\nVERIFY echo ok\n").unwrap();
    fs::write(&b2, "GOAL g\nSCOPE c.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!(
            "{HEADER}u0\tm0\tpending\t\t\t\t{}\nu1\tm1\tpending\t\t\t\t{}\nu2\tm1\tpending\t\t\t\t{}\n",
            b0.display(),
            b1.display(),
            b2.display()
        ),
    )
    .unwrap();

    // Dead owner claims u0 and exits.
    assert!(Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t3_slow_git_during_resumed_begin_and_accept_never_blocks_readers_or_second_accept",
        ])
        .env(DEAD_OWNER, &store)
        .env(DEAD_REPO, &fast_repo)
        .status()
        .unwrap()
        .success());

    // Part A: slow git during resumed begin.
    let (res_tx, res_rx) = std::sync::mpsc::channel();
    std::thread::spawn({
        let store = store.clone();
        let slow_repo = slow_repo.clone();
        move || {
            let _ = res_tx.send(orch::begin_unit(&store, "u0", "sol", &slow_repo, false));
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !slow_repo.join(".git/entered").exists() {
        assert!(Instant::now() < deadline, "resumed begin did not enter slow git");
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    assert!(!store.join(".orch.lock").exists(), "store lock must be free during resumed git");
    assert_eq!(orch::run(&store, &["status".into()], false, false).exit_code, 0);
    let _ = orch::ready_units(&store).unwrap();
    let _ = orch::waiting_units(&store).unwrap();
    let Begin::Run { attempt_id: u1_id, .. } =
        orch::begin_unit(&store, "u1", "sol", &fast_repo, false).unwrap()
    else {
        panic!("expected disjoint begin")
    };
    let readers_elapsed = started.elapsed();
    fs::write(slow_repo.join(".git/proceed"), "go").unwrap();
    let Begin::Run { attempt_id: u0_id, .. } = res_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("resumed begin must finish")
        .expect("resumed begin must succeed")
    else {
        panic!("expected resumed run")
    };
    orch::release_claim(&store, "u1", &u1_id).unwrap();
    assert!(
        readers_elapsed < Duration::from_secs(2),
        "readers and disjoint begin must finish within 2s during resumed git: {readers_elapsed:?}"
    );

    // Build u0 so ACCEPT is ready for m0.
    let finished = orch::finish_unit(
        &store,
        "u0",
        &u0_id,
        &fast_repo,
        "sol",
        "fake",
        &serde_json::json!({"status":"completed"}),
    )
    .unwrap();
    assert_eq!(finished.state, "built");
    let tree = orch::snapshot(&fast_repo, &["a.txt".into()]);
    completion_fixture::quality_receipt(&store, "u0", &u0_id, &revision, &tree);

    // Part B: slow ACCEPT + immediate accept_running single-flight.
    let (acc_tx, acc_rx) = std::sync::mpsc::channel();
    std::thread::spawn({
        let store = store.clone();
        let fast_repo = fast_repo.clone();
        move || {
            let _ = acc_tx.send(orch::accept_if_ready(&store, "u0", &fast_repo));
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !accept_entered.is_file() {
        assert!(Instant::now() < deadline, "ACCEPT did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    assert_eq!(orch::run(&store, &["status".into()], false, false).exit_code, 0);
    let _ = orch::ready_units(&store).unwrap();
    let _ = orch::waiting_units(&store).unwrap();
    let Begin::Run { attempt_id: u2_id, .. } =
        orch::begin_unit(&store, "u2", "sol", &fast_repo, false).unwrap()
    else {
        panic!("expected disjoint begin during ACCEPT")
    };
    let (second_tx, second_rx) = std::sync::mpsc::channel();
    std::thread::spawn({
        let store = store.clone();
        let fast_repo = fast_repo.clone();
        move || {
            let _ = second_tx.send(orch::accept_if_ready(&store, "u0", &fast_repo));
        }
    });
    let second = second_rx.recv_timeout(Duration::from_secs(2));
    let readers_elapsed = started.elapsed();
    fs::write(&accept_proceed, "go").unwrap();
    let first = acc_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("first ACCEPT must finish")
        .expect("first ACCEPT must succeed");
    orch::release_claim(&store, "u2", &u2_id).unwrap();
    assert!(
        readers_elapsed < Duration::from_secs(2),
        "readers and disjoint begin must finish within 2s during ACCEPT: {readers_elapsed:?}"
    );
    assert!(
        matches!(second, Ok(Ok(orch::AutoAccept::Skipped { ref reason, ref detail })) if reason == "accept_running" && detail.contains("u0") && detail.contains(&std::process::id().to_string())),
        "second concurrent accept_if_ready must return Skipped(accept_running) immediately without waiting: {second:?}"
    );
    assert!(matches!(first, orch::AutoAccept::Ran { exit_code: 0, .. }), "{first:?}");
}

#[test]
fn t7_fence_changes_overlapping_begins_and_disjoint_wishes() {
    let t = tempfile::tempdir().unwrap();
    let project = t.path().join("home/orchestrate/demo");
    let store = project.join("w-1794742052141-a1b2c3");
    let store_b = project.join("w-1794742052141-d4e5f6");
    let repo = t.path().join("repo");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(store_b.join("reports")).unwrap();
    fs::create_dir_all(store_b.join("inbox")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());

    // Part A: lease replaced while finish_unit is in unlocked VERIFY must not overwrite successor files.
    let v_entered = t.path().join("v.entered");
    let v_proceed = t.path().join("v.proceed");
    let v_script = t.path().join("v_stall.py");
    write_stall_script(&v_script, &v_entered, &v_proceed);
    let verify_cmd = format!("\"{}\" \"{}\"", python_exe(), v_script.display());
    let brief = store.join("u1.brief");
    fs::write(&brief, format!("GOAL g\nSCOPE a.txt\nVERIFY {verify_cmd}\n")).unwrap();
    let brief2 = store.join("u2.brief");
    fs::write(&brief2, "GOAL g\nSCOPE b.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("{HEADER}u1\tm\tpending\t\t\t\t{}\nu2\tm\tpending\t\t\t\t{}\n", brief.display(), brief2.display()),
    )
    .unwrap();
    let Begin::Run { attempt_id, .. } = orch::begin_unit(&store, "u1", "sol", &repo, false).unwrap() else {
        panic!("expected run")
    };
    let (fin_tx, fin_rx) = std::sync::mpsc::channel();
    std::thread::spawn({
        let store = store.clone();
        let repo = repo.clone();
        let attempt_id = attempt_id.clone();
        move || {
            let _ = fin_tx.send(orch::finish_unit(
                &store,
                "u1",
                &attempt_id,
                &repo,
                "sol",
                "fake",
                &serde_json::json!({"status":"completed","final_message":"stale-worker"}),
            ));
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !v_entered.is_file() {
        let ended = fin_rx.try_recv()
            .map(|result| result.map(|finished| (finished.state, finished.verify_exit)));
        assert!(
            matches!(ended, Err(std::sync::mpsc::TryRecvError::Empty)) && Instant::now() < deadline,
            "finish_unit did not reach VERIFY: {ended:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let replaced_claims = fs::read_to_string(store.join("claims.tsv"))
        .unwrap()
        .replace(&attempt_id, "2-successor");
    fs::write(store.join("claims.tsv"), &replaced_claims).unwrap();
    fs::write(store.join("reports/u1.verify.txt"), "successor-verify").unwrap();
    fs::write(store.join("reports/u1.md"), "successor-report").unwrap();
    fs::write(&v_proceed, "go").unwrap();
    let fin_err = fin_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("finish_unit must return")
        .err()
        .expect("stale finish must fail with conflict");
    assert_eq!(fin_err.kind, "conflict", "{fin_err:?}");
    assert_eq!(
        fs::read_to_string(store.join("reports/u1.verify.txt")).unwrap(),
        "successor-verify",
        "stale finish must not overwrite successor's verify output or report"
    );
    assert_eq!(
        fs::read_to_string(store.join("reports/u1.md")).unwrap(),
        "successor-report",
        "stale finish must not overwrite successor's verify output or report"
    );
    assert_eq!(fs::read_to_string(store.join("claims.tsv")).unwrap(), replaced_claims);

    // Part B: overlapping begins produce exactly one owner.
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let outcomes: Vec<_> = std::thread::scope(|s| {
        (0..8)
            .map(|_| {
                let barrier = barrier.clone();
                let store = &store;
                let repo = &repo;
                s.spawn(move || {
                    barrier.wait();
                    orch::begin_unit(store, "u2", "sol", repo, false)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    let winners: Vec<_> = outcomes
        .into_iter()
        .filter_map(|r| match r {
            Ok(Begin::Run { attempt_id, .. }) => Some(attempt_id),
            _ => None,
        })
        .collect();
    assert_eq!(winners.len(), 1, "overlapping begins must produce one owner: {winners:?}");
    orch::release_claim(&store, "u2", &winners[0]).unwrap();

    // Part C: disjoint wishes proceed independently while wish A holds its store lock on another thread.
    let brief_b = store_b.join("wb.brief");
    fs::write(&brief_b, "GOAL g\nSCOPE wb.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store_b.join("units.tsv"),
        format!("{HEADER}wb\tm\tpending\t\t\t\t{}\n", brief_b.display()),
    )
    .unwrap();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (rel_tx, rel_rx) = std::sync::mpsc::channel();
    let holder_a = std::thread::spawn({
        let store = store.clone();
        move || {
            let _hold_a = orch::lock_store(&store).unwrap();
            held_tx.send(()).unwrap();
            let _ = rel_rx.recv();
        }
    });
    held_rx.recv().unwrap();
    let started = Instant::now();
    let Begin::Run { attempt_id: wb_id, .. } =
        orch::begin_unit(&store_b, "wb", "sol", &repo, false).unwrap()
    else {
        panic!("disjoint wish must begin")
    };
    assert!(started.elapsed() < Duration::from_secs(2));
    orch::release_claim(&store_b, "wb", &wb_id).unwrap();
    let _ = rel_tx.send(());
    holder_a.join().unwrap();
}

#[test]
fn t8_crash_at_begin_and_release_points_reclaims_and_replays_once() {
    const MODE: &str = "T8_CRASH_MODE";
    const STORE_ENV: &str = "T8_CRASH_STORE";
    const REPO_ENV: &str = "T8_CRASH_REPO";
    if let (Some(mode), Some(store), Some(repo)) = (
        std::env::var_os(MODE),
        std::env::var_os(STORE_ENV),
        std::env::var_os(REPO_ENV),
    ) {
        let store = std::path::PathBuf::from(store);
        let repo = std::path::PathBuf::from(repo);
        match mode.to_string_lossy().as_ref() {
            "reserve" => {
                let _ = orch::begin_unit(&store, "u0", "sol", &repo, false);
                return;
            }
            "commit" => {
                let Begin::Run { .. } = orch::begin_unit(&store, "u1", "sol", &repo, false).unwrap() else {
                    panic!()
                };
                std::process::exit(99);
            }
            _ => return,
        }
    }
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("home/orchestrate/t8");
    let fast_repo = t.path().join("fast");
    let slow_repo = t.path().join("slow");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&fast_repo).unwrap();
    fs::create_dir_all(&slow_repo).unwrap();
    for repo in [&fast_repo, &slow_repo] {
        assert!(Command::new("git").args(["init", "-q"]).current_dir(repo).status().unwrap().success());
    }
    assert!(Command::new("git")
        .args(["config", "core.fsmonitor", ".git/slow-monitor"])
        .current_dir(&slow_repo)
        .status()
        .unwrap()
        .success());
    let hook = slow_repo.join(".git/slow-monitor");
    fs::write(
        &hook,
        "#!/bin/sh\nif mkdir .git/entered 2>/dev/null; then sleep 30; fi\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(
        store.join("modules.md"),
        "## m0\nPURPOSE p\nPATHS a.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `echo ok`\n\n## m1\nPURPOSE p\nPATHS b.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    let b0 = store.join("u0.brief");
    let b1 = store.join("u1.brief");
    fs::write(&b0, "GOAL g\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    fs::write(&b1, "GOAL g\nSCOPE b.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("{HEADER}u0\tm0\tpending\t\t\t\t{}\nu1\tm1\tpending\t\t\t\t{}\n", b0.display(), b1.display()),
    )
    .unwrap();

    // Crash point 1: killed mid-begin after phase (a) reservation, before checkpoint exists.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t8_crash_at_begin_and_release_points_reclaims_and_replays_once",
        ])
        .env(MODE, "reserve")
        .env(STORE_ENV, &store)
        .env(REPO_ENV, &slow_repo)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !slow_repo.join(".git/entered").exists() {
        assert!(Instant::now() < deadline, "reserve child did not stall in git");
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        fs::read_to_string(store.join("claims.tsv")).unwrap().contains("-reserve-"),
        "phase (a) reservation must exist on disk before crash"
    );
    assert!(!store.join("checkpoints/u0.json").exists());
    let Begin::Run { attempt_id: u0_id, .. } =
        orch::begin_unit(&store, "u0", "sol", &fast_repo, false).expect("new process must reclaim dead reservation")
    else {
        panic!()
    };
    orch::release_claim(&store, "u0", &u0_id).unwrap();

    // Crash point 2: crashed after phase (c) commit (claim + checkpoint exist).
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "t8_crash_at_begin_and_release_points_reclaims_and_replays_once",
        ])
        .env(MODE, "commit")
        .env(STORE_ENV, &store)
        .env(REPO_ENV, &fast_repo)
        .status()
        .unwrap();
    assert!(!status.success());
    let Begin::Run { attempt_id: u1_id, .. } =
        orch::begin_unit(&store, "u1", "sol", &fast_repo, false).expect("new process must resume committed checkpoint")
    else {
        panic!()
    };

    // Crash point 3: crash during release after claims.tsv removed row, before MODULE_VERIFIED event.
    fs::write(
        store.join("reports/u1.evidence.tsv"),
        format!("{EVIDENCE}run\tgpt-6.1-terra\t0\t\t1\nverify\techo ok\t0\ttree:t8\t2\naccept\techo ok\t0\ttree:t8\t3\nreview\tchronos:reviewer\t0\ttree:t8\t4\n"),
    )
    .unwrap();
    let cp_path = store.join("checkpoints/u1.json");
    let mut cp: serde_json::Value = serde_json::from_slice(&fs::read(&cp_path).unwrap()).unwrap();
    cp["stage"] = serde_json::json!("releasing");
    cp["release_module"] = serde_json::json!("m1");
    fs::write(&cp_path, serde_json::to_vec(&cp).unwrap()).unwrap();
    fs::write(store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\n").unwrap();
    let replayed = orch::reconcile_releases(&store);
    assert_eq!(
        replayed.ok(),
        Some(1),
        "reconcile_releases must replay crashed releasing checkpoint exactly once"
    );
    assert!(!cp_path.exists(), "reconciled releasing checkpoint must be deleted");
    assert_eq!(orch::reconcile_releases(&store).unwrap(), 0);
    let events = orch::events::read_events(&store, 0).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == orch::events::MODULE_VERIFIED && e.module.as_deref() == Some("m1") && e.data["attempt"] == u1_id)
            .count(),
        1,
        "reconciliation must emit MODULE_VERIFIED exactly once"
    );
}

#[test]
fn finish_unit_surfaces_lock_timeout_on_release() {
    const HOLD: &str = "FIN_RELEASE_EVENTS_HOLD";
    if let Some(dir) = std::env::var_os(HOLD) {
        let dir = std::path::PathBuf::from(dir);
        let f = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(dir.join("events.lock"))
            .unwrap();
        f.lock().unwrap();
        fs::write(dir.join("events.holder"), format!("pid={}\nprocess_start={}\ncall=fin-hold\nstarted=2026-11-19T00:00:00.000Z\n", std::process::id(), base::locks::process_start_id())).unwrap();
        let _ = std::io::stdin().read_line(&mut String::new());
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = t.path().join("home/orchestrate/fin-rel");
    let repo = t.path().join("repo");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
    fs::write(
        store.join("modules.md"),
        "## m\nPURPOSE p\nPATHS a.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    let brief = store.join("u.brief");
    fs::write(&brief, "GOAL g\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("units.tsv"), format!("{HEADER}u\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    let Begin::Run { attempt_id, .. } = orch::begin_unit(&store, "u", "sol", &repo, false).unwrap() else {
        panic!()
    };
    let tree = orch::snapshot(&repo, &["a.txt".into()]);
    fs::write(
        store.join("reports/u.evidence.tsv"),
        format!("{EVIDENCE}run\tfake\t0\t\t1\nverify\techo ok\t0\t{tree}\t2\naccept\techo ok\t0\t{tree}\t3\nreview\tclaude\t0\t{tree}\t4\n"),
    )
    .unwrap();
    fs::write(store.join("reports/u.verify.txt"), "ok\n").unwrap();

    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "finish_unit_surfaces_lock_timeout_on_release"])
        .env(HOLD, &store)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let wait_start = Instant::now();
    while !store.join("events.holder").is_file() && wait_start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let res = base::locks::with_test_tick(Duration::from_millis(15), || {
        orch::finish_unit(
            &store,
            "u",
            &attempt_id,
            &repo,
            "sol",
            "fake",
            &serde_json::json!({"status":"completed"}),
        )
    });
    drop(holder.stdin.take());
    assert!(holder.wait().unwrap().success());
    assert!(
        matches!(res, Err(ref e) if e.kind == "lock_timeout"),
        "finish_unit must surface lock_timeout from release instead of swallowing it in Drop: {:?}",
        res.err()
    );
    assert!(
        fs::read_to_string(store.join("claims.tsv")).unwrap().contains(&attempt_id),
        "claim must remain on disk when release times out"
    );
    orch::release_claim(&store, "u", &attempt_id).unwrap();
}
