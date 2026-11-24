//! `axiom reframe`: Pstack's /reframe as a help-only command. It prints the answer template and,
//! with `--check`, refuses an answer that breaks the skill's shape or cites an unconfirmed link.

use crate::base::{Failure, Res};
use std::collections::BTreeMap;

pub struct Receipt {
    pub url: String,
    pub term: String,
    pub found: bool,
}

const TERMS: std::ops::RangeInclusive<usize> = 8..=12;
const FIELDS: std::ops::RangeInclusive<usize> = 2..=3;

fn sections(answer: &str) -> BTreeMap<String, Vec<&str>> {
    let mut out: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut current = String::new();
    for line in answer.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            current = title.trim().to_ascii_lowercase();
            out.entry(current.clone()).or_default();
        } else if !current.is_empty() {
            out.entry(current.clone()).or_default().push(line);
        }
    }
    out
}

fn cells(line: &str, count: usize) -> Option<Vec<&str>> {
    let cells: Vec<_> = line.split('|').map(str::trim).collect();
    (cells.len() == count).then_some(cells)
}

fn bullets<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines.iter().filter_map(|line| line.trim_start().strip_prefix("- ")).collect()
}

fn nonempty(lines: Option<&Vec<&str>>) -> bool {
    lines.is_some_and(|lines| lines.iter().any(|line| !line.trim().is_empty()))
}

/// Every reason the answer is refused; empty when it passes.
pub fn check(answer: &str, receipts: &[Receipt]) -> Vec<String> {
    let mut findings = Vec::new();
    let sections = sections(answer);
    let ambiguous = answer.lines().find_map(|line| line.trim().strip_prefix("Ambiguous:")).map(str::trim);
    match ambiguous {
        Some("yes") => {
            let candidates = sections.get("candidate problems").map(|lines| bullets(lines)).unwrap_or_default();
            let complete = candidates.iter().all(|line| cells(line, 3).is_some_and(|c| c.iter().all(|cell| !cell.is_empty())));
            let picked = answer.lines().any(|line| line.trim().strip_prefix("Picked:").is_some_and(|why| !why.trim().is_empty()));
            if !FIELDS.contains(&candidates.len()) || !complete || !picked {
                findings.push("an ambiguous description needs 2 or 3 candidate problems, each with its term and telling sign, and a Picked line".into());
            }
        }
        Some("no") => {}
        _ => findings.push("declare Ambiguous: yes or no".into()),
    }
    let terms: Vec<_> = sections
        .get("terms")
        .map(|lines| lines.iter().filter_map(|line| line.trim().split_once(". ").filter(|(rank, _)| rank.parse::<usize>().is_ok())).collect())
        .unwrap_or_default();
    if !TERMS.contains(&terms.len()) {
        findings.push(format!("give 8 to 12 terms, not {}", terms.len()));
    }
    for (index, (rank, line)) in terms.iter().enumerate() {
        if rank.parse::<usize>().ok() != Some(index + 1) {
            findings.push(format!("terms must be ranked 1 to {} in order; found {rank}", terms.len()));
        }
        let Some(cell) = cells(line, 5) else {
            findings.push(format!("term {rank} needs term | meaning | part it names | link | ask"));
            continue;
        };
        let (term, link) = (cell[0], cell[3]);
        for (value, what) in [(cell[0], "the term"), (cell[1], "its meaning"), (cell[2], "the part of the description it names"), (cell[4], "what it lets you ask an agent for")] {
            if value.is_empty() {
                findings.push(format!("{term} (rank {rank}): missing {what}"));
            }
        }
        if !(link.starts_with("https://") || link.starts_with("http://")) {
            findings.push(format!("{term} (rank {rank}): the link must be an http(s) URL to a real project, paper or system"));
        } else if !receipts.iter().any(|r| r.url == link && r.term == term && r.found) {
            findings.push(format!("cut the citation for {term}: no receipt shows {link} uses the term"));
        }
    }
    let fields = sections.get("neighboring fields").map(|lines| bullets(lines)).unwrap_or_default();
    if !FIELDS.contains(&fields.len()) {
        findings.push(format!("give 2 or 3 neighboring fields, not {}", fields.len()));
    }
    for line in &fields {
        let name = line.split('|').next().unwrap_or_default().trim();
        if !cells(line, 4).is_some_and(|c| c.iter().all(|cell| !cell.is_empty())) {
            findings.push(format!("{name}: a neighboring field needs what carries over, where the analogy breaks and the terms that come back"));
        }
    }
    for (section, what) in [("not mentioned", "name what the description left out"), ("rewritten description", "rewrite the description with the new words")] {
        if !nonempty(sections.get(section)) {
            findings.push(format!("## {section}: {what}"));
        }
    }
    findings
}

fn template(description: &str) -> Res<String> {
    let skill = super::pstack::skill("reframe")?;
    let template = skill
        .split_once("## Chronos answer template")
        .map(|(_, template)| template.trim())
        .filter(|template| template.contains("{description}"))
        .ok_or_else(|| Failure::new("invalid_template", "reframe template has no {description} slot"))?;
    Ok(template.replace("{description}", description))
}

fn receipts(text: &str) -> Res<Vec<Receipt>> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line)
                .map_err(|e| Failure::new("invalid_argument", format!("receipt is not JSON: {e}")))?;
            match (value["url"].as_str(), value["term"].as_str(), value["found"].as_bool()) {
                (Some(url), Some(term), Some(found)) => Ok(Receipt { url: url.into(), term: term.into(), found }),
                _ => Err(Failure::new("invalid_argument", format!("receipt needs url, term and found: {line}"))),
            }
        })
        .collect()
}

fn check_files(args: &[String]) -> Res<Vec<String>> {
    let (answer, receipts_path) = match args {
        [answer] => (answer, None),
        [answer, flag, path] if flag == "--receipts" => (answer, Some(path)),
        _ => return Err(Failure::new("invalid_argument", "usage: axiom reframe --check <answer.md> [--receipts <receipts.jsonl>]")),
    };
    let read = |path: &String| std::fs::read_to_string(path).map_err(|e| Failure::new("io", format!("{path}: {e}")));
    let receipts = receipts_path.map(read).transpose()?.map(|text| receipts(&text)).transpose()?.unwrap_or_default();
    Ok(check(&read(answer)?, &receipts))
}

pub fn command(args: &[String]) -> i32 {
    if let Some(("--check", rest)) = args.split_first().map(|(flag, rest)| (flag.as_str(), rest)) {
        return match check_files(rest) {
            Ok(findings) if findings.is_empty() => {
                println!("reframe answer passes");
                0
            }
            Ok(findings) => {
                for finding in findings {
                    println!("{finding}");
                }
                1
            }
            Err(failure) => {
                eprintln!("axiom: {}", failure.message);
                2
            }
        };
    }
    let description = args.join(" ");
    if description.trim().is_empty() {
        eprintln!("usage: axiom reframe <description>");
        return 2;
    }
    match template(description.trim()) {
        Ok(answer) => {
            println!("{answer}");
            0
        }
        Err(failure) => {
            eprintln!("axiom: {}", failure.message);
            2
        }
    }
}
