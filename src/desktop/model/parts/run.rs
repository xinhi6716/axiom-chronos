use super::Note;
use crate::{base::Failure, desktop::i18n::Lang};
use gpui_kit::SharedString;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Running,
    Done,
    Failed,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    Active,
    Waiting,
    /// Claude hit its usage limit; the wish resumes by itself. Not the same as waiting on a batch.
    LimitWait,
    /// The goal is still open but the process behind it has gone.
    Interrupted,
    Blocked,
    Done,
}

impl RunStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Running",
            Self::Waiting => "Waiting on batch",
            Self::LimitWait => "Waiting on usage limit",
            Self::Interrupted => "Stopped unexpectedly",
            Self::Blocked => "Needs you",
            Self::Done => "Done",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnitState {
    Pending,
    Running,
    Built,
    Verified,
    Failed,
}

impl UnitState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Running => "Running",
            Self::Built => "Awaiting review",
            Self::Verified => "Verified",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub name: SharedString,
    pub phase: Phase,
    pub note: Option<SharedString>,
}

/// Text shown in the detail panel: a file on disk, or text carried in the model.
#[derive(Clone, Debug, PartialEq)]
pub enum TextSource {
    Path(PathBuf),
    Inline(SharedString),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitFiles {
    pub brief: Option<TextSource>,
    pub report: Option<TextSource>,
    pub verify: Option<TextSource>,
    pub review: Option<TextSource>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub id: SharedString,
    /// The GOAL line of the unit's brief, or the id when there is none.
    pub title: SharedString,
    pub module: usize,
    pub state: UnitState,
    /// The state word exactly as stored, shown in the detail panel.
    pub raw_state: SharedString,
    pub attempts: u32,
    pub files: UnitFiles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub id: SharedString,
    pub purpose: SharedString,
    pub depends: Vec<usize>,
    pub units: Vec<usize>,
    pub contract: Option<TextSource>,
}

/// A numbered item of the plan, and the modules that deliver it.
#[derive(Clone, Debug, PartialEq)]
pub struct GoalItem {
    pub id: SharedString,
    pub title: SharedString,
    pub modules: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeedKind {
    Blocked,
    Waiting,
    Interjection,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub kind: NeedKind,
    pub title: SharedString,
    pub note: SharedString,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelCost {
    pub model: SharedString,
    /// `None` when the run has not reported a figure.
    pub usd: Option<f64>,
    /// Each count is `None` when the run did not report it.
    pub input: Option<u64>,
    pub cached: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: Option<u64>,
    pub total: Option<u64>,
}

/// Spend attributed to one role. Left empty when a run has no per-role record.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleCost {
    pub role: SharedString,
    /// `None` when the run has not reported a figure.
    pub usd: Option<f64>,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentContext {
    pub agent: SharedString,
    pub peak_tokens: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub total_usd: Option<f64>,
    pub models: Vec<ModelCost>,
    pub roles: Vec<RoleCost>,
    pub contexts: Vec<AgentContext>,
}

pub fn price_known(model: &str) -> bool {
    use crate::base::price::{self, CallUsage, CodexUsage};
    price::usd(model, &CallUsage::default()).is_some() || price::codex_usd(model, &CodexUsage::default()).is_some()
}

impl Usage {
    pub fn unpriced(&self) -> Vec<SharedString> {
        self.models.iter().filter(|model| !price_known(&model.model)).map(|model| model.model.clone()).collect()
    }

    pub fn incomplete(&self) -> Vec<SharedString> {
        self.models.iter().filter(|model| model.usd.is_none() && price_known(&model.model)).map(|model| model.model.clone()).collect()
    }
}

pub use crate::base::domain::EvolveVerdict as Verdict;

#[derive(Clone, Debug, PartialEq)]
pub struct EvolveIssue { pub id: SharedString, pub title: SharedString, pub count: u64, pub cost_usd: Option<f64> }
#[derive(Clone, Debug, PartialEq)]
pub struct EvolveGap { pub family: SharedString, pub location: SharedString, pub reason: SharedString }
#[derive(Clone, Debug, PartialEq)]
pub struct EvolvePreview {
    pub issues: Vec<EvolveIssue>, pub more_issues: usize, pub estimate_usd: Option<f64>,
    pub estimate_samples: u64, pub gaps: Vec<EvolveGap>, pub repo: Option<PathBuf>, pub text: SharedString,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PastEvolve {
    pub id: SharedString, pub started_ms: i64, pub repo: SharedString, pub branch: SharedString,
    pub state: SharedString, pub verdict: Verdict,
}
#[derive(Clone, Debug, PartialEq)]
pub struct EvolveFailure { pub kind: SharedString, pub message: SharedString }
impl From<Failure> for EvolveFailure {
    fn from(failure: Failure) -> Self { Self { kind: failure.kind.into(), message: failure.message.into() } }
}
#[derive(Clone, Debug, PartialEq)]
pub enum EvolveOutcome { NoOp { reason: SharedString }, Ran { exit_code: i32 } }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EvolveState {
    pub checking: bool, pub preview: Option<EvolvePreview>, pub runs: Vec<PastEvolve>,
    pub starting: bool, pub started_repo: Option<PathBuf>, pub outcome: Option<EvolveOutcome>, pub error: Option<EvolveFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Ok,
    Warn,
    Error,
}

/// The source of a log line the user wrote. Screens translate it.
pub const YOU: &str = "You";

#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    pub time: SharedString,
    pub source: SharedString,
    pub text: SharedString,
    pub level: LogLevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub session: SharedString,
    pub project: SharedString,
    pub cwd: Option<PathBuf>,
    pub wish: SharedString,
    pub status: RunStatus,
    /// Started from this app, so it can be interjected or stopped from here.
    pub hosted: bool,
    pub started: SharedString,
    /// Unix seconds, for ordering runs; `started` is display text with no year.
    pub started_at: Option<u64>,
    pub stages: Vec<Stage>,
    pub goals: Vec<GoalItem>,
    pub modules: Vec<Module>,
    pub units: Vec<Unit>,
    pub usage: Usage,
    pub needs: Vec<Need>,
    pub log: Vec<LogLine>,
    /// Choices Chronos made on the user's behalf.
    pub decisions: Vec<SharedString>,
    pub report: Option<TextSource>,
    pub elapsed: Option<SharedString>,
    /// Every warning to show, as text in the language of the day. It includes the text of `notes`.
    pub warnings: Vec<SharedString>,
    /// The warnings the usage ledger raised, grouped and still structured, so a screen can
    /// translate them or leave out the ones it already shows another way.
    pub notes: Vec<Note>,
}

/// "4 h 36 m" for an elapsed time in seconds; "<1 m" under a minute.
pub fn elapsed_text(seconds: u64) -> SharedString {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "<1 m".into(),
        (0, m) => format!("{m} m").into(),
        (h, m) => format!("{h} h {m} m").into(),
    }
}

impl Run {
    /// How long the run took, or has taken so far as drawn at `now` (Unix seconds). A live run's
    /// time runs on with the clock from its start, so the engine leaves it unset for the screen
    /// that draws it, and only a drawn run's clock asks for a redraw (AM-2026-12-02-256 (5)).
    pub fn elapsed_at(&self, now: u64) -> Option<SharedString> {
        let live = matches!(self.status, RunStatus::Active | RunStatus::LimitWait);
        self.elapsed.clone().or_else(|| {
            live.then_some(self.started_at?)
                .map(|start| elapsed_text(now.saturating_sub(start)))
        })
    }

