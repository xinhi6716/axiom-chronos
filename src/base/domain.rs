use crate::base::Res;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};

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

pub(crate) type PaperProgressObserver = fn(&Path, Vec<(u8, Status)>);
pub(crate) static PAPER_PROGRESS_OBSERVER: std::sync::OnceLock<PaperProgressObserver> =
    std::sync::OnceLock::new();

pub struct CouncilSetup {
    pub argon_every_round: bool,
    pub fable: Res<Vec<String>>,
    pub argon: Res<Vec<String>>,
    pub(crate) gemini_api: bool,
    pub(crate) gemini_model: String,
    pub fable_cap_usd: f64,
    pub astra_token_cap: u64,
    pub argon_token_cap: u64,
    pub rounds: u64,
    pub round1_timeout: Duration,
    pub round2_timeout: Duration,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemberCall {
    pub member: String,
    pub stage: String,
    pub prompt: String,
    pub readable: Vec<PathBuf>,
    pub out_dir: PathBuf,
    pub schema: Value,
    pub timeout_s: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemberReply {
    pub status: Status,
    pub output: Option<Value>,
    pub raw: Option<String>,
    pub model: Option<String>,
    pub provider: String,
    pub usd: Option<f64>,
    pub tokens: u64,
    pub detail: Option<String>,
}

pub trait ResearchMember: Sync {
    fn name(&self) -> &str;
    /// Production adapters persist detailed receipts themselves, including adjudication.
    fn meters_usage(&self) -> bool { false }
    fn call(&self, call: &MemberCall, stop: &AtomicBool) -> MemberReply;
}

pub trait PaperMember: ResearchMember {
    fn call_model(&self, call: &MemberCall, model: &str, stop: &AtomicBool) -> MemberReply;
}

pub struct PaperMembers<'a> {
    pub astra: &'a dyn PaperMember,
    pub fable: &'a dyn PaperMember,
    pub gemini: &'a dyn PaperMember,
    pub reviewer: &'a dyn PaperMember,
}

pub trait DomainHost: Sync {
    fn home(&self) -> Res<&Path>;
    fn store(&self) -> &Path;
    fn setup(&self) -> &CouncilSetup;
    fn stop(&self) -> &AtomicBool;
    fn cross(&self, cwd: &Path, request: &CrossRequest, readable: &[PathBuf]) -> CrossReply;
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RaiseReceipt {
    pub run_id: String,
    pub from_usd: f64,
    pub to_usd: f64,
    pub digest: String,
    pub approved_at: String,
}

pub trait DomainProgram: Send + Sync {
    fn id(&self) -> &'static str;
    fn gate(&self, store: &Path) -> Res<()>;
    fn tools(&self) -> Vec<String>;
    fn call(&self, tool: &str, args: &Value, host: &dyn DomainHost) -> Res<Value>;
}

static PROGRAMS: Mutex<Vec<std::sync::Arc<dyn DomainProgram>>> = Mutex::new(Vec::new());

pub fn install(p: std::sync::Arc<dyn DomainProgram>) {
    PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).push(p);
}

pub fn installed() -> Vec<std::sync::Arc<dyn DomainProgram>> {
    PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum EvolveVerdict {
    Improved,
    NotImproved,
    Unknown,
}
