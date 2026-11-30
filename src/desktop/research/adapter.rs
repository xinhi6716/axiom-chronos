pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}
impl<T: crate::seams::Clock> Clock for T {
    fn now_ms(&self) -> i64 {
        crate::seams::Clock::now_ms(self)
    }
}
pub(crate) mod actions;
pub(crate) mod dataset;
pub(crate) mod exports;
pub(crate) mod map_format;
use crate::research_workspace::{
    pdf::PdfiumProcess,
    seams::{PageRenderer, SnapshotConsumer, VaultActions},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Default)]
pub struct ResearchSeams {
    pub research_home: Option<PathBuf>,
    pub orch_home: Option<PathBuf>,
    pub goals_home: Option<PathBuf>,
    pub renderer: Option<Arc<dyn PageRenderer>>,
    pub snapshot_consumer: Option<Arc<dyn SnapshotConsumer>>,
    pub vault: Option<Arc<dyn VaultActions>>,
    pub page_cache_bytes: u64,
}
impl ResearchSeams {
    pub fn production(axiom_home: &Path) -> Self {
        let research_home = axiom_home.join("research");
        Self {
            renderer: Some(Arc::new(PdfiumProcess::from_env(&research_home))),
            research_home: Some(research_home),
            orch_home: Some(axiom_home.join("orchestrate")),
            goals_home: Some(axiom_home.to_path_buf()),
            snapshot_consumer: crate::research_workspace::paper_handoff::PaperHandoff::production(
                axiom_home,
            )
            .ok()
            .map(|handoff| Arc::new(handoff) as Arc<dyn SnapshotConsumer>),
            vault: None,
            page_cache_bytes: 256 * 1024 * 1024,
        }
    }
}

#[cfg(test)]
mod accept;

use crate::{
    base::{Failure, Res},
    desktop::ux::seams::research as dto,
};
#[cfg(test)]
use crate::desktop::data::{Cursor, Source};
use std::{
    collections::HashMap,
    sync::{mpsc, Mutex},
    time::Duration,
};

trait FeedValue: Clone + PartialEq + Send + 'static {
    fn append_delta(&self, newer: &Self) -> Option<Box<dyn FnOnce(&mut Self) + Send>>;
    fn capability(_error: &Failure) -> Option<Self> {
        None
    }
}
impl<T: Clone + PartialEq + Send + 'static> FeedValue for Vec<T> {
    fn append_delta(&self, newer: &Self) -> Option<Box<dyn FnOnce(&mut Self) + Send>> {
        newer.strip_prefix(self.as_slice()).map(|tail| {
            let tail = tail.to_vec();
            Box::new(move |rows: &mut Vec<T>| rows.extend(tail))
                as Box<dyn FnOnce(&mut Vec<T>) + Send>
        })
    }
}
macro_rules! display_feed {
    ($kind:ty, $rows:ident) => {
        impl FeedValue for $kind {
            fn capability(error: &Failure) -> Option<Self> {
                if error.kind != "not_capable"
                    && !(error.kind == "missing_artifact"
                        && error.message == "Measurements missing")
                {
                    return None;
                }
                let mut display = Self::default();
                display.notices.push(dto::ResearchNotice {
                    kind: error.kind.clone(),
                    message: error.message.clone(),
                });
                Some(display)
            }
            fn append_delta(&self, newer: &Self) -> Option<Box<dyn FnOnce(&mut Self) + Send>> {
                let mut new_meta = newer.clone();
                new_meta.$rows.clear();
                let tail = newer.$rows.strip_prefix(self.$rows.as_slice())?.to_vec();
                Some(Box::new(move |value: &mut Self| {
                    let mut rows = std::mem::take(&mut value.$rows);
                    rows.extend(tail);
                    *value = new_meta;
                    value.$rows = rows;
                }))
            }
        }
    };
}
display_feed!(dto::MapDisplay, stages);
display_feed!(dto::SourcesDisplay, rows);
display_feed!(dto::EvidenceDisplay, items);
display_feed!(dto::DatasetDisplay, rows);
display_feed!(dto::ExportsDisplay, results);

