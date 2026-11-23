use crate::{
    base::{arena::{self, ArenaStage}, Failure, Res},
    orch::{self, dag::Selection, events},
    seams::arena_record,
};
use serde_json::json;
use std::path::Path;

pub(in crate::orch) fn optional_map(store: &Path) -> Res<Option<orch::Map>> {
    let path = store.join("modules.md");
    match crate::base::read_view::read_to_string(&path) {
        Ok(text) => orch::parse_map(&text).map(Some).map_err(|error| Failure::new("invalid_map", error)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failure::new("io", format!("{}: {error}", path.display()))),
    }
}

pub(crate) fn require_unit_arms(
    store: &Path,
    map: Option<&orch::Map>,
    unit: &orch::Unit,
    stage: ArenaStage,
) -> Res<()> {
    if unit.brief.is_empty() {
        return Ok(());
    }
    let brief = orch::unit_brief(store, &unit.id)?;
    let module = map.and_then(|map| map.modules.iter().find(|module| module.id == unit.track));
    let prototype = orch::unit_kind(&brief) == Some("prototype");
    let novel = orch::dag::routed_risk(&unit.id, module, Some(&brief)) == Some("novel");
    if !prototype && !novel || prototype && stage == ArenaStage::Build {
        return Ok(());
    }
    let active = arena_record::active(store, &unit.id)?;
    arena::gate_unit(active.as_ref(), &unit.id, prototype, stage)?;
    if prototype {
        let decision = arena::require_unit(active.as_ref(), &unit.id, true)?;
        let scratch = decision.scratch.as_deref().ok_or_else(|| {
            Failure::new("arena_inconsistent", "closed prototype does not name its scratch")
        })?;
        arena::require_prototype_scope(scratch, &brief.scope)?;
    }
    Ok(())
}

fn gate_failure(error: &Failure) -> bool {
    error.kind.starts_with("arena_")
        || error.kind.starts_with("prototype_")
        || matches!(error.kind.as_str(), "arms_required" | "arm_unverified")
}

pub(super) fn claim_gate(store: &Path, module: &str, map: &orch::Map) -> Res<()> {
    for unit in orch::read_units(store)?.iter().filter(|unit| unit.track == module && unit.superseded_by().is_none()) {
        require_unit_arms(store, Some(map), unit, ArenaStage::Build)?;
    }
    Ok(())
}

pub(super) fn hold(store: &Path, map: &orch::Map, selection: &mut Selection) -> Res<()> {
    let units = orch::read_units(store)?;
    let rejected = selection.blocked_modules.clone();
    for unit in units.iter().filter(|unit| unit.superseded_by().is_none() && !rejected.contains(&unit.track)) {
        if selection.rejected_brief(&unit.id) {
            continue;
        }
        match require_unit_arms(store, Some(map), unit, ArenaStage::Build) {
            Ok(()) => (),
            Err(error) if gate_failure(&error) => {
                selection.blocked_modules.insert(unit.track.clone());
                let append = events::append_if(store, "arena_hold", Some(&unit.track), Some(&unit.id),
                    json!({"unit":unit.id,"kind":error.kind,"message":error.message}),
                    |history| {
                        if history.iter().any(|event| event.kind == "arena_hold"
                            && event.unit.as_deref() == Some(&unit.id)
                            && event.data["kind"] == error.kind)
                        {
                            Err(Failure::new("already_recorded", "the arena hold is recorded"))
                        } else {
                            Ok(())
                        }
                    });
                if let Err(error) = append {
                    if error.kind != "already_recorded" { return Err(error); }
                }
            }
            Err(error) => return Err(error),
        }
    }
    let held = |id: &str| units.iter().any(|unit| unit.id == id && selection.blocked_modules.contains(&unit.track));
    selection.ready.retain(|id| !held(id));
    selection.races.retain(|offer| !held(&offer.unit));
    Ok(())
}

pub(super) fn done(
    store: &Path, module: &str, map: Option<&orch::Map>, units: &[&orch::Unit],
) -> Res<bool> {
    let loaded = if map.is_none() { optional_map(store)? } else { None };
    let map = map.or(loaded.as_ref());
    for unit in units {
        if unit.track != module { continue; }
        match require_unit_arms(store, map, unit, ArenaStage::Done) {
            Ok(()) => (),
            Err(error) if gate_failure(&error) => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}
