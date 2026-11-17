//! SK-46's generated-skill validator in Rust (PB-8): checks a project-local
//! .claude/skills/verify-formal-<area>/SKILL.md written by create-formal-verification-skill.
//! Each problem is a stable code, with the path after a colon where it helps.
//!
//! The skill's sections: frontmatter (name, description), ## Property (Name: <rule>),
//! ## Run (one command in a fenced block), ## Bounds, ## Covered files (- <path>),
//! ## Sync commit, ## Broken-change run (Change:, Exit:, Output:), ## Clean run (Exit:, Output:), and
//! ## Hand-off (- Tool:, - Reason:, - Bounds:, - Finding:, - Not covered:, and
//! - Generated-input test: when no verifier runs on the language).
//! Output is a verifier JSON result (kind, command, variant, property, path), not
//! compiler text. The broken variant identifies the scratch change; clean uses `clean`.

use std::path::Path;
use std::process::Command;

fn sections(body: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in body.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            out.push((head.trim().to_string(), Vec::new()));
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(line.to_string());
        }
    }
    out
}

fn field<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    lines.iter().find_map(|l| {
        let l = l.trim().trim_start_matches("- ");
        l.strip_prefix(name).and_then(|r| r.strip_prefix(':')).map(str::trim)
    })
}

fn exit_of(lines: &[String]) -> Option<i32> {
    field(lines, "Exit").and_then(|e| e.parse().ok())
}

fn need(problems: &mut Vec<String>, ok: bool, code: &str) {
    if !ok {
        problems.push(code.to_string());
    }
}

fn one_tool(tool: &str) -> bool {
    let lower = format!(" {} ", tool.to_lowercase());
    ![" and ", " or ", ",", ";", " plus ", " with "].iter().any(|sep| lower.contains(sep))
}

pub fn check_skill(project: &Path, area: &str) -> Vec<String> {
    let path = project.join(".claude/skills").join(format!("verify-formal-{area}")).join("SKILL.md");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return vec!["skill_missing".into()];
    };
    let text = text.replace("\r\n", "\n");
    let mut problems: Vec<String> = Vec::new();
    let (front, body) = match text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n")) {
        Some((front, body)) => (Some(front), body),
        None => (None, text.as_str()),
    };
    match front {
        None => need(&mut problems, false, "frontmatter_missing"),
        Some(front) => {
            let value = |key: &str| front.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(':')).map(str::trim));
            need(&mut problems, value("name").is_some_and(|v| !v.is_empty()), "name_missing");
            need(&mut problems, value("description").is_some_and(|v| !v.is_empty()), "description_missing");
        }
    }
    let all = sections(body);
    let section = |name: &str| all.iter().find(|(h, _)| h == name).map(|(_, l)| l.as_slice());
    let property = section("Property").and_then(|l| field(l, "Name")).filter(|p| !p.is_empty()).map(str::to_string);
    need(&mut problems, property.is_some(), "property_missing");
    let commands: Vec<&String> = section("Run")
        .map(|lines| {
            let mut fenced = false;
            lines
                .iter()
                .filter(|l| {
                    if l.trim_start().starts_with("```") {
                        fenced = !fenced;
                        return false;
                    }
                    fenced && !l.trim().is_empty()
                })
                .collect()
        })
        .unwrap_or_default();
    need(&mut problems, commands.len() == 1, "rerun_command_count");
    let command = commands.first().map(|s| s.trim()).unwrap_or_default();
    need(&mut problems, section("Bounds").is_some_and(|l| l.iter().any(|x| !x.trim().is_empty())), "bounds_missing");
    let covered: Vec<&str> = section("Covered files")
        .map(|l| l.iter().filter_map(|x| x.trim().strip_prefix("- ")).map(str::trim).collect())
        .unwrap_or_default();
    need(&mut problems, !covered.is_empty(), "covered_missing");
    for file in &covered {
        if !project.join(file).exists() {
            problems.push(format!("covered_path_missing:{file}"));
        }
    }
    match section("Sync commit").and_then(|l| l.iter().map(|x| x.trim()).find(|x| !x.is_empty())) {
        None => problems.push("sync_commit_missing".into()),
        Some(sha) => {
            let known = Command::new("git")
                .arg("-C")
                .arg(project)
                .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
                .output()
                .is_ok_and(|o| o.status.success());
            if !known {
                problems.push("sync_commit_unknown".into());
            }
        }
    }
    match section("Broken-change run") {
        None => problems.push("broken_run_missing".into()),
        Some(lines) => {
            if exit_of(lines).is_none_or(|e| e == 0) {
                problems.push("broken_run_not_failing".into());
            }
            let output = field(lines, "Output").unwrap_or_default();
            let change = field(lines,"Change").unwrap_or_default();
            if change == "clean" || !crate::gate::proves(output,"property_failed",command,change,property.as_deref().unwrap_or_default()) {
                problems.push("broken_run_property_unnamed".into());
            }
        }
    }
    match section("Clean run") {
        None => problems.push("clean_run_missing".into()),
        Some(lines) => {
            if exit_of(lines) != Some(0) || !crate::gate::proves(field(lines,"Output").unwrap_or_default(),"property_passed",command,"clean",property.as_deref().unwrap_or_default()) {
                problems.push("clean_run_not_passing".into());
            }
        }
    }
    let Some(hand_off) = section("Hand-off") else {
        problems.push("handoff_missing".into());
        return problems;
    };
    let tool = field(hand_off, "Tool").filter(|t| !t.is_empty());
    match tool {
        None => problems.push("handoff_tool_missing".into()),
        Some(t) if !one_tool(t) => problems.push("handoff_tool_not_one".into()),
        Some(_) => {}
    }
    for (name, code) in [
        ("Reason", "handoff_reason_missing"),
        ("Bounds", "handoff_bounds_missing"),
        ("Finding", "handoff_finding_missing"),
        ("Not covered", "handoff_not_covered_missing"),
    ] {
        if field(hand_off, name).is_none_or(str::is_empty) {
            problems.push(code.into());
        }
    }
    let says_no_verifier = hand_off.iter().any(|l| l.to_lowercase().contains("no verifier runs on"));
    if says_no_verifier && field(hand_off, "Generated-input test").is_none_or(str::is_empty) {
        problems.push("handoff_generated_input_missing".into());
    }
    let model_checker = tool.is_some_and(|t| {
        let t = t.to_lowercase();
        t.contains("model checker") || t.contains("tla+")
    });
    if model_checker && !body.contains("statechart") {
        problems.push("statechart_missing".into());
    }
    problems
}
