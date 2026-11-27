use crate::base::{Failure, Res};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub mod domain;
pub(crate) mod paper;
pub(crate) mod research;
pub mod contracts;
pub mod model_call;
pub mod arena_record;
use std::collections::VecDeque;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

type CodexLauncher = fn(&[String], &[String], &crate::base::proc::ReadScope) -> Res<crate::base::proc::ManagedLaunch>;
static CODEX_LAUNCHER: OnceLock<CodexLauncher> = OnceLock::new();

type MemoryCorrection = fn(&Path, &crate::base::graph_write::Record) -> Res<Value>;
static MEMORY_CORRECTION: OnceLock<MemoryCorrection> = OnceLock::new();

pub(crate) fn install_memory_correction(record: MemoryCorrection) {
    MEMORY_CORRECTION.get_or_init(|| record);
}

pub(crate) fn record_memory_correction(home: &Path, record: &crate::base::graph_write::Record) -> Res<Value> {
    let write = MEMORY_CORRECTION.get().ok_or_else(|| {
        Failure::new("seam_not_installed", "Install the memory correction adapter during composition")
    })?;
    write(home, record)
}

/// One module of a wish's module map, as its store's modules.md records it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MapModule {
    pub id: String,
    /// The map's KIND, or `None` when the map leaves it out.
    pub kind: Option<String>,
    /// The map's SHARED_OWNER, or `None` when the map leaves it out.
    pub shared_owner: Option<String>,
}

/// Who holds one module claim in a wish's store. Either field is empty when the claim does not
/// record it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClaimHolder {
    pub pid: String,
    pub attempt: String,
}

/// Reads of a wish's store for the screens, which may not depend on the orchestrator.
#[derive(Clone, Copy)]
pub struct StoreReads {
    /// Parses the text of a modules.md.
    pub map: fn(&str) -> Result<Vec<MapModule>, String>,
    /// Reads the claims a store holds now.
    pub claims: fn(&Path) -> Res<Vec<ClaimHolder>>,
}
static STORE_READS: OnceLock<StoreReads> = OnceLock::new();

pub(crate) fn install_store_reads(reads: StoreReads) {
    STORE_READS.get_or_init(|| reads);
}

pub fn store_reads() -> Res<StoreReads> {
    STORE_READS.get().copied().ok_or_else(|| {
        Failure::new("seam_not_installed", "Install the store reads during composition")
    })
}

pub(crate) fn install_codex_launcher(launch: CodexLauncher) {
    CODEX_LAUNCHER.get_or_init(|| launch);
}

pub(crate) fn launch_codex(
    argv: &[String], args: &[String], scope: &crate::base::proc::ReadScope,
) -> Res<crate::base::proc::ManagedLaunch> {
    CODEX_LAUNCHER.get().ok_or_else(|| Failure::new("sandbox_unavailable", "Codex sandbox launcher is not installed"))?(argv, args, scope)
}
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn install<T: ?Sized>(slot: &OnceLock<Box<T>>, name: &str, adapter: Box<T>) -> Res<()> {
    slot.set(adapter).map_err(|_| {
        Failure::new(
            "seam_already_installed",
            format!("The {name} seam already has an adapter"),
        )
    })
}

fn required<'a, T: ?Sized>(slot: &'a OnceLock<Box<T>>, name: &str) -> Res<&'a T> {
    slot.get().map(Box::as_ref).ok_or_else(|| {
        Failure::new(
            "seam_not_installed",
            format!("Install the {name} adapter during composition before using it"),
        )
    })
}

pub trait VerdictObserver: Send + Sync {
    fn observe(&self, store: &Path, verdict: &Value);
}

static VERDICT_OBSERVER: OnceLock<Box<dyn VerdictObserver>> = OnceLock::new();

pub fn install_verdict_observer(o: Box<dyn VerdictObserver>) -> Res<()> {
    install(&VERDICT_OBSERVER, "verdict_observer", o)
}

