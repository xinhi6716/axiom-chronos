use axiom::{
    base::{Failure, Res},
    routines::{
        runner::{due, retry, status, tick},
        store::{Outcome, Store},
        validate, Cause, Event, EventKind, FakeLauncher, LaunchRequest, Routine, Schedule, Trigger,
        WishLauncher,
    },
    seams::{sha256_hex, FakeApproval, FakeClock},
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    },
};

fn temporary_home() -> tempfile::TempDir {
    axiom::compose_routines();
    tempfile::tempdir().unwrap()
}

fn routine() -> Routine {
    Routine {
        id: "my-routine".into(),
        project_dir: PathBuf::from("project"),
        wish: "Fix it".into(),
        enabled: true,
        schedule: Some(Schedule {
            every_minutes: 1,
            start_ms: 1_000,
        }),
        triggers: vec![Trigger {
            kind: EventKind::GithubIssue,
            repo: "Owner/Repo".into(),
        }],
    }
}
fn event() -> Event {
    Event {
        id: "123".into(),
        kind: EventKind::GithubIssue,
        repo: "owner/repo".into(),
        title: "Broken thing".into(),
        url: "https://example.com/123".into(),
    }
}

#[test]
fn schedule_coalesces_and_persists_across_restart() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut r = routine();
    r.triggers.clear();
    store.put(&r).unwrap();
    let clock = FakeClock::new(999);
    let launcher = FakeLauncher::new();
    let approval = FakeApproval::approving();
    assert_eq!(due(&r, None, 999), None);
    assert!(tick(&store, &clock, &[], &launcher, &approval)
        .unwrap()
        .is_empty());
    clock.set(1_000);
    let first = tick(&store, &clock, &[], &launcher, &approval).unwrap();
    assert_eq!(first[0].cause, Cause::Schedule { due_ms: 1_000 });
    clock.set(250_000);
    let next = tick(&store, &clock, &[], &launcher, &approval).unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].cause, Cause::Schedule { due_ms: 241_000 });
    assert_eq!(launcher.launched().len(), 2);
    let reopened = Store::open(home.path()).unwrap();
    assert!(tick(&reopened, &clock, &[], &launcher, &approval)
        .unwrap()
        .is_empty());
    assert_eq!(reopened.state().unwrap().log.len(), 2);
    assert_eq!(due(&r, None, i64::MAX), Some(9_223_372_036_854_721_000));
}

#[test]
fn event_redelivery_restart_matching_and_approval_request() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut r = routine();
    r.schedule = None;
    store.put(&r).unwrap();
    let clock = FakeClock::new(12);
    let launcher = FakeLauncher::new();
    let approval = FakeApproval::approving();
    let mut wrong_repo = event();
    wrong_repo.repo = "other/repo".into();
    let mut wrong_kind = event();
    wrong_kind.kind = EventKind::GithubPr;
    assert!(tick(
        &store,
        &clock,
        &[wrong_repo, wrong_kind],
        &launcher,
        &approval
    )
    .unwrap()
    .is_empty());
    let e = event();
    assert_eq!(
        tick(
            &store,
            &clock,
            &[e.clone(), e.clone()],
            &launcher,
            &approval
        )
        .unwrap()
        .len(),
        1
    );
    let request = &launcher.launched()[0];
    assert!(request.wish.contains(&e.title));
    assert!(request.wish.contains(&e.url));
    let asked = approval.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].subject, "routine:my-routine");
    assert_eq!(asked[0].action, "launch_wish");
    assert_eq!(
        asked[0].digest,
        sha256_hex(&serde_json::to_vec(request).unwrap())
    );
    let reopened = Store::open(home.path()).unwrap();
    assert!(tick(&reopened, &clock, &[e], &launcher, &approval)
        .unwrap()
        .is_empty());
    assert!(reopened.state().unwrap().seen.contains("my-routine/123"));
}

