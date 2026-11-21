use crate::base::{arena::{self, ArenaStage, ArenaSummary}, Failure, Res};
use std::{path::Path, sync::OnceLock};

pub type ArenaReader = fn(&Path, &str) -> Res<Option<ArenaSummary>>;
static READER: OnceLock<ArenaReader> = OnceLock::new();

pub fn install_arena_reader(reader: ArenaReader) -> Res<()> {
    READER.set(reader)
        .map_err(|_| Failure::new("seam_already_installed", "playbook arena reader is already installed"))
}

pub(super) fn unit_arms(store: &Path, unit: &str, prototype: bool) -> Res<()> {
    if prototype {
        return arena::gate_unit(None, unit, true, ArenaStage::Build);
    }
    let reader = READER.get()
        .ok_or_else(|| Failure::new("seam_not_installed", "install the playbook arena reader"))?;
    arena::gate_unit(reader(store, unit)?.as_ref(), unit, false, ArenaStage::Build)
}
