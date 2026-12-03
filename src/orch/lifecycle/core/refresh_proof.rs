use super::*;
use crate::orch::{evidence::snapshots::required_snapshot, proof};

pub(in crate::orch) fn refresh(store: &Path, unit: &str, repo: &Path) -> Res<Value> {
    let brief = unit_brief(store, unit)?;
    let scope = required_snapshot(repo, &brief.scope)?;
    let checkout_scope = [".".to_owned()];
    let checkout = required_snapshot(repo, &checkout_scope)?;
    let (verify, check, rows) = with_lock(store, false, || {
        let row = read_units(store)?.into_iter().find(|u| u.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        row.refuse_superseded()?;
        let verify = read_verify(store, unit)?.ok_or_else(|| invalid("run orch verify first"))?;
        let rows = evidence(store, unit)?;
        let last_run = rows.iter().rposition(|r| r.kind == "run").filter(|&i| rows[i].exit_code == 0);
        let check = rows.iter().rposition(|r| r.kind == "verify").filter(|&i| {
            last_run.is_some_and(|r| r < i && r >= verify.evidence_start)
                && verify.matches(&rows[i]) && verify.exit == 0 && verify.tree == scope
                && verify.command == brief.verify
        }).ok_or_else(|| invalid("refresh needs a passing VERIFY on this unchanged tree"))?;
        fence(store, unit, &verify, &rows[check], &brief)?;
        observed_rows(store, unit, &verify, &rows, 0)?;
        Ok((verify, rows[check].clone(), rows))
    })?;
    if !proof::quality_class(store, unit, repo, &scope, &rows)? {
        return Err(invalid("proof refresh requires a Quality unit"));
    }
    guard_verify(store, unit, repo)?;
    let checks = crate::orch::evidence::pool_quality_rows(store, unit, repo, &scope)?;
    with_lock(store, false, || {
        fence(store, unit, &verify, &check, &brief)?;
        for row in &checks {
            crate::orch::append_evidence_locked(store, unit, row)?;
        }
        Ok(())
    })?;
    let matrix = matrix::refresh_matrix(store, unit, repo, &verify.attempt_id, &brief, &check);
    if required_snapshot(repo, &checkout_scope)? != checkout {
        return Err(Failure::new("validation_key_stale", "candidate changed during proof refresh"));
    }

    let receipt = with_lock(store, false, || {
        fence(store, unit, &verify, &check, &brief)?;
        let receipt = observed_rows(store, unit, &verify, &evidence(store, unit)?, rows.len())?;
        proof::record_locked(store, unit, &receipt)?;
        Ok(receipt)
    })?;
    matrix?;
    if checks.len() != 2 || checks.iter().any(|r| r.exit_code != 0) || !proof::quality_runs(&receipt, &brief) {
        return Err(invalid(format!("{unit}: E03 types, lint or matrix failed or did not run; see the proof receipt and reports")));
    }
    Ok(receipt)
}

fn fence(store: &Path, unit: &str, verify: &Verify, check: &Evidence, brief: &Brief) -> Res<()> {
    let row = read_units(store)?.into_iter().find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    row.refuse_superseded()?;
    if read_claims(store)?.iter().any(|c| c.unit == unit)
        || current_attempt(store, unit)?.as_ref().is_some_and(|a| a != &verify.attempt_id)
        || read_verify(store, unit)?.as_ref() != Some(verify)
        || evidence(store, unit)?.iter().rfind(|r| r.kind == "verify") != Some(check)
        || crate::orch::store::brief_for_row(&row)?.text != brief.text
    {
        return Err(Failure::new("conflict", "VERIFY inputs changed or the unit has an active claim"));
    }
    Ok(())
}