#[test]
fn disabled_does_not_consume_event() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut r = routine();
    r.schedule = None;
    r.enabled = false;
    store.put(&r).unwrap();
    let clock = FakeClock::new(1000);
    let launcher = FakeLauncher::new();
    let approval = FakeApproval::approving();
    let e = event();
    assert!(tick(&store, &clock, &[e.clone()], &launcher, &approval)
        .unwrap()
        .is_empty());
    assert!(store.state().unwrap().seen.is_empty());
    r.enabled = true;
    store.put(&r).unwrap();
    assert_eq!(
        tick(&store, &clock, &[e], &launcher, &approval)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn denied_is_claimed_and_not_retried() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    store.put(&routine()).unwrap();
    let clock = FakeClock::new(1_000);
    let launcher = FakeLauncher::new();
    let denial = FakeApproval::denying();
    let records = tick(&store, &clock, &[event()], &launcher, &denial).unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r.outcome == Outcome::Denied));
    assert!(launcher.launched().is_empty());
    assert_eq!(store.state().unwrap().log, records);
    assert!(tick(
        &store,
        &clock,
        &[event()],
        &launcher,
        &FakeApproval::approving()
    )
    .unwrap()
    .is_empty());
}

struct FailingLauncher(AtomicUsize);
impl WishLauncher for FailingLauncher {
    fn launch(&self, _: &LaunchRequest) -> Res<String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(Failure::new("launch", "failure"))
    }
}
#[test]
fn failed_launch_is_logged_and_not_retried() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut r = routine();
    r.schedule = None;
    store.put(&r).unwrap();
    let clock = FakeClock::new(1000);
    let launcher = FailingLauncher(AtomicUsize::new(0));
    let approval = FakeApproval::approving();
    let records = tick(&store, &clock, &[event()], &launcher, &approval).unwrap();
    assert!(
        matches!(&records[0].outcome, Outcome::Failed { message } if message.contains("failure"))
    );
    assert_eq!(store.state().unwrap().log, records);
    assert!(tick(&store, &clock, &[event()], &launcher, &approval)
        .unwrap()
        .is_empty());
    assert_eq!(launcher.0.load(Ordering::SeqCst), 1);
}

