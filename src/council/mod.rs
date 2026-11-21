//! Advanced research: an ordered planning dialogue, one independent review, then replies. The
//! engine settles what they agree on mechanically. The switch is explicit: a session gets the
//! bridge's `council` tool only when `--advanced-research` launched it.
pub mod budgets;
pub mod packet;
pub mod sandbox_guard;
pub mod settings;
pub use budgets::Budgets;
mod converge;
mod dialogue;
mod session;
pub use session::{run, run_with_events};
mod member;
mod evidence;
pub use evidence::evidence_dirs;
pub(crate) use evidence::plain_path;
pub(crate) mod commands;
pub use crate::base::FABLE_MODEL;
pub use member::{claude_call, MemberUsage};
pub(crate) use member::claude_call_scoped;
pub mod running;
pub use converge::{digest, stage_note, DIGEST_MAX_CHARS};

use crate::base::{self, Failure, Res};
use member::{ask_argon, ask_fable, Answer, Ask, Meter, Tools};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, OnceLock},
    time::Duration,
};

pub const ENV: &str = "AXIOM_ADVANCED_RESEARCH";
pub const ARGON_MODEL: &str = "gemini-4-neon-xhigh";
pub(crate) use member::gemini::install as install_gemini_transport;
pub const DEFAULT_FABLE_CAP_USD: f64 = 5.0;
pub const TOOL: &str = "mcp__plugin_chronos_bridge__council";
pub const SYSTEM_PROMPT: &str = "Advanced research is on for this session: run the council bullet of the wish or research skill with the bridge `council` tool.";
pub const NOTICE: &str = "advanced research is on: ";
pub(crate) const MEMBERS: [&str; 3] = ["astra", "fable", "argon"];

