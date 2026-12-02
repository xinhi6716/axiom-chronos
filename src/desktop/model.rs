//! What the screens draw and the commands they send. Screens never read `~/.axiom` or start processes.
use super::i18n::{translate, Lang, Table};
use crate::service::protocol::GraphRef;
use crate::base::{Failure, Res};
use gpui_kit::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod feed;
pub mod facade;
mod undo;
mod menu;
mod board;
mod stars;
#[path = "model/parts/run.rs"]
mod run;
#[path = "model/parts/wish_text.rs"]
mod wish_text;
pub use feed::{FeedKind, FeedStatus, PanelState, panel_state};
pub use undo::*;
pub use menu::*;
pub use board::*;
pub use stars::Stars;
pub use run::*;
pub use wish_text::{clean_wish, plain_line};
#[doc(hidden)]
pub use super::live::smoke_read;
#[cfg(test)]
mod accept;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feeds {
    pub runs: FeedStatus,
    pub memory: FeedStatus,
    pub checks: FeedStatus,
    pub usage: FeedStatus,
    pub quota: FeedStatus,
    pub quit_requested: bool,
    pub login_start: bool,
}

impl Feeds {
    pub fn get(&self, kind: FeedKind) -> &FeedStatus {
        match kind { FeedKind::Runs => &self.runs, FeedKind::Memory => &self.memory, FeedKind::Checks => &self.checks, FeedKind::Usage => &self.usage, FeedKind::Quota => &self.quota }
    }
    pub fn get_mut(&mut self, kind: FeedKind) -> &mut FeedStatus {
        match kind { FeedKind::Runs => &mut self.runs, FeedKind::Memory => &mut self.memory, FeedKind::Checks => &mut self.checks, FeedKind::Usage => &mut self.usage, FeedKind::Quota => &mut self.quota }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemoryEntry {
    pub id: i64,
    pub project: SharedString,
    pub title: SharedString,
    pub body: SharedString,
    /// True only when the files it was learned from are known to have changed.
    pub stale: bool,
    /// The wish it was learned from, in the user's words. Empty when none was recorded.
    pub wish: SharedString,
    /// When it was last confirmed, as `Run::started` is written. Empty when not known.
    pub confirmed: SharedString,
    /// A person rewrote the text, so it is no longer what the engine first wrote.
    pub corrected: bool,
    pub graph: Option<GraphRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: SharedString,
    pub status: CheckStatus,
    pub detail: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Run,
    Wishes,
    Memory,
    Usage,
    Doctor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    None,
    Module(usize),
    Unit(usize),
}

/// A request to make a new wish.
#[derive(Clone, Debug)]
pub struct WishRequest {
    pub cwd: PathBuf,
    pub wish: String,
    pub creative: bool,
    /// `None` leaves the turn count uncapped, as `axiom wish` does without `--max-turns`.
    pub max_turns: Option<u32>,
    /// The council of Astra, Fable 5.2 and Argon, as `axiom wish --advanced-research`. It costs
    /// real money, so it is on only when the user turned it on for this wish.
    pub advanced_research: bool,
    pub council_budgets: Option<crate::council::Budgets>,
    pub codex_max_parallel: Option<u64>,
}

/// What the app was doing when something went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    StartWish,
    Interject,
    Stop,
    Resume,
    DeleteMemory,
    CorrectMemory,
    Refresh,
    Recheck,
    Session,
    ReadData,
    Engine,
}

impl Action {
    /// What happened and what it affects.
    pub fn headline(self) -> &'static str {
        match self {
            Self::StartWish => "The wish could not start",
            Self::Interject => "Your message was not delivered",
            Self::Stop => "The wish was not stopped",
            Self::Resume => "The wish did not resume",
            Self::DeleteMemory => "The memory was not deleted",
            Self::CorrectMemory => "The correction was not saved",
            Self::Refresh => "The runs could not be refreshed",
            Self::Recheck => "The environment could not be checked",
            Self::Session => "A wish stopped with an error",
            Self::ReadData => "Some saved data could not be read",
            Self::Engine => "The connection to the engine stopped",
        }
    }

