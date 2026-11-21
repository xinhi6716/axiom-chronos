//! The property-check gate (GD-53): a check may gate a module only after a run of its broken
//! variant has been recorded failing on the property, and a change to any covered file
//! forces a rerun.

use crate::checker::{Model, Outcome};
use crate::sync::Refusal;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub variant: String,
    pub exit: i32,
    pub output: String,
}

#[derive(Clone, Debug, Default)]
pub struct PropertyCheck {
    pub property: String,
    pub broken_variant: String,
    pub command: String,
    pub covered: Vec<String>,
    pub commit: String,
    pub broken_runs: Vec<Run>,
}

/// The run record of a checked model: exit 1 naming each broken rule with its path, or 0.
pub fn run_of<M: Model>(model: &M, outcome: &Outcome<M::State>, command: &str) -> Run {
    let mut lines = Vec::new();
    for trace in &outcome.counterexamples {
        let actions: Vec<&str> = trace.steps.iter().map(|(a, _)| a.as_str()).collect();
        lines.push(serde_json::json!({"kind":"property_failed","command":command,"variant":model.name(),"property":trace.rule,"path":actions}).to_string());
    }
    if lines.is_empty() {
        lines.push(format!("{}: every rule holds in {} states", model.name(), outcome.states.len()));
    }
    Run {
        variant: model.name().to_string(),
        exit: if outcome.counterexamples.is_empty() { 0 } else { 1 },
        output: lines.join("\n"),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    kind: String, command: String, variant: String, property: String, path: Vec<String>,
}

pub fn proves(output: &str, kind: &str, command: &str, variant: &str, property: &str) -> bool {
    if [command,variant,property].iter().any(|s| s.trim().is_empty()) { return false; }
    let Ok(rows) = output.lines().map(serde_json::from_str::<Evidence>).collect::<Result<Vec<_>,_>>() else { return false; };
    rows.iter().all(|r| r.kind == kind && r.command == command && r.variant == variant)
        && rows.iter().any(|r| r.property == property)
}

pub fn gate(check: &PropertyCheck) -> Result<(), Refusal> {
    if check.broken_runs.is_empty() {
        return Err(Refusal {
            code: "no_broken_variant_run",
            message: format!("{}: no broken-variant run is recorded; show the property failing before it gates", check.property),
        });
    }
    if check.broken_runs.iter().any(|r| r.exit == 1 && r.variant == check.broken_variant && proves(&r.output,"property_failed",&check.command,&check.broken_variant,&check.property)) {
        return Ok(());
    }
    Err(Refusal {
        code: "broken_variant_passed",
        message: format!(
            "{}: no recorded broken-variant run fails on this property ({} runs: {})",
            check.property,
            check.broken_runs.len(),
            check.broken_runs.iter().map(|r| r.variant.as_str()).collect::<Vec<_>>().join(", ")
        ),
    })
}

/// The covered files among `changed`; any one forces a rerun.
pub fn needs_rerun(check: &PropertyCheck, changed: &[String]) -> Vec<String> {
    let covered: Vec<String> = check.covered.iter().map(|c| c.replace('\\', "/")).collect();
    changed
        .iter()
        .map(|c| c.replace('\\', "/"))
        .filter(|c| covered.contains(c))
        .collect()
}
