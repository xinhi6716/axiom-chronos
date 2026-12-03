mod coverage;
use super::{
    asset,
    budgets::Role,
    calls::{self, EngineCall},
    kinds, policy,
};
use crate::{
    base::{self, Failure, Res},
    codex::AppServer,
    orch::{
        self,
        events::{self, Event},
    },
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub enum Case {
    NeedsCheck {
        unit: String,
        finding: usize,
        needs: String,
    },
    FixRounds {
        unit: String,
    },
    SelfCheckCoverage {
        unit: String,
        report_sha256: String,
    },
    CloseAsk {
        question: String,
    },
    CouncilDispute {
        claim: String,
        positions: Vec<String>,
    },
}
#[derive(Debug, Clone)]
pub struct Evidence {
    pub id: String,
    pub path: Option<PathBuf>,
    pub text: String,
}
#[derive(Debug, Clone)]
pub enum Outcome {
    Ruled(Ruling),
    Person { reason: String },
}
#[derive(Debug, Clone)]
pub struct Ruling {
    pub id: String,
    pub decision: String,
    pub reason: String,
    pub evidence: Vec<String>,
    pub answer: Option<String>,
}
impl Case {
    fn name(&self) -> &'static str {
        match self {
            Self::NeedsCheck { .. } => "needs_check",
            Self::FixRounds { .. } | Self::SelfCheckCoverage { .. } => "fix_rounds",
            Self::CloseAsk { .. } => "close_ask",
            Self::CouncilDispute { .. } => "council_dispute",
        }
    }
    fn unit(&self) -> Option<&str> {
        match self {
            Self::NeedsCheck { unit, .. } | Self::FixRounds { unit } | Self::SelfCheckCoverage { unit, .. } => Some(unit),
            _ => None,
        }
    }
    fn subject(&self) -> String {
        match self {
            Self::NeedsCheck { unit, finding, .. } => format!("{unit}#{finding}"),
            Self::FixRounds { unit } | Self::SelfCheckCoverage { unit, .. } => unit.clone(),
            Self::CloseAsk { question } => question.clone(),
            Self::CouncilDispute { claim, .. } => claim.clone(),
        }
    }
    fn description(&self) -> String {
        match self {
            Self::NeedsCheck {
                unit,
                finding,
                needs,
            } => format!("Needs check: unit {unit}, finding {finding}, needs {needs}"),
            Self::FixRounds { unit } => format!("Fix rounds: unit {unit}"),
            Self::SelfCheckCoverage { unit, .. } => format!(
                "Fix rounds: unit {unit}. Waive only supplemental untested findings, and only if each required CONTRACT behavior is already evidenced. Block if any finding is a defect or a material missing check. Cite the self-check report and runtime evidence."),

            Self::CloseAsk { question } => format!("Question: {question}"),
            Self::CouncilDispute { claim, positions } => {
                format!("Claim: {claim}\nPositions:\n{}", positions.join("\n"))
            }
        }
    }
    fn fix_unit(&self) -> Option<&str> {
        match self {
            Self::FixRounds { unit } | Self::SelfCheckCoverage { unit, .. } => Some(unit),
            _ => None,
        }
    }
    fn allowed(&self, d: &str) -> bool {
        match self {
            Self::NeedsCheck { .. } => matches!(d, "pass" | "block"),
            Self::FixRounds { .. } | Self::SelfCheckCoverage { .. } => matches!(d, "waive" | "block"),
            _ => matches!(d, "answer" | "block"),
        }
    }
}
fn person(store: &Path, case: &Case, reason: &str) -> Res<Outcome> {
    events::append_event(
        store,
        kinds::PERSON_REQUEST,
        None,
        case.unit(),
        json!({"case":case.name(),"reason":reason}),
    )?;
    Ok(Outcome::Person {
        reason: reason.into(),
    })
}
fn failed(store: &Path, case: &Case, error: Failure) -> Res<Outcome> {
    events::append_event(
        store,
        "adjudication_failed",
        None,
        case.unit(),
        json!({"case":case.name(),"error_kind":error.kind,"error":error.message}),
    )?;
    person(store, case, "failed")
}
fn line(store: &Path, text: &str) -> Res<()> {
    fs::create_dir_all(store).map_err(|e| Failure::new("io", e.to_string()))?;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(store.join("decisions.md"))
        .map_err(|e| Failure::new("io", e.to_string()))?;
    writeln!(f, "{}", text.replace(['\r', '\n'], " "))
        .map_err(|e| Failure::new("io", e.to_string()))
}
pub fn adjudicate(
    codex: &AppServer,
    store: &Path,
    repo: &Path,
    case: &Case,
    evidence: Vec<Evidence>,
    reserved: bool,
) -> Res<Outcome> {
    let family = base::family_of(&policy::effective_models(None, store)?.models.core.planning);
    adjudicate_from(codex, store, repo, case, evidence, reserved, family)
}

