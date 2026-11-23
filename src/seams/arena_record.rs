use super::{install, required};
use crate::base::{arena::ArenaSummary, Res};
use std::{path::Path, sync::OnceLock};

pub trait ArenaRecords: Send + Sync {
    fn active(&self, store: &Path, subject: &str) -> Res<Option<ArenaSummary>>;
}

static RECORDS: OnceLock<Box<dyn ArenaRecords>> = OnceLock::new();

#[allow(dead_code)]
pub(crate) fn install_adapter(adapter: Box<dyn ArenaRecords>) -> Res<()> {
    install(&RECORDS, "arena_record", adapter)
}

pub fn active(store: &Path, subject: &str) -> Res<Option<ArenaSummary>> {
    required(&RECORDS, "arena_record")?.active(store, subject)
}
