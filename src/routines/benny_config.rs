use super::followup::{valid_repo, Issue, RoutineWork};
use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub const CONFIG: &str = ".axiom/routines/benny.json";
pub const FEATURE_MAP: &str = ".axiom/routines/feature-map.md";
pub const ROUTING_MAP: &str = ".axiom/routines/routing.toml";

pub fn key_disposition(_: &str) -> Option<&'static str> {
    None
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BennyConfig {
    pub schema_version: u32,
    pub repo: String,
    pub triage_identity: String,
    #[serde(default)]
    pub bots: Vec<String>,
    pub verdict_wait_minutes: u32,
    pub triage_follow_up_minutes: u32,
    pub scope: std::path::PathBuf,
}

fn account(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

fn local_file(project: &Path, name: &str, kind: &str) -> Res<std::path::PathBuf> {
    let unavailable = || Failure::new(kind, format!("a regular project-owned {name} is required"));
    let project = project.canonicalize().map_err(|_| unavailable())?;
    let expected = project.join(name);
    let actual = expected.canonicalize().map_err(|_| unavailable())?;
    if actual != expected || !actual.is_file() {
        return Err(unavailable());
    }
    Ok(actual)
}

impl BennyConfig {
    pub fn load(project: &Path, issue: &Issue, work: &dyn RoutineWork) -> Res<Self> {
        let path = local_file(project, CONFIG, "missing_benny_config")?;
        let invalid =
            |e: &dyn std::fmt::Display| Failure::new("invalid_benny_config", e.to_string());
        let bytes = fs::read(path).map_err(|e| invalid(&e))?;
        let config: Self = serde_json::from_slice(&bytes).map_err(|e| invalid(&e))?;
        if config.schema_version != 1
            || !valid_repo(&config.repo)
            || !config.repo.eq_ignore_ascii_case(&issue.repo)
            || !account(&config.triage_identity)
            || config.bots.iter().any(|s| !account(s))
            || config.verdict_wait_minutes == 0
            || config.triage_follow_up_minutes == 0
            || !super::followup::relative(&config.scope)
        {
            return Err(invalid(
                &"invalid repository, identity, deadline or fix scope",
            ));
        }
        work.check_verify_harness(project)?;
        let map = local_file(project, FEATURE_MAP, "missing_feature_map")?;
        work.check_feature_map(&map)?;
        for name in ["why", "tdd", "unslop", "principles"] {
            if work.skill(name).map_or(true, |text| text.trim().is_empty()) {
                return Err(Failure::new(
                    "missing_shared_skill",
                    format!("missing Benny dependency {name}"),
                ));
            }
        }
        config.routes(project)?;
        Ok(config)
    }

    pub fn routes(&self, project: &Path) -> Res<Routes> {
        if fs::symlink_metadata(project.join(ROUTING_MAP))
            .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(Routes::default());
        }
        let file = local_file(project, ROUTING_MAP, "invalid_routing")?;
        let text = fs::read_to_string(file)
            .map_err(|err| Failure::new("invalid_routing", err.to_string()))?;
        Routes::parse(&text)
    }
}

#[derive(Default)]
pub struct Routes(Vec<Route>);

#[derive(Default)]
struct Route {
    error_signature: Option<String>,
    area: Option<String>,
    code_path_glob: Option<String>,
    destination: Option<String>,
}

impl Routes {
    pub fn parse(text: &str) -> Res<Self> {
        let invalid = || {
            Failure::new(
                "invalid_routing",
                "expected [[rule]] with a stable matcher and destination",
            )
        };
        let mut rules: Vec<Route> = Vec::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            if line == "[[rule]]" {
                rules.push(Route::default());
                continue;
            }
            let rule = rules.last_mut().ok_or_else(invalid)?;
            let (key, literal) = line.split_once('=').ok_or_else(invalid)?;
            let value: String = serde_json::from_str(literal.trim()).map_err(|_| invalid())?;
            let field = match key.trim() {
                "error_signature" => &mut rule.error_signature,
                "area" => &mut rule.area,
                "code_path_glob" => &mut rule.code_path_glob,
                "destination" => &mut rule.destination,
                _ => return Err(invalid()),
            };
            if field.is_some() || value.trim().is_empty() || value.contains('\n') {
                return Err(invalid());
            }
            *field = Some(value);
        }
        if rules.iter().any(|r| {
            r.destination.is_none()
                || (r.area.is_none() && r.code_path_glob.is_none() && r.error_signature.is_none())
                || r.code_path_glob
                    .as_deref()
                    .is_some_and(|glob| glob.chars().all(|c| matches!(c, '*' | '?' | '/')))
        }) {
            return Err(invalid());
        }
        Ok(Self(rules))
    }

    pub fn destination(
        &self,
        report: &str,
        area: Option<&str>,
        path: Option<&str>,
    ) -> Option<&str> {
        self.0
            .iter()
            .find(|rule| {
                rule.error_signature
                    .as_deref()
                    .is_none_or(|s| report.contains(s))
                    && rule.area.as_deref().is_none_or(|a| Some(a) == area)
                    && rule
                        .code_path_glob
                        .as_deref()
                        .is_none_or(|pattern| path.is_some_and(|p| glob_matches(pattern, p)))
            })
            .and_then(|r| r.destination.as_deref())
    }
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    let mut expression = String::from("\\A");
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.next_if_eq(&'*').is_some() => expression.push_str(".*"),
            '*' => expression.push_str("[^/]*"),
            '?' => expression.push_str("[^/]"),
            _ => expression.push_str(&regex::escape(&c.to_string())),
        }
    }
    expression.push_str("\\z");
    regex::Regex::new(&expression).is_ok_and(|r| r.is_match(path))
}
