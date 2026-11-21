mod common;
use axiom::{
    base::{Failure, Res},
    routines::{
        self,
        runner::status,
        store::{Outcome, Store},
        LaunchRequest, Routine, Schedule, WishLauncher,
    },
    seams::{ApprovalRequest, Decision, FakeApproval, FakeClock, PersonApproval},
    service::{
        self,
        client::Client,
        login,
        scheduler::{retry_routine, EnabledRoutineApproval, SchedulerConfig},
        server::{Server, ServerOptions},
        tray, StartRequest,
    },
    session,
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

fn temporary_home() -> tempfile::TempDir {
    axiom::compose_routines();
    common::temp()
}

fn routine(enabled: bool) -> Routine {
    Routine {
        id: "test".into(),
        project_dir: ".".into(),
        wish: "Fix the test fixture".into(),
        enabled,
        schedule: Some(Schedule {
            every_minutes: 1,
            start_ms: 1_000,
        }),
        triggers: vec![],
    }
}
fn options(home: &Path, login_launch: bool) -> ServerOptions {
    let cfg_home = home.to_path_buf();
    let calls = Arc::new(Mutex::new(vec![]));
    ServerOptions {
        home: home.to_path_buf(),
        config: Arc::new(move || {
            session::Config::with_home(cfg_home.clone())
        }),
        tray: Box::new(tray::Recording::new(calls.clone())),
        desktop: Box::new(tray::Recording::new(calls.clone())),
        login: Box::new(login::Recording::new(calls)),
        login_launch,
    }
}
fn config(
    clock: Arc<FakeClock>,
    launcher: Arc<dyn WishLauncher>,
    approval: Arc<dyn PersonApproval>,
) -> SchedulerConfig {
    SchedulerConfig {
        clock,
        launcher: Some(launcher),
        approval,
        interval: Duration::from_millis(25),
    }
}
fn until(mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !test() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn finish(s: service::RunningService) {
    s.quit(true).unwrap();
    assert_eq!(s.wait(), 0);
}

#[test]
fn schedule_and_restart_launch_once() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    store.put(&routine(true)).unwrap();
    let clock = Arc::new(FakeClock::new(999));
    let launcher = Arc::new(routines::FakeLauncher::new());
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(
            clock.clone(),
            launcher.clone(),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(120));
    assert!(launcher.launched().is_empty());
    clock.set(1_000);
    until(|| launcher.launched().len() == 1);
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!(launcher.launched().len(), 1);
    finish(s);
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(clock, launcher.clone(), Arc::new(FakeApproval::approving())),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(120));
    finish(s);
    assert_eq!(launcher.launched().len(), 1);
}
#[test]
fn disabled_and_denied_do_not_launch() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    store.put(&routine(false)).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let launcher = Arc::new(routines::FakeLauncher::new());
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(clock, launcher.clone(), Arc::new(FakeApproval::denying())),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(120));
    assert!(store.state().unwrap().log.is_empty());
    assert!(launcher.launched().is_empty());
    store.put(&routine(true)).unwrap();
    until(|| !store.state().unwrap().log.is_empty());
    finish(s);
    assert_eq!(store.state().unwrap().log[0].outcome, Outcome::Denied);
    assert!(launcher.launched().is_empty());
}
#[test]
fn enabled_approval_checks_current_store_and_request() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    store.put(&routine(true)).unwrap();
    let approval = EnabledRoutineApproval::new(temp.path());
    let mut req = ApprovalRequest {
        subject: "routine:test".into(),
        action: "launch_wish".into(),
        summary: String::new(),
        digest: String::new(),
    };
    assert_eq!(approval.decide(&req), Decision::Approved);
    store.put(&routine(false)).unwrap();
    assert_eq!(approval.decide(&req), Decision::Denied);
    req.subject = "routine:unknown".into();
    assert_eq!(approval.decide(&req), Decision::Denied);
    req.subject = "routine:test".into();
    req.action = "other".into();
    assert_eq!(approval.decide(&req), Decision::Denied);
    std::fs::write(temp.path().join("routines/routines.json"), b"invalid").unwrap();
    req.action = "launch_wish".into();
    assert_eq!(approval.decide(&req), Decision::Denied);
}
struct Fail;
impl WishLauncher for Fail {
    fn launch(&self, _: &LaunchRequest) -> Res<String> {
        Err(Failure::new("test", "launch failed"))
    }
}
#[test]
fn failed_launch_is_logged() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    store.put(&routine(true)).unwrap();
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(
            Arc::new(FakeClock::new(1_000)),
            Arc::new(Fail),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    until(|| !store.state().unwrap().log.is_empty());
    finish(s);
    assert!(
        matches!(&store.state().unwrap().log[0].outcome, Outcome::Failed { message } if message.contains("launch failed"))
    );
}