const CLAIMS_PER_MEMBER: usize = 10;
const CLAIM_TEXT_CHARS: usize = 400;
const CLAIM_EVIDENCE_CHARS: usize = 300;
const BRIEF_ECHO_CHARS: usize = 2_000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Missing,
    Quota,
    Timeout,
    BudgetCut,
    Malformed,
    Failed,
}
impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Missing => "missing",
            Status::Quota => "out of quota",
            Status::Timeout => "timed out",
            Status::BudgetCut => "cut by its cap",
            Status::Malformed => "malformed output",
            Status::Failed => "failed",
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Stance {
    Author,
    Agree,
    Concede,
    Disagree,
    /// Disagreed without checkable evidence: recorded, but it counts for nothing.
    Unsupported,
    Absent,
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
    Consensus,
    Majority,
    Disputed,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Member {
    pub name: String,
    pub model: String,
    pub family: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packet_session: Option<String>,
    pub tokens: Option<u64>,
    pub usd: Option<f64>,
    #[serde(default)]
    pub usage_unknown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unpriced_tokens: u64,
}
fn is_zero(n: &u64) -> bool { *n == 0 }
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Position {
    pub member: String,
    pub path: PathBuf,
    pub sha256: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Round {
    #[serde(default)]
    pub phase: String,
    pub n: u64,
    pub positions: Vec<Position>,
    #[serde(default)]
    pub turns: Vec<Turn>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Turn {
    #[serde(default, flatten)]
    pub usage: BTreeMap<String, Value>,
    pub member: String,
    pub status: Status,
    pub detail: Option<String>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Phase {
    pub phase: String,
    pub agreement: bool,
    pub reason: String,
    pub open: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ClaimTurn {
    pub phase: String,
    pub round: u64,
    pub member: String,
    pub stance: Stance,
    pub evidence: String,
    pub decision: Option<String>,
    pub change: Option<String>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Dissent {
    pub member: String,
    pub evidence: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Ruling {
    pub decision: String,
    pub reason: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Claim {
    pub id: String,
    pub text: String,
    pub evidence: String,
    pub stances: BTreeMap<String, Stance>,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub round: u64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub history: Vec<ClaimTurn>,
    #[serde(default)]
    pub dissent: Vec<Dissent>,
    pub status: ClaimStatus,
    pub ruling: Option<Ruling>,
}
#[derive(Deserialize, Clone, Debug)]
pub struct Cost {
    #[serde(default, deserialize_with = "read_cost_usd")]
    pub usd: f64,
    pub cap_usd: f64,
    #[serde(default)]
    pub unpriced_tokens: u64,
    #[serde(default)]
    pub usage_unknown: bool,
    pub cut: Vec<String>,
}
fn read_cost_usd<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.unwrap_or(0.0))
}
impl Serialize for Cost {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        json!({"usd":(!self.usage_unknown && self.unpriced_tokens == 0).then_some(self.usd),
            "usage_unknown":self.usage_unknown,
            "price":if self.usage_unknown || self.unpriced_tokens > 0 { "unknown" } else { "known" },
            "cap_usd":self.cap_usd, "unpriced_tokens":self.unpriced_tokens,
            "cut":self.cut}).serialize(s)
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Council {
    pub key: String,
    pub question: String,
    pub members: Vec<Member>,
    pub rounds: Vec<Round>,
    #[serde(default)]
    pub phases: Vec<Phase>,
    pub claims: Vec<Claim>,
    pub cost: Cost,
    #[serde(default)]
    pub dropped: usize,
    pub degraded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_unavailable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_alert: Option<sandbox_guard::OwnerAlert>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DegradedMember {
    pub member: String,
    pub phase: String,
    pub round: u64,
    pub status: Status,
    pub reason: String,
}

pub struct Setup {
    pub argon_every_round: bool,
    pub fable: Res<Vec<String>>,
    pub argon: Res<Vec<String>>,
    gemini_api: bool,
    gemini_model: String,
    pub fable_cap_usd: f64,
    pub astra_token_cap: u64,
    pub argon_token_cap: u64,
    pub rounds: u64,
    pub round1_timeout: Duration,
    pub round2_timeout: Duration,
}
impl Setup {
    pub fn new(fable: Res<Vec<String>>, argon: Res<Vec<String>>) -> Self {
        Self {
            argon_every_round: true,
            fable,
            argon,
            gemini_api: false,
            gemini_model: ARGON_MODEL.into(),
            fable_cap_usd: DEFAULT_FABLE_CAP_USD,
            astra_token_cap: 200_000,
            argon_token_cap: 400_000,
            rounds: 3,
            round1_timeout: Duration::from_secs(1800),
            round2_timeout: Duration::from_secs(900),
        }
    }
    /// Present only in a session launched with the switch; there is no other way on.
    pub fn from_env() -> Res<Option<Self>> {
        if std::env::var(ENV).as_deref() != Ok("1") {
            return Ok(None);
        }
        let budgets = Budgets::from_env()?;
        let use_api = match std::env::var(member::gemini::TRANSPORT_ENV).as_deref() {
            Ok("agy") => false,
            Ok("api") | Err(std::env::VarError::NotPresent) => true,
            _ => return Err(Failure::new("config", "AXIOM_COUNCIL_GEMINI_TRANSPORT must be api or agy")),
        };
        let model = member::gemini::model_from_env()?;
        let argon = if use_api {
            Err(Failure::new("config", "personal agy is not enabled"))
        } else {
            eprintln!("{}", member::gemini::AGY_WARNING);
            commands::resolve("AXIOM_AGY_CMD", "agy")
        };
        let mut setup = Self::new(commands::resolve("AXIOM_CLAUDE_CMD", "claude"), argon);
        setup.gemini_api = use_api;
        setup.gemini_model = model;
        setup.fable_cap_usd = budgets.fable_cap_usd;
        setup.astra_token_cap = budgets.astra_token_cap;
        setup.argon_token_cap = budgets.argon_token_cap;
        setup.rounds = budgets.rounds;
        setup.argon_every_round = match settings::parse_argon_every_round(budgets::env_value(
            settings::ARGON_EVERY_ROUND_ENV,
        ))? {
            Some(value) => value,
            None => settings::load(&base::axiom_home()?)?.argon_every_round,
        };
        Ok(Some(setup))
    }

    pub fn gemini_model(&self) -> &str {
        &self.gemini_model
    }
}

pub struct Request {
    pub brief: String,
    pub cwd: PathBuf,
    pub plan_path: PathBuf,
    pub schema_path: PathBuf,
}
pub struct CrossRequest {
    pub prompt: String,
    pub schema: Value,
    pub timeout_s: u64,
    pub token_cap: u64,
}
pub struct CrossReply {
    pub status: Status,
    pub output: Option<Value>,
    pub raw: Option<String>,
    pub tokens: u64,
    pub model: Option<String>,
    pub detail: Option<String>,
}

/// One agy call outside a council: `axiom review` asks Argon for a verdict on a diff. The
/// invocation and output parsing are the council's own, so the two cannot drift apart.
pub fn ask_agy(
    command: &Res<Vec<String>>,
    prompt: &str,
    cwd: &Path,
    schema: &Value,
    schema_path: &Path,
    timeout: Duration,
    stop: &AtomicBool,
) -> CrossReply {
    ask_agy_reading(
        command,
        prompt,
        cwd,
        &[],
        schema,
        schema_path,
        timeout,
        stop,
    )
}

/// `ask_agy` in plan mode with explicitly declared packet files.
#[allow(clippy::too_many_arguments)]
pub fn ask_agy_reading(
    command: &Res<Vec<String>>,
    prompt: &str,
    cwd: &Path,
    readable: &[PathBuf],
    schema: &Value,
    schema_path: &Path,
    timeout: Duration,
    stop: &AtomicBool,
) -> CrossReply {
    let (mut scope, data_home) = match member_paths(cwd) {
        Ok(paths) => paths,
        Err(error) => return member_setup_error(ARGON_MODEL, error),
    };
    scope.files.extend(readable.iter().filter(|path| path.is_file()).cloned());
    ask_agy_scoped(command, prompt, &scope, schema, schema_path, timeout, stop, &data_home)
}

pub(crate) fn ask_agy_scoped(
    command: &Res<Vec<String>>,
    prompt: &str,
    scope: &base::proc::ReadScope,
    schema: &Value,
    schema_path: &Path,
    timeout: Duration,
    stop: &AtomicBool,
    data_home: &Path,
) -> CrossReply {
    argon_reply(command, Ask {
        prompt: prompt.to_owned(),
        cwd: &scope.cwd,
        readable: &[],
        schema,
        timeout,
        stop,
        raw_path: None,
        scope,
        data_home,
    }, schema_path)
}

pub(crate) fn ask_gemini_reading(
    setup: &Setup,
    prompt: &str,
    cwd: &Path,
    readable: &[PathBuf],
    schema: &Value,
    schema_path: &Path,
    timeout: Duration,
    stop: &AtomicBool,
) -> CrossReply {
    let model = setup.gemini_model();
    let (mut scope, data_home) = match member_paths(cwd) {
        Ok(paths) => paths,
        Err(error) => return member_setup_error(model, error),
    };
    scope.files.extend(readable.iter().filter(|path| path.is_file()).cloned());
    let ask = Ask {
        prompt: prompt.to_owned(), cwd, readable: &[], schema, timeout, stop,
        raw_path: None, scope: &scope, data_home: &data_home,
    };
    let answer = member::gemini::ask(setup, ask, schema_path, "");
    CrossReply {
        status: answer.status,
        output: answer.output,
        raw: answer.raw,
        tokens: answer.tokens,
        model: Some(model.to_owned()),
        detail: answer.detail,
    }
}

fn argon_reply(command: &Res<Vec<String>>, ask: Ask<'_>, schema_path: &Path) -> CrossReply {
    let answer = ask_argon(command, ask, schema_path);
    CrossReply {
        status: answer.status,
        output: answer.output,
        raw: answer.raw,
        tokens: answer.tokens,
        model: Some(ARGON_MODEL.to_owned()),
        detail: answer.detail,
    }
}
// BEGIN research-program single Fable call
/// One Fable call for a research-program stage with read-only tools and declared packet files.
pub fn ask_fable_once(
    setup: &Setup,
    prompt: &str,
    cwd: &Path,
    readable: &[PathBuf],
    schema: &Value,
    timeout: Duration,
    stop: &AtomicBool,
) -> CrossReply {
    let (scope, data_home) = match member_paths(cwd) {
        Ok(paths) => paths,
        Err(error) => return member_setup_error(FABLE_MODEL, error),
    };
    ask_fable_scoped(setup, prompt, &scope, readable, schema, timeout, stop, &data_home)
}

pub(crate) fn ask_fable_scoped(
    setup: &Setup,
    prompt: &str,
    scope: &base::proc::ReadScope,
    readable: &[PathBuf],
    schema: &Value,
    timeout: Duration,
    stop: &AtomicBool,
    data_home: &Path,
) -> CrossReply {
    let mut meter = Meter::single_call();
    let answer = ask_fable(
        &setup.fable,
        Ask {
            prompt: prompt.to_owned(),
            cwd: &scope.cwd,
            readable,
            schema,
            timeout,
            stop,
            raw_path: None,
            scope,
            data_home,
        },
        Tools::ReadOnly,
        &mut meter,
    );
    CrossReply {
        status: answer.status,
        output: answer.output,
        raw: answer.raw,
        tokens: answer.tokens,
        model: Some(FABLE_MODEL.into()),
        detail: answer.detail,
    }
}

fn member_setup_error(model: &str, error: Failure) -> CrossReply {
    CrossReply {
        status: Status::Failed,
        output: None,
        raw: None,
        tokens: 0,
        model: Some(model.into()),
        detail: Some(error.to_string()),
    }
}

#[track_caller]
fn member_paths(cwd: &Path) -> Res<(base::proc::ReadScope, PathBuf)> {
    let config_home = base::axiom_home()?;
    let data_home = base::configured_data_home()?.unwrap_or_else(|| config_home.clone());
    Ok((base::proc::ReadScope::new(&config_home, cwd), data_home))
}
// END research-program single Fable call
/// The longest prompt `ask_agy` accepts, in UTF-16 units; it travels on the command line.
pub const AGY_PROMPT_LIMIT: usize = member::ARGV_LIMIT_UTF16;

fn io(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn family(model: &str) -> &'static str {
    match base::family_of(model) {
        base::Family::OpenAi => "openai",
        base::Family::Google => "google",
        base::Family::Anthropic => "anthropic",
        base::Family::Unknown => "unknown",
    }
}
fn turn_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["stances"],"properties":{
        "approved":{"type":"boolean"},
        "stances":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["claim","stance","evidence"],"properties":{
            "claim":{"type":"string"},"stance":{"type":"string","enum":["agree","disagree","concede"]},"evidence":{"type":"string"}}}},
        "claims":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["claim","evidence"],"properties":{"claim":{"type":"string"},"evidence":{"type":"string"}}}},
        "resolutions":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["claim","decision","reason","change"],"properties":{
            "claim":{"type":"string"},"decision":{"type":"string","enum":["accepted","rejected"]},"reason":{"type":"string"},"change":{"type":"string"}}}}
    }})
}

