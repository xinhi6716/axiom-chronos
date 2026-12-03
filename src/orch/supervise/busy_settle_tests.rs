use super::*;
use std::{fs::OpenOptions, sync::atomic::AtomicUsize};

struct Settles {
    busy_first: usize,
    calls: AtomicUsize,
    watch_ticks: Option<AtomicUsize>,
}

impl Neighbours for Settles {
    fn ready_units(&self, _: &Path, _: usize) -> Res<Vec<String>> {
        Ok(Vec::new())
    }
    fn brief(&self, _: &Path, unit: &str) -> Res<String> {
        unreachable!("no unit {unit} is launched")
    }
    fn check_brief(&self, _: &Path, _: &str, _: &str) -> Res<()> {
        unreachable!("no brief is checked")
    }
    fn writer_for(&self, _: &Path, _: &Path, _: &str) -> Res<Writer> {
        unreachable!("no writer is prepared")
    }
    fn release_writer(&self, _: &Path, _: &Path, _: &str) -> Res<()> {
        Ok(())
    }
    fn accept(&self, _: &Path, _: &Path, _: &str) -> Res<Value> {
        unreachable!("no unit is accepted")
    }
    fn open(&self, store: &Path, a: &AttemptOpen) -> Res<()> {
        orch::attempts::open(store, a)
    }
    fn settle(&self, store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
        if self.calls.fetch_add(1, Ordering::SeqCst) < self.busy_first {
            return Err(Failure::new("lock_timeout", "lock=attempts.lock operation=settle holder: test"));
        }
        orch::attempts::settle(store, attempt, end, u)
    }
    fn tick(&self, store: &Path) -> Res<Vec<Value>> {
        if let Some(ticks) = &self.watch_ticks {
            if ticks.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(Failure::new("lock_timeout", "lock=events.lock operation=watch holder: fixture"));
            }
            state::set_stopped(store, true)?;
        }
        Ok(Vec::new())
    }
}

fn store() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("home/orchestrate/demo");
    let repo = temp.path().join("repo");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    (temp, store, repo)
}

fn open_receipt(store: &Path, unit: &str, attempt: &str) {
    orch::attempts::open(store, &AttemptOpen {
        unit: Some(unit.into()), attempt_id: attempt.into(), stage: "codex".into(), role: "worker".into(),
        model: "unknown".into(), effort: "unknown".into(), reason: "busy settle".into(), claimed_ms: 1,
    }).unwrap();
}

fn settled(store: &Path, attempt: &str) -> bool {
    std::fs::read_to_string(store.join("receipts/attempts.jsonl")).unwrap_or_default().lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|row| row.to_string().contains(attempt) && row["end"].is_string())
}

#[test]
fn a_worker_settle_that_finds_attempts_lock_busy_settles_once_it_is_free() {
    let (_temp, store, repo) = store();
    let owner = process::Owner::current().unwrap();
    let lease = state::claim(&store, "u0", &owner, now_ms(&store).unwrap()).unwrap().unwrap();
    open_receipt(&store, "u0", &lease.attempt_id);
    let n = Settles { busy_first: 1, calls: AtomicUsize::new(0), watch_ticks: None };

    let result = settle(&store, &repo, &n, "u0", &lease, Stage::Claimed, true, &Usage::default(), false,
        Err(Failure::new("interrupted", "supervisor held or stopped")));

    assert!(result.is_ok(), "a busy attempts.lock must delay the settle, not fail the unit: {result:?}");
    assert_eq!(n.calls.load(Ordering::SeqCst), 2, "the busy settle must be retried");
    assert!(settled(&store, &lease.attempt_id), "the receipt must be settled once the lock is free");
    assert_eq!(state::load(&store).unwrap().entries["u0"].stage, Stage::Held);
}

#[test]
fn the_supervisor_keeps_running_while_attempts_lock_is_held_across_a_settle() {
    let (_temp, store, repo) = store();
    let owner = process::Owner::current().unwrap();
    let lease = state::claim(&store, "u0", &owner, now_ms(&store).unwrap()).unwrap().unwrap();
    open_receipt(&store, "u0", &lease.attempt_id);
    let mut journal = state::load(&store).unwrap();
    let entry = journal.entries.get_mut("u0").unwrap();
    entry.stage = Stage::Worker;
    entry.turn_started = Some(true);
    entry.receipt_open = true;
    entry.lease.expires_ms = 0;
    state::write(&store.join("supervise-steps.json"), &journal).unwrap();
    let held = OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(store.join("receipts/attempts.lock")).unwrap();
    held.try_lock().unwrap();
    let n = Settles { busy_first: 0, calls: AtomicUsize::new(0), watch_ticks: None };

    thread::scope(|scope| {
        let mut supervisor = Some(scope.spawn(|| super::super::run_with(&store, &repo, &n)));
        let finished = |s: &Option<thread::ScopedJoinHandle<'_, Res<()>>>| s.as_ref().is_some_and(|s| s.is_finished());
        let busy_until = Instant::now() + Duration::from_secs(7);
        while n.calls.load(Ordering::SeqCst) < 2 && Instant::now() < busy_until && !finished(&supervisor) {
            thread::sleep(Duration::from_millis(50));
        }
        held.unlock().unwrap();
        let early = supervisor.take_if(|s| s.is_finished()).map(|s| s.join().unwrap());
        assert!(early.is_none(), "a settle that waited out attempts.lock must not stop the supervisor: {early:?}");
        let deadline = Instant::now() + Duration::from_secs(30);
        while !settled(&store, &lease.attempt_id) && Instant::now() < deadline && !finished(&supervisor) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(settled(&store, &lease.attempt_id), "the deferred settle must land once attempts.lock is free");
        state::set_stopped(&store, true).unwrap();
        let stopped = supervisor.unwrap().join().unwrap();
        assert!(stopped.is_ok(), "the supervisor must stop cleanly after the deferred settle: {stopped:?}");
    });
}

#[test]
fn an_events_lock_timeout_leaves_the_next_supervisor_tick_running() {
    let (_temp, store, repo) = store();
    let n = Settles { busy_first: 0, calls: AtomicUsize::new(0), watch_ticks: Some(AtomicUsize::new(0)) };
    let result = super::super::run_with(&store, &repo, &n);
    assert!(result.is_ok(), "a contended watch must leave the supervisor running: {result:?}");
    assert_eq!(n.watch_ticks.unwrap().load(Ordering::SeqCst), 2);
    let log = std::fs::read_to_string(store.join("supervise.log")).unwrap();
    assert!(log.contains("lock=events.lock operation=watch holder: fixture"), "{log}");
}
