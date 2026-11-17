#[path = "common/race.rs"]
mod race;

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
        wait_for(&slow.join(".git/entered"));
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
        assert!(matches!(ended, Ok(Ok(()))), "{ended:?}");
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
        assert!(matches!(begun, Ok(Begin::Run { .. })), "{:?}", begun.err());
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let store = empty_store(t.path());
    let repo = t.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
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
    let store = empty_store(root);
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
    let store = empty_store(t.path());
    fs::write(
        store.join("units.tsv"),
        format!("{HEADER}u\tm\tverified\t\t\t\t\n"),
    )
    .unwrap();
    fs::write(
        store.join("reports/_full.evidence.tsv"),
        format!("{EVIDENCE}full\ttest\t0\t\t9999\n"),
    )
    .unwrap();
    assert!(orch::done_gate(&store, true).is_ok());
    fs::write(
        store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\nu\t2-running\tf.txt\t2026-01-01T00:00:00Z\n",
    )
    .unwrap();
    let refused = orch::done_gate(&store, true).unwrap_err();
    assert_eq!(refused.kind, "not_done");
    assert!(refused.message.contains('u'), "{}", refused.message);
    fs::write(store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\n").unwrap();
    assert!(orch::done_gate(&store, true).is_ok());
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