    /// Warnings that are not the text of a ledger note.
    pub fn other_warnings(&self) -> impl Iterator<Item = &SharedString> {
        let texts: Vec<String> = self.notes.iter().flat_map(|n| [n.text(Lang::En), n.text(Lang::ZhTw)]).collect();
        self.warnings.iter().filter(move |w| !texts.iter().any(|t| t == w.as_ref()))
    }

    pub fn count(&self, state: UnitState) -> usize {
        self.units.iter().filter(|u| u.state == state).count()
    }

    pub fn module_done(&self, module: &Module) -> usize {
        module
            .units
            .iter()
            .filter(|&&u| self.units[u].state == UnitState::Verified)
            .count()
    }

    /// True while something is moving, so screens animate only when there is something to show.
    pub fn is_live(&self) -> bool {
        self.status == RunStatus::Active && self.units.iter().any(|u| u.state == UnitState::Running)
    }

    /// The run ended with every unit verified and the full test passed. A goal closed as done
    /// by a model session is not enough.
    pub fn verified_end(&self) -> bool {
        self.status == RunStatus::Done
            && !self.units.is_empty()
            && self.count(UnitState::Verified) == self.units.len()
            && self.stages.iter().any(|s| s.name.eq_ignore_ascii_case("Full test") && s.phase == Phase::Done)
    }

    /// The status word to show: an ending that was not verified is never called done.
    pub fn status_label(&self) -> &'static str {
        if self.status == RunStatus::Done && !self.verified_end() {
            "Ended, needs attention"
        } else {
            self.status.label()
        }
    }
}
