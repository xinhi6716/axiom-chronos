//! The quota strip's low-disk notice reads free space when the strip is drawn, and idle engine
//! ticks no longer redraw the window (AM-2026-12-01-246 F5). So the engine reads the same storage
//! seam each tick and sends a reading only when the notice would read differently.
use super::*;
use crate::desktop::ux::seams::{DiskSpace, StorageService};

#[derive(Default)]
pub(super) struct DiskWatch {
    storage: Option<Arc<dyn StorageService>>,
    /// The notice as last sent, `None` before the first reading.
    sent: Option<Option<String>>,
}

impl DiskWatch {
    pub(super) fn new(storage: Option<Arc<dyn StorageService>>) -> Self {
        Self { storage, sent: None }
    }

    /// The reading to send when the notice it gives differs from the one last sent.
    pub(super) fn changed(&mut self) -> Option<Option<DiskSpace>> {
        let space = self.storage.as_ref()?.space();
        let notice = crate::desktop::quota::low_disk_text(space);
        if self.sent.as_ref() == Some(&notice) {
            return None;
        }
        self.sent = Some(notice);
        Some(space)
    }
}