struct SlotInner<T> {
    /// Stored only under `result`'s lock, after the value it names: a reader holding the lock reads the
    /// version of the value it reads, and the UI thread compares a cursor with no lock at all, so it never
    /// waits while the research worker compares, replaces or drops a display (AM-2026-12-01-248 G1).
    version: std::sync::atomic::AtomicU64,
    result: Mutex<Res<T>>,
}
struct Slot<T>(Arc<SlotInner<T>>);
impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T: Default> Default for Slot<T> {
    fn default() -> Self {
        Self(Arc::new(SlotInner {
            version: 1.into(),
            result: Mutex::new(Ok(T::default())),
        }))
    }
}
impl<T> Slot<T> {
    fn version(&self) -> u64 {
        self.0.version.load(std::sync::atomic::Ordering::Acquire)
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Res<T>> {
        self.0.result.lock().unwrap_or_else(|e| e.into_inner())
    }
}
impl<T: FeedValue> Slot<T> {
    fn set(&self, result: Res<T>) {
        let mut stored = self.lock();
        if *stored != result {
            let version = self.version().checked_add(1).expect("research cursor overflow");
            let previous = std::mem::replace(&mut *stored, result);
            self.0
                .version
                .store(version, std::sync::atomic::Ordering::Release);
            drop(stored);
            drop(previous);
        }
    }
    fn replace(&self, value: T) {
        self.set(Ok(value));
    }
    fn fail(&self, kind: &str, message: &str) {
        self.set(Err(Failure::new(kind, message)));
    }
    fn snapshot(&self) -> Res<T> {
        self.lock().clone()
    }
    /// A source that never parks: tests poll it directly.
    #[cfg(test)]
    fn source(&self) -> SlotSource<T> {
        SlotSource::new(self.clone(), None)
    }
}
impl<T: Clone + PartialEq + Send + 'static> Slot<Vec<T>> {
    #[cfg(test)]
    fn append(&self, tail: Vec<T>) {
        let mut rows = self.snapshot().unwrap();
        rows.extend(tail);
        self.replace(rows);
    }
}
mod slot_source;
use slot_source::{Activity, Done, SlotSource};
#[cfg(test)]
type SharedRows<T> = Slot<Vec<T>>;
fn spawn_worker(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(f);
}

#[derive(Default)]
struct Outputs {
    page: Slot<Vec<()>>,
    preference_notices: Slot<Vec<String>>,
    map: Slot<dto::MapDisplay>,
    sources: Slot<dto::SourcesDisplay>,
    evidence: Slot<dto::EvidenceDisplay>,
    dataset: Slot<dto::DatasetDisplay>,
    exports: Slot<dto::ExportsDisplay>,
    load: Mutex<dto::LoadState>,
    views: Mutex<HashMap<dto::Tab, dto::TabView>>,
    preview_waiters: Mutex<Vec<MapSignal>>,
    /// Every Slot write happens inside a unit counted here: a worker command or a session write.
    activity: Arc<Activity>,
}
impl Outputs {
    /// A feed source for one Slot that parks while no counted unit can write it.
    fn source<T: FeedValue>(&self, slot: &Slot<T>) -> SlotSource<T> {
        SlotSource::new(slot.clone(), Some(self.activity.clone()))
    }
}

pub struct ResearchFeeds {
    pub page: crate::desktop::data::Feed<Vec<()>>,
    pub map: crate::desktop::data::Feed<dto::MapDisplay>,
    pub sources: crate::desktop::data::Feed<dto::SourcesDisplay>,
    pub evidence: crate::desktop::data::Feed<dto::EvidenceDisplay>,
    pub dataset: crate::desktop::data::Feed<dto::DatasetDisplay>,
    pub exports: crate::desktop::data::Feed<dto::ExportsDisplay>,
}

