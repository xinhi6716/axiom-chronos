use crate::base::verify::Surface;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Brief {
    #[serde(default)]
    pub depends: Vec<String>,
    pub goal: String,
    pub scope: Vec<String>,
    pub verify: String,
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Surface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_feature: Option<String>,
    pub effort: Option<String>,
    pub tier: Option<String>,
    #[serde(default)]
    pub risk: Option<String>,
    pub text: String,
    #[serde(default)]
    pub contract: Vec<String>,
    #[serde(default)]
    pub test_matrix: Vec<MatrixRow>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixRow {
    pub id: String,
    pub kind: MatrixKind,
    pub file: String,
    pub case: String,
    pub assertion: String,
    pub command: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatrixKind {
    New,
    Existing,
    Check,
    Pin,
    Repro,
    Command,
    Behaviour,
    Edge,
    Failure,
}
impl MatrixKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Existing => "existing",
            Self::Check => "check",
            Self::Pin => "pin",
            Self::Repro => "repro",
            Self::Command => "command",
            Self::Behaviour => "behaviour",
            Self::Edge => "edge",
            Self::Failure => "failure",
        }
    }
}
impl std::fmt::Display for MatrixKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}
impl PartialEq<&str> for MatrixKind {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl std::str::FromStr for MatrixKind {
    type Err = String;

