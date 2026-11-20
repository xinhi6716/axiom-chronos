use crate::desktop::ux::{real::routines::StoreRoutines, seams::{RoutineRow, RoutineSeam}};
use std::prelude::v1::test;

fn row() -> RoutineRow {
    RoutineRow {
        id: "audit".into(), name: "Review changes".into(), enabled: false,
        schedule: "every 10 min".into(), next_run_ms: None, last_run_ms: None,
        last_outcome: None, last_error: None,
    }
}

#[test]
fn routine_adapter_round_trips_configuration_and_status() {
    let home = tempfile::tempdir().unwrap();
    let adapter = StoreRoutines::new(home.path().into());
    let result = adapter.put(&row());
    assert!(result.is_ok(), "Routine configuration must persist: {result:?}");
    let listed = adapter.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Review changes");
    assert_eq!(listed[0].schedule, "every 10 min");
    assert_eq!(listed[0].next_run_ms, None);
    adapter.set_enabled("audit", true).unwrap();
    assert!(adapter.list().unwrap()[0].enabled);
    let reopened = StoreRoutines::new(home.path().into());
    assert!(reopened.list().unwrap()[0].enabled);
    assert!(reopened.list().unwrap()[0].next_run_ms.is_some());
    adapter.remove("audit").unwrap();
    assert!(adapter.list().unwrap().is_empty());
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
    let store = crate::routines::store::Store::open(home.path()).unwrap();
    let trigger = crate::routines::Trigger { kind: crate::routines::EventKind::GithubIssue, repo: "org/repo".into() };
    store.put(&crate::routines::Routine {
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
    use crate::{routines::{self, FakeLauncher, Routine, Schedule}, seams::{FakeApproval, FakeClock}, service::scheduler::SchedulerConfig};
    use std::{sync::Arc, time::Duration};
    let home = tempfile::tempdir().unwrap();
    let store = routines::store::Store::open(home.path()).unwrap();
    store.put(&Routine { id: "audit".into(), project_dir: home.path().into(), wish: "Review".into(),
        enabled: true, schedule: Some(Schedule { every_minutes: 10, start_ms: 0 }), triggers: vec![] }).unwrap();
    let clock = Arc::new(FakeClock::new(0));
    let launcher = Arc::new(FakeLauncher::new());
    routines::runner::tick(&store, &*clock, &[], &*launcher, &FakeApproval::denying()).unwrap();
    let adapter = StoreRoutines::with_scheduler(home.path().into(), SchedulerConfig {
        clock, launcher: Some(launcher.clone()), approval: Arc::new(FakeApproval::approving()), interval: Duration::from_secs(60),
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