#[test]
fn status_reports_next_and_last_run() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut scheduled = routine();
    scheduled.id = "z-scheduled".into();
    scheduled.schedule = Some(Schedule {
        every_minutes: 10,
        start_ms: 0,
    });
    scheduled.triggers.clear();
    let mut disabled = scheduled.clone();
    disabled.id = "a-disabled".into();
    disabled.enabled = false;
    let mut event_only = routine();
    event_only.id = "m-event-only".into();
    event_only.schedule = None;
    for r in [&scheduled, &disabled, &event_only] {
        store.put(r).unwrap();
    }

    let clock = FakeClock::new(25 * 60_000);
    let state_before_status = store.state().unwrap();
    let initial = status(&store, &clock);
    assert!(initial.is_ok(), "routine status must be implemented: {initial:?}");
    let initial = initial.unwrap();
    assert_eq!(store.state().unwrap(), state_before_status);
    assert_eq!(initial.len(), 3, "status must include every stored routine");
    assert_eq!(
        initial
            .iter()
            .map(|s| s.routine.as_str())
            .collect::<Vec<_>>(),
        vec!["z-scheduled", "a-disabled", "m-event-only"],
        "status must preserve store order, including disabled routines"
    );
    assert_eq!(initial[0].next_run_ms, Some(1_800_000));
    assert_eq!(initial[1].next_run_ms, None);
    assert_eq!(initial[2].next_run_ms, None);
    for s in &initial {
        assert_eq!(s.last_run_ms, None);
        assert_eq!(s.last_outcome, None);
        assert_eq!(s.last_error, None);
    }

    clock.set(-1);
    assert_eq!(status(&store, &clock).unwrap()[0].next_run_ms, Some(0));
    clock.set(0);
    assert_eq!(
        status(&store, &clock).unwrap()[0].next_run_ms,
        Some(600_000)
    );
    let approval = FakeApproval::approving();
    let launched = tick(&store, &clock, &[], &FakeLauncher::new(), &approval).unwrap();
    assert_eq!(launched.len(), 1);
    assert!(matches!(launched[0].outcome, Outcome::Launched { .. }));
    let after_launch = status(&store, &clock).unwrap();
    assert_eq!(after_launch[0].last_run_ms, Some(launched[0].at_ms));
    assert_eq!(after_launch[0].last_outcome.as_deref(), Some("launched"));
    assert_eq!(after_launch[0].last_error, None);

    clock.set(25 * 60_000);
    let failed = tick(
        &store,
        &clock,
        &[],
        &FailingLauncher(AtomicUsize::new(0)),
        &approval,
    )
    .unwrap();
    assert_eq!(failed.len(), 1);
    let failure_text = match &failed[0].outcome {
        Outcome::Failed { message } => message,
        other => panic!("expected a failed setup launch, got {other:?}"),
    };
    assert!(failure_text.contains("failure"));
    assert_eq!(failed[0].at_ms, 1_500_000);

    clock.set(26 * 60_000);
    let other = tick(&store, &clock, &[event()], &FakeLauncher::new(), &approval).unwrap();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].routine, event_only.id);
    let latest = status(&Store::open(home.path()).unwrap(), &clock).unwrap();
    assert_eq!(latest.len(), 3);
    assert_eq!(latest[0].routine, scheduled.id);
    assert_eq!(latest[0].next_run_ms, Some(1_800_000));
    assert_eq!(latest[0].last_run_ms, Some(failed[0].at_ms));
    assert_eq!(latest[0].last_outcome.as_deref(), Some("failed"));
    assert_eq!(latest[0].last_error.as_deref(), Some(failure_text.as_str()));
    assert_eq!(latest[1].routine, disabled.id);
    assert_eq!(latest[1].next_run_ms, None);
    assert_eq!(latest[1].last_run_ms, None);
    assert_eq!(latest[1].last_outcome, None);
    assert_eq!(latest[1].last_error, None);
    assert_eq!(latest[2].routine, event_only.id);
    assert_eq!(latest[2].next_run_ms, None);
    assert_eq!(latest[2].last_run_ms, Some(other[0].at_ms));
    assert_eq!(latest[2].last_outcome.as_deref(), Some("launched"));
    assert_eq!(latest[2].last_error, None);

    clock.set(30 * 60_000);
    let state_before_status = store.state().unwrap();
    let at_slot = status(&store, &clock).unwrap();
    assert_eq!(
        at_slot[0].next_run_ms,
        Some(2_400_000),
        "the next slot must be strictly after now, even if now is an unconsumed slot"
    );
    assert_eq!(at_slot[0].last_run_ms, Some(failed[0].at_ms));
    assert_eq!(at_slot[0].last_outcome.as_deref(), Some("failed"));
    assert_eq!(
        at_slot[0].last_error.as_deref(),
        Some(failure_text.as_str())
    );
    assert_eq!(
        store.state().unwrap(),
        state_before_status,
        "reading status must not consume a due slot or change launch history"
    );
}

