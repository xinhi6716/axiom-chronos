//! Connects the screens to the service and local read-only data on a worker thread.
use crate::desktop::model::*;
use crate::desktop::ux::seams::BackgroundService;
use crate::service::protocol::{GraphRef, Neighbour};
use crate::{
    app::{self, Poller, Snapshot},
    base::{self, Failure, Res},
    service::diagnostics as doctor,
    evolve::{
        self,
        digest::{self, Digest},
    },
    host::Event,
    memory::{Memory, MemoryPriorRow},
    service::{self, Client, Subscription},
    session::{self, Config},
    usage::{self, Ledger, Locations, Warning},
};

use crate::usage::quota::{Provider, ProviderQuota, Quotas};
use gpui_kit::{App, Entity, SharedString};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    task::{Context as TaskContext, Poll, Waker},
    time::{Duration, Instant, SystemTime},
};

use crate::desktop::live::{activity, council, events};

mod board;
mod board_state;
mod commands;
mod disk;
mod feed;
mod launch_facts;
mod mapping;
mod models;
mod publication;
mod quota;
mod quota_state;
mod run_usage;
mod service_events;
mod structure;
mod ui_updates;
mod worker;

use mapping::Sources;
use mapping::{
    clipped, clock_of, confirmed_text, early_run, map_check, map_wish, read_memory,
    unix_now,
};
use models::snapshot_models;
use run_usage::usage_of;
use structure::store_prefix;
use ui_updates::{apply, apply_batch, evolve_preview, evolve_runs};

#[cfg(test)]
mod accept;
#[cfg(test)]
pub(in crate::desktop) mod pools_refresh;
#[cfg(test)]
pub(in crate::desktop) mod tests;
#[cfg(test)]
mod ux_accept;

#[cfg(test)]
use board_state::board_revision;
#[cfg(test)]
use mapping::started_text;
#[cfg(test)]
use run_usage::claude_models;
#[cfg(test)]
use structure::{goal_items, goal_line, stage_of, status_of};

const ACTIVE_POLL_SECS: u64 = 1;
const ACTIVE_POLL: Duration = Duration::from_secs(ACTIVE_POLL_SECS);
const IDLE_POLL_SECS: u64 = 5;
const IDLE_POLL: Duration = Duration::from_secs(IDLE_POLL_SECS);
/// An open goal with no activity for this long, and nothing in flight, has lost its process.
const QUIET_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The same, while a tool call is open or the last turn ended in an error such as a usage limit:
/// those go quiet for hours while the process is alive. A dead run offers Resume late; a live one
/// offered Resume would be run twice.
const LONG_QUIET_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);
/// Reading a transcript can take seconds, so a live run's ledger is refreshed this rarely.
const LEDGER_EVERY_SECS: u64 = 60;
const LEDGER_EVERY: Duration = Duration::from_secs(LEDGER_EVERY_SECS);
const MEMORY_EVERY_SECS: u64 = 60;
const MEMORY_EVERY: Duration = Duration::from_secs(MEMORY_EVERY_SECS);
/// The shortest gap between two board summaries of the same run.
const BOARD_MIN_GAP_SECS: u64 = 120;
/// While the service is on, the engine loop wakes at least this often to read its subscription.
const SERVICE_WAKE_MS: u64 = 200;
/// How long the rate-limit listener waits for an event before it checks whether to stop.
const RATE_EVENT_WAIT_MS: u64 = 200;
/// How long connecting to the service may take when it has to be started first.
const SERVICE_SPAWN_TIMEOUT_SECS: u64 = 10;
/// After a failed service connection (other than a gap), the next attempt waits this long.
const SERVICE_RETRY_SECS: u64 = 2;
const MEMORY_SHOWN: i64 = 500;
const LOG_LINES_KEPT: usize = 2000;
const LOG_LINE_CHARS: usize = 400;
const TITLE_BYTES: u64 = 16 << 10;

const STAGE_NAMES: [(&str, &str); 7] = [
    ("astra", "Astra"),
    ("critic", "Critic"),
    ("architect", "Architect"),
    ("build", "Build"),
    ("full_test", "Full test"),
    ("memory", "Memory"),
    ("report", "Report"),
];

