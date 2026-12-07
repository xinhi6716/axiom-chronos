use super::{dual, ruling, Bridge, Case, Outcome};
use crate::{
    base::{Failure, Res},
    engine::{adjudicator, dual_core, self_check::waiver},
    orch,
};
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn run(b: &Bridge, store: &Path, unit: &str, repo: &Path) -> Res<Value> {
    let (report_sha256, premise) = waiver::candidate(store, unit, repo)?;
    let case = Case::SelfCheckCoverage { unit: unit.into(), report_sha256: report_sha256.clone() };
    let evidence = adjudicator::evidence_for(store, repo, &case)?;
    let decision_basis = evidence.iter().map(|e| format!("{} {}", e.id, e.text)).collect::<Vec<_>>().join("\n");
    let question = format!("Should the engine consider waiving only supplemental coverage findings for {unit}? Judge against the standing contract and recorded runs.\n{decision_basis}");
    let judgment = dual(b, store, repo, dual_core::Kind::FixRounds, Some(unit), "adjudicate", &question)?;
    if !judgment.as_ref().and_then(Value::as_str)
        .is_some_and(|text| text == "Agree" || text.starts_with("Upheld"))
    {
        return Err(Failure::new("selfcheck_waiver", "the independent judgment did not authorize adjudication"));
    }
    let (current, binding) = waiver::candidate(store, unit, repo)?;
    if current != report_sha256 || binding != premise {
        return Err(Failure::new("conflict", "the standing self-check changed during countersign"));
    }
    let result = adjudicator::adjudicate(b.codex()?.as_ref(), store, repo, &case, evidence, false)?;
    let result = match result {
        Outcome::Ruled(result) => result,
        Outcome::Person { reason } => return Err(Failure::new("selfcheck_waiver",
            format!("the adjudicator did not issue a coverage waiver: {reason}"))),
    };
    waiver::apply_on_standing_premise(store, unit, repo, &report_sha256, &premise, &result)?;
    let pack = orch::hooks::reviewer_start(store, &orch::hooks::UnitId::new(unit), repo)?;
    Ok(json!({"status":"completed","store":store,"exit_code":0,"unit":unit,
        "selfcheck":"pass","state":"passed","next":"review","pack":pack.path,
        "adjudication":ruling(&result),"dual_core":judgment,"error":null}))
}
