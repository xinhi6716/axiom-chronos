use crate::{
    base::Res,
    desktop::ux::seams::{RoutineRow, RoutineSeam},
    service::scheduler::{controls::RoutineControls, SchedulerConfig},
};
use std::path::{Path, PathBuf};

pub struct StoreRoutines(RoutineControls);

impl StoreRoutines {
    pub fn new(home: PathBuf) -> Self {
        Self(RoutineControls::new(home))
    }

    pub fn register_maintain_verify(&self, store: &Path, repo: &Path, owner_enabled: bool) -> Res<()> {
        self.0.register_maintain_verify(store, repo, owner_enabled)
    }

    pub fn with_scheduler(home: PathBuf, scheduler: SchedulerConfig) -> Self {
        Self(RoutineControls::with_scheduler(home, scheduler))
    }
}

impl RoutineSeam for StoreRoutines {
    fn list(&self) -> Res<Vec<RoutineRow>> {
        Ok(self
            .0
            .list()?
            .into_iter()
            .map(|routine| {
                let status = routine.status;
                RoutineRow {
                    id: routine.id,
                    name: routine.name,
                    enabled: routine.enabled,
                    schedule: routine.schedule,
                    next_run_ms: status.as_ref().and_then(|s| s.next_run_ms),
                    last_run_ms: status.as_ref().and_then(|s| s.last_run_ms),
                    last_outcome: status.as_ref().and_then(|s| s.last_outcome.clone()),
                    last_error: status.and_then(|s| s.last_error),
                }
            })
            .collect())
    }

    fn put(&self, row: &RoutineRow) -> Res<()> {
        self.0.put(&row.id, &row.name, row.enabled, &row.schedule)
    }

    fn set_enabled(&self, id: &str, on: bool) -> Res<()> {
        self.0.set_enabled(id, on)
    }

    fn retry(&self, id: &str) -> Res<()> {
        self.0.retry(id)
    }

    fn remove(&self, id: &str) -> Res<()> {
        self.0.remove(id)
    }
}
