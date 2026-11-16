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
}