pub fn observe_verdict(store: &Path, verdict: &Value) {
    if let Some(observer) = VERDICT_OBSERVER.get() {
        observer.observe(store, verdict);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictVerdict {
    Disjoint,
    Overlap { paths: Vec<String> },
    Unknown { reason: String },
}

pub trait ConflictOracle: Send + Sync {
    fn check(&self, repo: &Path, a: &[String], b: &[String]) -> ConflictVerdict;
}

static CONFLICT_ORACLE: OnceLock<Box<dyn ConflictOracle>> = OnceLock::new();

pub fn install_conflict_oracle(o: Box<dyn ConflictOracle>) -> Res<()> {
    install(&CONFLICT_ORACLE, "conflict_oracle", o)
}

pub fn conflict_oracle() -> Option<&'static dyn ConflictOracle> {
    CONFLICT_ORACLE.get().map(Box::as_ref)
}

#[derive(Debug, Clone)]
pub struct ClaudeRequest {
    pub command: Vec<String>,
    pub model: String,
    pub prompt: String,
    pub cwd: PathBuf,
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    pub schema: Value,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallUsage {
    pub model: String,
    pub usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

pub trait ClaudeCall: Send + Sync {
    fn call(&self, r: &ClaudeRequest) -> Res<(Value, CallUsage)>;
}

static CLAUDE_CALL: OnceLock<Box<dyn ClaudeCall>> = OnceLock::new();

pub fn install_claude_call(c: Box<dyn ClaudeCall>) -> Res<()> {
    install(&CLAUDE_CALL, "claude_call", c)
}

pub fn claude_call() -> Res<&'static dyn ClaudeCall> {
    required(&CLAUDE_CALL, "claude_call")
}

/// The help-only `axiom reframe` command, installed by CLI composition.
pub type ReframeCommand = fn(&[String]) -> i32;

static REFRAME: OnceLock<Box<ReframeCommand>> = OnceLock::new();

pub fn install_reframe(command: ReframeCommand) -> Res<()> {
    install(&REFRAME, "reframe", Box::new(command))
}

pub fn reframe() -> Res<ReframeCommand> {
    required(&REFRAME, "reframe").copied()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCheck {
    pub root: PathBuf,
    pub base_commit: String,
    pub branch: String,
    pub original_branch: String,
}

pub trait RepoOps: Send + Sync {
    fn check(&self, dir: &Path, date: &str) -> Res<RepoCheck>;
    fn create_branch(&self, c: &RepoCheck) -> Res<()>;
}

static REPO_OPS: OnceLock<Box<dyn RepoOps>> = OnceLock::new();

pub fn install_repo_ops(r: Box<dyn RepoOps>) -> Res<()> {
    install(&REPO_OPS, "repo_ops", r)
}

pub fn repo_ops() -> Res<&'static dyn RepoOps> {
    required(&REPO_OPS, "repo_ops")
}

pub trait GraphTx: Send + Sync {
    fn migrate(&self, tx: &Transaction<'_>) -> Res<()>;
    fn apply_typed(
        &self,
        tx: &Transaction<'_>,
        project_dir: &Path,
        entry_id: i64,
        typed: &Value,
    ) -> Res<Value>;
    fn lint(&self, home: &Path, project_dir: &Path) -> Res<Vec<Value>>;
}

static GRAPH_TX: OnceLock<Box<dyn GraphTx>> = OnceLock::new();
static DEFAULT_GRAPH_TX: OnceLock<&'static dyn GraphTx> = OnceLock::new();

pub(crate) fn install_default_graph_tx(adapter: &'static dyn GraphTx) {
    DEFAULT_GRAPH_TX.get_or_init(|| adapter);
}

pub fn install_graph_tx(g: Box<dyn GraphTx>) -> Res<()> {
    install(&GRAPH_TX, "graph_tx", g)
}

pub fn graph_tx() -> Res<&'static dyn GraphTx> {
    match DEFAULT_GRAPH_TX.get() {
        Some(default) => Ok(GRAPH_TX.get().map_or(*default, Box::as_ref)),
        None => required(&GRAPH_TX, "graph_tx"),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ApprovalRequest {
    /// A workshop, routine, compute project, or research run identifier.
    pub subject: String,
    pub action: String,
    pub summary: String,
    pub digest: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approved,
    Denied,
}

pub trait PersonApproval: Send + Sync {
    fn decide(&self, request: &ApprovalRequest) -> Decision;
}

pub struct DenyAll;

impl PersonApproval for DenyAll {
    fn decide(&self, _request: &ApprovalRequest) -> Decision {
        Decision::Denied
    }
}

pub struct TtyApproval;

impl PersonApproval for TtyApproval {
    fn decide(&self, request: &ApprovalRequest) -> Decision {
        eprintln!(
            "{}\n{}\n{}",
            request.subject, request.action, request.summary
        );
        let stdin = io::stdin();
        if !stdin.is_terminal() {
            return Decision::Denied;
        }
        let mut answer = String::new();
        if stdin.read_line(&mut answer).is_ok()
            && (answer.trim().eq_ignore_ascii_case("y")
                || answer.trim().eq_ignore_ascii_case("yes"))
        {
            Decision::Approved
        } else {
            Decision::Denied
        }
    }
}

struct FakeApprovalState {
    decisions: VecDeque<Decision>,
    fallback: Decision,
    asked: Vec<ApprovalRequest>,
}

pub struct FakeApproval {
    state: Mutex<FakeApprovalState>,
}

impl FakeApproval {
    pub fn approving() -> Self {
        Self::with_decisions(Vec::new(), Decision::Approved)
    }

    pub fn denying() -> Self {
        Self::with_decisions(Vec::new(), Decision::Denied)
    }

    pub fn scripted(decisions: Vec<Decision>) -> Self {
        Self::with_decisions(decisions, Decision::Denied)
    }

    fn with_decisions(decisions: Vec<Decision>, fallback: Decision) -> Self {
        Self {
            state: Mutex::new(FakeApprovalState {
                decisions: decisions.into(),
                fallback,
                asked: Vec::new(),
            }),
        }
    }

    pub fn asked(&self) -> Vec<ApprovalRequest> {
        self.state.lock().unwrap().asked.clone()
    }
}

impl PersonApproval for FakeApproval {
    fn decide(&self, request: &ApprovalRequest) -> Decision {
        let mut state = self.state.lock().unwrap();
        state.asked.push(request.clone());
        state.decisions.pop_front().unwrap_or(state.fallback)
    }
}

pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
            Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
        }
    }
}

pub struct FakeClock {
    ms: AtomicI64,
}

impl FakeClock {
    pub fn new(ms: i64) -> Self {
        Self {
            ms: AtomicI64::new(ms),
        }
    }

    pub fn set(&self, ms: i64) {
        self.ms.store(ms, Ordering::SeqCst);
    }

    pub fn advance(&self, ms: i64) {
        self.ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> i64 {
        self.ms.load(Ordering::SeqCst)
    }
}

pub use crate::base::sha256_hex;