enum Command {
    Board {
        choice: crate::board::Choice,
        lang: crate::board::Lang,
    },
    BoardDone {
        session: String,
        revision: u64,
        result: Res<crate::board::Summary>,
        real_call: bool,
    },
    EvolveCheck,
    EvolveChecked(Res<(Digest, EvolvePreview, Vec<PastEvolve>)>),
    EvolveStart(PathBuf),
    EvolveStarted {
        result: Res<EvolveOutcome>,
        runs: Res<Vec<PastEvolve>>,
    },
    Start(WishRequest),
    Interject {
        session: String,
        text: String,
    },
    Stop(String),
    Resume {
        session: String,
        note: Option<String>,
    },
    DeleteMemory(i64),
    CorrectMemory(i64, String),
    RestoreMemory {
        id: i64,
        prior: MemoryPrior,
    },
    Reload(FeedKind),
    Refresh,
    Recheck,
    Follow(String),
    /// Every ledger one helper run read.
    Ledger(Vec<LedgerReply>),
    Memory(Res<Vec<MemoryEntry>>),
    Checks(Vec<Check>),
    CodexRead {
        result: Res<Value>,
        generation: u64,
        at: i64,
    },
    CodexUpdate {
        params: Value,
        at: i64,
    },
    LoginStart(bool),
    Quit,
}

enum Update {
    Ux(Vec<feed::Row>),
    /// The feed rows that show something new, and the wishes gone (AM-2026-12-02-258 (2)).
    UxChanged(Vec<feed::Row>, Vec<String>),
    Board {
        session: String,
        entry: BoardEntry,
    },
    BoardSpent(crate::board::TokenUse),
    EvolveChecked(Res<(EvolvePreview, Vec<PastEvolve>)>),
    EvolveStarted {
        result: Res<EvolveOutcome>,
        runs: Res<Vec<PastEvolve>>,
    },
    EvolveBusy,
    /// The runs that changed, or every run to replace the screen's copy whole, and every run's
    /// session in order when that changed.
    Runs {
        runs: Vec<Run>,
        order: Option<Vec<SharedString>>,
        renamed: Vec<(String, String)>,
        open: Option<String>,
    },
    Memory(Vec<MemoryEntry>),
    MeshGraph(BTreeMap<String, GraphRef>),
    Corrected {
        id: i64,
        prior: MemoryPrior,
    },
    Feed {
        kind: FeedKind,
        error: Option<String>,
    },
    QuitRequested,
    LoginStart(bool),
    Quota(Quotas),
    Pools(Vec<crate::usage::pools::PoolStatus>),
    CodexSlots(Option<u64>),
    CodexModels(Vec<RunningModel>),
    LiveModels(Vec<RunningModel>),
    Checks(Vec<Check>),
    /// A free-space reading whose low-disk notice differs from the last one sent.
    Disk(Option<crate::desktop::ux::seams::DiskSpace>),
    Failed {
        action: Action,
        session: Option<String>,
        message: String,
    },
}

#[derive(Default)]
struct Mailbox {
    updates: Vec<Update>,
    pushed: u64,
    closed: bool,
    waker: Option<Waker>,
}

/// Worker to UI. The UI task sleeps until something arrives, so an idle app uses no CPU.
#[derive(Clone, Default)]
struct Inbox(Arc<Mutex<Mailbox>>);

impl Inbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, Mailbox> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, update: Update) {
        let mut mailbox = self.lock();
        mailbox.updates.push(update);
        mailbox.pushed = mailbox.pushed.wrapping_add(1);
        if let Some(waker) = mailbox.waker.take() {
            waker.wake();
        }
    }

    fn close(&self) {
        let mut mailbox = self.lock();
        mailbox.closed = true;
        if let Some(waker) = mailbox.waker.take() {
            waker.wake();
        }
    }

    fn next(&self) -> Next {
        Next(self.clone())
    }
}

struct Next(Inbox);