/// A single ordered background worker owns all engine operations.
#[derive(Clone)]
pub struct ResearchAdapter {
    sender: mpsc::Sender<(Command, Done)>,
    outputs: Arc<Outputs>,
}
#[derive(Default)]
struct MapWaitState {
    ready: bool,
    deterministic: bool,
    waker: Option<std::task::Waker>,
}
struct MapSignal(Arc<Mutex<MapWaitState>>);
impl MapSignal {
    fn notify(self) {
        let waker = {
            let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            state.ready = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}
pub(crate) struct MapWaiter(Arc<Mutex<MapWaitState>>);
impl std::future::Future for MapWaiter {
    type Output = ();
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.ready {
            std::task::Poll::Ready(())
        } else {
            if state.deterministic {
                // The deterministic GPUI scheduler cannot be awakened from an OS worker.
                cx.waker().wake_by_ref();
            } else {
                state.waker = Some(cx.waker().clone());
            }
            std::task::Poll::Pending
        }
    }
}
enum Command {
    #[cfg(test)]
    Probe(Box<dyn FnOnce() + Send>),
    Open(
        PathBuf,
        Option<PathBuf>,
        Vec<MapSignal>,
        Option<OpenObserver>,
    ),
    Action(
        dto::ActionRequest,
        i64,
        mpsc::Sender<Res<dto::ActionSnapshot>>,
    ),
    MapReady(MapSignal),
    Refresh,
    Sample(String, usize, u64),
    Correct(dto::Correction),
    Export(exports::Action, PathBuf),
    Locate(String, bool),
    Entity(String),
    View(dto::Tab, dto::TabView, bool),
    Filters(dto::Tab, Vec<dto::Filter>),
}

struct OpenObserver {
    events: mpsc::Sender<dto::OpenEvent>,
    now: i64,
    writes: Option<Arc<OpenWrites>>,
}

impl ResearchAdapter {
    pub fn new(
        seams: ResearchSeams,
        interjections: Option<Arc<dyn crate::desktop::ux::seams::Interjections>>,
    ) -> Self {
        let outputs = Arc::new(Outputs::default());
        let (sender, receiver) = mpsc::channel();
        let shared = outputs.clone();
        spawn_worker(move || Worker::new(seams, interjections, shared).run(receiver));
        Self { sender, outputs }
    }
    pub fn feeds(&self, cx: &mut gpui_kit::App) -> ResearchFeeds {
        const FEED_PERIOD_MS: u64 = 100;
        let period = Duration::from_millis(FEED_PERIOD_MS);
        ResearchFeeds {
            page: crate::desktop::data::Feed::spawn(
                "research.page",
                self.outputs.source(&self.outputs.page),
                period,
                cx,
            ),
            map: self.map_feed(cx),
            sources: self.sources_feed(cx),
            evidence: self.evidence_feed(cx),
            dataset: crate::desktop::data::Feed::spawn(
                "research.dataset.panel",
                self.outputs.source(&self.outputs.dataset),
                period,
                cx,
            ),
            exports: crate::desktop::data::Feed::spawn(
                "research.exports.panel",
                self.outputs.source(&self.outputs.exports),
                period,
                cx,
            ),
        }
    }
    pub(super) fn preference_notices(
        &self,
        cx: &mut gpui_kit::App,
    ) -> crate::desktop::data::Feed<Vec<String>> {
        const FEED_PERIOD_MS: u64 = 100;
        crate::desktop::data::Feed::spawn(
            "research.preferences",
            self.outputs.source(&self.outputs.preference_notices),
            Duration::from_millis(FEED_PERIOD_MS),
            cx,
        )
    }
    pub(crate) fn dataset_feed(
        &self,
        cx: &mut gpui_kit::App,
    ) -> crate::desktop::data::Feed<dto::DatasetDisplay> {
        const FEED_PERIOD_MS: u64 = 100;
        crate::desktop::data::Feed::spawn(
            "research.dataset.panel",
            self.outputs.source(&self.outputs.dataset),
            Duration::from_millis(FEED_PERIOD_MS),
            cx,
        )
    }
    pub(crate) fn exports_feed(
        &self,
        cx: &mut gpui_kit::App,
    ) -> crate::desktop::data::Feed<dto::ExportsDisplay> {
        const FEED_PERIOD_MS: u64 = 100;
        crate::desktop::data::Feed::spawn(
            "research.exports.panel",
            self.outputs.source(&self.outputs.exports),
            Duration::from_millis(FEED_PERIOD_MS),
            cx,
        )
    }
    pub(crate) fn sources_feed(
        &self,
        cx: &mut gpui_kit::App,
    ) -> crate::desktop::data::Feed<dto::SourcesDisplay> {
        const FEED_PERIOD_MS: u64 = 100;
        crate::desktop::data::Feed::spawn(
            "research.sources.panel",
            self.outputs.source(&self.outputs.sources),
            Duration::from_millis(FEED_PERIOD_MS),
            cx,
        )
    }
    pub(crate) fn evidence_feed(
        &self,
        cx: &mut gpui_kit::App,
    ) -> crate::desktop::data::Feed<dto::EvidenceDisplay> {
        const FEED_PERIOD_MS: u64 = 100;
        crate::desktop::data::Feed::spawn(
            "research.evidence.panel",
            self.outputs.source(&self.outputs.evidence),
            Duration::from_millis(FEED_PERIOD_MS),
            cx,
        )
    }
    pub(crate) fn map_feed(
        &self,
        cx: &mut gpui_kit::App,
    ) -> crate::desktop::data::Feed<dto::MapDisplay> {
        const FEED_PERIOD_MS: u64 = 100;
        crate::desktop::data::Feed::spawn(
            "research.map.panel",
            self.outputs.source(&self.outputs.map),
            Duration::from_millis(FEED_PERIOD_MS),
            cx,
        )
    }
    pub(crate) fn after_preview(&self, deterministic: bool) -> MapWaiter {
        let state = Arc::new(Mutex::new(MapWaitState {
            deterministic,
            ..Default::default()
        }));
        self.outputs
            .preview_waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(MapSignal(state.clone()));
        MapWaiter(state)
    }
    pub(crate) fn after_map(&self, deterministic: bool) -> MapWaiter {
        let state = Arc::new(Mutex::new(MapWaitState {
            deterministic,
            ..Default::default()
        }));
        self.send(Command::MapReady(MapSignal(state.clone())));
        MapWaiter(state)
    }
    /// Counts the command until the worker has run it, then wakes parked feeds; callers are on the UI thread.
    fn send(&self, command: Command) {
        let done = self.outputs.activity.begin();
        let _ = self.sender.send((command, done));
        self.outputs.activity.wake();
    }
    pub(super) fn view_saved(&self, tab: dto::Tab, view: dto::TabView) {
        self.send(Command::View(tab, view, false));
    }
    fn start_open(&self, root: PathBuf, store: Option<PathBuf>, observer: Option<OpenObserver>) {
        let signals = std::mem::take(
            &mut *self
                .outputs
                .preview_waiters
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        self.send(Command::Open(root, store, signals, observer));
    }
    pub(super) fn open_workbench(
        &self,
        reference: &dto::ResearchRef,
        now: i64,
        events: mpsc::Sender<dto::OpenEvent>,
        queue: Option<mpsc::Sender<SessionCommand>>,
    ) -> Option<Arc<OpenWrites>> {
        let writes = queue.map(|queue| Arc::new(OpenWrites::new(queue, self.outputs.clone())));
        self.start_open(
            reference.root.clone(),
            reference.store.clone(),
            Some(OpenObserver {
                events,
                now,
                writes: writes.clone(),
            }),
        );
        writes
    }
    #[cfg(test)]
    pub(super) fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        self.send(Command::Probe(Box::new(move || {
            let _ = tx.send(());
        })));
        rx.recv_timeout(Duration::from_secs(30))
            .expect("research worker stopped");
    }
    #[cfg(test)]
    pub(super) fn before_index(&self, probe: impl FnOnce() + Send + 'static) {
        self.send(Command::Probe(Box::new(move || {
            worker::BEFORE_INDEX.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(probe));
            });
        })));
    }
}
impl dto::ResearchPort for ResearchAdapter {
    fn open(&self, root: PathBuf, store: Option<PathBuf>) {
        self.start_open(root, store, None);
    }
    fn open_observed(
        &self,
        root: PathBuf,
        store: Option<PathBuf>,
        now: i64,
        events: mpsc::Sender<dto::OpenEvent>,
    ) {
        self.start_open(
            root,
            store,
            Some(OpenObserver {
                events,
                now,
                writes: None,
            }),
        );
    }
    fn remember(&self, prefs: &mut dto::SessionPrefs, reference: dto::ResearchRef) {
        remember(prefs, reference);
    }
    fn action(
        &self,
        request: dto::ActionRequest,
        now_ms: i64,
        reply: mpsc::Sender<Res<dto::ActionSnapshot>>,
    ) {
        self.send(Command::Action(request, now_ms, reply));
    }
    fn refresh(&self) {
        self.send(Command::Refresh);
    }
    fn sample(&self, node: String, count: usize, seed: u64) {
        self.send(Command::Sample(node, count, seed));
    }
    fn correct(&self, c: dto::Correction) {
        self.send(Command::Correct(c));
    }
    fn export_csv(&self, dest: PathBuf) {
        self.send(Command::Export(exports::Action::Csv, dest));
    }
    fn export_bundle(&self, dest: PathBuf) {
        self.send(Command::Export(exports::Action::Bundle, dest));
    }
    fn export_snapshot(&self, dest: PathBuf) {
        self.send(Command::Export(exports::Action::Snapshot, dest));
    }
    fn select_entity(&self, entity: String) {
        self.send(Command::Entity(entity));
    }
    fn locate_page(&self, id: String) {
        self.send(Command::Locate(id, false));
    }
    fn render_page(&self, id: String) {
        self.send(Command::Locate(id, true));
    }
    fn set_view(&self, tab: dto::Tab, view: dto::TabView) {
        self.send(Command::View(tab, view, true));
    }
    fn set_filters(&self, tab: dto::Tab, filters: Vec<dto::Filter>) {
        self.send(Command::Filters(tab, filters));
    }
    fn load_state(&self) -> dto::LoadState {
        self.outputs
            .load
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn view(&self, tab: dto::Tab) -> dto::TabView {
        self.outputs
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&tab)
            .cloned()
            .unwrap_or_default()
    }
    fn map(&self) -> Res<dto::MapDisplay> {
        self.outputs.map.snapshot()
    }
    fn sources(&self) -> Res<dto::SourcesDisplay> {
        self.outputs.sources.snapshot()
    }
    fn evidence(&self) -> Res<dto::EvidenceDisplay> {
        self.outputs.evidence.snapshot()
    }
    fn dataset(&self) -> Res<dto::DatasetDisplay> {
        self.outputs.dataset.snapshot()
    }
    fn exports(&self) -> Res<dto::ExportsDisplay> {
        self.outputs.exports.snapshot()
    }
}

