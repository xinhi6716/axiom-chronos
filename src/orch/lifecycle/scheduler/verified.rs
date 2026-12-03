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
        if orch::derive_unit_state(store, &u.id, &rows, needs_accept) != "verified" || !smoke_current(store, &u.id, &rows)? {
            return Ok(false);
        }
    }
    super::arms::done(store, module, map, &relevant)
}

fn smoke_current(store: &Path, unit: &str, rows: &[orch::Evidence]) -> Res<bool> {
    use orch::findings::{self, Needs};
    use crate::base::verify::ProofBinding;

    let Some(verdict) = findings::read_verdict(store, unit)? else {
        return Ok(true);
    };
    if verdict.unit != unit {
        return Ok(false);
    }
    let rejected = findings::rejections(rows);
    if !verdict.findings.iter().any(|finding| finding.needs_check()
        && finding.needs == Some(Needs::Smoke)
        && !rejected.iter().any(|(number, _)| *number == finding.number))
    {
        return Ok(true);
    }
    let latest_verify = rows.iter().rfind(|row| row.kind == "verify").filter(|row| row.exit_code == 0);
    let verified = orch::proof::current_receipt(store, unit)?.and_then(|receipt| {
        let tree = receipt["tree"].as_str()?;
        let attempt = receipt["attempt_id"].as_str()?;
        (latest_verify.is_some_and(|row| row.commit == tree)
            && receipt["e04_proof"]["kind"] == "journey"
            && receipt["e04_proof"]["status"] == "PASS")
            .then(|| ProofBinding { tree: tree.into(), attempt: attempt.into() })
    });
    match (orch::proof::journey()?.smoke)(store, unit, &verdict.tree, verified.as_ref()) {
        Ok(()) => Ok(true),
        Err(error) if error.kind == "missing_check" => Ok(false),
        Err(error) => Err(error),
    }
}