    /// What to do next.
    pub fn advice(self) -> &'static str {
        match self {
            Self::StartWish => "Nothing was changed. Check Settings, then try again.",
            Self::Interject => "The run did not receive it. Check that it is still going, then send it again.",
            Self::Stop => "It may still be working. Try again, or stop it where it was started.",
            Self::Resume => "It is still stopped. Read the details, then try again.",
            Self::DeleteMemory => "It is still stored. Try again.",
            Self::CorrectMemory => "The old text is still in use. Try again.",
            Self::Refresh => "What you see may be out of date.",
            Self::Recheck => "The results shown may be out of date.",
            Self::Session => "Open it to see how far it got. It can be resumed.",
            Self::ReadData => "The rest of the app keeps working; the affected panel may be incomplete.",
            Self::Engine => "Nothing will update any more. Restart Chronos.",
        }
    }
}

/// A command or background read that failed, kept until the screens have shown it.
#[derive(Clone, Debug, PartialEq)]
pub struct AppError {
    pub id: u64,
    pub action: Action,
    pub session: Option<SharedString>,
    /// The raw message, offered behind Copy.
    pub message: SharedString,
}

/// How many failures are kept for the screens.
const ERRORS_KEPT: usize = 50;

/// Commands a screen can send. They return as soon as the command is queued, so the interface
/// never waits on the engine: `Err` means it could not be queued, and a failure that happens
/// later arrives in `AppState::errors`.
pub trait Backend: 'static {
    fn restore_memory(&self, _id: i64, _prior: &MemoryPrior) -> Res<()> { Err(Failure::new("unsupported", "restore is not supported")) }
    fn reload(&self, _f: FeedKind) -> Res<()> { self.refresh() }
    fn evolve_check(&self) -> Res<()> { Err(Failure::new("unsupported", "evolve check is not supported")) }
    fn evolve_start(&self, _repo: &Path) -> Res<()> { Err(Failure::new("unsupported", "evolve start is not supported")) }
    fn start_wish(&self, request: WishRequest) -> Res<()>;
    fn interject(&self, session: &str, text: &str) -> Res<()>;
    fn stop(&self, session: &str) -> Res<()>;
    fn resume(&self, session: &str, note: Option<&str>) -> Res<()>;
    fn delete_memory(&self, id: i64) -> Res<()>;
    fn correct_memory(&self, id: i64, text: &str) -> Res<()>;
    /// Read the runs from disk now instead of at the next poll.
    fn refresh(&self) -> Res<()>;
    /// Run the environment checks again.
    fn recheck(&self) -> Res<()>;
    /// The user is looking at this run: read its logs and usage in full.
    fn follow(&self, session: &str) -> Res<()>;
    fn quit_service(&self, _stop_running: bool) -> Res<()> { Err(Failure::new("unsupported", "service quit is not supported")) }
    fn set_login_start(&self, _on: bool) -> Res<()> { Err(Failure::new("unsupported", "login start is not supported")) }
    /// Detach from the service, waiting at most `wait`; wishes continue running.
    /// Safe to call more than once.
    fn shutdown(&self, _wait: Duration) {}
}

/// Words to put in the interjection box of one run, naming what the person is talking about.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub session: SharedString,
    pub text: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelProvider { Codex, Claude, Gemini }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningModel {
    pub provider: ModelProvider,
    pub model: String,
    pub count: u64,
}

/// The single shared model. Screens read it and call its command methods.
pub struct AppState {
    pub feeds: Feeds,
    pub undo: UndoStack,
    pub quota: crate::usage::quota::Quotas,
    pub codex_slots: Option<u64>,
    pub codex_models: Vec<RunningModel>,
    pub live_models: Vec<RunningModel>,
    pub board: HashMap<SharedString, BoardEntry>,
    pub evolve: EvolveState,
    pub view: Screen,
    pub runs: Vec<Run>,
    pub mesh_graph: BTreeMap<String, GraphRef>,
    pub current: Option<usize>,
    pub selection: Selection,
    pub memory: Vec<MemoryEntry>,
    pub checks: Vec<Check>,
    pub reduce_motion: bool,
    pub composing: bool,
    pub backend: Option<Box<dyn Backend>>,
    /// Identity of the service seam installed alongside the live backend.
    pub(crate) service_background: Option<std::sync::Weak<dyn super::ux::seams::BackgroundService>>,
    /// Demo only: a scene name that a screen acts on at startup, so states can be captured.
    pub scene: Option<String>,
    /// Newest last. Ids only grow, so a screen can tell which ones it has already shown.
    pub errors: Vec<AppError>,
    pub next_error: u64,
    /// A run's real session id to the provisional id it had before `Event::Started`.
    pub renames: HashMap<SharedString, SharedString>,
    /// Set by the details panel; the control bar takes it and opens its box with the text in it.
    pub address: Option<Address>,
    // ux: begin state
    pub ux: super::ux::UxState,
    // ux: end
}