use crate::research_workspace::{
    self as engine,
    dataset::DataLayer,
    evidence,
    funnel::{self, Node},
    index::{Index, Op},
    manifest::{locate, LocateOptions},
    read::Limits,
    session::{ResearchRef, SessionPrefs},
    stages,
};

mod worker;
use worker::Worker;

fn unavailable_exports() -> dto::ExportsDisplay {
    dto::ExportsDisplay {
        results: vec![],
        notices: vec![dto::ResearchNotice {
            kind: "unavailable".into(),
            message: "Vault and memory are not in this version".into(),
        }],
        ..Default::default()
    }
}

pub(crate) fn safe_home(home: &Path, ix: &Index) -> bool {
    engine::export::home_is_separate_from_sources(ix.located(), home)
}
pub(crate) fn engine_view(view: &dto::TabView) -> engine::session::TabView {
    engine::session::TabView {
        offset: view.offset,
        selection: view.selection.clone(),
        node: view.node.clone(),
        filters: view
            .filters
            .iter()
            .map(|filter| engine::index::Filter {
                column: filter.column.clone(),
                op: match &filter.op {
                    dto::FilterOp::Eq(v) => Op::Eq(v.clone()),
                    dto::FilterOp::Contains(v) => Op::Contains(v.clone()),
                    dto::FilterOp::In(v) => Op::In(v.clone()),
                    dto::FilterOp::Empty => Op::Empty,
                    dto::FilterOp::NotEmpty => Op::NotEmpty,
                },
            })
            .collect(),
    }
}
pub(crate) fn display_filter(filter: &engine::index::Filter) -> dto::Filter {
    display_view(&engine::session::TabView {
        filters: vec![filter.clone()],
        ..Default::default()
    })
    .filters
    .remove(0)
}
pub(crate) fn display_view(view: &engine::session::TabView) -> dto::TabView {
    dto::TabView {
        offset: view.offset,
        selection: view.selection.clone(),
        node: view.node.clone(),
        filters: view
            .filters
            .iter()
            .map(|filter| dto::Filter {
                column: filter.column.clone(),
                op: match &filter.op {
                    Op::Eq(v) => dto::FilterOp::Eq(v.clone()),
                    Op::Contains(v) => dto::FilterOp::Contains(v.clone()),
                    Op::In(v) => dto::FilterOp::In(v.clone()),
                    Op::Empty => dto::FilterOp::Empty,
                    Op::NotEmpty => dto::FilterOp::NotEmpty,
                },
            })
            .collect(),
    }
}
mod display;
pub(crate) use display::{dataset_display, evidence_display};
use display::{map_display, preview_display, sources_display};

