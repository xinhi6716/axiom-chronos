use super::{adjudicate, dual, ruling, Bridge, Case, Outcome};
use crate::{
    base::{
        events::{Event, PERSON_REQUEST},
        Res,
    },
    engine::{adjudicator::person_request, dual_core, policy},
};
use serde_json::{json, Value};
use std::path::Path;

fn show(result: &mut Value, event: Event) {
    if event.kind == PERSON_REQUEST {
        result["person_requests"] = json!([event.data["reason"]]);
        result["person_request_seq"] = json!(event.seq);
        result["person_request_decisions"] = event.data["decisions"].clone();
        result["next"] = json!(format!(
            "For blocked close cite Reason: person_request:{}. The owner can reply with axiom wish --resume <session> 'person_request:{} {{\"decision\":\"grant_fix\",\"reason\":\"...\"}}'. For waive, include evidence IDs and why_answer.",
            event.seq, event.seq
        ));
    } else {
        result["person_request_resolution"] = json!(event);
    }
}

pub(super) fn decide(
    bridge: &Bridge,
    store: &Path,
    repo: &Path,
    unit: &str,
    gate: &str,
    result: &mut Value,
) -> Res<()> {
    if let Some(event) = person_request::fix_status(store, repo, unit)? {
        show(result, event);
        return Ok(());
    }
    let case = Case::FixRounds { unit: unit.into() };
    if let Some(verdict) = dual(
        bridge,
        store,
        repo,
        dual_core::Kind::FixRounds,
        Some(unit),
        "adjudicate",
        gate,
    )? {
        result["dual_core"] = verdict.clone();
        if let Some(reason) = verdict.as_str().filter(|text| {
            text.starts_with("Overruled") || text.starts_with("ToPerson") || *text == "Reserved"
        }) {
            show(result, person_request::record(store, &case, reason, None)?);
            return Ok(());
        }
    }
    if !policy::load(store)?.adjudicator.enabled {
        show(
            result,
            person_request::record(store, &case, "disabled", None)?,
        );
        return Ok(());
    }
    match adjudicate(bridge, store, repo, &case)? {
        Outcome::Ruled(decision) => {
            result["adjudication"] = ruling(&decision);
            if decision.decision == "block" {
                show(
                    result,
                    person_request::record(store, &case, &decision.reason, Some(&decision.id))?,
                );
            } else if decision.decision == "grant_fix" {
                result["next"] = json!(
                    "Rebrief the successor according to the ruling and retry unit add --fixes."
                );
            }
        }
        Outcome::Person { reason } => {
            if let Some(event) = person_request::fix_status(store, repo, unit)? {
                show(result, event);
            } else {
                result["person_requests"] = json!([reason]);
            }
        }
    }
    Ok(())
}
