//! SK-46's generated-skill validator in Rust (PB-8): checks a project-local
//! .claude/skills/verify-formal-<area>/SKILL.md written by create-formal-verification-skill.
//! Each problem is a stable code, with the path or section after a colon where it helps.

use std::path::Path;

pub fn check_skill(project: &Path, area: &str) -> Vec<String> {
    let _ = (project, area);
    vec!["not_implemented".into()]
}