impl Future for Next {
    /// `None` once the worker has gone and everything it sent has been taken.
    type Output = Option<Vec<Update>>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut mailbox = self.0.lock();
        if !mailbox.updates.is_empty() {
            return Poll::Ready(Some(std::mem::take(&mut mailbox.updates)));
        }
        if mailbox.closed {
            return Poll::Ready(None);
        }
        mailbox.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// Closes the inbox however the worker ends, so a panic reaches the screen.
struct CloseOnExit(Inbox);

impl Drop for CloseOnExit {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct LiveBackend {
    commands: mpsc::Sender<Command>,
    background: Arc<dyn BackgroundService>,
    /// Receives one message, or disconnects, when the worker has finished and dropped everything it owned.
    finished: Mutex<mpsc::Receiver<()>>,
}

#[cfg(test)]
pub(crate) fn test_service_background(home: PathBuf) -> Arc<dyn BackgroundService> {
    super::production_background(&home)
}

impl LiveBackend {
    fn send(&self, command: Command) -> Res<()> {
        self.commands
            .send(command)
            .map_err(|_| Failure::new("engine_stopped", "the engine worker is no longer running"))
    }
}

impl Backend for LiveBackend {
    fn evolve_check(&self) -> Res<()> {
        self.send(Command::EvolveCheck)
    }
    fn evolve_start(&self, repo: &Path) -> Res<()> {
        self.send(Command::EvolveStart(repo.to_path_buf()))
    }
    fn start_wish(&self, request: WishRequest) -> Res<()> {
        self.send(Command::Start(request))
    }

    fn interject(&self, session: &str, text: &str) -> Res<()> {
        self.send(Command::Interject {
            session: session.into(),
            text: text.into(),
        })
    }

    fn stop(&self, session: &str) -> Res<()> {
        self.send(Command::Stop(session.into()))
    }

    fn resume(&self, session: &str, note: Option<&str>) -> Res<()> {
        self.send(Command::Resume {
            session: session.into(),
            note: note.map(str::to_owned),
        })
    }

    fn delete_memory(&self, id: i64) -> Res<()> {
        self.send(Command::DeleteMemory(id))
    }

    fn correct_memory(&self, id: i64, text: &str) -> Res<()> {
        self.send(Command::CorrectMemory(id, text.into()))
    }

    fn restore_memory(&self, id: i64, prior: &MemoryPrior) -> Res<()> {
        self.send(Command::RestoreMemory {
            id,
            prior: prior.clone(),
        })
    }

    fn reload(&self, kind: FeedKind) -> Res<()> {
        self.send(Command::Reload(kind))
    }

    fn refresh(&self) -> Res<()> {
        self.send(Command::Refresh)
    }

    fn recheck(&self) -> Res<()> {
        self.send(Command::Recheck)
    }

    fn follow(&self, session: &str) -> Res<()> {
        self.send(Command::Follow(session.into()))
    }

    fn quit_service(&self, stop_running: bool) -> Res<()> {
        self.background.quit(stop_running)
    }
    fn set_login_start(&self, on: bool) -> Res<()> {
        self.send(Command::LoginStart(on))
    }