#[test]
fn retry_launches_a_failed_slot_exactly_once() {
    struct ClaimCheckingApproval {
        store: Store,
        approval: Arc<FakeApproval>,
    }
    impl PersonApproval for ClaimCheckingApproval {
        fn decide(&self, request: &ApprovalRequest) -> Decision {
            let state = self.store.state().unwrap();
            assert_eq!(
                serde_json::to_value(&state).unwrap()["retried"],
                serde_json::json!(["test/0"]),
                "retry must persist its claim before approval and launch"
            );
            assert_eq!(state.log.len(), 1, "the retry has not launched yet");
            self.approval.decide(request)
        }
    }

    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let r = routine(true);
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let approval = Arc::new(FakeApproval::approving());
    let failed = routines::runner::tick(&store, &*clock, &[], &Fail, &*approval).unwrap();
    assert_eq!(failed.len(), 1);
    assert!(
        matches!(&failed[0].outcome, Outcome::Failed { message } if message.contains("launch failed"))
    );
    let due_before_retry = store.state().unwrap().last_due_ms;
    drop(store);

    clock.set(2_000);
    let launcher = Arc::new(routines::FakeLauncher::new());
    let retry_approval = Arc::new(FakeApproval::approving());
    let cfg = config(
        clock.clone(),
        launcher.clone(),
        Arc::new(ClaimCheckingApproval {
            store: Store::open(temp.path()).unwrap(),
            approval: retry_approval.clone(),
        }),
    );
    let result = retry_routine(temp.path(), &cfg, &r.id);
    assert!(
        result.is_ok(),
        "a failed slot must be retryable: {result:?}"
    );
    let record = result.unwrap();
    assert_eq!(record.routine, r.id);
    assert_eq!(record.cause, failed[0].cause);
    assert_eq!(record.at_ms, 2_000);
    assert_eq!(
        record.outcome,
        Outcome::Launched {
            id: "fake-1".into()
        }
    );
    let requests = launcher.launched();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].routine, r.id);
    assert_eq!(requests[0].project_dir, r.project_dir);
    assert_eq!(requests[0].wish, r.wish);
    assert_eq!(requests[0].cause, failed[0].cause);
    let asked = retry_approval.asked();
    assert_eq!(
        asked.len(),
        1,
        "retry must use the configured approval path"
    );
    assert_eq!(asked[0].subject, "routine:test");
    assert_eq!(asked[0].action, "launch_wish");
    assert_eq!(asked[0].summary, requests[0].wish);
    assert_eq!(
        asked[0].digest,
        axiom::seams::sha256_hex(&serde_json::to_vec(&requests[0]).unwrap())
    );

    let reopened = Store::open(temp.path()).unwrap();
    let state = reopened.state().unwrap();
    assert_eq!(state.log, vec![failed[0].clone(), record]);
    assert_eq!(
        state.last_due_ms, due_before_retry,
        "a manual retry must not consume a different schedule slot"
    );
    let persisted = serde_json::to_value(&state).unwrap();
    assert_eq!(persisted["retried"], serde_json::json!(["test/0"]));
    drop(reopened);

    let second = retry_routine(temp.path(), &cfg, &r.id);
    assert_eq!(second.unwrap_err().kind, "already_retried");
    let reopened = Store::open(temp.path()).unwrap();
    assert_eq!(reopened.state().unwrap(), state);
    assert!(
        routines::runner::tick(&reopened, &*clock, &[], &*launcher, &*retry_approval,)
            .unwrap()
            .is_empty(),
        "the original due slot must remain claimed after reopening"
    );
    assert_eq!(launcher.launched().len(), 1);
    assert_eq!(retry_approval.asked().len(), 1);
}

