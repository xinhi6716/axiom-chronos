use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;

type SteerCommand = fn(&str, &[String]) -> i32;
type LintCommand = fn(&[String]) -> Option<i32>;
type SetupCommand = fn(&Path, &[String]) -> Option<Res<Value>>;
type CandidateReviewer = fn(&Path, &Path, &Path, &str, &str, &str) -> Res<Value>;
static STEER: std::sync::OnceLock<SteerCommand> = std::sync::OnceLock::new();
static LINT: std::sync::OnceLock<LintCommand> = std::sync::OnceLock::new();
static SETUP: std::sync::OnceLock<SetupCommand> = std::sync::OnceLock::new();
static CANDIDATE_REVIEWER: std::sync::OnceLock<CandidateReviewer> = std::sync::OnceLock::new();

pub(crate) fn install_candidate_reviewer(review: CandidateReviewer) {
    CANDIDATE_REVIEWER.set(review).expect("candidate reviewer already installed");
}

pub(crate) fn candidate_review(
    home: &Path, store: &Path, checkout: &Path, base: &str, tree: &str, worker: &str,
) -> Res<Value> {
    let review = CANDIDATE_REVIEWER.get().ok_or_else(|| {
        Failure::new("seam_not_installed", "install candidate review during application composition")
    })?;
    review(home, store, checkout, base, tree, worker)
}

pub(crate) fn install_steer(command: SteerCommand) {
    STEER.set(command).expect("steer command already installed");
}

pub(crate) fn install_lint(command: LintCommand) {
    LINT.set(command).expect("lint command already installed");
}

pub(crate) fn install_setup(command: SetupCommand) {
    SETUP.set(command).expect("setup command already installed");
}

pub(crate) fn setup(store: &Path, args: &[String]) -> Res<Value> {
    SETUP.get().and_then(|run| run(store, args)).ok_or_else(|| {
        Failure::new("seam_not_installed", "install the setup command during CLI composition")
    })?
}

type Command = fn(&[String]) -> i32;

pub(crate) struct EngineCommands {
    pub arena: fn(&Path, &[String]) -> i32,
    pub help: Command,
    pub sharpen: Command,
}

static ENGINE: std::sync::OnceLock<EngineCommands> = std::sync::OnceLock::new();

pub(crate) fn install_engine(commands: EngineCommands) {
    assert!(ENGINE.set(commands).is_ok(), "engine commands already installed");
}

pub fn orch(store: &Path, cmd: &str, args: &[String]) -> Option<i32> {
    match cmd {
        "arena" => Some((ENGINE.get()?.arena)(store, args)),
        _ => None,
    }
}
pub fn axiom(cmd: &str, args: &[String]) -> Option<i32> {
    match cmd {
        "help" => Some((ENGINE.get()?.help)(args)),
        "sharpen" => Some((ENGINE.get()?.sharpen)(args)),
        "attach" | "steer" | "release" => STEER.get().map(|run| run(cmd, args)),
        "lint" => LINT.get().and_then(|run| run(args)),
        _ => None,
    }
}
