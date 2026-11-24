use crate::base::{Failure, Res};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::pstack_files::FILES;

pub struct UnitAttrs {
    pub risk: Vec<String>,
    pub area: Option<String>,
    pub scope: Vec<String>,
    pub mode: String,
    pub role: String,
    pub unattended: bool,
}

pub struct Selected {
    pub skill: String,
    pub lanes: Vec<String>,
    pub text: String,
}

pub fn skill(name: &str) -> Res<String> {
    skill_asset(name)
        .map(|(_, text)| text)
        .or_else(|| {
            let (skill, reference) = name.split_once("/references/")?;
            if !valid_skill_name(skill)
                || !reference.split('/').all(|part| {
                    !matches!(part, "" | "." | "..")
                        && part.bytes().all(|ch| ch.is_ascii_alphanumeric() || b"-_.".contains(&ch))
                })
            {
                return None;
            }
            asset(&format!("pstack/skills/{name}"))
        })
        .map(str::to_owned)
        .ok_or_else(|| Failure::new("unknown_skill", format!("unknown skill: {name}")))
}

pub fn role(name: &str) -> Res<String> {
    asset(&format!("pstack/roles/{name}.md"))
        .map(str::to_owned)
        .ok_or_else(|| Failure::new("unknown_role", format!("unknown role: {name}")))
}

/// Pstack's worker.md operator rules, carried by every Chronos worker brief.
pub fn worker_rules() -> Res<String> {
    let text = asset("pstack/skills/poteto-mode/worker.md")
        .map(|text| text.replace("\r\n", "\n"))
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| Failure::new("unknown_skill", "worker.md is not installed"))?;
    Ok(format!("<worker-rules>\n{}\n</worker-rules>", text.trim_end()))
}

/// A worker brief that opens with the worker.md rules, once.
pub fn worker_brief(brief: &str) -> Res<String> {
    let rules = worker_rules()?;
    if brief.starts_with(&rules) {
        return Ok(brief.to_owned());
    }
    Ok(format!("{rules}\n{brief}"))
}

pub fn select(a: &UnitAttrs) -> Vec<Selected> {
    let mut selected: Vec<Selected> = Vec::new();
    for rule in rules().iter().filter(|rule| rule.applies(a)) {
        let index = selected.iter().position(|entry| entry.skill == rule.skill);
        let index = index.unwrap_or_else(|| {
            let text = skill(rule.skill).expect("trigger refers to an embedded Pstack skill");
            selected.push(Selected {
                skill: rule.skill.into(),
                lanes: Vec::new(),
                text,
            });
            selected.len() - 1
        });
        for lane in &rule.lanes {
            if !selected[index].lanes.iter().any(|listed| listed == lane) {
                selected[index].lanes.push((*lane).into());
            }
        }
    }
    selected
}

pub fn principle_ids() -> Vec<String> {
    FILES
        .iter()
        .filter_map(|(path, _)| {
            path.strip_prefix("pstack/principles/")?
                .strip_suffix(".md")
                .map(str::to_owned)
        })
        .collect()
}

pub fn resolve_principles(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let mut hits = Vec::new();
    for id in principle_ids() {
        let words = id.replace('-', " ");
        let full = format!("principle-{id}");
        let first = [id.as_str(), &words, &full]
            .into_iter()
            .flat_map(|name| {
                text.match_indices(name).filter_map(|(start, _)| {
                    name_boundary(&text, start, name.len()).then_some(start)
                })
            })
            .min();
        if let Some(start) = first {
            hits.push((start, id));
        }
    }
    hits.sort_unstable();
    hits.into_iter().map(|(_, id)| id).collect()
}

pub fn render_sharpen(template: &str, wish: &str) -> Res<String> {
    let wish = wish.trim();
    if wish.is_empty() {
        return Err(Failure::new("invalid_argument", "wish is empty"));
    }
    if !template.contains("{wish}") {
        return Err(Failure::new(
            "invalid_template",
            "sharpen template has no {wish} slot",
        ));
    }
    for key in ["Prototype choices:", "Owner choices:"] {
        let filled = template.lines().any(|line| {
            line.strip_prefix(key)
                .is_some_and(|value| !value.trim().is_empty())
        });
        if !filled {
            return Err(Failure::new(
                "invalid_template",
                format!("sharpen template must supply {key}"),
            ));
        }
    }
    Ok(template.replace("{wish}", wish))
}

pub fn help_command(args: &[String]) -> i32 {
    let question = args.join(" ");
    let question = question.trim();
    if question.is_empty() {
        eprintln!("usage: axiom help <question>");
        return 2;
    }
    let lookup = question.to_lowercase();
    let principle = resolve_principles(&lookup).into_iter().next();
    let routes =
        asset("pstack/skills/poteto-help/references/routes.tsv").expect("embedded help routes");
    let binding = routes
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (phrases, rest) = line.split_once('\t')?;
            let (target, example) = rest.split_once('\t')?;
            phrases
                .split('|')
                .any(|phrase| {
                    lookup
                        .match_indices(phrase)
                        .any(|(start, _)| name_boundary(&lookup, start, phrase.len()))
                })
                .then_some((target, example))
        })
        .next();
    let (name, wish) = match (&principle, binding) {
        (Some(id), _) => (id.as_str(), format!("Apply {id} to the change. Name the decision it changes and show the check that proves it.")),
        (_, Some((target, example))) => (target, example.to_owned()),
        _ => ("poteto-mode", "State the outcome you want and how we can tell it is done. Recommend a playbook before starting the work.".into()),
    };
    let (path, text) = skill_asset(name).expect("help route refers to an embedded Pstack skill");
    let summary = text.lines().find_map(|line| {
        line.strip_prefix("description:")
            .or_else(|| line.strip_prefix("### "))
    });
    println!(
        "{name}: {}\n\nWish: {wish}\nSource: {path}",
        summary.unwrap_or(name).trim().trim_matches('"')
    );
    0
}