pub(crate) fn adjudicate_from(
    codex: &AppServer,
    store: &Path,
    repo: &Path,
    case: &Case,
    evidence: Vec<Evidence>,
    reserved: bool,
    author: base::Family,
) -> Res<Outcome> {
    if reserved
        || match case {
            Case::CloseAsk { question } => is_reserved(question),
            Case::CouncilDispute { claim, .. } => is_reserved(claim),
            _ => false,
        }
    {
        return person(store, case, "reserved");
    }
    let p = policy::load(store)?.adjudicator;
    if !p.enabled {
        return person(store, case, "disabled");
    }
    if evidence.is_empty() {
        return person(store, case, "missing_evidence");
    }
    let premise = case.fix_unit().map(|unit| orch::premise::require_standing_receipt(store, unit, Some(repo))).transpose()?;
    let why = match &premise {
        Some(premise) => match match case {
            Case::SelfCheckCoverage { .. } => coverage::premise_trail(store, premise),
            _ => why_trail(store, repo, &premise.unit),
        } {
            Ok(trail) => trail,
            Err(error) => return failed(store, case, error),
        },
        None => WhyTrail::default(),
    };
    let trail = why.citations();
    let mut pack = format!(
        "{}\n{}",
        asset("roles/adjudicator.md").unwrap_or_default(),
        case.description()
    );
    for item in &evidence {
        pack.push_str(&format!("\n[{}] {}", item.id, item.text));
    }
    if case.fix_unit().is_some() {
        let record = json!({"commits":why.commits,"pr_discussions":why.discussions,"sources":why.sources,"runtime_records":why.runtime_records});
        pack.push_str(&format!("\n{}\nWhy record trail: {record}", super::pstack::skill("why")?));
        events::append_event(store, "why_trail", None, case.unit(), record)?;
    }
    let mut call = EngineCall {
        role: Role::Adjudicator,
        case: case.name(),
        pack,
        cwd: repo,
        schema: ruling_schema(),
        timeout_s: 600,
    };
    let response = |call: &EngineCall<'_>| match author {
        base::Family::Anthropic | base::Family::Google => calls::astra_max(codex, store, call),
        base::Family::OpenAi => calls::claude_quick(store, call, "sonnet"),
        base::Family::Unknown => Err(Failure::new("unknown_family", "cannot select an independent adjudicator")),
    };
    let mut value = match response(&call) {
        Ok(v) => v,
        Err(e) => return failed(store, case, e),
    };
    if let Some(answer) = value.get("why_answer") {
        if let Err(err) = validate_why_answer(answer, &trail) {
            call.pack.push_str(&format!("\nThe why answer was refused. {}", err.message));
            value = match response(&call) {
                Ok(value) => value,
                Err(err) => return failed(store, case, err),
            };
            match value.get("why_answer") {
                Some(answer) => {
                    if let Err(err) = validate_why_answer(answer, &trail) {
                        return failed_why(store, case, err, &trail);
                    }
                }
                None => return failed_why(store, case, Failure::new("invalid_response", "missing retried why answer"), &trail),
            }
        }
    }
    let confidence = match response_confidence(&value, repo, store) {
        Ok(confidence) => confidence,
        Err(err) => return failed(store, case, err),
    };
    let parsed = || -> Option<(String, String, Vec<String>, Option<String>)> {
        let decision = value.get("decision")?.as_str()?.to_owned();
        let reason = value.get("reason")?.as_str()?.to_owned();
        let ids = value
            .get("evidence")?
            .as_array()?
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let answer = match value.get("answer") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str()?.to_owned()),
        };
        Some((decision, reason, ids, answer))
    };
    let Some((decision, reason, ids, answer)) = parsed() else {
        return failed(store, case, Failure::new("invalid_response", "invalid adjudication response"));
    };
    if !case.allowed(&decision) || reason.trim().is_empty() {
        return failed(store, case, Failure::new("invalid_response", "missing reason or invalid decision for case"));
    }
    let cited: Vec<_> = evidence.iter().filter(|e| ids.contains(&e.id)).collect();
    if decision == "pass" && cited.is_empty() {
        return person(store, case, "missing_evidence");
    }
    if decision == "waive" {
        let mut found = false;
        for path in cited.iter().filter_map(|e| e.path.as_deref()) {
            if artifact_path(repo, store, path)?.is_some() {
                found = true;
                break;
            }
        }
        if !found {
            return person(store, case, "missing_runtime_artifact");
        }
        if trail.is_empty() || value.get("why_answer").is_none() {
            return person(store, case, "missing_why_trail");
        }
    }
    if let Case::SelfCheckCoverage { unit, .. } = case {
        let reports = [super::self_check::report_path(store, unit), super::self_check::waiver::archive(store, unit)];
        if decision == "waive" && (!cited.iter().any(|e| e.path.as_ref().is_some_and(|p| reports.contains(p)))
            || !cited.iter().any(|e| e.path.as_ref().is_some_and(|p| !reports.contains(p))))
        {
            return person(store, case, "missing_coverage_evidence");
        }
    }
    let subject = case.subject();
    if let (Some(unit), Some(before)) = (case.fix_unit(), &premise) {
        if orch::premise::require_standing_receipt(store, unit, Some(repo))? != *before {
            return Err(Failure::new("premise_check", "the verified premise changed during adjudication"));
        }
    }
    let id = orch::with_lock(store, false, || {
        if let (Some(unit), Some(before)) = (case.fix_unit(), &premise) {
            if orch::premise::standing_receipt(store, unit)? != *before {
                return Err(Failure::new("premise_check", "the verified premise changed during adjudication"));
            }
        }
        let count = events::read_events(store, 0)?
            .iter()
            .filter(|e| e.kind == kinds::ADJUDICATION)
            .count()
            .checked_add(1)
            .ok_or_else(|| Failure::new("overflow", "adjudication count overflow"))?;
        let id = format!("adj-{count}");
        let mut data = json!({"id":id,"case":case.name(),"subject":subject,"decision":decision,"reason":reason,"evidence":ids,
            "confidence":confidence,"quote":value.get("quote"),"searched":value.get("searched"),
            "why_answer":value.get("why_answer"),"on_behalf_of_person":true});
        if let Some(premise) = &premise {
            data["premise"] = premise.binding();
        }
        if let Case::SelfCheckCoverage { report_sha256, .. } = case {
            data["selfcheck_sha256"] = json!(report_sha256);
        }
        events::append_event(store, kinds::ADJUDICATION, None, case.unit(), data)?;
        line(
            store,
            &format!(
                "- [adjudicator {id}] {} {subject}: {decision}: {reason} (evidence: {})",
                case.name(),
                ids.join(", ")
            ),
        )?;
        Ok(id)
    })?;
    Ok(Outcome::Ruled(Ruling {
        id,
        decision,
        reason,
        evidence: ids,
        answer,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cited {
    quote: String,
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inferred {
    claim: String,
    basis: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unanswered {
    question: String,
    searched: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WhyAnswer {
    cited: Vec<Cited>,
    inferred: Vec<Inferred>,
    unanswered: Vec<Unanswered>,
}

fn validate_why_answer(value: &Value, trail: &BTreeMap<String, String>) -> Res<()> {
    let invalid = |message| Failure::new("invalid_why_answer", message);
    let answer: WhyAnswer = serde_json::from_value(value.clone())
        .map_err(|err| Failure::new("invalid_why_answer", err.to_string()))?;
    if answer.cited.is_empty() && answer.unanswered.is_empty() {
        return Err(invalid("a why answer without a citation must record an unanswered question"));
    }
    for citation in answer.cited {
        if citation.quote.trim().is_empty()
            || !trail.get(&citation.source).is_some_and(|text| text.contains(&citation.quote))
        {
            return Err(invalid("why citation does not match the record trail"));
        }
    }
    if answer.inferred.iter().any(|item| item.claim.trim().is_empty() || item.basis.trim().is_empty())
        || answer.unanswered.iter().any(|item| item.question.trim().is_empty()
            || item.searched.is_empty() || item.searched.iter().any(|source| source.trim().is_empty()))
    {
        return Err(invalid("empty inference or unanswered evidence"));
    }
    Ok(())
}

pub(crate) fn response_confidence(value: &Value, repo: &Path, store: &Path) -> Res<super::lanes::Confidence> {
    use super::lanes::Confidence;
    let invalid = |message| Failure::new("invalid_response", message);
    match value.get("confidence") {
        None => Ok(Confidence::Inferred),
        Some(Value::String(kind)) if kind == "inferred" => Ok(Confidence::Inferred),
        Some(Value::String(kind)) if kind == "direct" => {
            if value["quote"].as_str().is_some_and(|quote| {
                super::lanes::resolving_quote(quote, repo) || super::lanes::resolving_quote(quote, store)
            }) {
                Ok(Confidence::Direct)
            } else {
                Err(invalid("direct claim requires a resolving quote"))
            }
        }
        Some(Value::String(kind)) if kind == "unknown" => {
            if value["searched"].as_array().is_some_and(|sources| {
                !sources.is_empty() && sources.iter().all(|source| source.as_str().is_some_and(|s| !s.trim().is_empty()))
            }) {
                Ok(Confidence::Unknown)
            } else {
                Err(invalid("unknown claim requires searched sources"))
            }
        }
        _ => Err(invalid("invalid confidence tier")),
    }
}

pub(crate) fn ruling_schema() -> Value {
    let mut schema = json!({"type":"object","required":["decision","reason","evidence"],"additionalProperties":false,
        "properties":{
            "decision":{"type":"string"},
            "reason":{"type":"string"},
            "evidence":{"type":"array","items":{"type":"string"}},
            "answer":{"type":"string"},
            "why_answer":{"type":"object","properties":{
                "cited":{"type":"array","items":{"type":"object","properties":{
                    "quote":{"type":"string"},"source":{"type":"string"}
                }}},
                "inferred":{"type":"array","items":{"type":"object","properties":{
                    "claim":{"type":"string"},"basis":{"type":"string"}
                }}},
                "unanswered":{"type":"array","items":{"type":"object","properties":{
                    "question":{"type":"string"},"searched":{"type":"array","items":{"type":"string"}}
                }}}
            }}
        }
    });
    confidence_fields(&mut schema["properties"]);
    schema
}

pub(crate) fn confidence_fields(properties: &mut Value) {
    properties["confidence"] = json!({"enum":["direct","inferred","unknown"]});
    properties["quote"] = json!({"type":"string"});
    properties["searched"] = json!({"type":"array","items":{"type":"string"}});
}

fn failed_why(store: &Path, case: &Case, error: Failure, trail: &BTreeMap<String, String>) -> Res<Outcome> {
    events::append_event(store, "why_unanswered", None, case.unit(), json!({
        "confidence":"unknown","reason":error.message,"searched":trail.keys().collect::<Vec<_>>()
    }))?;
    failed(store, case, error)
}

#[derive(Default)]
struct WhyTrail {
    commits: BTreeMap<String, String>,
    discussions: BTreeMap<String, String>,
    sources: Vec<Value>,
    runtime_records: BTreeMap<String, String>,
}

impl WhyTrail {
    fn citations(&self) -> BTreeMap<String, String> {
        self.commits.iter().chain(&self.discussions).chain(&self.runtime_records)
            .map(|(key, value)| (key.clone(), value.clone())).collect()
    }
}

fn github_command(repo: &Path, argv: &[String], args: &[&str]) -> Res<Vec<u8>> {
    let mut command = base::proc::command(argv);
    command.current_dir(repo).env("GH_PROMPT_DISABLED", "1").args(args);
    super::lanes::command_output(&mut command, "github")
}

fn github_available(repo: &Path) -> Res<Option<Vec<String>>> {
    let command = match base::resolve_command("AXIOM_GH_CMD", "gh") {
        Ok(command) => command,
        Err(error) if error.kind == "not_installed" => return Ok(None),
        Err(error) => return Err(error),
    };
    match github_command(repo, &command, &["auth", "status"]) {
        Ok(_) => Ok(Some(command)),
        Err(error) if error.kind == "github" && !error.message.contains("403") => Ok(None),
        Err(error) => Err(error),
    }
}

fn pr_numbers(commits: &BTreeMap<String, String>) -> Res<BTreeSet<u64>> {
    static PR: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let pattern = PR.get_or_init(|| Regex::new(r"(?m)(?:^Merge pull request #([0-9]+)\b|\(#([0-9]+)\)$)")
        .expect("PR title pattern"));
    commits.values().flat_map(|message| pattern.captures_iter(message)).map(|capture| {
        capture.get(1).or_else(|| capture.get(2)).unwrap().as_str().parse::<u64>()
            .ok().filter(|number| *number != 0)
            .ok_or_else(|| Failure::new("invalid_pr_number", "invalid PR reference in a commit"))
    }).collect()
}

fn thin_trail_sources(store: &Path, repo: &Path, unit: &str,
    locations: &BTreeSet<(String, usize)>, github: Option<&[String]>) -> Res<Vec<Value>> {
    let mut rows = Vec::new();
    let roster = include_str!("../../engine/pstack/sources.toml");
    for entry in roster.lines().filter_map(|line| line.strip_prefix("id = ")) {
        let id: String = serde_json::from_str(entry).map_err(|e| Failure::new("invalid_why_sources", e.to_string()))?;
        let result = match id.as_str() {
            "git" => {
                let mut command = base::proc::checked_cmd("git")?;
                let output = super::lanes::command_output(command.current_dir(repo).args(["notes","list"]), "git")?;
                let text = String::from_utf8(output).map_err(|err| Failure::new("git", err.to_string()))?;
                if text.trim().is_empty() { Value::Null } else { json!(text) }
            }
            "github" if github.is_some() => {
                let query = locations.iter().map(|(path, _)| path.as_str()).collect::<BTreeSet<_>>()
                    .into_iter().collect::<Vec<_>>().join(" ");
                let data = github_command(repo, github.unwrap(),
                    &["pr","list","--state","all","--search",&query,"--json","number,title,body"])?;
                let found: Vec<Value> = serde_json::from_slice(&data)
                    .map_err(|err| Failure::new("github", err.to_string()))?;
                if found.is_empty() { Value::Null } else { json!(found) }
            }
            _ => {
                let row = json!({"source":id,"status":"skipped","reason":"no connector"});
                events::append_event(store, "why_source", None, Some(unit), row.clone())?;
                rows.push(row);
                continue;
            }
        };
        let row = json!({"source":id,"status":"completed","result":result});
        events::append_event(store, "why_source", None, Some(unit), row.clone())?;
        rows.push(row);
    }
    Ok(rows)
}

fn why_trail(store: &Path, repo: &Path, unit: &str) -> Res<WhyTrail> {
    base::require_slug("unit", unit)?;
    let Some(verdict) = orch::read_verdict(store, unit)? else { return Ok(WhyTrail::default()); };
    let mut locations = BTreeSet::new();
    for finding in verdict.findings {
        let Some((file, row)) = finding.location.rsplit_once(':') else { continue; };
        let path = Path::new(file);
        let Ok(row) = row.parse::<usize>() else { continue; };
        if row == 0 || path.as_os_str().is_empty()
            || !path.components().all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            continue;
        }
        locations.insert((file.to_owned(), row));
    }
    collect_why_trail(store, repo, unit, &locations)
}

pub(super) fn comment_why_trail(
    store: &Path, repo: &Path, unit: &str, path: &str, line: usize,
) -> Res<Value> {
    let trail = collect_why_trail(store, repo, unit, &BTreeSet::from([(path.to_owned(), line)]))?;
    Ok(json!({"commits":trail.commits,"pr_discussions":trail.discussions,"sources":trail.sources}))
}

fn collect_why_trail(
    store: &Path, repo: &Path, unit: &str, locations: &BTreeSet<(String, usize)>,
) -> Res<WhyTrail> {
    let mut history = WhyTrail::default();
    for (file, row) in locations {
        let mut command = base::proc::checked_cmd("git")?;
        let output = super::lanes::command_output(command.current_dir(repo)
            .args(["log","--no-patch","--format=%H%x00%B%x00","-L",&format!("{row},{row}:{file}")]), "git")
            .map_err(|err| Failure::new(&err.kind, format!("why trail for {file}:{row}: {}", err.message)))?;
        let text = String::from_utf8(output).map_err(|err| Failure::new("git", err.to_string()))?;
        let mut fields = text.split('\0');
        while let Some(id) = fields.next().map(str::trim).filter(|id| !id.is_empty()) {
            let message = fields.next().ok_or_else(|| Failure::new("git", "incomplete record trail"))?;
            if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Failure::new("git", "invalid commit ID in record trail"));
            }
            history.commits.insert(id.into(), message.to_owned());
        }
    }
    if locations.is_empty() {
        return Ok(history);
    }
    let numbers = pr_numbers(&history.commits)?;
    let no_commit_body = history.commits.values().all(|message| message.lines().skip(1).all(|line| line.trim().is_empty()));
    let github = if no_commit_body || !numbers.is_empty() { github_available(repo)? } else { None };
    if let Some(argv) = &github {
        for number in numbers {
            let output = github_command(repo, argv, &["pr","view",&number.to_string(),"--json","number,body,comments,reviews"])?;
            let discussion: Value = serde_json::from_slice(&output).map_err(|err| Failure::new("github", err.to_string()))?;
            if discussion["number"].as_u64() != Some(number)
                || !discussion["body"].is_string() || !discussion["comments"].is_array() || !discussion["reviews"].is_array()
            {
                return Err(Failure::new("github", "invalid or mismatched PR discussion"));
            }
            let mut text = discussion["body"].as_str().unwrap().to_owned();
            for item in discussion["comments"].as_array().unwrap().iter().chain(discussion["reviews"].as_array().unwrap()) {
                if let Some(body) = item["body"].as_str() {
                    text.push('\n');
                    text.push_str(body);
                }
            }
            history.discussions.insert(format!("pr:{number}"), text);
        }
    } else if !numbers.is_empty() {
        events::append_event(store, "why_pr_discussion", None, Some(unit),
            json!({"status":"skipped","reason":"no connector","pull_requests":numbers}))?;
    }
    if no_commit_body && history.discussions.values().all(|text| text.trim().is_empty()) {
        history.sources = thin_trail_sources(store, repo, unit, locations, github.as_deref())?;
    }
    Ok(history)
}
pub use crate::base::goal::is_reserved;
fn cap(text: &str) -> String {
    let mut end = text.len().min(8192);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
fn excluded(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        s.contains("brief")
            || s.contains("handoff")
            || s.contains("dispatcher")
            || s.contains("core-notes")
            || s.contains("core_notes")
            || s.starts_with("core.")
            || s == "core"
    })
}
fn artifact_path(repo: &Path, store: &Path, path: &Path) -> Res<Option<PathBuf>> {
    let canonical = match fs::canonicalize(path) {
        Ok(canonical) => canonical,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    for root in [repo, store] {
        let root = fs::canonicalize(root).map_err(|e| Failure::new("io", e.to_string()))?;
        if canonical.starts_with(root) {
            let metadata = fs::metadata(&canonical).map_err(|e| Failure::new("io", e.to_string()))?;
            return Ok(metadata.is_file().then_some(canonical));
        }
    }
    Ok(None)
}

fn add_file(pack: &mut Vec<Evidence>, seen: &mut HashSet<PathBuf>, repo: &Path, store: &Path, path: PathBuf) -> Res<()> {
    if excluded(&path) {
        return Ok(());
    }
    let Some(canonical) = artifact_path(repo, store, &path)? else { return Ok(()); };
    if excluded(&canonical) || !seen.insert(canonical.clone()) {
        return Ok(());
    }
    let bytes = fs::read(&canonical).map_err(|e| Failure::new("io", e.to_string()))?;
    pack.push(Evidence {
        id: format!("E{}", pack.len() + 1),
        path: Some(path),
        text: cap(&String::from_utf8_lossy(&bytes)),
    });
    Ok(())
}
pub fn evidence_for(store: &Path, repo: &Path, case: &Case) -> Res<Vec<Evidence>> {
    let mut pack = Vec::new();
    let mut seen = HashSet::new();
    let Some(unit) = case.unit() else {
        return Ok(pack);
    };
    base::require_slug("unit", unit)?;
    if let Some(verdict) = orch::read_verdict(store, unit)? {
        let paths = Regex::new(r#"[^\s`'\"<>|,;()\[\]{}]+"#).unwrap();
        for finding in &verdict.findings {
            if matches!(case,Case::NeedsCheck{finding:n,..} if *n != finding.number) {
                continue;
            }
            for m in paths.find_iter(&finding.evidence) {
                let name = m.as_str().trim_end_matches(|c: char| c == ':' || c == '.');
                if name.is_empty() {
                    continue;
                }
                let path = Path::new(name);
                if path.is_absolute() {
                    add_file(&mut pack, &mut seen, repo, store, path.to_path_buf())?;
                } else {
                    add_file(&mut pack, &mut seen, repo, store, repo.join(path))?;
                    add_file(&mut pack, &mut seen, repo, store, store.join(path))?;
                }
            }
        }
    }
    add_file(
        &mut pack,
        &mut seen,
        repo,
        store,
        store.join("reports").join(format!("{unit}.verify.txt")),
    )?;
    if let Case::SelfCheckCoverage { report_sha256, .. } = case {
        let report = super::self_check::waiver::evidence_path(store, unit, report_sha256)?;
        add_file(&mut pack, &mut seen, repo, store, report)?;
        let contract = orch::unit_brief(store, unit)?.contract.join("\n");
        pack.push(Evidence { id: format!("E{}", pack.len() + 1), path: None, text: cap(&contract) });
        return Ok(pack);
    }
    for event in events::read_events(store, 0)?
        .into_iter()
        .filter(|e| e.unit.as_deref() == Some(unit)
            && !(matches!(case, Case::FixRounds { .. }) && e.kind == "codex_turn"))
    {
        let text = serde_json::to_string(&event)
            .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
        pack.push(Evidence {
            id: format!("E{}", pack.len() + 1),
            path: None,
            text: cap(&text),
        });
    }
    Ok(pack)
}
pub fn apply(store: &Path, case: &Case, ruling: &Ruling) -> Res<()> {
    let Case::FixRounds { unit } = case else {
        return Ok(());
    };
    if ruling.decision != "waive" {
        return Ok(());
    }
    let receipt = orch::premise::require_standing_receipt(store, unit, None)?;
    orch::with_lock(store, false, || {
        let binding = receipt.binding();
        if orch::premise::standing_receipt(store, unit)? != receipt
            || !events::read_events(store, 0)?.iter().any(|event| {
                event.kind == kinds::ADJUDICATION && event.data["id"] == ruling.id
                    && event.data["case"] == case.name() && event.data["subject"] == *unit
                    && event.data["decision"] == ruling.decision && event.data["reason"] == ruling.reason
                    && event.data["premise"] == binding
            })
        {
            return Err(Failure::new("premise_check", "the waiver ruling does not cite the current verified premise"));
        }
        let rows = orch::evidence(store, &receipt.unit)?;
        let review = rows.iter().rfind(|r| r.kind == "review")
            .filter(|r| r.commit == receipt.tree)
            .ok_or_else(|| Failure::new("invalid_argument", "no current review to waive"))?;
        let verdict = orch::read_verdict(store, &receipt.unit)?
            .filter(|verdict| verdict.tree == receipt.tree)
            .ok_or_else(|| Failure::new("invalid_argument", "no current verdict file to waive"))?;
        let waived: HashSet<_> = orch::waivers(&rows).into_iter().map(|waiver| waiver.number).collect();
        let remaining: Vec<_> = verdict.findings.iter()
            .filter(|finding| finding.fails() && !waived.contains(&finding.number)).collect();
        for (i, finding) in remaining.iter().enumerate() {
            orch::append_evidence_locked(
                store,
                &receipt.unit,
                &orch::waive_row(
                    finding.number,
                    &format!("adjudicator {}: {}", ruling.id, ruling.reason),
                    &review.commit,
                    i + 1 == remaining.len(),
                ),
            )?;
        }
        Ok(())
    })?;
    orch::evidence::update_unit_state(store, &receipt.unit)?;
    Ok(())
}
pub fn overturn(store: &Path, ruling_id: &str, reason: &str) -> Res<Event> {
    if !events::read_events(store, 0)?
        .iter()
        .any(|e| e.kind == kinds::ADJUDICATION && e.data["id"] == ruling_id)
    {
        return Err(Failure::new(
            "not_found",
            format!("adjudication {ruling_id} not found"),
        ));
    }
    let event = events::append_event(
        store,
        kinds::ADJUDICATION_OVERTURNED,
        None,
        None,
        json!({"id":ruling_id,"reason":reason,"on_behalf_of_person":false}),
    )?;
    line(
        store,
        &format!("- [person] overturned {ruling_id}: {reason}"),
    )?;
    Ok(event)
}
