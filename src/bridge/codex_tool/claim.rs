use crate::{base::Res, orch};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub(super) struct UnitGuard(pub(super) Option<(PathBuf, String, String)>);

type FailedHandbacks = BTreeMap<(PathBuf, String), String>;
static FAILED_HANDBACKS: Mutex<FailedHandbacks> = Mutex::new(BTreeMap::new());

impl UnitGuard {
    pub(super) fn suspend(&mut self) -> Res<()> {
        if let Some((root, unit, attempt)) = &self.0 {
            orch::lifecycle::suspend_claim(root, unit, attempt)?;
        }
        self.0 = None;
        Ok(())
    }

    pub(super) fn hand_back_checkpoint(&mut self) -> Res<()> {
        if let Err(error) = self.suspend() {
            if let Some((root, unit, attempt)) = self.0.take() {
                FAILED_HANDBACKS.lock().unwrap_or_else(|e| e.into_inner())
                    .insert((root, unit), attempt);
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn retry_handback(root: &Path, unit: &str) -> Res<()> {
        let mut pending = FAILED_HANDBACKS.lock().unwrap_or_else(|e| e.into_inner());
        let key = (root.to_owned(), unit.to_owned());
        if let Some(attempt) = pending.get(&key) {
            match orch::lifecycle::suspend_claim(root, unit, attempt) {
                Ok(()) => (),
                Err(error) if matches!(error.kind.as_str(), "conflict" | "claim_mismatch") => (),
                Err(error) => return Err(error),
            }
            pending.remove(&key);
        }
        Ok(())
    }
}

impl Drop for UnitGuard {
    fn drop(&mut self) {
        if let Some((root, unit, attempt)) = &self.0 {
            orch::abort_unit(root, unit, attempt);
        }
    }
}