#[derive(Default)]
struct ResearchTarget {
    pending: Option<dto::Tab>,
    active: Option<gpui_kit::WeakEntity<super::Workbench>>,
}
impl gpui_kit::Global for ResearchTarget {}

pub(super) fn compose(
    state: &gpui_kit::Entity<crate::desktop::model::AppState>,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<super::ResearchPage>,
) -> (
    gpui_kit::Entity<super::Workbench>,
    gpui_kit::Entity<super::map::MapPanel>,
    gpui_kit::Entity<super::sources::SourcesPanel>,
    gpui_kit::Entity<super::evidence::EvidencePanel>,
    gpui_kit::Entity<super::dataset::DatasetPanel>,
    gpui_kit::Entity<super::exports::ExportsPanel>,
) {
    use gpui_kit::AppContext as _;
    let seams = state.read(cx).ux.research.clone();
    let interjections = state.read(cx).ux.seams.interjections.clone();
    let wb = cx.new(|cx| {
        super::Workbench::new(
            seams,
            interjections,
            Arc::new(crate::seams::SystemClock),
            cx,
        )
    });
    register_workbench(&wb, cx);
    let map = cx.new(|cx| super::map::MapPanel::new(wb.clone(), window, cx));
    let sources = cx.new(|cx| super::sources::SourcesPanel::new(wb.clone(), window, cx));
    let evidence = cx.new(|cx| super::evidence::EvidencePanel::new(wb.clone(), window, cx));
    let dataset = cx.new(|cx| super::dataset::DatasetPanel::new(wb.clone(), window, cx));
    let exports = cx.new(|cx| super::exports::ExportsPanel::new(wb.clone(), window, cx));
    (wb, map, sources, evidence, dataset, exports)
}