    fn from_str(kind: &str) -> Result<Self, Self::Err> {
        match kind {
            "new" => Ok(Self::New),
            "existing" => Ok(Self::Existing),
            "check" => Ok(Self::Check),
            "pin" => Ok(Self::Pin),
            "repro" => Ok(Self::Repro),
            "command" => Ok(Self::Command),
            "behaviour" => Ok(Self::Behaviour),
            "edge" => Ok(Self::Edge),
            "failure" => Ok(Self::Failure),
            _ => Err(format!("has an unknown TEST_MATRIX kind {kind}")),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Module {
    #[serde(default)]
    pub routing: Vec<RouteLine>,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub purpose: String,
    pub paths: Vec<String>,
    pub depends: Vec<String>,
    pub contract: String,
    pub accept_file: String,
    pub accept_command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Surface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_accept: Option<SurfaceAccept>,
    /// Plan item ids this module delivers (`SERVES`); empty in maps written before the field existed.
    #[serde(default)]
    pub serves: Vec<String>,
    #[serde(default)]
    pub new_paths: Vec<String>,
    #[serde(default)]
    pub shared_owner: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurfaceAccept {
    pub argv: Vec<String>,
}

pub use crate::codex::routing::RouteLine;

/// A plan item the map records as not built: `OUT OF SCOPE <id> <reason>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutOfScope {
    pub id: String,
    pub reason: String,
}
/// One item of `astra/plan-final.md`, a heading `### <id> <title>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub id: String,
    pub title: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Map {
    pub preamble: String,
    pub modules: Vec<Module>,
    pub full_test: Option<String>,
    #[serde(default)]
    pub out_of_scope: Vec<OutOfScope>,
}
impl Map {
    pub fn module_kind(&self, id: &str) -> Option<&str> {
        self.modules.iter().find(|m| m.id == id)?.kind.as_deref()
    }
}
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const TIERS: [&str; 3] = ["terra", "sol", "astra"];
const RISKS: [&str; 11] = [
    "trivial", "standard", "state_machine", "concurrency", "migration", "parser", "security",
    "privacy", "cross_module", "prior_failure", "novel",
];
fn is_field(line: &str, name: &str) -> bool {
    line.strip_prefix(name)
        .is_some_and(|s| s.is_empty() || s.starts_with(char::is_whitespace))
}
fn fields(text: &str, names: &[&str]) -> HashMap<String, String> {
    let mut result = HashMap::<String, String>::new();
    let mut active: Option<&str> = None;
    for line in text.lines() {
        let field = names.iter().find(|name| is_field(line, name));
        if let Some(name) = field {
            active = Some(name);
            result
                .entry(name.to_string())
                .or_default()
                .push_str(line[name.len()..].trim());
        } else if line.starts_with(char::is_whitespace) {
            if let Some(name) = active {
                let value = result.get_mut(name).unwrap();
                if !value.is_empty() {
                    value.push('\n');
                }
                value.push_str(line.trim());
            }
        } else {
            active = None;
        }
    }
    result
}
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}
fn setting(
    line: &str,
    name: &str,
    allowed: &[&str],
    slot: &mut Option<String>,
) -> Result<(), String> {
    let value = line[name.len()..].trim();
    if slot.is_some() || !allowed.contains(&value) {
        return Err(format!(
            "has invalid {name} {value:?}: give it once, as one of {}",
            allowed.join(", ")
        ));
    }
    *slot = Some(value.into());
    Ok(())
}
fn is_valid_setting(line: &str) -> bool {
    let valid = |name: &str, allowed: &[&str]| {
        is_field(line, name) && allowed.contains(&line[name.len()..].trim())
    };
    valid("EFFORT", &EFFORTS)
        || valid("TIER", &TIERS)
        || valid("TIER", &["luna"])
        || valid("RISK", &RISKS)
}
const SECTION_FIELDS: [&str; 19] = [
    "SURFACE",
    "VERIFY_FEATURE",
    "KIND",
    "GOAL",
    "SCOPE",
    "VERIFY",
    "CONTEXT",
    "EFFORT",
    "TIER",
    "RISK",
    "CONTRACT",
    "TEST_MATRIX",
    "SERVES",
    "PLAYBOOK",
    "UNCHANGED",
    "LEVER",
    "ROOT_CAUSE",
    "PROTOTYPE",
    "DECISION",
];
/// The complete SCOPE section: its own line and every following line up to the next brief field,
/// bullets and blank lines allowed. Line numbers in errors are 1-based in the whole brief.
fn scope_section(text: &str, from: usize) -> Result<Vec<String>, String> {
    let mut scope = Vec::new();
    let mut first: Option<usize> = None;
    let mut inside = false;
    for (index, line) in text.lines().enumerate().skip(from) {
        let number = index + 1;
        let field = SECTION_FIELDS.iter().find(|name| is_field(line, name));
        if let Some(name) = field {
            inside = false;
            if *name == "SCOPE" {
                if let Some(m) = first {
                    return Err(format!(
                        "has SCOPE twice: line {number} repeats line {m}"
                    ));
                }
                first = Some(number);
                inside = true;
            }
        }
        if !inside {
            continue;
        }
        let mut rest = if field.is_some() {
            &line["SCOPE".len()..]
        } else {
            line
        };
        rest = rest.trim();
        for bullet in ["- ", "* ", "+ "] {
            if let Some(r) = rest.strip_prefix(bullet) {
                rest = r;
                break;
            }
        }
        for token in words(rest) {
            if token.contains(['(', ')', '"', '`']) || token.ends_with(':') {
                return Err(format!(
                    "has SCOPE entry {token:?} on line {number} that is not a path; put notes in CONTEXT"
                ));
            }
            scope.push(token);
        }
    }
    Ok(scope)
}
fn brief_sections(body: &str, scope: &[String]) -> Result<(Vec<String>, Vec<MatrixRow>), String> {
    let (mut contract_seen, mut matrix_seen) = (false, false);
    let mut active = "";
    let mut contract = Vec::new();
    let mut raw_rows = Vec::new();
    for line in body.lines() {
        if is_field(line, "CONTEXT") {
            break;
        }
        let field = SECTION_FIELDS.iter().find(|name| is_field(line, name));
        let value = if let Some(name) = field {
            active = name;
            if *name == "CONTRACT" {
                if contract_seen {
                    return Err("has CONTRACT twice".into());
                }
                contract_seen = true;
            } else if *name == "TEST_MATRIX" {
                if matrix_seen {
                    return Err("has TEST_MATRIX twice".into());
                }
                matrix_seen = true;
            }
            &line[name.len()..]
        } else {
            line
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if active == "CONTRACT" {
            contract.push(
                value
                    .strip_prefix("- ")
                    .or_else(|| value.strip_prefix("* "))
                    .unwrap_or(value)
                    .trim()
                    .to_string(),
            );
        } else if active == "TEST_MATRIX" {
            raw_rows.push(value.to_string());
        }
    }
    if contract_seen && !matrix_seen {
        return Err("has CONTRACT without TEST_MATRIX".into());
    }
    if matrix_seen && !contract_seen {
        return Err("has TEST_MATRIX without CONTRACT".into());
    }
    Ok((contract, super::brief_gate::parse_matrix(raw_rows, scope)?))
}
pub fn parse_brief(text: &str) -> Result<Brief, String> {
    let start = text.lines().position(|line| is_field(line, "GOAL"));
    let body = start
        .map(|n| text.lines().skip(n).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let (mut depends, mut depends_seen, mut context_seen, mut body_lines) = (Vec::new(), false, false, Vec::new());
    for line in body.lines() {
        if is_field(line, "CONTEXT") { context_seen = true; }
        if !context_seen && is_field(line, "DEPENDS") {
            if depends_seen { return Err("has DEPENDS twice".into()); }
            depends_seen = true;
            for id in words(&line["DEPENDS".len()..]) {
                crate::base::require_slug("unit id", &id).map_err(|e| format!("invalid DEPENDS id {id:?}: {}", e.message))?;
                depends.push(id);
            }
        } else { body_lines.push(line); }
    }
    let body = body_lines.join("\n");
    let f = fields(&body, &SECTION_FIELDS);
    if f.get("GOAL").is_none_or(|s| s.trim().is_empty()) {
        return Err("is missing GOAL".into());
    }
    let scope = if depends_seen { scope_section(&body, 0)? } else { scope_section(text, start.unwrap_or(0))? };
    if scope.is_empty() {
        return Err("is missing SCOPE".into());
    }
    if f.get("VERIFY").is_none_or(|s| s.trim().is_empty()) {
        return Err("is missing VERIFY".into());
    }
    let (contract, test_matrix) = brief_sections(&body, &scope)?;
    let (mut effort, mut tier, mut risk) = (None, None, None);
    let mut worker_text = String::with_capacity(text.len());
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next_if(|l| !is_field(l, "GOAL")) {
        worker_text.push_str(line);
    }
    // Pasted CONTEXT can start a line with anything, so only lines before it are settings.
    while let Some(line) = lines.next_if(|l| !is_field(l, "CONTEXT")) {
        if is_field(line, "EFFORT") {
            setting(line, "EFFORT", &EFFORTS, &mut effort)?;
        } else if is_field(line, "TIER") {
            if line["TIER".len()..].trim() == "luna" {
                return Err("TIER luna is below the terra worker floor".into());
            }
            setting(line, "TIER", &TIERS, &mut tier)?;
        } else if is_field(line, "RISK") {
            setting(line, "RISK", &RISKS, &mut risk)?;
        } else if !is_field(line, "DEPENDS") {
            worker_text.push_str(line);
        }
    }
    worker_text.extend(lines);
    if let Some(stray) = worker_text.lines().find(|l| is_valid_setting(l)) {
        return Err(format!(
            "has {stray:?} outside the lines between GOAL and CONTEXT"
        ));
    }
    let setting = |key: &str| {
        let mut found = body.lines().take_while(|line| !is_field(line, "CONTEXT"))
            .filter(|line| is_field(line, key)).map(|line| line[key.len()..].trim());
        let value = found.next();
        if found.next().is_some() || value == Some("") {
            return Err(format!("give {key} once with a value"));
        }
        Ok(value)
    };
    let surface = setting("SURFACE")?.map(str::parse).transpose()?;
    let verify_feature = setting("VERIFY_FEATURE")?.map(str::to_owned);
    if let Some(feature) = &verify_feature {
        crate::base::require_slug("verification feature", feature).map_err(|error| error.message)?;
    }
    Ok(Brief {
        surface,
        verify_feature,
        depends,
        goal: f["GOAL"].clone(),
        scope,
        verify: f["VERIFY"].clone(),
        context: f.get("CONTEXT").cloned(),
        decision: body.lines().take_while(|line| !is_field(line, "CONTEXT"))
            .find_map(|line| is_field(line, "DECISION").then(|| line["DECISION".len()..].trim()))
            .filter(|value| !value.is_empty()).map(str::to_owned),
        effort,
        tier,
        risk,
        text: worker_text,
        contract,
        test_matrix,
    })
}
pub fn unit_kind(brief: &Brief) -> Option<&str> {
    brief.text.lines()
        .skip_while(|line| !is_field(line, "GOAL"))
        .take_while(|line| !is_field(line, "CONTEXT"))
        .find_map(|line| is_field(line, "KIND").then(|| line["KIND".len()..].trim()))
}

fn normalized(s: &str) -> String {
    let s = s.replace('\\', "/");
    s.trim_start_matches("./").to_string()
}
pub(super) fn repo_path_exists(repo: &std::path::Path, path: &str) -> bool {
    let path = normalized(path);
    let bytes = path.as_bytes();
    if path.starts_with('/')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || path.split('/').any(|part| part == "..")
    {
        return false;
    }
    repo.join(path).exists()
}
pub fn covers(patterns: &[String], path: &str) -> bool {
    let p = normalized(path);
    patterns.iter().any(|x| {
        let x = normalized(x);
        x == p || (x.ends_with('/') && p.starts_with(&x))
    })
}
pub fn overlaps(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| covers(b, x)) || b.iter().any(|x| covers(a, x))
}
fn backtick(s: &str) -> Option<String> {
    let (_, tail) = s.split_once('`')?;
    Some(tail.split_once('`')?.0.to_string())
}
/// A plan item id is the `id` of a change in `astra/plan.json`, which the schema leaves free:
/// any one word, without the spaces and commas that separate ids in SERVES.
fn is_plan_id(s: &str) -> bool {
    !s.is_empty() && !s.contains(|c: char| c.is_whitespace() || c == ',')
}
/// Plan items in order: each `### <id> <title>` heading outside the `## Coverage` section, whose
/// read and not-read lists may have `###` headings of their own.
pub fn parse_plan(text: &str) -> Vec<PlanItem> {
    let mut items: Vec<PlanItem> = Vec::new();
    let mut coverage = false;
    for line in text.lines() {
        if let Some(section) = line.strip_prefix("## ") {
            coverage = section.trim_start().starts_with("Coverage");
            continue;
        }
        let Some(rest) = line.strip_prefix("### ").filter(|_| !coverage) else {
            continue;
        };
        let rest = rest.trim();
        let (id, title) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let id = id.trim_end_matches(':');
        let title = title.trim().trim_start_matches([':', '-', ' ']).trim();
        if !id.is_empty() && !items.iter().any(|i| i.id == id) {
            items.push(PlanItem {
                id: id.into(),
                title: title.into(),
            });
        }
    }
    items
}
/// Every plan item must be served by a module or recorded out of scope, and the map may name no other item.
pub fn check_goals(map: &Map, plan: &[PlanItem]) -> Result<(), String> {
    if plan.is_empty() {
        return Ok(());
    }
    let known = |id: &str| plan.iter().any(|i| i.id == id);
    for m in &map.modules {
        if let Some(id) = m.serves.iter().find(|id| !known(id)) {
            return Err(format!("module {}: SERVES unknown plan item {id}", m.id));
        }
    }
    if let Some(o) = map.out_of_scope.iter().find(|o| !known(&o.id)) {
        return Err(format!("OUT OF SCOPE names unknown plan item {}", o.id));
    }
    for item in plan {
        let served = map.modules.iter().any(|m| m.serves.contains(&item.id));
        let out = map.out_of_scope.iter().any(|o| o.id == item.id);
        if !served && !out {
            return Err(format!(
                "plan item {} ({}) is not served by any module and not listed as OUT OF SCOPE",
                item.id, item.title
            ));
        }
    }
    Ok(())
}
fn routing_lines(value: Option<&String>) -> Result<Vec<RouteLine>, (&'static str, String)> {
    use crate::codex::routing::{self, Routing, Tier};
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let mut routes = Vec::new();
    for line in value.lines().filter(|l| !l.trim().is_empty()) {
        let parts: Vec<_> = line.split_whitespace().collect();
        if parts.len() < 3 {
            return Err(("routing_value", format!("invalid routing line: {line}")));
        }
        if parts.len() == 3 {
            return Err(("routing_reason", format!("missing reason: {line}")));
        }
        let (tier, effort) = parts[1]
            .split_once('/')
            .ok_or(("routing_value", format!("invalid tier/effort: {line}")))?;
        let t = routing::parse_tier(tier).map_err(|e| ("routing_value", e))?;
        let e = routing::parse_effort(effort).map_err(|e| ("routing_value", e))?;
        let risk: routing::Risk =
            serde_json::from_value(serde_json::Value::String(parts[2].into()))
                .map_err(|e| ("routing_value", e.to_string()))?;
        if t == Tier::Luna {
            return Err(("routing_luna", "luna is not valid in maps".into()));
        }
        let reason = parts[3..].join(" ");
        routing::check_rubric(&Routing {
            tier: t,
            effort: e,
            risk: Some(risk),
            reason: reason.clone(),
        })
        .map_err(|e| ("routing_rubric", e))?;
        routes.push(RouteLine {
            key: parts[0].into(),
            tier: tier.into(),
            effort: effort.into(),
            risk: parts[2].into(),
            reason,
        });
    }
    if !routes.iter().any(|r| r.key == "default") {
        return Err(("routing_default", "ROUTING needs a default".into()));
    }
    Ok(routes)
}
fn module_surface(
    fields: &HashMap<String, String>,
    accept: &str,
) -> Result<(Option<Surface>, Option<SurfaceAccept>), String> {
    let surface: Option<Surface> = fields.get("SURFACE").map(|value| value.parse()).transpose()?;
    match (surface, fields.get("SURFACE_ACCEPT")) {
        (None, None) => Ok((None, None)),
        (None, Some(_)) => Err("SURFACE_ACCEPT requires SURFACE".into()),
        (Some(surface), driver) => {
            let refusal = || format!("{} SURFACE requires a SURFACE_ACCEPT command executed by ACCEPT", surface.as_str());
            let driver = driver.ok_or_else(refusal)?;
            let command = backtick(driver).unwrap_or_else(|| driver.clone());
            let steps = super::brief_gate::portable_steps(&command).map_err(|_| refusal())?;
            let [argv] = steps.as_slice() else { return Err(refusal()); };
            let accept_steps = super::brief_gate::portable_steps(accept).map_err(|_| refusal())?;
            if !accept_steps.contains(argv) {
                return Err(refusal());
            }
            Ok((Some(surface), Some(SurfaceAccept { argv: argv.clone() })))
        }
    }
}

pub fn parse_map(text: &str) -> Result<Map, String> {
    let mut preamble = String::new();
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut full_test = None;
    let mut out_of_scope: Vec<OutOfScope> = Vec::new();
    for line in text.lines() {
        if let Some(v) = line
            .strip_prefix("OUT OF SCOPE")
            .filter(|v| v.starts_with(char::is_whitespace))
        {
            let (id, reason) = v
                .trim()
                .split_once(char::is_whitespace)
                .unwrap_or((v.trim(), ""));
            let id = id.trim_end_matches(':');
            if !is_plan_id(id) || reason.trim().is_empty() {
                return Err(format!(
                    "OUT OF SCOPE needs a plan item id and a reason, got {:?}",
                    line.trim()
                ));
            }
            if out_of_scope.iter().any(|o| o.id == id) {
                return Err(format!("OUT OF SCOPE {id}: duplicate"));
            }
            out_of_scope.push(OutOfScope {
                id: id.into(),
                reason: reason.trim().into(),
            });
            continue;
        }
        if let Some(v) = line
            .strip_prefix("FULL TEST")
            .filter(|v| v.is_empty() || v.starts_with(char::is_whitespace))
        {
            full_test = Some(backtick(v).unwrap_or_else(|| v.trim().into()));
            break;
        }
        if let Some(id) = line.strip_prefix("## ") {
            sections.push((id.trim().into(), String::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        } else {
            preamble.push_str(line);
            preamble.push('\n');
        }
    }
    let mut modules: Vec<Module> = Vec::new();
    for (id, body) in sections {
        let f = fields(
            &body,
            &[
                "PURPOSE",
                "KIND",
                "SURFACE",
                "SURFACE_ACCEPT",
                "PATHS",
                "DEPENDS",
                "CONTRACT",
                "ACCEPT",
                "SERVES",
                "NEW_PATHS",
                "SHARED_OWNER",
                "ROUTING",
            ],
        );
        if modules.iter().any(|m| m.id == id) {
            return Err(format!("module {id}: duplicate id"));
        }
        for n in ["PURPOSE", "PATHS", "DEPENDS", "CONTRACT", "ACCEPT"] {
            if f.get(n).is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("module {id}: missing {n}"));
            }
        }
        let depends = if f["DEPENDS"].trim() == "none" {
            vec![]
        } else {
            words(&f["DEPENDS"])
        };
        if f["DEPENDS"].trim() != "none" && depends.is_empty() {
            return Err(format!("module {id}: missing DEPENDS"));
        }
        for dep in &depends {
            if !modules.iter().any(|m| m.id == *dep) {
                return Err(format!("module {id}: unknown or later dependency {dep}"));
            }
        }
        let paths = words(&f["PATHS"]);
        if paths.is_empty() {
            return Err(format!("module {id}: missing PATHS"));
        }
        let owners = words(f.get("SHARED_OWNER").map_or("", String::as_str));
        if f.contains_key("SHARED_OWNER") && owners.len() != 1 {
            return Err(format!("module {id}: SHARED_OWNER needs one module id"));
        }
        let shared_owner = owners.first().cloned();
        for m in &modules {
            if overlaps(&paths, &m.paths)
                && ![shared_owner.as_deref(), m.shared_owner.as_deref()]
                    .iter()
                    .flatten()
                    .any(|owner| *owner == id || *owner == m.id)
            {
                return Err(format!("module {id}: PATHS overlap module {}", m.id));
            }
        }
        let accept = &f["ACCEPT"];
        let first = accept
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(',');
        let command = backtick(accept).unwrap_or_else(|| {
            accept
                .split_once(char::is_whitespace)
                .map(|(_, rest)| rest.trim().to_string())
                .unwrap_or_default()
        });
        if first.is_empty() || command.is_empty() {
            return Err(format!("module {id}: missing ACCEPT"));
        }
        let serves = words(f.get("SERVES").map_or("", String::as_str));
        if let Some(bad) = serves.iter().find(|s| !is_plan_id(s)) {
            return Err(format!("module {id}: invalid SERVES item {bad:?}"));
        }
        if f.contains_key("SERVES") && serves.is_empty() {
            return Err(format!("module {id}: empty SERVES; omit the field instead"));
        }
        if let Some(s) = serves
            .iter()
            .find(|s| out_of_scope.iter().any(|o| &o.id == *s))
        {
            return Err(format!(
                "module {id}: SERVES {s}, which is also OUT OF SCOPE"
            ));
        }
        let routing = routing_lines(f.get("ROUTING"))
            .map_err(|(kind, msg)| format!("module {id}: {kind}: {msg}"))?;
        let (surface, surface_accept) = module_surface(&f, &command)
            .map_err(|error| format!("module {id}: {error}"))?;
        modules.push(Module {
            surface,
            surface_accept,
            routing,
            id,
            kind: f.get("KIND").filter(|kind| !kind.is_empty()).cloned(),
            serves,
            new_paths: words(f.get("NEW_PATHS").map_or("", String::as_str)),
            shared_owner,
            purpose: f["PURPOSE"].clone(),
            paths,
            depends,
            contract: f["CONTRACT"].clone(),
            accept_file: first.into(),
            accept_command: command,
        });
    }
    let routed_count = modules.iter().filter(|m| !m.routing.is_empty()).count();
    if routed_count > 0 && routed_count != modules.len() {
        return Err("routing_partial: not every module has ROUTING".into());
    }
    Ok(Map {
        preamble,
        modules,
        full_test,
        out_of_scope,
    })
}

mod map_lint;
pub use map_lint::*;
