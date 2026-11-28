use crate::desktop::{
    i18n::{translate, Lang, Table},
    model::AppState,
    ux::seams::Interjections,
};
use gpui_kit::{
    base::{TestSupportExt as _, TestTextExt as _},
    component::input::InputState,
    *,
};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
};

#[cfg(test)]
use crate::base::Failure;
#[cfg(test)]
use crate::research_workspace::{
    manifest::{locate, LocateOptions},
    read::Limits,
};
#[cfg(test)]
use std::{path::Path, sync::Mutex};

pub mod adapter;

#[cfg(test)]
mod accept;
pub mod actions;
#[cfg(test)]
mod actions_accept;
mod dataset;
#[cfg(test)]
mod dataset_accept;
mod evidence;
#[cfg(test)]
mod evidence_accept;
mod exports;
#[cfg(test)]
mod exports_accept;
mod map;
#[cfg(test)]
mod map_accept;
mod page;
mod sources;
#[cfg(test)]
mod sources_accept;
#[cfg(test)]
mod split_accept;

pub use crate::desktop::ux::seams::research::{
    Filter, LoadState, ManifestSource, ResearchRef, SessionPrefs, Tab, TabView,
};
pub use adapter::ResearchSeams;

/// A whole CURL_ENV test body (AM-228): CURL_ENV alone is unfair, so another
/// test could take it between one test's release and reacquire.
#[cfg(test)]
pub(crate) struct CurlTestBody {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
pub(crate) fn curl_test_body() -> CurlTestBody {
    static CURL_TESTS: Mutex<()> = Mutex::new(());
    CurlTestBody {
        _lock: CURL_TESTS.lock().unwrap_or_else(|e| e.into_inner()),
    }
}

/// CURL_ENV, reachable only from inside a test body.
#[cfg(test)]
pub(crate) fn hold_curl(_body: &CurlTestBody) -> crate::research_workspace::curl_env::CurlEnvGuard {
    crate::research_workspace::curl_env::CurlEnvGuard::hold()
}

#[cfg(test)]
mod production_seams_tests;

use crate::desktop::ux::seams::research::OpenEvent;
#[cfg(test)]
use crate::research_workspace::index::Index;
use adapter::{session_queue, Clock, OpenWrites, SessionCommand, SessionUpdate};

fn restore_tab(prefs: &SessionPrefs, id: &str) -> Tab {
    prefs
        .views
        .get(id)
        .and_then(|v| Tab::from_key(&v.tab))
        .unwrap_or(Tab::Map)
}
fn update_view(prefs: &mut SessionPrefs, id: &str, tab: Tab, f: impl FnOnce(&mut TabView)) {
    f(prefs
        .views
        .entry(id.to_owned())
        .or_default()
        .tabs
        .entry(tab.key().into())
        .or_default());
}

pub struct Workbench {
    pub port: Arc<dyn crate::desktop::ux::seams::research::ResearchPort>,
    map_adapter: adapter::ResearchAdapter,
    map_pending: bool,
    page_feed: crate::desktop::data::Feed<Vec<()>>,
    preference_notices: crate::desktop::data::Feed<Vec<String>>,
    pub map_feed: crate::desktop::data::Feed<crate::desktop::ux::seams::research::MapDisplay>,
    pub sources_feed:
        crate::desktop::data::Feed<crate::desktop::ux::seams::research::SourcesDisplay>,
    pub evidence_feed:
        crate::desktop::data::Feed<crate::desktop::ux::seams::research::EvidenceDisplay>,
    pub dataset_feed:
        crate::desktop::data::Feed<crate::desktop::ux::seams::research::DatasetDisplay>,
    pub exports_feed:
        crate::desktop::data::Feed<crate::desktop::ux::seams::research::ExportsDisplay>,
    pub seams: ResearchSeams,
    pub interjections: Option<Arc<dyn Interjections>>,
    pub located: Option<crate::desktop::ux::seams::research::ResearchInfo>,
    blocker: Option<(Option<String>, Option<String>)>,
    pub load: LoadState,
    pub tab: Tab,
    target_tab: Option<Tab>,
    pub prefs: SessionPrefs,
    pub clock: Arc<dyn Clock>,
    current: Option<ResearchRef>,
    pending: Option<ResearchRef>,
    loading_prefs: bool,
    generation: u64,
    saves: Option<mpsc::Sender<SessionCommand>>,
    open_writes: Option<Arc<OpenWrites>>,
    notice_text: Option<String>,
}
impl Workbench {
    pub fn new(
        seams: ResearchSeams,
        interjections: Option<Arc<dyn Interjections>>,
        clock: Arc<dyn Clock>,
        cx: &mut Context<Self>,
    ) -> Self {
        if cx
            .try_global::<crate::desktop::layout::persist::LayoutState>()
            .is_none()
        {
            if let Some(home) = seams.research_home.as_deref() {
                crate::desktop::layout::persist::init(home, cx);
            }
        }
        let adapter = adapter::ResearchAdapter::new(seams.clone(), interjections.clone());
        let feeds = adapter.feeds(cx);
        feeds.page.observe(cx);
        let preference_notices = adapter.preference_notices(cx);
        preference_notices.observe(cx);
        feeds.sources.observe(cx);
        feeds.evidence.observe(cx);
        feeds.dataset.observe(cx);
        feeds.exports.observe(cx);
        let port: Arc<dyn crate::desktop::ux::seams::research::ResearchPort> =
            Arc::new(adapter.clone());
        let loading_prefs = seams.research_home.is_some();
        let saves = seams.research_home.as_deref().map(session_queue);
        if let Some(queue) = &saves {
            let (reply, response) = mpsc::channel();
            let _ = queue.send(SessionCommand::Load(reply));
            let task = cx.background_spawn(async move { response.recv().unwrap_or_default() });
            cx.spawn(async move |this, cx| {
                let prefs = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.prefs = prefs;
                    this.loading_prefs = false;
                    let next = this.pending.take().or_else(|| this.prefs.last.clone());
                    if let Some(r) = next {
                        this.open(r, cx);
                    } else {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        Self {
            port,
            map_adapter: adapter,
            map_pending: false,
            page_feed: feeds.page,
            preference_notices,
            map_feed: feeds.map,
            sources_feed: feeds.sources,
            evidence_feed: feeds.evidence,
            dataset_feed: feeds.dataset,
            exports_feed: feeds.exports,
            seams,
            interjections,
            located: None,
            blocker: None,
            load: LoadState::NoResearch,
            tab: Tab::Map,
            target_tab: None,
            prefs: SessionPrefs::default(),
            clock,
            current: None,
            pending: None,
            loading_prefs,
            generation: 0,
            saves,
            open_writes: None,
            notice_text: None,
        }
    }
    fn save(&self, change: SessionUpdate) {
        if let Some(writes) = &self.open_writes {
            writes.save(change);
        }
    }
    pub fn open_paths(&mut self, root: PathBuf, store: Option<PathBuf>, cx: &mut Context<Self>) {
        self.open(ResearchRef { root, store }, cx);
    }
    pub fn open(&mut self, r: ResearchRef, cx: &mut Context<Self>) {
        self.notice_text = None;
        self.map_pending = true;
        if self.loading_prefs {
            self.pending = Some(r);
            self.load = LoadState::Opening;
            cx.notify();
            return;
        }
        let preview_ready = self
            .map_adapter
            .after_preview(cx.background_executor().is_test());
        let (tx, rx) = mpsc::channel();
        self.open_writes =
            self.map_adapter.open_workbench(&r, self.clock.now_ms(), tx, self.saves.clone());
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            preview_ready.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation && this.map_pending {
                    let dataset = this.map_adapter.dataset_feed(cx);
                    dataset.observe(cx);
                    this.dataset_feed = dataset;
                    cx.notify();
                }
            });
        })
        .detach();
        let ready = self
            .map_adapter
            .after_map(cx.background_executor().is_test());
        self.current = Some(r.clone());
        self.located = None;
        self.blocker = None;
        self.tab = Tab::Map;
        self.load = LoadState::Opening;
        self.port.remember(&mut self.prefs, r);
        let deterministic = cx.background_executor().is_test();
        cx.spawn(async move |this, cx| {
            let mut rx = rx;
            let mut ready = Some(ready);
            loop {
                let result = if deterministic {
                    std::future::poll_fn(|cx| match rx.try_recv() {
                        Ok(event) => std::task::Poll::Ready(Ok(event)),
                        Err(mpsc::TryRecvError::Disconnected) => {
                            std::task::Poll::Ready(Err(mpsc::RecvError))
                        }
                        Err(mpsc::TryRecvError::Empty) => {
                            // Like MapWaiter, yield to the deterministic scheduler:
                            // an OS worker cannot wake it directly.
                            cx.waker().wake_by_ref();
                            std::task::Poll::Pending
                        }
                    })
                    .await
                } else {
                    let task = cx.background_executor().spawn(async move {
                        let result = rx.recv();
                        (rx, result)
                    });
                    let (receiver, result) = task.await;
                    rx = receiver;
                    result
                };
                let Ok(event) = result else { break };
                let terminal = matches!(event, OpenEvent::Ready { .. } | OpenEvent::Failed(..));
                if terminal {
                    ready.take().expect("one terminal Research event").await;
                }
                let active = this
                    .update(cx, |this, cx| {
                        if this.generation != generation {
                            return false;
                        }
                        if terminal {
                            this.map_feed = this.map_adapter.map_feed(cx);
                            this.sources_feed = this.map_adapter.sources_feed(cx);
                            this.evidence_feed = this.map_adapter.evidence_feed(cx);
                            this.dataset_feed = this.map_adapter.dataset_feed(cx);
                            this.exports_feed = this.map_adapter.exports_feed(cx);
                            this.map_feed.observe(cx);
                            this.sources_feed.observe(cx);
                            this.evidence_feed.observe(cx);
                            this.dataset_feed.observe(cx);
                            this.exports_feed.observe(cx);
                            this.map_pending = false;
                        }
                        match event {
                            OpenEvent::Located(l, total) => {
                                this.tab = this
                                    .target_tab
                                    .take()
                                    .unwrap_or_else(|| restore_tab(&this.prefs, &l.id));
                                this.located = Some(l);
                                this.load = LoadState::Indexing { done: 0, total };
                            }
                            OpenEvent::Progress(done, total) => {
                                this.load = LoadState::Indexing { done, total }
                            }
                            OpenEvent::Preview(_) => {}
                            OpenEvent::Ready {
                                blocker_en,
                                blocker_zh,
                                ..
                            } => {
                                this.blocker = Some((blocker_en, blocker_zh));
                                this.load = LoadState::Ready;
                            }
                            OpenEvent::Failed(e) => {
                                this.load = LoadState::Failed {
                                    kind: e.kind,
                                    message: e.message,
                                }
                            }
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if terminal || !active {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.current.clone() {
            self.open(r, cx);
        }
    }
    pub(crate) fn select_target_tab(&mut self, t: Tab, cx: &mut Context<Self>) {
        self.set_tab(t, cx);
        if !matches!(self.load, LoadState::Ready) {
            self.target_tab = Some(t);
        }
    }
    pub fn set_tab(&mut self, t: Tab, cx: &mut Context<Self>) {
        self.target_tab = None;
        self.tab = t;
        if let Some(l) = &self.located {
            self.prefs.views.entry(l.id.clone()).or_default().tab = t.key().into();
            self.save(SessionUpdate::Tab(l.id.clone(), t.key().into()));
        }
        cx.notify();
    }
    pub fn view(&self, t: Tab) -> TabView {
        self.located
            .as_ref()
            .and_then(|l| self.prefs.views.get(&l.id))
            .and_then(|v| v.tabs.get(t.key()))
            .cloned()
            .unwrap_or_default()
    }
    pub(crate) fn tab_view(&self, t: Tab) -> crate::desktop::ux::seams::research::TabView {
        self.view(t)
    }
    pub(crate) fn set_tab_view(
        &mut self,
        t: Tab,
        f: impl FnOnce(&mut crate::desktop::ux::seams::research::TabView),
        cx: &mut Context<Self>,
    ) {
        let mut view = self.tab_view(t);
        f(&mut view);
        self.set_view(t, |current| *current = view, cx);
    }
    pub fn set_view(&mut self, t: Tab, f: impl FnOnce(&mut TabView), cx: &mut Context<Self>) {
        if let Some(l) = &self.located {
            update_view(&mut self.prefs, &l.id, t, f);
            let id = l.id.clone();
            let view = self.view(t);
            self.save(SessionUpdate::View(id, t.key().into(), view.clone()));
            self.map_adapter.view_saved(t, view);
            self.refresh_tab_feeds(cx);
            cx.notify();
        }
    }
    pub(crate) fn refresh_tab_feeds(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let ready = self
            .map_adapter
            .after_map(cx.background_executor().is_test());
        cx.spawn(async move |this, cx| {
            ready.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    let sources = this.map_adapter.sources_feed(cx);
                    let evidence = this.map_adapter.evidence_feed(cx);
                    sources.observe(cx);
                    evidence.observe(cx);
                    this.sources_feed = sources;
                    this.evidence_feed = evidence;
                    let dataset = this.map_adapter.dataset_feed(cx);
                    let exports = this.map_adapter.exports_feed(cx);
                    dataset.observe(cx);
                    exports.observe(cx);
                    this.dataset_feed = dataset;
                    this.exports_feed = exports;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub fn open_evidence(&mut self, evidence_id: &str, cx: &mut Context<Self>) {
        self.set_view(
            Tab::Evidence,
            |v| v.selection = Some(evidence_id.into()),
            cx,
        );
        self.set_tab(Tab::Evidence, cx);
    }
    pub(crate) fn remember_layout(&mut self, id: &str, sizes: Vec<f32>, cx: &mut Context<Self>) {
        use crate::desktop::layout::persist;
        if !matches!(self.load, LoadState::Ready) {
            return;
        }
        let Some(writes) = self.open_writes.clone() else { return };
        let Some(path) = persist::output_path(cx) else { return };
        if !writes.layout_safe(path) {
            self.notice(preference_save_notice(*cx.global::<Lang>(), "layout overlaps a research source"), cx);
            return;
        }
        let guarded = writes.clone();
        let result = persist::remember_guarded(id, sizes, move |path| {
            if guarded.layout_safe(path) {
                Ok(())
            } else {
                Err(crate::base::Failure::new("protected_source", "layout overlaps a research source"))
            }
        }, cx);
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                self.notice(preference_save_notice(*cx.global::<Lang>(), &error.to_string()), cx);
                return;
            }
        };
        cx.spawn(async move |workbench, cx| {
            if let Err(error) = persist::write_result(reply, cx).await {
                let _ = workbench.update(cx, |this, cx| {
                    if this.open_writes.as_ref().is_some_and(|open| Arc::ptr_eq(open, &writes)) {
                        this.notice(preference_save_notice(*cx.global::<Lang>(), &error.to_string()), cx);
                    }
                });
            }
        }).detach();
    }
    pub(crate) fn show_evidence_rows(&mut self, id: &str, cx: &mut Context<Self>) {
        self.show_rows(
            vec![adapter::display_filter(&adapter::evidence_filter(id))],
            cx,
        );
    }
    pub fn show_dataset(&mut self, cx: &mut Context<Self>) {
        self.show_rows(Vec::new(), cx);
    }
    pub fn show_rows(&mut self, filters: Vec<Filter>, cx: &mut Context<Self>) {
        self.set_view(
            Tab::Dataset,
            |v| {
                v.filters = filters;
                v.offset = 0;
            },
            cx,
        );
        self.set_tab(Tab::Dataset, cx);
    }
    pub fn notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice_text = Some(text);
        cx.notify();
    }
    fn visible_notice(&self, lang: Lang) -> Option<String> {
        self.notice_text.clone().or_else(|| {
            let notices = self.preference_notices.snapshot().value?;
            notices
                .first()
                .map(|error| preference_save_notice(lang, error))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrimaryAction {
    Open,
    Retry,
    Blocker,
    Freeze,
}
fn primary_action(load: &LoadState, has_map: bool, blocked: bool) -> PrimaryAction {
    if matches!(load, LoadState::Failed { .. }) {
        PrimaryAction::Retry
    } else if !matches!(load, LoadState::Ready) || !has_map {
        PrimaryAction::Open
    } else if blocked {
        PrimaryAction::Blocker
    } else {
        PrimaryAction::Freeze
    }
}
impl PrimaryAction {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open a research folder",
            Self::Retry => "Retry opening",
            Self::Blocker => "Show what is blocking",
            Self::Freeze => "Freeze a snapshot",
        }
    }
}

const T: Table = &[
    ("Research", "研究"),
    ("Back", "返回"),
    ("Research folder", "研究資料夾"),
    ("Enter a research folder", "請輸入研究資料夾"),
    ("Store folder (optional)", "儲存資料夾（選填）"),
    ("Open", "開啟"),
    ("Open a research folder", "開啟研究資料夾"),
    ("Show what is blocking", "顯示阻礙事項"),
    ("Retry opening", "重試開啟"),
    ("Freeze a snapshot", "凍結快照"),
    ("Reading the research...", "正在讀取研究…"),
    (
        "Nothing is blocking this research",
        "目前沒有阻礙這項研究的事項",
    ),
    ("Map", "地圖"),
    ("Sources", "來源"),
    ("Evidence", "證據"),
    ("Dataset", "資料集"),
    ("Exports", "匯出"),
    ("No research open", "尚未開啟研究"),
    (
        "Could not save research preferences",
        "無法儲存研究偏好設定",
    ),
    ("Opening", "正在開啟"),
    ("Indexing", "正在建立索引"),
    ("indexer stopped", "索引器已停止"),
    ("Ready to browse the research index", "研究索引已就緒，可供查閱"),
    ("Failed", "失敗"),
    ("Manifest file", "資訊清單檔案"),
    ("Adapter", "介接器"),
    ("Not started", "尚未開始"),
    ("Paused", "已暫停"),
    ("Blocked", "受阻"),
    ("Rate limited", "達到速率限制"),
    ("Stalled", "已停滯"),
    ("Recent", "最近開啟"),
];
fn preference_save_notice(lang: Lang, error: &str) -> String {
    format!(
        "{}: {error}",
        tr(lang, "Could not save research preferences")
    )
}

fn tr(lang: Lang, key: &'static str) -> &'static str {
    translate(lang, T, key)
}
fn load_text(load: &LoadState, lang: Lang) -> String {
    match load {
        LoadState::NoResearch => tr(lang, "No research open").into(),
        LoadState::Opening => tr(lang, "Opening").into(),
        LoadState::Indexing { done, total } => format!("{} {done}/{total}", tr(lang, "Indexing")),
        LoadState::Ready => tr(lang, "Ready to browse the research index").into(),
        LoadState::Failed { kind, message } => {
            let detail = if kind == "index" && message == "indexer stopped" {
                tr(lang, "indexer stopped")
            } else {
                message.as_str()
            };
            format!("{}: {kind} — {detail}", tr(lang, "Failed"))
        }
    }
}
fn view_state_text(
    view: &crate::desktop::ux::seams::research::TabView,
    lang: Lang,
) -> Option<String> {
    use crate::desktop::ux::seams::research::FilterOp as Op;
    if view.filters.is_empty() && view.offset == 0 {
        return None;
    }
    let mut parts = Vec::new();
    if !view.filters.is_empty() {
        let filters = view
            .filters
            .iter()
            .map(|filter| {
                let value = match &filter.op {
                    Op::Eq(value) | Op::Contains(value) => value.clone(),
                    Op::In(values) => values.join(", "),
                    Op::Empty => match lang {
                        Lang::En => "empty",
                        Lang::ZhTw => "空白",
                    }
                    .into(),
                    Op::NotEmpty => match lang {
                        Lang::En => "not empty",
                        Lang::ZhTw => "非空白",
                    }
                    .into(),
                };
                format!("{} = {value}", filter.column)
            })
            .collect::<Vec<_>>()
            .join(", ");
        parts.push(match lang {
            Lang::En => format!("{} filter(s): {filters}", view.filters.len()),
            Lang::ZhTw => format!("{} 個篩選條件：{filters}", view.filters.len()),
        });
    }
    if view.offset != 0 {
        let item = view.offset as u128 + 1;
        parts.push(match lang {
            Lang::En => format!("starting at item {item}"),
            Lang::ZhTw => format!("從第 {item} 項開始"),
        });
    }
    Some(match lang {
        Lang::En => format!("Restored view: {}", parts.join(" ; ")),
        Lang::ZhTw => format!("已還原檢視：{}", parts.join("；")),
    })
}
fn tab_label(t: Tab) -> &'static str {
    match t {
        Tab::Map => "Map",
        Tab::Sources => "Sources",
        Tab::Evidence => "Evidence",
        Tab::Dataset => "Dataset",
        Tab::Exports => "Exports",
    }
}
fn marked(id: impl Into<ElementId>, text: String) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .child(text.clone().test_text(text))
}

fn empty_state(lang: Lang) -> impl IntoElement {
    marked("research-load", load_text(&LoadState::NoResearch, lang))
}

fn form_ref(root: &str, store: &str) -> Option<ResearchRef> {
    let root = root.trim();
    if root.is_empty() {
        return None;
    }
    let store = store.trim();
    Some(ResearchRef {
        root: root.into(),
        store: (!store.is_empty()).then(|| PathBuf::from(store)),
    })
}

pub struct ResearchPage {
    state: Entity<AppState>,
    wb: Entity<Workbench>,
    panic_pending: bool,
    path: Entity<InputState>,
    store: Entity<InputState>,
    map: Entity<map::MapPanel>,
    sources: Entity<sources::SourcesPanel>,
    evidence: Entity<evidence::EvidencePanel>,
    dataset: Entity<dataset::DatasetPanel>,
    exports: Entity<exports::ExportsPanel>,
}
impl ResearchPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wb, map, sources, evidence, dataset, exports) = adapter::compose(&state, window, cx);
        cx.observe(&wb, |_, _, cx| cx.notify()).detach();
        let path = cx.new(|cx| InputState::new(window, cx));
        let store = cx.new(|cx| InputState::new(window, cx));
        Self {
            state,
            wb,
            panic_pending: false,
            path,
            store,
            map,
            sources,
            evidence,
            dataset,
            exports,
        }
    }
    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.path.read(cx).value().to_string();
        let store = self.store.read(cx).value().to_string();
        let Some(r) = form_ref(&root, &store) else {
            let message = tr(*cx.global::<Lang>(), "Enter a research folder").to_owned();
            self.wb.update(cx, |wb, cx| wb.notice(message, cx));
            self.path.read(cx).focus_handle(cx).focus(window, cx);
            return;
        };
        self.wb.update(cx, |wb, cx| wb.open(r, cx));
    }
}
