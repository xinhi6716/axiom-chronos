//! A dependency exists from each retained lock to every later lock in an acquisition
//! sequence. A circular wait among any number of callers would induce a directed cycle.
//! Shared and exclusive modes collapse to the same node. Treating all pairs of modes as
//! conflicting overapproximates which waits are possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lock {
    ModuleSeed,
    ModuleShared,
    ModuleExclusive,
    FullShared,
    FullExclusive,
    SetupStep,
    MergeQueue,
    MergeBuild,
    CodexSlot,
    PoolSlot0,
    PoolSlot1,
    CargoProfile,
    LedgerPath,
    SupervisorJournal,
    Store,
    Events,
    Runs,
    Routing,
    Claims,
}

impl Lock {
    fn identity(self) -> Self {
        match self {
            Self::ModuleShared => Self::ModuleExclusive,
            Self::FullShared => Self::FullExclusive,
            lock => lock,
        }
    }
}

pub(super) fn acyclic(reverse_merge_slot: bool) -> bool {
    use Lock::*;
    let programs: &[&[Lock]] = &[
        // D1 store sections and event receipts.
        &[Store, Events, Runs, Routing, Claims],
        // Reseeding takes the exclusive lock before replacing the builders.
        &[ModuleSeed, ModuleExclusive, Events],
        // Admission holds the Codex seat before any turn can borrow the lane.
        // Each turn drops the shared lock before lint or RED evidence runs.
        &[CodexSlot, ModuleShared, SupervisorJournal],
        &[CodexSlot, ModuleShared, Events],
        &[CodexSlot, ModuleShared, CargoProfile],
        &[ModuleExclusive, CargoProfile, Events],
        &[ModuleExclusive, Store, Events],
        // FULL TEST and setup share a target. Setup drops its build lock before
        // taking its step lock again to publish the result.
        &[FullExclusive, CargoProfile, Events],
        &[SetupStep, FullShared, Events],
        &[FullShared, CargoProfile],
        // The evidence pool tries both slots but retains exactly one.
        &[PoolSlot0, LedgerPath],
        &[PoolSlot1, LedgerPath],
        &[PoolSlot0, CargoProfile, Events],
        &[PoolSlot1, CargoProfile, Events],
        // The merge queue takes its own build lock before competing for slot 0.
        &[MergeQueue, MergeBuild, PoolSlot0, CargoProfile, Events],
        &[MergeQueue, LedgerPath],
        &[MergeQueue, Store, Events],
    ];
    let mut edges = Vec::new();
    for program in programs {
        for (index, before) in program.iter().enumerate() {
            edges.extend(
                program[index + 1..]
                    .iter()
                    .map(|after| (before.identity(), after.identity())),
            );
        }
    }
    if reverse_merge_slot {
        edges.push((PoolSlot0, MergeBuild));
    }
    while !edges.is_empty() {
        let Some(source) = edges
            .iter()
            .map(|(from, _)| *from)
            .find(|candidate| edges.iter().all(|(_, to)| to != candidate))
        else {
            return false;
        };
        edges.retain(|(from, _)| *from != source);
    }
    true
}