#[test]
fn retry_recovers_the_saved_request_after_a_process_exits_during_approval() {
    use axiom::{
        seams::{ApprovalRequest, Decision, PersonApproval},
        service::scheduler::{retry_routine, SchedulerConfig},
    };
    const CHILD_HOME: &str = "AXIOM_TEST_RETRY_EXIT_HOME";
    const APPROVAL_EXIT: i32 = 29;

    struct ExitDuringApproval;
    impl PersonApproval for ExitDuringApproval {
        fn decide(&self, _: &ApprovalRequest) -> Decision {
            std::process::exit(APPROVAL_EXIT)
        }
    }

    let mut routine = routine();
    let clock = Arc::new(FakeClock::new(1_000));
    let launcher = Arc::new(FakeLauncher::new());
    let config = |approval: Arc<dyn PersonApproval>| SchedulerConfig {
        clock: clock.clone(),
        launcher: Some(launcher.clone()),
        approval,
        interval: std::time::Duration::from_millis(25),
    };
    if let Some(home) = std::env::var_os(CHILD_HOME) {
        let _ = retry_routine(home.as_ref(), &config(Arc::new(ExitDuringApproval)), &routine.id);
        return;
    }

    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    store.put(&routine).unwrap();
    let approval = Arc::new(FakeApproval::approving());
    let failing = FailingLauncher(AtomicUsize::new(0));
    tick(&store, &*clock, &[], &failing, &*approval).unwrap();
    let request = store.state().unwrap().launch_requests[&0].clone();
    let child = axiom::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", "retry_recovers_the_saved_request_after_a_process_exits_during_approval"])
        .env(CHILD_HOME, home.path())
        .env("AXIOM_HOME", home.path())
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .status()
        .unwrap();
    assert_eq!(child.code(), Some(APPROVAL_EXIT), "child must exit at the approval boundary");
    assert_eq!(store.state().unwrap().pending_retries[&routine.id].request, request);

    routine.wish = "Edited after the interruption".into();
    store.put(&routine).unwrap();
    let reopened = Store::open(home.path()).unwrap();
    let row = status(&reopened, &*clock).unwrap().remove(0);
    assert!(
        row.last_error.as_deref().is_some_and(|e| e.contains("interrupted")),
        "a process that exited before approval must leave a recoverable interrupted retry"
    );
    let cfg = config(approval);
    retry_routine(home.path(), &cfg, &routine.id).unwrap();
    let duplicate = retry_routine(home.path(), &cfg, &routine.id).unwrap_err();
    assert_eq!(duplicate.kind, "already_retried");
    assert_eq!(launcher.launched(), vec![request], "the recovered request must launch exactly once");
    let state = reopened.state().unwrap();
    assert!(state.pending_retries.is_empty());
    assert!(matches!(&state.log[1].outcome, Outcome::Failed { message } if message.contains("interrupted")));
}

#[test]
fn retry_rechecks_approval_and_each_failed_attempt_has_its_own_claim() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    std::fs::write(
        home.path().join("routines/state.json"),
        br#"{"last_due_ms":{},"seen":[],"log":[]}"#,
    )
    .unwrap();
    assert!(store.state().unwrap().retried.is_empty());
    let r = routine();
    store.put(&r).unwrap();
    let clock = FakeClock::new(1_000);
    let launcher = FakeLauncher::new();
    let denied = tick(&store, &clock, &[], &launcher, &FakeApproval::denying()).unwrap();
    assert_eq!(denied[0].outcome, Outcome::Denied);

    let approval = FakeApproval::approving();
    let failed = retry(
        &store,
        &clock,
        &r.id,
        &FailingLauncher(AtomicUsize::new(0)),
        &approval,
    )
    ;
    assert!(failed.is_ok(), "failed routine retry must be implemented: {failed:?}");
    let failed = failed.unwrap();
    assert!(matches!(failed.outcome, Outcome::Failed { .. }));
    let denied_again = retry(&store, &clock, &r.id, &launcher, &FakeApproval::denying()).unwrap();
    assert_eq!(denied_again.outcome, Outcome::Denied);
    assert!(launcher.launched().is_empty());
    let launched = retry(&store, &clock, &r.id, &launcher, &approval).unwrap();
    assert!(matches!(launched.outcome, Outcome::Launched { .. }));
    assert_eq!(launched.cause, denied[0].cause);
    assert_eq!(approval.asked().len(), 2);
    assert_eq!(launcher.launched().len(), 1);
    let state = Store::open(home.path()).unwrap().state().unwrap();
    assert_eq!(
        state.retried.into_iter().collect::<Vec<_>>(),
        vec!["my-routine/0", "my-routine/1", "my-routine/2"]
    );
    assert_eq!(
        state.log,
        vec![denied[0].clone(), failed, denied_again, launched]
    );
}

