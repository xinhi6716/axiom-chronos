use crate::{
    base::{self, proc::ReadScope, Failure, Family, Res},
    engine::{self, budgets::{self, Role}, calls::EngineCall, finding_verification, lanes, policy},
    orch::{self, report},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

pub(crate) fn review(
    home: &Path, store: &Path, checkout: &Path, before: &str, tree: &str, worker: &str,
) -> Res<Value> {
    let models = policy::effective_models(Some(home), store)?.models;
    let seat = models.cross_judge_pool.iter()
        .filter_map(|model| policy::model_switch(model))
        .find(|model| matches!(base::family_of(model), Family::Anthropic | Family::OpenAi)
            && finding_verification::independent(worker, model))
        .ok_or_else(|| candidate_error("candidate verdict requires an independent reviewer"))?;
    let prompt = format!(
        "{}\nReview the isolated integration checkout. Check the merge against the integration base. Echo the exact candidate tree in the structured verdict.\nCandidate tree: {tree}\nIntegration base: {before}\n",
        engine::pstack::role("judge")?,
    );
    let mut scope = ReadScope::new(home, checkout);
    let mut files = report::changed_files(checkout, before, tree)?;
    scope.tree = report::verified_files(checkout, &format!("tree:{tree}"))?;
    let changed: BTreeSet<_> = files.iter().map(|(path, _, _)| path.as_str()).collect();
    scope.tree.retain(|path, _| changed.contains(path.as_str()));
    let mut listing = String::new();
    let mut diffs = String::new();
    report::pack_diffs(super::CODEX_BUDGET, prompt.len(), &mut files, &mut listing, &mut diffs,
        |path| report::file_diff(checkout, before, tree, path))?;
    let call = EngineCall {
        role: Role::Reviewer,
        case: "candidate_review",
        pack: format!("{prompt}\n{listing}\n{diffs}"),
        cwd: checkout,
        timeout_s: 900,
        schema: candidate_schema(),
    };
    budgets::check(store, call.role, call.case)?;
    let (mut answer, receipt) = lanes::confined_seat_with_receipt(store, &scope, seat, &models.reviewer.effort, &call)
        .map_err(|error| {
            match error.kind.as_str() {
                "invalid_response" | "not_installed" | "no_confined_launcher" => {
                    candidate_error(format!("missing candidate verdict: {}", error.message))
                }
                _ => error,
            }
        })?;
    let reviewer = receipt.data["model"].as_str().filter(|reviewer| {
        finding_verification::independent(worker, reviewer)
    }).ok_or_else(|| candidate_error("candidate verdict requires an independent reviewer receipt"))?;
    if answer["tree"] != tree {
        return Err(candidate_error(format!("candidate verdict tree {} differs from {tree}", answer["tree"])));
    }
    answer["unit"] = json!("integration");
    let verdict = orch::parse_verdict(&answer.to_string())
        .map_err(|error| candidate_error(format!("missing candidate verdict: {}", error.message)))?;
    if !matches!(verdict.verdict.as_str(), "pass" | "fail") {
        return Err(candidate_error("missing candidate verdict: expected pass or fail"));
    }
    let mut record = json!({"tree":tree,"verdict":"pass","reviewer":reviewer,"worker":worker,
        "receipt_seq":receipt.seq});
    if verdict.verdict == "fail" || !orch::passes(&verdict, &BTreeSet::new()) {
        record["verdict"] = json!("fail");
        record["findings"] = answer["findings"].take();
    }
    Ok(record)
}

fn candidate_error(message: impl Into<String>) -> Failure {
    Failure::new("integration_gate", message)
}

pub(crate) fn candidate_schema() -> Value {
    json!({
            "type":"object","required":["tree","verdict","findings"],"additionalProperties":false,
            "properties":{
                "tree":{"type":"string"},
                "verdict":{"enum":["pass","fail"]},
                "findings":{"type":"array","items":{"type":"object","additionalProperties":false,
                    "required":["severity","location","check","evidence","fix"],
                    "properties":{
                        "severity":{"enum":["blocker","major","minor"]},"location":{"type":"string"},
                        "check":{"type":"string"},"evidence":{"type":"string"},"fix":{"type":"string"}
                    }}}
            }
        })
}