/// The file the switch leaves behind so a resumed session still counts as opted in. Nothing
/// in a wish's words can create it.
fn switch_file(home: &Path, session: &str) -> Option<PathBuf> {
    base::require_slug("session", session).ok()?;
    Some(home.join("council-switch").join(session))
}
pub fn remember_switch(home: &Path, session: &str) {
    if let Some(path) = switch_file(home, session) {
        let _ = path
            .parent()
            .map(std::fs::create_dir_all)
            .transpose()
            .and_then(|_| base::atomic_write(&path, b"on"));
    }
}
pub fn switch_remembered(home: &Path, session: &str) -> bool {
    switch_file(home, session).is_some_and(|p| p.is_file())
}

struct Seat {
    name: &'static str,
    opted_out: bool,
    model: String,
    status: Status,
    tokens: u64,
    usd: Option<f64>,
    detail: Option<String>,
    unpriced_tokens: u64,
    usage_unknown: bool,
}
impl Seat {
    fn count_tokens(&mut self, tokens: u64) {
        if let Some(total) = self.tokens.checked_add(tokens) { self.tokens = total; }
        else { self.usage_unknown = true; }
    }

    fn new(name: &'static str, model: &str) -> Self {
        Self {
            name,
            opted_out: false,
            model: model.into(),
            status: Status::Ok,
            tokens: 0,
            usd: Some(0.0),
            detail: None,
            unpriced_tokens: 0,
            usage_unknown: false,
        }
    }

}
fn write_position(
    dir: &Path,
    member: &str,
    phase: &str,
    round: u64,
    value: &Value,
) -> Res<Position> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io)?;
    let path = dir.join(format!("{phase}-r{round}-{member}.json"));
    base::atomic_write(&path, &bytes).map_err(io)?;
    Ok(Position {
        member: member.into(),
        path,
        sha256: sha256(&bytes),
    })
}