#[test]
fn event_retry_preserves_the_original_launch_context() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut original = routine();
    original.schedule = None;
    store.put(&original).unwrap();
    let clock = FakeClock::new(1_000);
    let trigger = event();
    let failed = tick(&store, &clock, &[trigger.clone()], &FailingLauncher(AtomicUsize::new(0)), &FakeApproval::approving()).unwrap();
    let mut edited = original.clone();
    edited.wish = "An edited future routine".into();
    edited.project_dir = home.path().join("other-project");
    store.put(&edited).unwrap();
    let launcher = FakeLauncher::new();
    let result = retry(&store, &clock, &original.id, &launcher, &FakeApproval::approving());
    assert!(result.is_ok(), "event retry must preserve the failed launch request: {result:?}");
    let request = launcher.launched().remove(0);
    assert_eq!(request.wish, format!("{}\n\n{}\n{}", original.wish, trigger.title, trigger.url));
    assert_eq!(request.project_dir, original.project_dir);
    assert_eq!(request.cause, failed[0].cause);
}

#[test]
fn validation_and_store_operations() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let mut r = routine();
    assert!(validate(&r).is_ok());
    for id in ["", "Bad", "under_score", "a/b", &"a".repeat(65)] {
        r.id = id.into();
        assert!(validate(&r).is_err());
        assert!(store.put(&r).is_err());
    }
    r = routine();
    r.wish = " \n".into();
    assert!(validate(&r).is_err());
    r = routine();
    r.schedule.as_mut().unwrap().every_minutes = 0;
    assert!(validate(&r).is_err());
    r = routine();
    r.schedule = None;
    r.triggers.clear();
    assert!(validate(&r).is_err());
    r = routine();
    store.put(&r).unwrap();
    r.wish = "new".into();
    store.put(&r).unwrap();
    assert_eq!(store.routines().unwrap(), vec![r]);
    let state = store.state().unwrap();
    store.save_state(&state).unwrap();
    assert_eq!(store.state().unwrap(), state);
    store.remove("my-routine").unwrap();
    assert!(store.routines().unwrap().is_empty());
}

#[test]
fn concurrent_ticks_claim_once() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    store.put(&routine()).unwrap();
    let launcher = Arc::new(FakeLauncher::new());
    let barrier = Arc::new(Barrier::new(8));
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let store = store.clone();
            let launcher = launcher.clone();
            let barrier = barrier.clone();
            scope.spawn(move || {
                barrier.wait();
                tick(
                    &store,
                    &FakeClock::new(1000),
                    &[event()],
                    &*launcher,
                    &FakeApproval::approving(),
                )
                .unwrap();
            });
        }
    });
    assert_eq!(launcher.launched().len(), 2);
    assert_eq!(store.state().unwrap().log.len(), 2);
}

#[test]
fn maintain_verify_registration_is_daily_idempotent_and_off_by_default() {
    let home = temporary_home();
    let store = Store::open(home.path()).unwrap();
    let repo = tempfile::tempdir().unwrap();
    let wish_store = tempfile::tempdir().unwrap();
    assert!(axiom::base::proc::cmd("git").args(["init", "-q"]).current_dir(repo.path())
        .status().unwrap().success());
    store.register_maintain_verify(wish_store.path(), repo.path(), false, 10).unwrap();
    let before = store.routines().unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].id, "maintain-verify");
    assert!(!before[0].enabled);
    assert_eq!(before[0].schedule.as_ref().unwrap().every_minutes, 1_440);
    store.register_maintain_verify(wish_store.path(), repo.path(), true, 20).unwrap();
    store.register_maintain_verify(wish_store.path(), repo.path(), false, 30).unwrap();
    let after = store.routines().unwrap();
    assert_eq!(after.len(), 1);
    assert!(after[0].enabled);
    assert_eq!(after[0].schedule.as_ref().unwrap().start_ms, 10);
}
