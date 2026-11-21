use super::*;

pub(super) fn module_verified_using(store: &Path, module: &str, map: Option<&orch::Map>) -> Res<bool> {
    let units = orch::read_units(store)?;
    let relevant: Vec<_> = units
        .iter()
        .filter(|u| u.track == module && u.superseded_by().is_none())
        .collect();
    if relevant.is_empty() {
        return Ok(false);
    }
    let claims = orch::read_claims(store)?;
    if claims
        .iter()
        .any(|c| c.module == module || units.iter().any(|u| u.track == module && u.id == c.unit))
    {
        return Ok(false);
    }
    for u in &relevant {
        if u.brief.is_empty() || orch::unit_brief(store, &u.id).is_err() {
            return Ok(false);
        }
        let rows = orch::evidence(store, &u.id)?;
        // derive_state orders ACCEPT and review: a review stands until a later VERIFY or ACCEPT
        // saw different files, so re-running ACCEPT on reviewed, unchanged code keeps it.
        let needs_accept = match map {
            Some(map) => map.modules.iter().any(|m| m.id == module),
            None => orch::needs_accept(store, &u.id)?,
        };
        if orch::derive_state(&rows, needs_accept) != "verified" {
            return Ok(false);
        }
    }
    super::arms::done(store, module, map, &relevant)
}