pub(crate) fn register_workbench(wb: &gpui_kit::Entity<super::Workbench>, cx: &mut gpui_kit::App) {
    if cx.try_global::<ResearchTarget>().is_none() {
        cx.set_global(ResearchTarget::default());
    }
    let target = cx.global_mut::<ResearchTarget>();
    target.active = Some(wb.downgrade());
    if let Some(tab) = target.pending.take() {
        wb.update(cx, |wb, cx| wb.select_target_tab(tab, cx));
    }
}

pub(crate) fn capture_content_ready(cx: &gpui_kit::App) -> bool {
    cx.try_global::<ResearchTarget>()
        .and_then(|target| target.active.as_ref()?.upgrade())
        .is_some_and(|wb| {
            let wb = wb.read(cx);
            matches!(wb.load, super::LoadState::Ready) && !wb.map_pending
        })
}

pub(crate) fn open_target(tab: Option<dto::Tab>, already_open: bool, cx: &mut gpui_kit::App) {
    if cx.try_global::<ResearchTarget>().is_none() {
        cx.set_global(ResearchTarget::default());
    }
    let target = cx.global_mut::<ResearchTarget>();
    let active = already_open
        .then(|| target.active.as_ref().and_then(|wb| wb.upgrade()))
        .flatten();
    target.pending = if active.is_some() { None } else { tab };
    if let (Some(wb), Some(tab)) = (active, tab) {
        wb.update(cx, |wb, cx| wb.select_target_tab(tab, cx));
    }
}

pub(crate) fn evidence_filter(id: &str) -> engine::index::Filter {
    engine::dataset::evidence_filter(id)
}

/// Interval for polling asynchronous correction receipts, not an animation duration.
pub(super) fn receipt_poll_interval() -> Duration {
    const RECEIPT_POLL_SECONDS: u64 = 1;
    Duration::from_secs(RECEIPT_POLL_SECONDS)
}

use crate::research_workspace::stages::ResearchMap;
mod session;
use session::session_update;
pub(super) use session::{remember, session_queue, OpenWrites, SessionCommand, SessionUpdate};

#[cfg(test)]
mod persistence_accept;

use crate::desktop::i18n::Lang;

fn blocker_text(map: &ResearchMap, lang: Lang) -> Option<String> {
    let stage = stages::first_blocking(map)?;
    let progress = stage.progress.as_ref().map(|p| (p.done, p.total));
    Some(map_format::blocker_text(&stage.label, &stage.state, progress, lang))
}