fn load_council(path: &Path) -> Option<Council> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}
fn save_council(path: &Path, council: &Council) -> Res<()> {
    let bytes = serde_json::to_vec_pretty(council).map_err(io)?;
    let work = path.with_file_name("council");
    std::fs::create_dir_all(&work).map_err(io)?;
    base::atomic_write(&work.join("record.json"), &bytes).map_err(io)?;
    let mut readiness = stage_note(council);
    if let Some(alert) = &council.owner_alert {
        readiness.push_str(&format!("\n{}\n", alert.message));
    }
    base::atomic_write(&work.join("readiness.md"), readiness.as_bytes()).map_err(io)?;
    base::atomic_write(path, &bytes).map_err(io)
}
fn finish(dir: &Path, council: &Council, reused: bool) -> Res<Value> {
    let mut result = digest(council, &dir.join("council.json"), reused);
    let digest_path = dir.join("council-digest.json");
    result["digest_path"] = json!(digest_path);
    converge::bound_digest(&mut result);
    base::atomic_write(&digest_path, result.to_string().as_bytes()).map_err(io)?;
    Ok(result)
}
const RULINGS: [&str; 3] = ["upheld", "rejected", "narrowed"];

/// Records the core's ruling on open claims; a consensus claim takes none.
pub fn rule(plan_path: &Path, rulings: &[(String, String, String)]) -> Res<Value> {
    let invalid = |m: String| Failure::new("invalid_argument", m);
    let path = plan_path
        .parent()
        .ok_or_else(|| invalid("plan_path has no parent".into()))?
        .join("council.json");
    let mut council =
        load_council(&path).ok_or_else(|| invalid(format!("no council at {}", path.display())))?;
    for (id, decision, reason) in rulings {
        if !RULINGS.contains(&decision.as_str()) || reason.trim().is_empty() {
            return Err(invalid(format!(
                "{id}: a ruling needs a decision of upheld, rejected or narrowed and a reason"
            )));
        }
        let claim = council
            .claims
            .iter_mut()
            .find(|c| c.id == *id)
            .ok_or_else(|| invalid(format!("unknown claim {id}")))?;
        if claim.status == ClaimStatus::Consensus {
            return Err(invalid(format!("{id} is settled and takes no ruling")));
        }
        claim.ruling = Some(Ruling {
            decision: decision.clone(),
            reason: reason.clone(),
        });
    }
    save_council(&path, &council)?;
    let (next, total) = converge::unruled_batch(&council);
    let ids: Vec<&str> = next.iter().filter_map(|e| e["id"].as_str()).collect();
    Ok(json!({
        "status": "completed",
        "unruled": ids,
        "unruled_total": total,
        "more_open": total > next.len(),
        "next": next,
    }))
}

/// The one-line state for a report or the app; None when no council ran.
pub fn stage_note_at(dir: &Path) -> Option<String> {
    Some(stage_note(&load_council(&dir.join("council.json"))?))
}
pub mod paper_member; // p8