pub fn sharpen_command(args: &[String]) -> i32 {
    let wish = args.join(" ");
    if wish.trim().is_empty() {
        eprintln!("usage: axiom sharpen <wish>");
        return 2;
    }
    let (_, skill) = skill_asset("sharpen").expect("embedded sharpen skill");
    let template = skill
        .split_once("## Chronos answer template")
        .map_or("", |(_, template)| template.trim());
    match render_sharpen(template, &wish) {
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

fn name_boundary(text: &str, start: usize, len: usize) -> bool {
    let part = |ch: char| ch.is_alphanumeric() || ch == '-' || ch == '_';
    !text[..start].chars().next_back().is_some_and(part)
        && !text[start + len..].chars().next().is_some_and(part)
}

fn asset(path: &str) -> Option<&'static str> {
    FILES
        .iter()
        .find(|(candidate, _)| *candidate == path)
        .map(|(_, text)| *text)
}

fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'-')
}

fn skill_asset(name: &str) -> Option<(&'static str, &'static str)> {
    if !valid_skill_name(name) {
        return None;
    }
    let paths = [
        format!("pstack/skills/{name}/SKILL.md"),
        format!(
            "pstack/principles/{}.md",
            name.strip_prefix("principle-").unwrap_or(name)
        ),
        format!("pstack/playbooks/{name}.md"),
    ];
    paths.iter().find_map(|path| {
        FILES
            .iter()
            .find(|(candidate, _)| candidate == path)
            .copied()
    })
}

#[derive(Default)]
struct Trigger {
    skill: &'static str,
    lanes: Vec<&'static str>,
    risk: Vec<&'static str>,
    area: Vec<&'static str>,
    mode: Vec<&'static str>,
    role: Vec<&'static str>,
    scope: Vec<Regex>,
    unattended: Option<bool>,
}

impl Trigger {
    fn applies(&self, a: &UnitAttrs) -> bool {
        let contains =
            |options: &[&str], value: &str| options.is_empty() || options.contains(&value);
        (self.risk.is_empty() || a.risk.iter().any(|risk| self.risk.contains(&risk.as_str())))
            && contains(&self.area, a.area.as_deref().unwrap_or_default())
            && contains(&self.mode, &a.mode)
            && contains(&self.role, &a.role)
            && self.unattended.is_none_or(|value| value == a.unattended)
            && (self.scope.is_empty()
                || a.scope.iter().any(|path| {
                    let path = path.replace('\\', "/");
                    self.scope.iter().any(|pattern| pattern.is_match(&path))
                }))
    }
}

fn rules() -> &'static [Trigger] {
    static TRIGGERS: OnceLock<Vec<Trigger>> = OnceLock::new();
    TRIGGERS.get_or_init(|| {
        parse_triggers(asset("pstack-triggers.toml").expect("embedded Pstack trigger table"))
            .unwrap_or_else(|err| panic!("invalid embedded Pstack trigger table: {err}"))
    })
}

fn parse_triggers(text: &'static str) -> Result<Vec<Trigger>, String> {
    let mut tables = Vec::<BTreeMap<&str, &str>>::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[trigger]]" {
            tables.push(BTreeMap::new());
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .map(|(key, value)| (key.trim(), value.trim()))
            .ok_or_else(|| format!("invalid field: {line}"))?;
        let table = tables.last_mut().ok_or("field outside [[trigger]]")?;
        if table.insert(key, value).is_some() {
            return Err(format!("duplicate field: {key}"));
        }
    }
    tables
        .into_iter()
        .map(|mut fields| {
            let skill = string(fields.remove("skill").ok_or("missing skill")?)?;
            let unattended = fields
                .remove("unattended")
                .map(str::parse)
                .transpose()
                .map_err(|_| "invalid unattended boolean")?;
            let mut list = |key| {
                fields
                    .remove(key)
                    .map(strings)
                    .transpose()
                    .map(Option::unwrap_or_default)
            };
            let result = Trigger {
                skill,
                unattended,
                lanes: list("lanes")?,
                risk: list("risk")?,
                area: list("area")?,
                mode: list("mode")?,
                role: list("role")?,
                scope: list("scope")?
                    .into_iter()
                    .map(scope_pattern)
                    .collect::<Result<_, _>>()?,
            };
            if let Some(key) = fields.keys().next() {
                return Err(format!("unknown field: {key}"));
            }
            Ok(result)
        })
        .collect()
}

fn string(value: &str) -> Result<&str, String> {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .filter(|v| !v.is_empty() && !v.contains(['"', '\\']))
        .ok_or_else(|| format!("expected non-empty quoted string: {value}"))
}

fn strings(value: &str) -> Result<Vec<&str>, String> {
    let array = value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or_else(|| format!("expected array: {value}"))?;
    array.split(',').map(|value| string(value.trim())).collect()
}

fn scope_pattern(glob: &str) -> Result<Regex, String> {
    let mut chars = glob.chars().peekable();
    let mut pattern = String::from("^");
    while let Some(ch) = chars.next() {
        match ch {
            '*' if chars.next_if_eq(&'*').is_some() => {
                if chars.next_if_eq(&'/').is_some() {
                    pattern.push_str("(?:.*/)?");
                } else {
                    pattern.push_str(".*");
                }
            }
            '*' => pattern.push_str("[^/]*"),
            '?' => pattern.push_str("[^/]"),
            ch => pattern.push_str(&regex::escape(&ch.to_string())),
        }
    }
    pattern.push('$');
    Regex::new(&pattern).map_err(|err| err.to_string())
}
