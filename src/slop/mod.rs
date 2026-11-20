use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;

pub struct Violation {
    pub file: String,
    pub line: usize,
    pub rule_id: String,
    pub why: String,
    pub how: String,
    pub example: String,
}

impl Violation {
    pub fn for_worker(&self) -> String {
        format!(
            "[AST GATE VIOLATION: {}] at {}:{}\n[WHY]: {}\n[HOW TO FIX]: {}\n",
            self.rule_id, self.file, self.line, self.why, self.how
        )
    }
}

pub fn edges(_repo: &Path) -> Res<Value> {
    Err(Failure::new("not_implemented", "slop::edges"))
}

pub fn lint_diff(
    repo: &Path,
    base: &str,
    head: &str,
    layers: Option<&Value>,
) -> Res<Vec<Violation>> {
    let _ = (repo, base, head, layers);
    Ok(vec![])
}

pub fn command(args: &[String]) -> i32 {
    let _ = args;
    eprintln!("axiom: not_implemented: lint --code");
    2
}
