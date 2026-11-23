use super::{retry_routine, SchedulerConfig};
use crate::{
    base::{Failure, Res},
    routines::{
        runner,
        store::{Outcome, Store},
        Routine, RoutineStatus, Schedule,
    },
};
#[cfg(feature = "app")]
use std::path::Path;
use std::path::PathBuf;

pub(crate) struct RoutineView {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) schedule: String,
    pub(crate) status: Option<RoutineStatus>,
}

pub(crate) struct RoutineControls {
    home: PathBuf,
    scheduler: SchedulerConfig,
}
impl RoutineControls {
    pub(crate) fn new(home: PathBuf) -> Self {
        let scheduler = SchedulerConfig::production(&home);
        Self { home, scheduler }
    }
    pub(crate) fn with_scheduler(home: PathBuf, scheduler: SchedulerConfig) -> Self {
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
impl RoutineControls {
    pub(crate) fn list(&self) -> Res<Vec<RoutineView>> {
        let store = Store::open(&self.home)?;
        let statuses = runner::status(&store, &*self.scheduler.clock)?;
        Ok(store
            .routines()?
            .into_iter()
            .map(|r| {
                let status = statuses.iter().find(|s| s.routine == r.id).cloned();
                RoutineView {
                    schedule: r
                        .schedule
                        .map(|s| format!("every {} min", s.every_minutes))
                        .unwrap_or_else(|| "events".into()),
                    status,
                    id: r.id,
                    name: r.wish,
                    enabled: r.enabled,
                }
            })
            .collect())
    }
    pub(crate) fn put(&self, id: &str, name: &str, enabled: bool, schedule: &str) -> Res<()> {
        let store = Store::open(&self.home)?;
        let existing = store.routines()?.into_iter().find(|r| r.id == id);
        let schedule =
            if schedule == "events" && existing.as_ref().is_some_and(|r| !r.triggers.is_empty()) {
                None
            } else {
                Some(Schedule {
                    every_minutes: interval(schedule)?,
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
            id: id.into(),
            wish: name.into(),
            enabled,
            project_dir,
            schedule,
            triggers: existing.map(|r| r.triggers).unwrap_or_default(),
        })
    }
    #[cfg(feature = "app")]
    pub(crate) fn register_maintain_verify(&self, store: &Path, repo: &Path, owner_enabled: bool) -> Res<()> {
        Store::open(&self.home)?.register_maintain_verify(store, repo, owner_enabled, self.scheduler.clock.now_ms())
    }

    pub(crate) fn set_enabled(&self, id: &str, on: bool) -> Res<()> {
        Store::open(&self.home)?.set_enabled(id, on)
    }
    pub(crate) fn retry(&self, id: &str) -> Res<()> {
        match retry_routine(&self.home, &self.scheduler, id)?.outcome {
            Outcome::Launched { .. } => Ok(()),
            Outcome::Denied => Err(Failure::new("approval_denied", "Routine launch was denied")),
            Outcome::Failed { message } => Err(Failure::new("launch_failed", message)),
        }
    }
    pub(crate) fn remove(&self, id: &str) -> Res<()> {
        Store::open(&self.home)?.remove(id)
    }
}