/// The run to open when none is selected: live work first, otherwise the newest.
fn default_run(runs: &[Run]) -> Option<usize> {
    let live = |run: &Run| matches!(run.status, RunStatus::Active | RunStatus::LimitWait);
    runs.iter()
        .position(|run| live(run) && run.hosted)
        .or_else(|| runs.iter().position(live))
        .or((!runs.is_empty()).then_some(0))
}

impl AppState {
    pub fn evolve_check(&mut self, cx: &mut Context<Self>) {
        self.queue_evolve_check();
        cx.notify();
    }

    fn queue_evolve_check(&mut self) {
        if self.evolve.checking { return; }
        self.evolve.error = None;
        self.evolve.outcome = None;
        if let Some(backend) = self.backend.as_deref() {
            self.evolve.checking = true;
            if let Err(failure) = backend.evolve_check() {
                self.evolve.checking = false;
                self.evolve.error = Some(failure.into());
            }
        } else {
            self.evolve.preview = Some(super::demo::evolve_preview());
            self.evolve.runs = super::demo::evolve_runs();
        }
    }

    pub fn evolve_start(&mut self, repo: PathBuf, cx: &mut Context<Self>) -> bool {
        let queued = self.queue_evolve_start(repo);
        cx.notify();
        queued
    }

    fn queue_evolve_start(&mut self, repo: PathBuf) -> bool {
        if self.evolve.starting || self.evolve.checking || self.evolve.preview.as_ref().is_none_or(|p| p.issues.is_empty()) { return false; }
        let Some(backend) = self.backend.as_deref() else {
            self.evolve.error = Some(Failure::new("unavailable", "evolve is unavailable in demo mode").into());
            return false;
        };
        self.evolve.starting = true;
        self.evolve.started_repo = Some(repo.clone());
        self.evolve.error = None;
        self.evolve.outcome = None;
        let queued = match backend.evolve_start(&repo) {
            Ok(()) => true,
            Err(failure) => { self.evolve.starting = false; self.evolve.error = Some(failure.into()); false }
        };
        queued
    }

    pub fn evolve_dismiss(&mut self, cx: &mut Context<Self>) {
        self.clear_evolve_result();
        cx.notify();
    }

    fn clear_evolve_result(&mut self) {
        self.evolve.error = None;
        self.evolve.outcome = None;
    }

    pub fn run(&self) -> Option<&Run> {
        self.current.and_then(|i| self.runs.get(i))
    }

    pub fn set_view(&mut self, view: Screen, cx: &mut Context<Self>) {
        self.change_view(view);
        cx.notify();
    }

    fn change_view(&mut self, view: Screen) {
        self.view = view;
    }

    pub fn open_run(&mut self, index: usize, cx: &mut Context<Self>) {
        self.current = Some(index);
        self.selection = Selection::None;
        self.view = Screen::Run;
        self.follow_current();
        cx.notify();
    }

    /// Tells the engine which run is on screen, so its logs and usage are read in full.
    pub fn follow_current(&mut self) {
        let Some(session) = self.run().map(|run| run.session.clone()) else { return };
        self.command(Action::Refresh, None, |backend| backend.follow(&session));
    }

    /// Takes a fresh list of runs. The poller re-sorts runs and units may be added, so the
    /// open run and its selection are carried over by session and unit id, never by position.
    pub fn replace_runs(&mut self, runs: Vec<Run>, renamed: &[(String, String)], open: Option<&str>) {
        self.put_runs(renamed, open, |kept| *kept = runs);
    }

    /// Takes the runs that changed, by session, and every run's session in `order` when that
    /// changed; the runs that did not change stay as they are, none copied or rebuilt
    /// (AM-2026-12-02-258 (2)). The open run and its selection are carried over as `replace_runs`
    /// carries them.
    pub fn merge_runs(&mut self, changed: Vec<Run>, order: Option<&[SharedString]>, renamed: &[(String, String)], open: Option<&str>) {
        self.put_runs(renamed, open, |kept| match order {
            Some(order) => {
                let mut by_session: std::collections::HashMap<SharedString, Run> =
                    std::mem::take(kept).into_iter().chain(changed).map(|run| (run.session.clone(), run)).collect();
                *kept = order.iter().filter_map(|session| by_session.remove(session)).collect();
            }
            None => {
                for run in changed {
                    match kept.iter_mut().find(|kept| kept.session == run.session) {
                        Some(kept) => *kept = run,
                        None => kept.push(run),
                    }
                }
            }
        });
    }

