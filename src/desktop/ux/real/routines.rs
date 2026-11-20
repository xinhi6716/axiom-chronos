use crate::{
    base::{Failure, Res},
    desktop::ux::seams::{RoutineRow, RoutineSeam},
    routines::{
        runner,
        store::{Outcome, Store},
        Routine, Schedule,
    },
    service::scheduler::{self, SchedulerConfig},
};
use std::path::PathBuf;

pub struct StoreRoutines {
    home: PathBuf,
    scheduler: SchedulerConfig,
}
impl StoreRoutines {
    pub fn new(home: PathBuf) -> Self {
        let scheduler = SchedulerConfig::production(&home);
        Self { home, scheduler }
    }
    pub fn with_scheduler(home: PathBuf, scheduler: SchedulerConfig) -> Self {
        Self { home, scheduler }
    }
}
fn interval(text: &str) -> Res<u64> {
    text.strip_prefix("every ")
        .and_then(|s| s.strip_suffix(" min"))
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| Failure::new("validation", "Use every N min with a positive interval"))
}
impl RoutineSeam for StoreRoutines {
    fn list(&self) -> Res<Vec<RoutineRow>> {
        let store = Store::open(&self.home)?;
        let statuses = runner::status(&store, &*self.scheduler.clock)?;
        Ok(store
            .routines()?
            .into_iter()
            .map(|r| {
                let status = statuses.iter().find(|s| s.routine == r.id);
                RoutineRow {
                    schedule: r
                        .schedule
                        .map(|s| format!("every {} min", s.every_minutes))
                        .unwrap_or_else(|| "events".into()),
                    next_run_ms: status.and_then(|s| s.next_run_ms),
                    last_run_ms: status.and_then(|s| s.last_run_ms),
                    last_outcome: status.and_then(|s| s.last_outcome.clone()),
                    last_error: status.and_then(|s| s.last_error.clone()),
                    id: r.id,
                    name: r.wish,
                    enabled: r.enabled,
                }
            })
            .collect())
    }
    fn put(&self, row: &RoutineRow) -> Res<()> {
        let store = Store::open(&self.home)?;
        let existing = store.routines()?.into_iter().find(|r| r.id == row.id);
        let schedule = if row.schedule == "events"
            && existing.as_ref().is_some_and(|r| !r.triggers.is_empty())
        {
            None
        } else {
            Some(Schedule {
                every_minutes: interval(&row.schedule)?,
                start_ms: existing
                    .as_ref()
                    .and_then(|r| r.schedule.as_ref())
                    .map(|s| s.start_ms)
                    .unwrap_or_else(|| self.scheduler.clock.now_ms()),
            })
        };
        let project_dir = match &existing {
            Some(r) => r.project_dir.clone(),
            None => std::env::current_dir().map_err(|e| Failure::new("io", e.to_string()))?,
        };
        store.put(&Routine {
            id: row.id.clone(),
            wish: row.name.clone(),
            enabled: row.enabled,
            project_dir,
            schedule,
            triggers: existing.map(|r| r.triggers).unwrap_or_default(),
        })
    }
    fn set_enabled(&self, id: &str, on: bool) -> Res<()> {
        Store::open(&self.home)?.set_enabled(id, on)
    }
    fn retry(&self, id: &str) -> Res<()> {
        match scheduler::retry_routine(&self.home, &self.scheduler, id)?.outcome {
            Outcome::Launched { .. } => Ok(()),
            Outcome::Denied => Err(Failure::new("approval_denied", "Routine launch was denied")),
            Outcome::Failed { message } => Err(Failure::new("launch_failed", message)),
        }
    }
    fn remove(&self, id: &str) -> Res<()> {
        Store::open(&self.home)?.remove(id)
    }
}