    fn shutdown(&self, wait: Duration) {
        let _ = self.commands.send(Command::Quit);
        // Wait only for the desktop worker to detach.
        let finished = self.finished.lock().unwrap_or_else(|e| e.into_inner());
        let _ = finished.recv_timeout(wait);
    }
}

impl Drop for LiveBackend {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
    }
}

/// Runs `engine` on its own thread. The returned backend's `shutdown` ends it and waits.
fn launch(
    engine: Engine,
    commands: mpsc::Sender<Command>,
    receiver: mpsc::Receiver<Command>,
    background: Arc<dyn BackgroundService>,
) -> LiveBackend {
    let (done, finished) = mpsc::channel();
    std::thread::Builder::new()
        .name("chronos-engine".into())
        .spawn(move || {
            // Wishes continue in the service when this worker exits.
            engine.run(receiver);
            let _ = done.send(());
        })
        .expect("could not start the engine worker");
    LiveBackend {
        commands,
        background,
        finished: Mutex::new(finished),
    }
}

/// Starts the worker and keeps `state` up to date from it. The task holds `state` weakly: the
/// state owns the backend, and the worker only exits once the backend has told it to quit.
pub fn connect(state: Entity<AppState>, home: PathBuf, cx: &mut App) {
    let spawn = match std::env::current_exe() {
        Ok(exe) => Some(exe),
        Err(error) => {
            state.update(cx, |s, cx| {
                s.report(Action::Engine, None, error.to_string());
                cx.notify();
            });
            None
        }
    };
    connect_service(state, home, spawn, cx);
}

fn install_service_background(
    s: &mut AppState,
    backend: Box<dyn Backend>,
    background: Arc<dyn BackgroundService>,
) {
    s.backend = Some(backend);
    s.service_background = Some(Arc::downgrade(&background));
    s.ux.seams.background = Some(background);
}

pub fn connect_service(
    state: Entity<AppState>,
    home: PathBuf,
    spawn: Option<PathBuf>,
    cx: &mut App,
) {
    quota::publish_pools(crate::desktop::quota::unknown_pools(), cx);
    let (commands, receiver) = mpsc::channel();
    let inbox = Inbox::default();
    let engine_home = home.clone();
    let mut engine = Engine::new(
        home.clone(),
        Locations::projects_from_env(),
        Box::new(move || Config::with_home(engine_home.clone())),
        commands.clone(),
        inbox.clone(),
    );
    engine.service_enabled = true;
    engine.service_spawn = spawn;
    engine.disk = disk::DiskWatch::new(state.read(cx).ux.seams.storage.clone());
    let prefs = settings_board(cx);
    let mut prior = None;
    if board_settings_changed(&mut prior, prefs) {
        let _ = commands.send(Command::Board {
            choice: prefs.0,
            lang: prefs.1,
        });
    }
    let board_commands = commands.clone();
    let observer = cx.observe_global::<crate::desktop::settings::Store>(move |cx| {
        let next = settings_board(cx);
        if board_settings_changed(&mut prior, next) {
            let _ = board_commands.send(Command::Board {
                choice: next.0,
                lang: next.1,
            });
        }
    });
    let background = state
        .read(cx)
        .ux
        .seams
        .background
        .clone()
        .unwrap_or_else(|| super::production_background(&home));
    let backend = launch(engine, commands, receiver, background.clone());
    state.update(cx, |s, _| {
        install_service_background(s, Box::new(backend), background);
    });
    // The engine pushes a wish only when it changes; any redraw may change the run labels that read
    // the clock (a batch, another open wish), so each one arms their next redraw again. The observer
    // holds the armed clock; replacing it cancels the one before.
    let mut _armed = None;
    let relabel = cx.observe(&state, move |state, cx| {
        _armed = Some(run_clock(state.downgrade(), crate::desktop::quota::wall_clock, cx));
    });
    let state = state.downgrade();
    cx.spawn(async move |cx| {
        let _observer = observer;
        let _relabel = relabel;
        let mut followed: Option<SharedString> = None;
        let mut labels = None;
        while let Some(updates) = inbox.next().await {
            let quota_read = updates.iter().any(|update| matches!(update, Update::Quota(_)));
            let alive = cx.update(|cx| {
                let mut spent = Vec::new();
                let result = state.update(cx, |s, cx| {
                    spent = apply_batch(s, updates, cx);
                    let viewing = s.run().map(|run| run.session.clone());
                    if viewing != followed {
                        followed = viewing;
                        s.follow_current();
                    }
                    cx.notify();
                });
                for tokens in spent {
                    crate::desktop::settings::add_board_tokens(tokens.input, tokens.output, cx);
                }
                if quota_read {
                    labels = Some(quota_clock(state.clone(), crate::desktop::quota::wall_clock, cx));
                }
                result
            });
            if alive.is_err() {
                return;
            }
        }
        let _ = cx.update(|cx| {
            state.update(cx, |s, cx| {
                s.report(Action::Engine, None, "the engine worker stopped");
                cx.notify();
            })
        });
    })
    .detach();
}

/// Redraws when the quota strip's wall-clock labels next change: idle engine ticks no longer redraw
/// the app (AM-2026-12-01-246 F5). Notifying AppState repaints both the Shell and the Mini strip.
/// `now` reads the wall clock the labels are drawn from; tests hold it still.
fn quota_clock(state: gpui_kit::WeakEntity<AppState>, now: impl Fn() -> Duration + 'static, cx: &mut App) -> gpui_kit::Task<()> {
    cx.spawn(async move |cx| loop {
        let wait = cx.update(|cx| {
            let lang = cx.try_global::<crate::desktop::i18n::Lang>().copied().unwrap_or(crate::desktop::i18n::Lang::En);
            state.upgrade().and_then(|state| crate::desktop::quota::next_repaint(state.read(cx), lang, now()))
        });
        let Some(wait) = wait else { return };
        cx.background_executor().timer(wait).await;
        if state.update(cx, |_, cx| cx.notify()).is_err() {
            return;
        }
    })
}

/// One redraw when the run labels that read the clock next change (`run_view::clock`); the
/// AppState observer in `connect_service` arms the next one from that redraw.
fn run_clock(state: gpui_kit::WeakEntity<AppState>, now: impl Fn() -> Duration + 'static, cx: &mut App) -> gpui_kit::Task<()> {
    cx.spawn(async move |cx| {
        let wait = cx.update(|cx| {
            let lang = cx.try_global::<crate::desktop::i18n::Lang>().copied().unwrap_or(crate::desktop::i18n::Lang::En);
            state.upgrade().and_then(|state| crate::desktop::run_view::clock::next_repaint(state.read(cx), lang, now()))
        });
        let Some(wait) = wait else { return };
        cx.background_executor().timer(wait).await;
        let _ = state.update(cx, |_, cx| cx.notify());
    })
}

fn board_settings_changed(
    prior: &mut Option<(crate::board::Choice, crate::board::Lang)>,
    next: (crate::board::Choice, crate::board::Lang),
) -> bool {
    if *prior == Some(next) {
        return false;
    }
    *prior = Some(next);
    true
}

fn next_wake(now: Instant, next_poll: Instant, board_wake: Option<Instant>) -> Duration {
    board_wake
        .map_or(next_poll, |at| at.min(next_poll))
        .saturating_duration_since(now)
}

fn settings_board(cx: &App) -> (crate::board::Choice, crate::board::Lang) {
    let settings = crate::desktop::settings::Store::current(cx);
    map_board_settings(settings.board, settings.language.resolve())
}

fn map_board_settings(
    choice: crate::desktop::settings::BoardChoice,
    lang: crate::desktop::i18n::Lang,
) -> (crate::board::Choice, crate::board::Lang) {
    use crate::desktop::{i18n, settings::BoardChoice};
    (
        match choice {
            BoardChoice::Luna => crate::board::Choice::Luna,
            BoardChoice::Haiku => crate::board::Choice::Haiku,
            BoardChoice::Off => crate::board::Choice::Off,
        },
        match lang {
            i18n::Lang::En => crate::board::Lang::En,
            i18n::Lang::ZhTw => crate::board::Lang::ZhTw,
        },
    )
}

/// Drives the existing reads and update application synchronously for desktop smoke tests.
#[doc(hidden)]
pub fn smoke_read(home: &Path, state: &mut AppState) -> Res<()> {
    let (commands, _receiver) = mpsc::channel();
    let inbox = Inbox::default();
    let config_home = home.to_path_buf();
    let mut engine = Engine::new(
        home.to_path_buf(),
        home.join("projects"),
        Box::new(move || Config::with_home(config_home.clone())),
        commands,
        inbox.clone(),
    );
    engine.snapshot = Some(engine.poller.poll());
    engine.publish();
    engine.handle(Command::Memory(Ok(read_memory(home)?)));
    let updates = std::mem::take(&mut inbox.lock().updates);
    apply(state, updates);
    Ok(())
}

/// A wish started from this app. Kept after it ends: its log exists nowhere else.
struct Hosted {
    /// Only ever dropped on the worker, and only once its thread has finished.
    running: bool,
    handle: String,
    /// The session id is not known yet; the key is a stand-in until `Event::Started`.
    provisional: bool,
    text: String,
    cwd: PathBuf,
    started: u64,
    log: Vec<LogLine>,
    limit_until: Option<i64>,
    ended_at: Option<String>,
    ending: String,
    /// The end needs no error: the user asked for it, or an error was already reported.
    quiet_end: bool,
}

impl Hosted {
    fn new(provisional: bool, text: String, cwd: PathBuf) -> Self {
        Self {
            running: true,
            handle: String::new(),
            provisional,
            text,
            cwd,
            started: app::unix(SystemTime::now()).unwrap_or(0),
            log: vec![],
            limit_until: None,
            ended_at: None,
            ending: String::new(),
            quiet_end: false,
        }
    }

