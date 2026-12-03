use super::{Case, WhyTrail};
use crate::{
    base::{Failure, Res},
    orch::premise::StandingPremise,
};
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path};

/// Self-check runs before review. Cite the engine's standing premise receipt
/// instead of requiring Git history for a review finding that does not exist yet.
pub(super) fn trail_for_fix(store: &Path, repo: &Path, case: &Case, premise: &StandingPremise) -> Res<WhyTrail> {
    if !matches!(case, Case::SelfCheckCoverage { .. }) {
        return super::why_trail(store, repo, &premise.unit);
    }
    let path = store.join("reports").join(format!("{}.premise.json", premise.unit));
    let bytes = fs::read(path).map_err(|e| Failure::new("io", e.to_string()))?;
    let digest = crate::seams::sha256_hex(&bytes);
    let record: Value = serde_json::from_slice(&bytes).map_err(|e| Failure::new("premise_check", e.to_string()))?;
    if premise.binding()["sha256"] != digest || record["tree"] != premise.tree
        || record["exit_code"] != 0 || record["engine_run"] != true
    {
        return Err(Failure::new("premise_check", "the passing premise has changed"));
    }
    let text = String::from_utf8(bytes).map_err(|e| Failure::new("premise_check", e.to_string()))?;
    Ok(WhyTrail { runtime_records: BTreeMap::from([(format!("premise:{}", premise.unit), super::cap(&text))]),
        ..WhyTrail::default() })
}