#[test]
fn retry_refuses_when_nothing_failed() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let r = routine(true);
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let approval = FakeApproval::approving();
    let failed = routines::runner::tick(&store, &*clock, &[], &Fail, &approval).unwrap();
    assert_eq!(failed.len(), 1);
    assert!(matches!(failed[0].outcome, Outcome::Failed { .. }));
    clock.set(61_000);
    let launched = routines::runner::tick(
        &store,
        &*clock,
        &[],
        &routines::FakeLauncher::new(),
        &approval,
    )
    .unwrap();
    assert_eq!(launched.len(), 1);
    assert!(matches!(launched[0].outcome, Outcome::Launched { .. }));
    let mut no_history = routine(true);
    no_history.id = "no-history".into();
    store.put(&no_history).unwrap();
    let before = store.state().unwrap();

    let launcher = Arc::new(routines::FakeLauncher::new());
    let retry_approval = Arc::new(FakeApproval::approving());
    let cfg = config(clock, launcher.clone(), retry_approval.clone());
    for (id, expected_kind) in [
        (r.id.as_str(), "nothing_to_retry"),
        ("unknown", "not_found"),
        (no_history.id.as_str(), "nothing_to_retry"),
    ] {
        let result = retry_routine(temp.path(), &cfg, id);
        assert!(result.is_err(), "retry must refuse {id}: {result:?}");
        assert_eq!(result.unwrap_err().kind, expected_kind, "routine: {id}");
        assert!(launcher.launched().is_empty(), "routine: {id}");
        assert!(retry_approval.asked().is_empty(), "routine: {id}");
        assert_eq!(
            Store::open(temp.path()).unwrap().state().unwrap(),
            before,
            "a refused retry must leave state unchanged: {id}"
        );
    }
}