    fn say(&mut self, source: &str, text: impl AsRef<str>, level: LogLevel) {
        self.log.push(LogLine {
            time: crate::desktop::control::now_clock(),
            source: source.to_owned().into(),
            text: clipped(text.as_ref().trim(), LOG_LINE_CHARS).into(),
            level,
        });
        if self.log.len() > LOG_LINES_KEPT {
            self.log.remove(0);
        }
    }

    fn view(&self) -> HostedView<'_> {
        HostedView {
            running: self.running && self.ended_at.is_none(),
            limit_until: self.limit_until,
            ended_at: self.ended_at.as_deref(),
            log: &self.log,
        }
    }
}

#[derive(Clone, Copy)]
struct HostedView<'a> {
    running: bool,
    limit_until: Option<i64>,
    ended_at: Option<&'a str>,
    log: &'a [LogLine],
}

/// One wish's ledger as a helper read it, with the wish's last activity when it was asked for.
struct LedgerReply { session: String, activity: Option<String>, result: Res<Ledger> }

struct LedgerEntry {
    ledger: Option<Ledger>,
    activity: Option<String>,
    at: Instant,
}

type EvolveJob = dyn Fn(&evolve::Inputs, &Path, &Config) -> Res<evolve::StartOutcome> + Send + Sync;