    /// Puts the runs in place with `put`, carrying the open run and its selection over.
    fn put_runs(&mut self, renamed: &[(String, String)], open: Option<&str>, put: impl FnOnce(&mut Vec<Run>)) {
        let current_id = |session: &SharedString| -> SharedString {
            renamed
                .iter()
                .find(|(old, _)| old.as_str() == session.as_ref())
                .map_or_else(|| session.clone(), |(_, new)| new.clone().into())
        };
        let viewing = self.run().map(|run| current_id(&run.session));
        enum Anchor {
            Unit(SharedString),
            Module(SharedString),
        }
        let anchor = self.run().and_then(|run| match self.selection {
            Selection::None => None,
            Selection::Unit(i) => run.units.get(i).map(|unit| Anchor::Unit(unit.id.clone())),
            Selection::Module(i) => run.modules.get(i).map(|module| Anchor::Module(module.id.clone())),
        });
        for (old, new) in renamed {
            self.renames.insert(new.clone().into(), old.clone().into());
        }
        put(&mut self.runs);
        let target: Option<SharedString> = open.map(|s| s.to_owned().into()).or_else(|| viewing.clone());
        let same_run = target.is_some() && target == viewing;
        let found = target.and_then(|session| self.runs.iter().position(|run| run.session == session));
        self.current = found.or_else(|| default_run(&self.runs));
        let run = found.filter(|_| same_run).and_then(|i| self.runs.get(i));
        self.selection = match (run, anchor) {
            (Some(run), Some(Anchor::Unit(id))) => {
                run.units.iter().position(|unit| unit.id == id).map_or(Selection::None, Selection::Unit)
            }
            (Some(run), Some(Anchor::Module(id))) => {
                run.modules.iter().position(|module| module.id == id).map_or(Selection::None, Selection::Module)
            }
            _ => Selection::None,
        };
    }

    /// Records a failure for the screens to show.
    pub fn report(&mut self, action: Action, session: Option<SharedString>, message: impl Into<SharedString>) {
        self.next_error += 1;
        self.errors.push(AppError { id: self.next_error, action, session, message: message.into() });
        if self.errors.len() > ERRORS_KEPT {
            self.errors.remove(0);
        }
    }

    fn command(&mut self, action: Action, session: Option<SharedString>, send: impl FnOnce(&dyn Backend) -> Res<()>) {
        let Some(backend) = self.backend.as_deref() else { return };
        if let Err(failure) = send(backend) {
            self.report(action, session, failure.message);
        }
    }