#[test]
fn retry_of_a_disabled_routine_is_denied_and_recorded() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let mut r = routine(true);
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let failed =
        routines::runner::tick(&store, &*clock, &[], &Fail, &FakeApproval::approving()).unwrap();
    assert_eq!(failed.len(), 1);
    assert!(matches!(failed[0].outcome, Outcome::Failed { .. }));
    r.enabled = false;
    store.put(&r).unwrap();
    let before_retry = store.state().unwrap();
    clock.set(2_000);
    let launcher = Arc::new(routines::FakeLauncher::new());
    let cfg = config(
        clock.clone(),
        launcher.clone(),
        Arc::new(FakeApproval::approving()),
    );
    let result = retry_routine(temp.path(), &cfg, &r.id);
    assert!(
        result.is_ok(),
        "a disabled retry must record a denial: {result:?}"
    );
    let record = result.unwrap();
    assert_eq!(record.routine, r.id);
    assert_eq!(record.cause, failed[0].cause);
    assert_eq!(record.at_ms, 2_000);
    assert_eq!(record.outcome, Outcome::Denied);
    assert!(launcher.launched().is_empty());
    let reopened = Store::open(temp.path()).unwrap();
    let state = reopened.state().unwrap();
    assert_eq!(state.log, vec![failed[0].clone(), record.clone()]);
    assert_eq!(state.last_due_ms, before_retry.last_due_ms);
    assert_eq!(state.seen, before_retry.seen);
    assert_eq!(
        serde_json::to_value(&state).unwrap()["retried"],
        serde_json::json!(["test/0"])
    );

    let statuses = status(&reopened, &*clock).unwrap();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].routine, r.id);
    assert_eq!(statuses[0].next_run_ms, None);
    assert_eq!(statuses[0].last_run_ms, Some(record.at_ms));
    assert_eq!(statuses[0].last_outcome.as_deref(), Some("denied"));
    assert!(statuses[0]
        .last_error
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty()));
    assert!(routines::runner::tick(
        &reopened,
        &*clock,
        &[],
        &*launcher,
        &FakeApproval::approving(),
    )
    .unwrap()
    .is_empty());
    assert_eq!(reopened.state().unwrap(), state);
    assert!(launcher.launched().is_empty());
}
struct Block {
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
    calls: AtomicUsize,
}
impl WishLauncher for Block {
    fn launch(&self, _: &LaunchRequest) -> Res<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        Ok("ok".into())
    }
}
#[test]
fn retry_claim_is_persisted_before_launch_and_blocks_concurrent_retry() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let mut other = routine(true);
    other.id = "other".into();
    store.put(&other).unwrap();
    let r = routine(true);
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let approval = Arc::new(FakeApproval::approving());
    let failed = routines::runner::tick(&store, &*clock, &[], &Fail, &*approval).unwrap();
    assert_eq!(failed.len(), 2);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let launcher = Arc::new(Block {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let cfg = config(clock.clone(), launcher.clone(), approval.clone());
    let competing_launcher = Arc::new(routines::FakeLauncher::new());
    let competing_cfg = config(clock, competing_launcher.clone(), approval.clone());
    std::thread::scope(|scope| {
        let first = scope.spawn(|| retry_routine(temp.path(), &cfg, &r.id));
        let entered = entered_rx.recv_timeout(Duration::from_secs(5));
        assert!(entered.is_ok(), "retry must reach the configured launcher: {entered:?}");
        let during_launch = Store::open(temp.path()).and_then(|store| store.state());
        let second = retry_routine(temp.path(), &competing_cfg, &r.id);
        release_tx.send(()).unwrap();
        let record = first.join().unwrap().unwrap();
        let during_launch = during_launch.unwrap();
        assert_eq!(during_launch.log, failed);
        assert_eq!(
            during_launch.retried.into_iter().collect::<Vec<_>>(),
            vec!["test/1"]
        );
        assert_eq!(second.unwrap_err().kind, "already_retried");
        assert!(matches!(record.outcome, Outcome::Launched { .. }));
    });
    assert_eq!(launcher.calls.load(Ordering::SeqCst), 1);
    assert!(competing_launcher.launched().is_empty());
    assert_eq!(approval.asked().len(), 3);
    assert_eq!(store.state().unwrap().log.len(), 3);
}

#[test]
fn interrupted_retry_claim_is_reconciled_and_retryable_once() {
    struct Crash;
    impl WishLauncher for Crash {
        fn launch(&self, _: &LaunchRequest) -> Res<String> {
            panic!("host died between the claim and the launch record");
        }
    }
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let r = routine(true);
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let approval = Arc::new(FakeApproval::approving());
    routines::runner::tick(&store, &*clock, &[], &Fail, &*approval).unwrap();
    let crashing = config(clock.clone(), Arc::new(Crash), approval.clone());
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        retry_routine(temp.path(), &crashing, &r.id)
    }));
    assert!(crashed.is_err(), "the launcher must have been reached");
    let state = store.state().unwrap();
    assert_eq!(
        state.log.len(),
        2,
        "an interrupted retry must record a failed entry in the log instead of leaving the claim orphaned"
    );
    assert!(
        matches!(state.log[1].outcome, Outcome::Failed { .. }),
        "interrupted retry log entry must be Failed: {:?}",
        state.log[1]
    );
    let statuses = routines::runner::status(&store, &*clock).unwrap();
    assert_eq!(statuses[0].last_outcome.as_deref(), Some("failed"));
    assert!(statuses[0]
        .last_error
        .as_deref()
        .is_some_and(|e| e.to_lowercase().contains("interrupt")));
    let launcher = Arc::new(routines::FakeLauncher::new());
    let after = config(clock, launcher.clone(), approval);
    let retried = retry_routine(temp.path(), &after, &r.id);
    assert!(
        retried
            .as_ref()
            .is_ok_and(|rec| matches!(rec.outcome, Outcome::Launched { .. })),
        "an interrupted retry must be retryable once: {retried:?}"
    );
    assert_eq!(launcher.launched().len(), 1);
    let duplicate = retry_routine(temp.path(), &after, &r.id);
    assert_eq!(
        duplicate.unwrap_err().kind,
        "already_retried",
        "a succeeded retry after reconciliation must not launch a second time"
    );
    assert_eq!(launcher.launched().len(), 1);
}