/// Everything that is owned by the worker thread.
struct Engine {
    ux_feed: feed::Feed,
    /// What the last `Update::Ux` left on screen; a batch that would change nothing is not pushed.
    ux_pushed: feed::Pushed,
    due: publication::Due,
    /// Wakes the UI when the strip's low-disk notice would read differently.
    disk: disk::DiskWatch,
    board_scheduler: crate::board::Scheduler,
    board_cache: Arc<Mutex<crate::board::Cache>>,
    board_model: Option<Arc<dyn crate::board::Model>>,
    board_worker: Option<mpsc::Sender<board::Job>>,
    board_cancel: Arc<AtomicBool>,
    board_choice: crate::board::Choice,
    board_lang: crate::board::Lang,
    board_epoch: u64,
    board_known: HashSet<String>,
    board_flights: HashMap<String, u64>,
    board_generations: HashMap<String, u64>,
    board_entries: HashMap<String, BoardEntry>,
    quotas: Quotas,
    pools_sent: Option<Vec<crate::usage::pools::PoolStatus>>,
    pools_updates_seen: u64,
    codex: Arc<quota::SharedCodex>,
    rate_source: Arc<dyn quota::RateSource>,
    quota_stop: Arc<AtomicBool>,
    quota_events_started: Arc<AtomicBool>,
    quota_busy: bool,
    quota_reload_pending: bool,
    quota_started: Instant,
    quota_last: Option<(Instant, u64, u64)>,
    runs_revision: u64,
    evolve_digest: Option<Digest>,
    evolve_starting: bool,
    evolve_job: Arc<EvolveJob>,
    home: PathBuf,
    projects: PathBuf,
    config: Box<dyn Fn() -> Config + Send>,
    poller: Poller,
    hosted: HashMap<String, Hosted>,
    service_enabled: bool,
    service_spawn: Option<PathBuf>,
    service: Option<Client>,
    subscription: Option<Subscription>,
    service_instance: String,
    next_service_retry: Instant,
    /// Provisional ids that have become real, for commands sent just before the switch.
    aliases: HashMap<String, String>,
    snapshot: Option<Snapshot>,
    ledgers: HashMap<String, LedgerEntry>,
    ledger_busy: bool,
    ledger_reload_pending: bool,
    memory_busy: bool,
    memory_read: Option<Instant>,
    memory_dirty: bool,
    memory: Vec<MemoryEntry>,
    followed: Option<String>,
    titles: mapping::Titles,
    reported: HashSet<String>,
    feed_sent: Vec<(FeedKind, Option<String>)>,
    sent: Option<Vec<Run>>,
    mesh_graph_sent: BTreeMap<String, GraphRef>,
    live_models: Vec<RunningModel>,
    renamed: Vec<(String, String)>,
    open: Option<String>,
    provisional_count: u64,
    /// Helper threads answer on the same channel, which also wakes the loop.
    commands: mpsc::Sender<Command>,
    inbox: Inbox,
}

/// The desktop's copy of a graph read: the one place the real wiring names the graph's own type.
fn graph_view(read: crate::graph::desktop::GraphRef) -> GraphRef {
    GraphRef {
        key: read.key,
        kind: read.kind,
        source: read.source,
        status: read.status,
        revision: read.revision,
        neighbours: read
            .neighbours
            .into_iter()
            .map(|n| Neighbour { key: n.key, kind: n.kind, label: n.label, edge: n.edge, outgoing: n.outgoing })
            .collect(),
        omitted: read.omitted,
    }
}