    pub fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.selection = selection;
        cx.notify();
    }

    pub fn set_composing(&mut self, composing: bool, cx: &mut Context<Self>) {
        self.composing = composing;
        cx.notify();
    }

    pub fn start_wish(&mut self, request: WishRequest, cx: &mut Context<Self>) {
        self.composing = false;
        self.command(Action::StartWish, None, |backend| backend.start_wish(request));
        cx.notify();
    }

    pub fn interject(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(session) = self.run().map(|run| run.session.clone()) {
            self.command(Action::Interject, Some(session.clone()), |backend| backend.interject(&session, text));
        }
        cx.notify();
    }

    pub fn stop_current(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.run().map(|run| run.session.clone()) {
            self.stop(&session);
        }
        cx.notify();
    }

    /// Asks one run to stop. Does not notify; callers do.
    pub fn stop(&mut self, session: &SharedString) {
        self.command(Action::Stop, Some(session.clone()), |backend| backend.stop(session));
    }

    pub fn resume_current(&mut self, note: Option<&str>, cx: &mut Context<Self>) {
        if let Some(session) = self.run().map(|run| run.session.clone()) {
            self.command(Action::Resume, Some(session.clone()), |backend| backend.resume(&session, note));
        }
        cx.notify();
    }

    /// With an engine connected the entry stays listed until the engine reports it gone.
    pub fn delete_memory(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.backend.is_some() {
            self.command(Action::DeleteMemory, None, |backend| backend.delete_memory(id));
        } else {
            self.memory.retain(|m| m.id != id);
        }
        cx.notify();
    }

    /// `text` becomes the entry's new body, which is what later briefs see. With an engine
    /// connected the entry changes when the engine reports it; without one it changes here.
    pub fn correct_memory(&mut self, id: i64, text: &str, cx: &mut Context<Self>) {
        self.apply_memory_correction(id, text);
        cx.notify();
    }

    pub fn apply_memory_correction(&mut self, id: i64, text: &str) {
        if self.backend.is_some() {
            self.command(Action::CorrectMemory, None, |backend| backend.correct_memory(id, text));
        } else if let Some(entry) = self.memory.iter_mut().find(|m| m.id == id) {
            let prior = MemoryPrior { body: entry.body.to_string(), summary: entry.title.to_string(), corrected: entry.corrected.then_some(0.0), confirmed: 0.0 };
            entry.body = text.trim().to_owned().into();
            entry.corrected = true;
            self.undo.push(Undoable::Memory { id, prior });
        }
    }

    pub fn undo_memory(&mut self, id: i64, prior: MemoryPrior, cx: &mut Context<Self>) {
        self.restore_memory(id, prior);
        cx.notify();
    }

    pub fn restore_memory(&mut self, id: i64, prior: MemoryPrior) {
        if self.backend.is_some() {
            self.command(Action::CorrectMemory, None, |backend| backend.restore_memory(id, &prior));
        } else if let Some(entry) = self.memory.iter_mut().find(|m| m.id == id) {
            entry.body = prior.body.into();
            entry.corrected = prior.corrected.is_some();
        }
    }

    pub fn take_undo(&mut self) -> Option<Undoable> { self.undo.pop() }
    pub fn record_undo(&mut self, u: Undoable) { self.undo.push(u); }

    pub fn retry(&mut self, f: FeedKind, cx: &mut Context<Self>) {
        self.retry_feed(f);
        cx.notify();
    }

    pub fn retry_feed(&mut self, f: FeedKind) {
        if self.backend.is_some() {
            self.command(Action::Refresh, None, |backend| backend.reload(f));
        } else {
            let feed = self.feeds.get_mut(f);
            feed.loaded = true;
            feed.error = None;
        }
    }

    /// Asks the control bar to open its box for the current run, starting with `text`.
    pub fn address_interjection(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(session) = self.run().map(|run| run.session.clone()) {
            self.address = Some(Address { session, text: text.into() });
        }
        cx.notify();
    }

    /// Runs the environment checks again.
    pub fn recheck(&mut self, cx: &mut Context<Self>) {
        self.command(Action::Recheck, None, |backend| backend.recheck());
        cx.notify();
    }
}

/// A warning the usage ledger raised, kept as facts so each screen can word it for its reader.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    ContextHigh { agent: String, model: String, peak: u64 },
    CacheRewrites { agent: String, count: u64, tokens: u64, usd: f64 },
    FileReads { agent: String, path: String, reads: u64, largest: u64 },
    CopiedHistory { file: String, calls: u64 },
}

const NOTE_TEXT: Table = &[
    ("{agent} reached {peak} tokens of context on {model}.", "{agent}的上下文累積到 {peak} 個 token（模型 {model}）。"),
    (
        "{agent} rewrote its cache {count} times after long waits ({tokens} tokens, about ${usd}).",
        "{agent}在長時間等待後重寫快取 {count} 次（{tokens} 個 token，約 ${usd}）。",
    ),
    ("{agent} read {file} {reads} times, up to {size}.", "{agent}讀了 {file} {reads} 次，最多 {size}。"),
    (
        "{calls} calls in {file} could not be told apart from copied history and were not counted.",
        "{file} 中有 {calls} 次呼叫無法和複製來的歷史區分開，沒有計入。",
    ),
    ("{n} bytes", "{n} 位元組"),
];

fn commas(value: u64) -> String {
    let mut text = value.to_string();
    let mut at = text.len();
    while at > 3 {
        at -= 3;
        text.insert(at, ',');
    }
    text
}

/// "100 KB" for people reading Chinese; English keeps the exact byte count.
fn size_text(lang: Lang, bytes: u64) -> String {
    let figure = |value: f64| if value < 10.0 { format!("{value:.1}") } else { format!("{value:.0}") };
    match lang {
        Lang::En => format!("{} bytes", commas(bytes)),
        Lang::ZhTw if bytes < 1024 => translate(lang, NOTE_TEXT, "{n} bytes").replace("{n}", &bytes.to_string()),
        Lang::ZhTw if bytes < 1024 * 1024 => format!("{} KB", figure(bytes as f64 / 1024.0)),
        Lang::ZhTw => format!("{} MB", figure(bytes as f64 / (1024.0 * 1024.0))),
    }
}

