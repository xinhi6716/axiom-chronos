use super::*;

fn writer_model(store: &Path, row: &Row) -> Res<String> {
    let invalid = || Failure::new("integration_gate", "candidate verdict requires a current writer receipt");
    let unit = read_units(store)?.into_iter().find(|unit| {
        unit.track == row.module && unit.branch == row.branch && unit.sha == row.tip
            && unit.state == "verified" && unit.superseded_by().is_none()
    }).ok_or_else(invalid)?;
    crate::orch::evidence(store, &unit.id)?.into_iter().rfind(|record| record.kind == "run")
        .filter(|record| record.exit_code == 0 && base::family_of(&record.command) != base::Family::Unknown)
        .map(|record| record.command)
        .ok_or_else(invalid)
}

fn rejected_tree(tree: &str) -> Failure {
    Failure::new(CANDIDATE_REVIEW_FAILED, format!("independent candidate review rejected {tree}"))
}

pub(super) fn require_unrejected_tree(history: &[Row], row: &mut Row) -> Res<()> {
    if let Some(verdict) = history.iter().rev()
        .filter(|prior| prior.tip == row.tip && prior.candidate_tree == row.candidate_tree)
        .find_map(|prior| prior.candidate_verdict.as_ref())
    {
        row.candidate_verdict = Some(verdict.clone());
        return Err(rejected_tree(&row.candidate_tree));
    }
    Ok(())
}

pub(super) fn check(ctx: &Context, store: &Path, checkout: &Path, head: &str, row: &mut Row) -> Res<()> {
    validation::require_integration_suite(store, checkout, &row.candidate_tree)?;
    let writer = writer_model(store, row)?;
    let verdict = crate::orch::ext::candidate_review(
        &ctx.home, store, checkout, &row.pre_ref, &row.candidate_tree, &writer,
    )?;
    if verdict["verdict"] == "fail" {
        row.candidate_verdict = Some(verdict);
        return Err(rejected_tree(&row.candidate_tree));
    }
    clean_checkout(checkout, head)?;
    if writer_model(store, row)? != writer {
        return Err(Failure::new("integration_gate", "candidate writer changed during review"));
    }
    let bytes = serde_json::to_vec(&verdict).map_err(io)?;
    base::atomic_write(&store.join("evidence/candidate-verdict.json"), &bytes).map_err(io)
}