#[test]
fn orphaned_retry_claim_from_dead_process_is_reconciled_and_retryable_once() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let r = routine(true);
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let approval = Arc::new(FakeApproval::approving());
    routines::runner::tick(&store, &*clock, &[], &Fail, &*approval).unwrap();
    let mut state = store.state().unwrap();
    state.retried.insert("test/0".into());
    store.save_state(&state).unwrap();
    let statuses = routines::runner::status(&store, &*clock).unwrap();
    assert_eq!(statuses[0].last_outcome.as_deref(), Some("failed"));
    assert!(
        statuses[0]
            .last_error
            .as_deref()
            .is_some_and(|e| e.to_lowercase().contains("interrupt")),
        "status must surface an orphaned retry claim as interrupted: {:?}",
        statuses[0].last_error
    );
    let launcher = Arc::new(routines::FakeLauncher::new());
    let cfg = config(clock, launcher.clone(), approval);
    let retried = retry_routine(temp.path(), &cfg, &r.id);
    assert!(
        retried
            .as_ref()
            .is_ok_and(|rec| matches!(rec.outcome, Outcome::Launched { .. })),
        "an orphaned retry claim from a dead process must reconcile and launch once: {retried:?}"
    );
    assert_eq!(launcher.launched().len(), 1);
    assert_eq!(store.state().unwrap().log.len(), 3);
    assert_eq!(
        retry_routine(temp.path(), &cfg, &r.id).unwrap_err().kind,
        "already_retried"
    );
    assert_eq!(launcher.launched().len(), 1);
}
#[test]
fn ipc_remains_responsive_during_launch_and_shutdown_joins() {
    let temp = temporary_home();
    Store::open(temp.path())
        .unwrap()
        .put(&routine(true))
        .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let launcher = Arc::new(Block {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let clock = Arc::new(FakeClock::new(1_000));
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(
            clock.clone(),
            launcher.clone(),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let client = Client::connect(temp.path()).unwrap();
    assert!(client.status().is_ok());
    let (quit_tx, quit_rx) = mpsc::channel();
    let ipc_quit = std::thread::spawn(move || quit_tx.send(client.quit(true)).unwrap());
    let quit_result = quit_rx.recv_timeout(Duration::from_secs(2));
    if quit_result.is_err() {
        release_tx.send(()).unwrap();
        let _ = ipc_quit.join();
        let _ = s.wait();
        panic!("IPC quit blocked on launcher");
    }
    quit_result.unwrap().unwrap();
    ipc_quit.join().unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let join = std::thread::spawn(move || done_tx.send(s.wait()).unwrap());
    assert!(done_rx.recv_timeout(Duration::from_millis(100)).is_err());
    release_tx.send(()).unwrap();
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
    join.join().unwrap();
    clock.advance(60_000);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(launcher.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn disabled_login_start_does_not_start_scheduler() {
    let temp = temporary_home();
    Store::open(temp.path())
        .unwrap()
        .put(&routine(true))
        .unwrap();
    let launcher = Arc::new(routines::FakeLauncher::new());
    let s = Server::start_with_scheduler(
        options(temp.path(), true),
        config(
            Arc::new(FakeClock::new(1_000)),
            launcher.clone(),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    finish(s);
    assert!(launcher.launched().is_empty());
}
#[test]
fn tick_errors_are_reported_and_later_ticks_continue() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    std::fs::write(temp.path().join("routines/routines.json"), b"invalid").unwrap();
    let launcher = Arc::new(routines::FakeLauncher::new());
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(
            Arc::new(FakeClock::new(1_000)),
            launcher.clone(),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    until(|| temp.path().join("service/scheduler-error.txt").exists());
    std::fs::remove_file(temp.path().join("routines/routines.json")).unwrap();
    store.put(&routine(true)).unwrap();
    until(|| launcher.launched().len() == 1);
    finish(s);
}
#[test]
fn quit_wakes_long_scheduler_interval_and_ipc_quit_joins() {
    let temp = temporary_home();
    Store::open(temp.path())
        .unwrap()
        .put(&routine(true))
        .unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    let launcher = Arc::new(routines::FakeLauncher::new());
    let probe = Arc::downgrade(&launcher);
    let mut cfg = config(clock, launcher, Arc::new(FakeApproval::approving()));
    cfg.interval = Duration::from_secs(60);
    let s = Server::start_with_scheduler(options(temp.path(), false), cfg).unwrap();
    until(|| {
        probe
            .upgrade()
            .is_some_and(|launcher| !launcher.launched().is_empty())
    });
    let client = Client::connect(temp.path()).unwrap();
    client.quit(true).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(s.wait()).unwrap());
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
    assert!(probe.upgrade().is_none());
}
#[test]
fn quit_joins_an_inflight_launcher() {
    let temp = temporary_home();
    Store::open(temp.path())
        .unwrap()
        .put(&routine(true))
        .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let launcher = Arc::new(Block {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let clock = Arc::new(FakeClock::new(1_000));
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(
            clock.clone(),
            launcher.clone(),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (tx, rx) = mpsc::channel();
    let (quit_tx, quit_rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        s.quit(true).unwrap();
        quit_tx.send(()).unwrap();
        tx.send(s.wait()).unwrap();
    });
    let quit_prompt = quit_rx.recv_timeout(Duration::from_secs(1));
    if quit_prompt.is_err() {
        release_tx.send(()).unwrap();
        join.join().unwrap();
        panic!("quit blocked on launcher");
    }
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    release_tx.send(()).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
    join.join().unwrap();
    clock.advance(60_000);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(launcher.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn direct_quit_wakes_long_interval() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    store.put(&routine(true)).unwrap();
    let launcher = Arc::new(routines::FakeLauncher::new());
    let mut cfg = config(
        Arc::new(FakeClock::new(1_000)),
        launcher.clone(),
        Arc::new(FakeApproval::approving()),
    );
    cfg.interval = Duration::from_secs(60);
    let s = Server::start_with_scheduler(options(temp.path(), false), cfg).unwrap();
    until(|| !store.state().unwrap().log.is_empty());
    let (tx, rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        finish(s);
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    join.join().unwrap();
}

fn fake_host_options(home: &Path) -> ServerOptions {
    let mut opts = options(home, false);
    let home = home.to_path_buf();
    opts.config = Arc::new(move || session::Config {
        claude: Ok(common::fake("fake_claude")),
        home: home.clone(),
        bin: home.join("axiom"),
        clock: session::Clock::system(),
    });
    opts
}

#[test]
fn default_launcher_starts_through_own_service() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let mut r = routine(true);
    r.project_dir = temp.path().into();
    store.put(&r).unwrap();
    let cfg = SchedulerConfig {
        clock: Arc::new(FakeClock::new(1_000)),
        launcher: None,
        approval: Arc::new(EnabledRoutineApproval::new(temp.path())),
        interval: Duration::from_millis(25),
    };
    let s = Server::start_with_scheduler(fake_host_options(temp.path()), cfg).unwrap();
    until(|| !store.state().unwrap().log.is_empty());
    let state = store.state().unwrap();
    assert!(
        matches!(&state.log[0].outcome, Outcome::Launched { .. }),
        "{:?}",
        state.log
    );
    assert_eq!(
        Client::connect(temp.path())
            .unwrap()
            .snapshot()
            .unwrap()
            .wishes
            .len(),
        1
    );
    finish(s);
}

#[test]
fn retry_without_override_uses_the_scheduler_service_launcher() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    let mut r = routine(true);
    r.project_dir = temp.path().into();
    store.put(&r).unwrap();
    let clock = Arc::new(FakeClock::new(1_000));
    routines::runner::tick(&store, &*clock, &[], &Fail, &FakeApproval::approving()).unwrap();
    let cfg = SchedulerConfig {
        clock,
        launcher: None,
        approval: Arc::new(EnabledRoutineApproval::new(temp.path())),
        interval: Duration::from_secs(60),
    };
    let s = Server::start_with_scheduler(
        fake_host_options(temp.path()),
        SchedulerConfig {
            clock: cfg.clock.clone(),
            launcher: None,
            approval: cfg.approval.clone(),
            interval: cfg.interval,
        },
    )
    .unwrap();
    let result = retry_routine(temp.path(), &cfg, &r.id);
    let snapshot = Client::connect(temp.path()).and_then(|client| client.snapshot());
    finish(s);
    assert!(result.is_ok(), "retry must use the service launcher: {result:?}");
    let record = result.unwrap();
    assert!(
        matches!(record.outcome, Outcome::Launched { .. }),
        "{record:?}"
    );
    assert_eq!(snapshot.unwrap().wishes.len(), 1);
    assert_eq!(store.state().unwrap().log.len(), 2);
}

#[test]
fn production_config_and_server_start_run_scheduler() {
    let temp = temporary_home();
    let cfg = SchedulerConfig::production(temp.path());
    assert_eq!(cfg.interval, Duration::from_secs(60));
    assert!(cfg.launcher.is_none());
    let store = Store::open(temp.path()).unwrap();
    let mut r = routine(true);
    r.schedule.as_mut().unwrap().start_ms = 0;
    r.project_dir = temp.path().into();
    store.put(&r).unwrap();
    let s = Server::start(fake_host_options(temp.path())).unwrap();
    until(|| !store.state().unwrap().log.is_empty());
    assert!(matches!(
        store.state().unwrap().log[0].outcome,
        Outcome::Launched { .. }
    ));
    finish(s);
}

#[test]
fn stop_preserves_unclaimed_slots_for_restart() {
    let temp = temporary_home();
    let store = Store::open(temp.path()).unwrap();
    store.put(&routine(true)).unwrap();
    let mut second = routine(true);
    second.id = "second".into();
    store.put(&second).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let launcher = Arc::new(Block {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let cfg = config(
        Arc::new(FakeClock::new(1_000)),
        launcher,
        Arc::new(FakeApproval::approving()),
    );
    let s = Server::start_with_scheduler(fake_host_options(temp.path()), cfg).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    s.quit(true).unwrap();
    release_tx.send(()).unwrap();
    let _ = release_tx.send(());
    assert_eq!(s.wait(), 0);
    let state = store.state().unwrap();
    assert!(!state.last_due_ms.contains_key("second"), "{state:?}");
    let replacement = Arc::new(routines::FakeLauncher::new());
    let s = Server::start_with_scheduler(
        options(temp.path(), false),
        config(
            Arc::new(FakeClock::new(1_000)),
            replacement.clone(),
            Arc::new(FakeApproval::approving()),
        ),
    )
    .unwrap();
    until(|| replacement.launched().len() == 1);
    finish(s);
    assert_eq!(replacement.launched()[0].routine, "second");
}

#[test]
fn start_is_accepted_during_quit() {
    let temp = temporary_home();
    Store::open(temp.path())
        .unwrap()
        .put(&routine(true))
        .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let launcher = Arc::new(Block {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let cfg = config(
        Arc::new(FakeClock::new(1_000)),
        launcher,
        Arc::new(FakeApproval::approving()),
    );
    let s = Server::start_with_scheduler(fake_host_options(temp.path()), cfg).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let client = match Client::connect(temp.path()) {
        Ok(client) => client,
        Err(error) => {
            release_tx.send(()).unwrap();
            finish(s);
            panic!("connect: {error}");
        }
    };
    s.quit(true).unwrap();
    let start = client.start(StartRequest {
        wish: "Investigate the shutdown fixture".into(),
        cwd: temp.path().to_string_lossy().into(),
        need_bytes: Some(u64::MAX),
        ..Default::default()
    });
    release_tx.send(()).unwrap();
    assert_eq!(s.wait(), 0);
    assert!(start.is_ok(), "{start:?}");
}

#[cfg(feature = "app")]
mod desktop_adapter {
    use axiom::desktop::ux::{
        real::routines::StoreRoutines,
        seams::{RoutineRow, RoutineSeam},
    };

    fn row() -> RoutineRow {
        RoutineRow {
            id: "audit".into(), name: "Review changes".into(), enabled: false,
            schedule: "every 10 min".into(), next_run_ms: None, last_run_ms: None,
            last_outcome: None, last_error: None,
        }
    }

    #[test]
    fn routine_adapter_rejects_invalid_schedules_without_losing_event_triggers() {
        let home = tempfile::tempdir().unwrap();
        let adapter = StoreRoutines::new(home.path().into());
        let mut bad = row();
        for schedule in ["every 0 min", "later", "every 9999999999999999999999 min"] {
            bad.schedule = schedule.into();
            assert!(adapter.put(&bad).is_err());
        }
        assert!(adapter.list().is_ok(), "Routine list must support an empty store");
        let store = axiom::routines::store::Store::open(home.path()).unwrap();
        let trigger = axiom::routines::Trigger { kind: axiom::routines::EventKind::GithubIssue, repo: "org/repo".into() };
        store.put(&axiom::routines::Routine {
            id: "audit".into(), wish: "Original".into(), enabled: false,
            project_dir: home.path().join("project"), schedule: None, triggers: vec![trigger.clone()],
        }).unwrap();
        let mut row = adapter.list().unwrap().remove(0);
        assert_eq!(row.schedule, "events");
        row.name = "Updated".into();
        adapter.put(&row).unwrap();
        row.schedule = "every 20 min".into();
        adapter.put(&row).unwrap();
        let saved = store.routines().unwrap().remove(0);
        assert_eq!(saved.triggers, vec![trigger]);
        assert_eq!(saved.project_dir, home.path().join("project"));
        assert_eq!(saved.wish, "Updated");
        assert_eq!(adapter.set_enabled("missing", true).unwrap_err().kind, "not_found");
    }

    #[test]
    fn routine_adapter_exposes_denials_and_retries_through_scheduler_once() {
        use axiom::{routines::{self, FakeLauncher, Routine, Schedule}, seams::{FakeApproval, FakeClock}, service::scheduler::SchedulerConfig};
        use std::sync::Arc;
        let home = tempfile::tempdir().unwrap();
        let store = routines::store::Store::open(home.path()).unwrap();
        store.put(&Routine { id: "audit".into(), project_dir: home.path().into(), wish: "Review".into(),
            enabled: true, schedule: Some(Schedule { every_minutes: 10, start_ms: 0 }), triggers: vec![] }).unwrap();
        let clock = Arc::new(FakeClock::new(0));
        let launcher = Arc::new(FakeLauncher::new());
        routines::runner::tick(&store, &*clock, &[], &*launcher, &FakeApproval::denying()).unwrap();
        let adapter = StoreRoutines::with_scheduler(home.path().into(), SchedulerConfig {
            clock, launcher: Some(launcher.clone()), approval: Arc::new(FakeApproval::approving()),
            ..SchedulerConfig::production(home.path())
        });
        let result = adapter.list();
        assert!(result.is_ok(), "Routine status must expose launch refusal: {result:?}");
        let denied = result.unwrap().remove(0);
        assert_eq!(denied.last_outcome.as_deref(), Some("denied"));
        assert!(denied.last_error.is_some());
        assert_eq!(denied.last_run_ms, Some(0));
        assert_eq!(denied.next_run_ms, Some(600_000));
        assert!(adapter.retry("audit").is_ok());
        assert_eq!(launcher.launched().len(), 1);
        assert_eq!(adapter.retry("audit").unwrap_err().kind, "already_retried");
        assert_eq!(launcher.launched().len(), 1);
        assert_eq!(adapter.list().unwrap()[0].last_outcome.as_deref(), Some("launched"));
    }
}