/// The role under its one name, shared with the usage screen and the log.
fn agent_label(lang: Lang, agent: &str) -> String {
    super::i18n::role_name(lang, agent).to_string()
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path)
}

impl Note {
    /// The warning as a sentence, with its figures.
    pub fn text(&self, lang: Lang) -> String {
        match self {
            Self::ContextHigh { agent, model, peak } => {
                translate(lang, NOTE_TEXT, "{agent} reached {peak} tokens of context on {model}.")
                    .replace("{agent}", &agent_label(lang, agent))
                    .replace("{peak}", &commas(*peak))
                    .replace("{model}", model)
            }
            Self::CacheRewrites { agent, count, tokens, usd } => translate(
                lang,
                NOTE_TEXT,
                "{agent} rewrote its cache {count} times after long waits ({tokens} tokens, about ${usd}).",
            )
            .replace("{agent}", &agent_label(lang, agent))
            .replace("{count}", &count.to_string())
            .replace("{tokens}", &commas(*tokens))
            .replace("{usd}", &format!("{usd:.2}")),
            Self::FileReads { agent, path, reads, largest } => {
                translate(lang, NOTE_TEXT, "{agent} read {file} {reads} times, up to {size}.")
                    .replace("{agent}", &agent_label(lang, agent))
                    .replace("{file}", if lang == Lang::En { path } else { file_name(path) })
                    .replace("{reads}", &reads.to_string())
                    .replace("{size}", &size_text(lang, *largest))
            }
            Self::CopiedHistory { file, calls } => translate(
                lang,
                NOTE_TEXT,
                "{calls} calls in {file} could not be told apart from copied history and were not counted.",
            )
            .replace("{calls}", &calls.to_string())
            .replace("{file}", file),
        }
    }

    pub fn weight(&self) -> (u8, u64) {
        match self {
            Self::ContextHigh { peak, .. } => (3, *peak),
            Self::CacheRewrites { tokens, .. } => (2, *tokens),
            Self::FileReads { largest, .. } => (1, *largest),
            Self::CopiedHistory { calls, .. } => (0, *calls),
        }
    }
}

/// One note per fact: the same agent reading the same file is one line with the reads added and
/// the largest size kept; an agent's context warning or cache rewrites are one line each. The
/// largest come first.
pub fn group_notes(notes: impl IntoIterator<Item = Note>) -> Vec<Note> {
    let mut grouped: Vec<Note> = vec![];
    for note in notes {
        let same = grouped.iter_mut().find(|have| match (&**have, &note) {
            (Note::ContextHigh { agent: a, .. }, Note::ContextHigh { agent: b, .. }) => a == b,
            (Note::CacheRewrites { agent: a, .. }, Note::CacheRewrites { agent: b, .. }) => a == b,
            (Note::FileReads { agent: a, path: p, .. }, Note::FileReads { agent: b, path: q, .. }) => a == b && p == q,
            (Note::CopiedHistory { file: a, .. }, Note::CopiedHistory { file: b, .. }) => a == b,
            _ => false,
        });
        match (same, note) {
            (None, note) => grouped.push(note),
            (Some(Note::ContextHigh { model, peak, .. }), Note::ContextHigh { model: m, peak: p, .. }) => {
                if p > *peak {
                    (*model, *peak) = (m, p);
                }
            }
            (Some(Note::CacheRewrites { count, tokens, usd, .. }), Note::CacheRewrites { count: c, tokens: t, usd: u, .. }) => {
                *count += c;
                *tokens += t;
                *usd += u;
            }
            (Some(Note::FileReads { reads, largest, .. }), Note::FileReads { reads: r, largest: l, .. }) => {
                *reads += r;
                *largest = (*largest).max(l);
            }
            (Some(Note::CopiedHistory { calls, .. }), Note::CopiedHistory { calls: c, .. }) => *calls = (*calls).max(c),
            (Some(_), _) => {}
        }
    }
    grouped.sort_by(|a, b| b.weight().cmp(&a.weight()));
    grouped
}

#[cfg(test)]
#[path = "model/parts/tests.rs"]
mod tests;
