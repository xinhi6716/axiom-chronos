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
    pub command: String,
    pub covered: Vec<String>,
    pub commit: String,
    pub broken_runs: Vec<Run>,
}

/// The run record of a checked model: exit 1 naming each broken rule with its path, or 0.
pub fn run_of<M: Model>(model: &M, outcome: &Outcome<M::State>) -> Run {
    let _ = (model, outcome);
    Run { variant: String::new(), exit: 0, output: "not_implemented".into() }
}

pub fn gate(check: &PropertyCheck) -> Result<(), Refusal> {
    let _ = check;
    Err(Refusal { code: "not_implemented", message: "not_implemented: gate".into() })
}

/// The covered files among `changed`; any one forces a rerun.
pub fn needs_rerun(check: &PropertyCheck, changed: &[String]) -> Vec<String> {
    let _ = (check, changed);
    Vec::new()
}
