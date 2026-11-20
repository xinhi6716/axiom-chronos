//! The right-hand panel of the Run screen: an overview of the run, one module, or one unit.
use super::i18n::{self, tr};
use super::model::{AppState, FeedKind, LogLevel, LogLine, Module, Need, NeedKind, Note, Phase, Run, RunStatus, Selection, Stage, TextSource, Unit, UnitFiles, UnitState, Usage};
use super::{ornament, theme};
use super::model::facade::{work as plain_text, usage};
use super::components::{self, Button, ButtonVariant, CopyButton, Icon, IconColor, ListItem, Tabs, Tag, TextView, notify, Notification, NotificationKind};
use super::theme::{Step, TypeSize, Tokened as _, Tokens};
use gpui_kit::base::SelectableText;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

mod events;
mod approvals;
mod actions;
#[path = "wishes/detail/documents.rs"]
mod documents;
use documents::*;
#[path = "wishes/detail/render.rs"]
mod render;
pub(crate) mod sessions;

/// How much of a file is shown. Anything longer is cut and says so.
const SHOWN_BYTES: usize = 200 * 1024;
const RECENT_EVENTS: usize = 8;
const DOT_SIZE: Pixels = theme::RADIUS;
const NOTE_MIN_WIDTH: Pixels = components::NOTE_MIN_WIDTH;
const NARROW_WIDTH: Pixels = components::LOG_HEIGHT;
const TOOLTIP_MAX_WIDTH: Pixels = components::TOOLTIP_MAX_WIDTH;
const REM_BASE: Pixels = components::REM_BASE;
/// How long Resume stays disabled after a click if the run does not visibly react.
const RESUME_SETTLE: Duration = components::RESUME_SETTLE;
const STAGE_NAMES: [&str; 7] = ["Astra", "Critic", "Architect", "Build", "Full test", "Memory", "Report"];
const BRIEF_FIELDS: [&str; 4] = ["GOAL", "SCOPE", "VERIFY", "CONTEXT"];

const TABLE: i18n::Table = &[
    ("Watch session", "觀看工作階段"),
    ("Overview", "總覽"),
    ("Back to overview", "返回總覽"),
    ("Open module", "開啟模組"),
    ("Resume", "接續"),
    ("Copy", "複製"),
    ("Open in editor", "在編輯器開啟"),
    ("Comment on this item", "評論此項目"),
    ("Opens the message box with this item named at the start.", "開啟訊息框，並在開頭標明此項目。"),
    ("No wish is open.", "目前沒有開啟的願望。"),
    ("The item you selected is no longer in this run.", "你選的項目已不在這次執行中。"),
    ("Running now", "正在進行"),
    ("Nothing is running right now.", "目前沒有正在進行的工作。"),
    ("Stopped until you respond.", "已暫停，等你回應。"),
    ("Waiting for the background batch to finish.", "正在等背景批次完成。"),
    ("Waiting for the usage limit to reset.", "正在等用量額度恢復。"),
    ("It stopped before finishing. Resume to continue.", "它在完成前就停止了。可以接續。"),
    ("This wish has ended. {done} of {total} units verified.", "這個願望已結束。已驗收 {done} / {total} 個單元。"),
    ("{stage}: in progress", "{stage} 進行中"),
    ("Interjection", "插話"),
    ("Resume now", "立即接續"),
    ("Decisions made for you", "替你做的決定"),
    ("Chronos has not decided anything on your behalf.", "Chronos 還沒有替你做任何決定。"),
    ("Recent events", "最近事件"),
    ("Nothing has been logged yet.", "還沒有任何紀錄。"),
    ("Module", "模組"),
    ("Purpose", "用途"),
    ("Contract", "介面約定"),
    ("No contract was written for this module.", "這個模組沒有寫介面約定。"),
    ("Depends on", "相依模組"),
    ("This module depends on nothing else.", "這個模組不依賴其他模組。"),
    ("Units", "單元"),
    ("This module has no units yet.", "這個模組還沒有單元。"),
    ("{done} of {total} verified", "已驗收 {done} / {total}"),
    ("Not attempted yet", "尚未嘗試"),
    ("1 attempt", "嘗試 1 次"),
    ("{n} attempts", "嘗試 {n} 次"),
    ("Brief", "任務說明"),
    ("Verify", "驗證"),
    ("Review", "審查"),
    ("No brief was saved for this unit.", "這個單元沒有留下任務說明。"),
    ("Not started yet.", "還沒開始。"),
    ("Still being built. The report comes when the work is finished.", "還在施工，完成後才會有報告。"),
    ("No report was left for this unit.", "這個單元沒有留下報告。"),
    ("Verification runs when the work is finished.", "完成施工後才會執行驗證。"),
    ("No verification output was saved.", "沒有留下驗證輸出。"),
    ("Not reviewed yet.", "尚未審查。"),
    ("No review was saved for this unit.", "這個單元沒有留下審查紀錄。"),
    ("Loading…", "讀取中…"),
    ("This file is no longer there.", "這個檔案已不存在。"),
    ("VS Code was not found, so this file was not opened.", "找不到 VS Code，所以沒有開啟這個檔案。"),
    ("This file could not be read.", "無法讀取這個檔案。"),
    ("This file is empty.", "這個檔案是空的。"),
    ("This text is not saved as a file.", "這段文字沒有存成檔案。"),
    ("Copied the part shown", "已複製顯示的部分"),
    ("Copy the part shown", "複製顯示的部分"),
    ("Showing the first {shown} of {total}.", "只顯示前 {shown}，完整內容共 {total}。"),
    ("Open the full file", "開啟完整檔案"),
    ("Verdict", "審查結果"),
    ("No findings.", "沒有發現問題。"),
    ("That file is outside this project, so it was not opened.", "這個檔案在專案資料夾之外，所以沒有開啟。"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocTab {
    Brief,
    Report,
    Verify,
    Review,
}

impl DocTab {
    const ALL: [DocTab; 4] = [DocTab::Brief, DocTab::Report, DocTab::Verify, DocTab::Review];

    fn label(self) -> &'static str {
        match self {
            DocTab::Brief => "Brief",
            DocTab::Report => "Report",
            DocTab::Verify => "Verify",
            DocTab::Review => "Review",
        }
    }

    fn source(self, files: &UnitFiles) -> Option<&TextSource> {
        match self {
            DocTab::Brief => files.brief.as_ref(),
            DocTab::Report => files.report.as_ref(),
            DocTab::Verify => files.verify.as_ref(),
            DocTab::Review => files.review.as_ref(),
        }
    }
}

/// Why a tab has nothing to show, in the unit's current state.
fn empty_reason(tab: DocTab, state: UnitState) -> &'static str {
    use UnitState::*;
    match (tab, state) {
        (DocTab::Brief, _) => "No brief was saved for this unit.",
        (DocTab::Report | DocTab::Verify, Pending) => "Not started yet.",
        (DocTab::Report, Running) => "Still being built. The report comes when the work is finished.",
        (DocTab::Report, _) => "No report was left for this unit.",
        (DocTab::Verify, Running) => "Verification runs when the work is finished.",
        (DocTab::Verify, _) => "No verification output was saved.",
        (DocTab::Review, Pending | Running | Built) => "Not reviewed yet.",
        (DocTab::Review, Verified | Failed) => "No review was saved for this unit.",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    Overview,
    Module(usize),
    Unit(usize),
}

/// The pane for a selection. A selection that no longer points at anything shows the Overview.
fn pane_for(run: &Run, selection: &Selection) -> Pane {
    match *selection {
        Selection::Unit(i) if i < run.units.len() => Pane::Unit(i),
        Selection::Module(i) if i < run.modules.len() => Pane::Module(i),
        _ => Pane::Overview,
    }
}

/// The selected item by name, so a refresh that renumbers units can keep it selected.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Anchor {
    session: SharedString,
    selection: Selection,
    id: SharedString,
}

fn anchor_of(run: &Run, selection: &Selection) -> Option<Anchor> {
    let id = match *selection {
        Selection::Unit(i) => run.units.get(i)?.id.clone(),
        Selection::Module(i) => run.modules.get(i)?.id.clone(),
        Selection::None => return None,
    };
    Some(Anchor { session: run.session.clone(), selection: selection.clone(), id })
}

/// Where the selection must move after the model changed, when the item it named has moved or gone.
fn followed(anchor: &Anchor, run: &Run, selection: &Selection) -> Option<Selection> {
    if anchor.session != run.session || anchor.selection != *selection {
        return None;
    }
    if anchor_of(run, selection).is_some_and(|now| now.id == anchor.id) {
        return None;
    }
    Some(match selection {
        Selection::Unit(_) => run
            .units
            .iter()
            .position(|u| u.id == anchor.id)
            .map_or(Selection::None, Selection::Unit),
        Selection::Module(_) => run
            .modules
            .iter()
            .position(|m| m.id == anchor.id)
            .map_or(Selection::None, Selection::Module),
        Selection::None => Selection::None,
    })
}

/// Files the pane reads, so nothing else stays in memory.
fn wanted_paths(run: &Run, pane: Pane) -> Vec<PathBuf> {
    let sources: Vec<&TextSource> = match pane {
        Pane::Overview => Vec::new(),
        Pane::Module(i) => run.modules[i].contract.iter().collect(),
        Pane::Unit(i) => DocTab::ALL.iter().filter_map(|tab| tab.source(&run.units[i].files)).collect(),
    };
    sources
        .into_iter()
        .filter_map(|source| match source {
            TextSource::Path(path) => Some(path.clone()),
            TextSource::Inline(_) => None,
        })
        .collect()
}

fn module_counts(run: &Run, module: &Module) -> (usize, usize) {
    let done = module
        .units
        .iter()
        .filter(|&&u| run.units.get(u).is_some_and(|unit| unit.state == UnitState::Verified))
        .count();
    (done, module.units.len())
}

/// One state standing for a whole module: trouble first, then activity.
fn module_state(run: &Run, module: &Module) -> UnitState {
    let states: Vec<UnitState> = module.units.iter().filter_map(|&u| run.units.get(u)).map(|u| u.state).collect();
    let any = |state| states.contains(&state);
    if any(UnitState::Failed) {
        UnitState::Failed
    } else if any(UnitState::Running) {
        UnitState::Running
    } else if any(UnitState::Built) {
        UnitState::Built
    } else if !states.is_empty() && states.iter().all(|s| *s == UnitState::Verified) {
        UnitState::Verified
    } else {
        UnitState::Pending
    }
}

/// Units that are really moving: a run that stopped for the user is not running anything.
fn running_units(run: &Run) -> Vec<usize> {
    if !matches!(run.status, RunStatus::Active | RunStatus::Waiting | RunStatus::LimitWait) {
        return Vec::new();
    }
    (0..run.units.len()).filter(|&i| run.units[i].state == UnitState::Running).collect()
}

fn file_label(path: &Path) -> String {
    let mut parts: Vec<String> = path
        .components()
        .rev()
        .take(2)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.reverse();
    parts.join("/")
}

fn state_icon_color(state: UnitState) -> IconColor {
    match state {
        UnitState::Pending => IconColor::Muted,
        UnitState::Running => IconColor::Info,
        UnitState::Built => IconColor::Warning,
        UnitState::Verified => IconColor::Success,
        UnitState::Failed => IconColor::Danger,
    }
}

fn unit_icon(state: UnitState) -> IconName {
    match state {
        UnitState::Pending => IconName::Minus,
        UnitState::Running => IconName::LoaderCircle,
        UnitState::Built => IconName::Eye,
        UnitState::Verified => IconName::CircleCheck,
        UnitState::Failed => IconName::CircleX,
    }
}

fn level_icon(level: LogLevel) -> IconName {
    match level {
        LogLevel::Info => IconName::Info,
        LogLevel::Ok => IconName::CircleCheck,
        LogLevel::Warn => IconName::TriangleAlert,
        LogLevel::Error => IconName::CircleX,
    }
}

fn fill(cx: &App, en: &'static str, values: &[(&str, &str)]) -> String {
    let mut text = tr(cx, TABLE, en).to_owned();
    for (name, value) in values {
        text = text.replace(name, value);
    }
    text
}

fn attempts_text(attempts: u32, cx: &App) -> String {
    match attempts {
        0 => tr(cx, TABLE, "Not attempted yet").to_owned(),
        1 => tr(cx, TABLE, "1 attempt").to_owned(),
        n => fill(cx, "{n} attempts", &[("{n}", &n.to_string())]),
    }
}

fn tooltip_of(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| components::tooltip("detail-tooltip", text.clone(), Some(TOOLTIP_MAX_WIDTH), window, cx)
}

fn section_title(text: &'static str, t: &Tokens, cx: &App) -> Div {
    div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).font_weight(FontWeight::MEDIUM).text_color(t.muted).child(tr(cx, TABLE, text))
}

fn quiet_line(text: impl Into<SharedString>, t: &Tokens) -> Div {
    div().text_color(t.muted).child(text.into())
}

fn quiet_panel(icon: IconName, text: impl Into<SharedString>, detail: Option<SharedString>, t: &Tokens, cx: &App) -> Div {
    v_flex()
        .w_full()
        .items_center()
        .px(theme::space(theme::density(cx), Step::Xl))
        .py(theme::space(theme::density(cx), Step::Xxl))
        .gap(theme::space(theme::density(cx), Step::Sm))
        .text_color(t.muted)
        .child(Icon::new("detail-icon", icon, &t).size(Step::Lg).color(IconColor::Muted))
        .child(div().text_center().child(text.into()))
        .when_some(detail, |this, detail| {
            this.child(div().w_full().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_center().child(SelectableText::new("quiet-detail", detail)))
        })
}

pub struct Detail {
    state: Entity<AppState>,
    expanded_events: std::collections::HashSet<String>,
    approval_cards: Vec<super::ux::seams::ApprovalCard>,
    approval_reasons: HashMap<(String, u64), Entity<gpui_kit::component::input::InputState>>,
    action_panel: Option<Entity<actions::UnitActionsPanel>>,
    worker_sessions: Vec<super::ux::seams::WorkerSession>,
    approval_seen_stale: std::collections::HashSet<String>,
    linked: RefCell<Option<Linked>>,
    tab: DocTab,
    anchor: Option<Anchor>,
    /// The run whose selected item disappeared; its Overview says so once.
    lost_in: Option<SharedString>,
    /// Files of the current selection only, so this stays small.
    docs: HashMap<PathBuf, Doc>,
    /// The run whose Resume was just pressed, so a second press cannot start it twice.
    resuming: Option<SharedString>,
    resume_settle: Option<Task<()>>,
    /// Demo only: lays the panel out at the minimum width.
    narrow: bool,
    /// Demo only: leaves files unread so the loading state can be captured.
    hold_reads: bool,
}

impl Detail {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| this.model_changed(cx)).detach();
        if let Some(service) = state.read(cx).ux.seams.approvals.clone() {
            let task = cx.background_spawn(async move { service.pending() });
            cx.spawn(async move |this, cx| {
                let cards = task.await;
                this.update(cx, |this, cx| { this.approval_cards = cards; cx.notify(); }).ok();
            }).detach();
        }
        if let Some(service) = state.read(cx).ux.seams.sessions.clone() {
            let task = cx.background_spawn(async move { service.sessions() });
            cx.spawn(async move |this, cx| { let sessions = task.await; this.update(cx, |this, cx| { this.worker_sessions = sessions; cx.notify(); }).ok(); }).detach();
        }
        let action_panel = state.read(cx).ux.seams.unit_actions.clone().map(|service| {
            let state = state.clone();
            cx.new(|cx| actions::UnitActionsPanel::new(state, service, window, cx))
        });
        let scene = state.read(cx).scene.clone();
        let mut this = Self {
            state,
            expanded_events: std::collections::HashSet::new(),
            approval_cards: Vec::new(),
            approval_reasons: HashMap::new(),
            action_panel,
            worker_sessions: Vec::new(),
            approval_seen_stale: std::collections::HashSet::new(),
            linked: RefCell::new(None),
            tab: DocTab::Brief,
            anchor: None,
            lost_in: None,
            docs: HashMap::new(),
            resuming: None,
            resume_settle: None,
            narrow: false,
            hold_reads: false,
        };
        if let Some(scene) = scene {
            this.apply_scene(&scene, cx);
        }
        this.model_changed(cx);
        this
    }

    fn model_changed(&mut self, cx: &mut Context<Self>) {
        let app = self.state.read(cx);
        let correction = match (&self.anchor, app.run()) {
            (Some(anchor), Some(run)) => followed(anchor, run, &app.selection),
            _ => None,
        };
        if let Some(selection) = correction {
            if selection == Selection::None {
                self.lost_in = app.run().map(|run| run.session.clone());
            }
            self.state.update(cx, |app, cx| app.select(selection, cx));
            return;
        }
        self.anchor = app.run().and_then(|run| anchor_of(run, &app.selection));
        if self.anchor.is_some() {
            self.lost_in = None;
        }
        let settled = match (&self.resuming, app.run()) {
            (Some(session), Some(run)) => *session != run.session || run.needs.is_empty(),
            _ => true,
        };
        if settled {
            self.resuming = None;
            self.resume_settle = None;
        }
        let wanted = app
            .run()
            .map(|run| wanted_paths(run, pane_for(run, &app.selection)))
            .unwrap_or_default();
        let stale: Vec<String> = app.ux.approvals.errors.iter().filter(|(key, error)| error.as_str() == "stale" && !self.approval_seen_stale.contains(*key)).map(|(key, _)| key.clone()).collect();
        let approvals_service = app.ux.seams.approvals.clone();
        if !stale.is_empty() {
            self.approval_seen_stale.extend(stale);
            if let Some(service) = approvals_service {
                let task = cx.background_spawn(async move { service.pending() });
                cx.spawn(async move |this, cx| { let cards = task.await; this.update(cx, |this, cx| { this.approval_cards = cards; cx.notify(); }).ok(); }).detach();
            }
        }
        self.docs.retain(|path, _| wanted.contains(path));
        if !self.hold_reads {
            for path in wanted {
                self.read_doc(path, cx);
            }
        }
        cx.notify();
    }

    fn read_doc(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let doc = self.docs.entry(path.clone()).or_default();
        let known = match &doc.load {
            Load::Text(file) => Some(file.stamp),
            _ => None,
        };
        let source = path.clone();
        let reader = cx.background_spawn(async move { read_capped(&source, SHOWN_BYTES, known) });
        doc.reading = Some(cx.spawn(async move |this, cx| {
            let read = reader.await;
            this.update(cx, |this, cx| this.finish_read(&path, read, cx)).ok();
        }));
    }

    fn finish_read(&mut self, path: &Path, read: Read, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.get_mut(path) else {
            return;
        };
        doc.load = match read {
            Read::Unchanged => return,
            Read::Text(file) => Load::Text(file),
            Read::Missing => Load::Missing,
            Read::Unreadable(reason) => Load::Unreadable(reason.into()),
        };
        cx.notify();
    }

    fn resume(&mut self, cx: &mut Context<Self>) {
        self.resuming = self.state.read(cx).run().map(|run| run.session.clone());
        self.state.update(cx, |app, cx| app.resume_current(None, cx));
        self.resume_settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESUME_SETTLE).await;
            this.update(cx, |this, cx| {
                this.resuming = None;
                cx.notify();
            })
            .ok();
        }));
    }

    fn go(&self, selection: Selection) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let state = self.state.clone();
        move |_, _, cx| state.update(cx, |app, cx| app.select(selection.clone(), cx))
    }

    fn load_of(&self, source: &TextSource) -> Load {
        match source {
            TextSource::Inline(text) => Load::Text(FileText {
                text: match clean(text) {
                    Cow::Borrowed(_) => text.clone(),
                    Cow::Owned(cleaned) => cleaned.into(),
                },
                cut_from: None,
                stamp: (0, None),
            }),
            TextSource::Path(path) => self.docs.get(path).map_or(Load::Reading, |doc| doc.load.clone()),
        }
    }

    fn project(&self, cx: &App) -> Option<PathBuf> {
        self.state.read(cx).run().and_then(|run| run.cwd.clone()).filter(|cwd| cwd.is_absolute())
    }

    /// The text a tab draws, with its file references as links. Kept until the text, the tab or
    /// the project changes, so a large log is not scanned again on every frame.
    fn linked_text(&self, key: usize, tab: DocTab, file: &FileText, project: Option<&Path>, cx: &App) -> SharedString {
        let lang = *cx.global::<i18n::Lang>();
        if let Some(cached) = self.linked.borrow().as_ref() {
            if cached.serves(key, tab, &file.text, project, lang) {
                return cached.text.clone();
            }
        }
        let text: String = match tab {
            DocTab::Verify => match project {
                Some(project) => link_plain(&file.text, project),
                None => file.text.to_string(),
            },
            DocTab::Brief | DocTab::Report | DocTab::Review => {
                let shaped = match tab {
                    DocTab::Brief => brief_markdown(&file.text),
                    DocTab::Review => review_markdown(&file.text, tr(cx, TABLE, "Verdict"), tr(cx, TABLE, "No findings."), project, &str::to_owned),
                    _ => None,
                }
                .unwrap_or_else(|| file.text.to_string());
                match project {
                    Some(project) => link_markdown(&shaped, project),
                    None => shaped,
                }
            }
        };
        let text: SharedString = text.into();
        *self.linked.borrow_mut() = Some(Linked {
            key,
            tab,
            source: file.text.clone(),
            project: project.map(Path::to_path_buf),
            lang,
            text: text.clone(),
        });
        text
    }

    fn text_view(&self, key: usize, tab: DocTab, file: &FileText, scrolls: bool, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let project = self.project(cx);
        if tab == DocTab::Verify {
            let mono = cx.theme().mono_font_family.clone();
            let body = match project.as_deref() {
                Some(root) => div().font_family(mono.clone()).child(markdown_view(("doc-mono", key), self.linked_text(key, tab, file, Some(root), cx), project.clone(), cx).size(TypeSize::Caption)).into_any_element(),
                None => SelectableText::new(("doc-mono", key), file.text.clone()).into_any_element(),
            };
            return div()
                .size_full()
                .overflow_y_scrollbar()
                .id(("doc-scroll", key))
                .child(
                    div()
                        .mx(theme::space(theme::density(cx), Step::Lg))
                        .mb(theme::space(theme::density(cx), Step::Lg))
                        .px(theme::space(theme::density(cx), Step::Md))
                        .py(theme::space(theme::density(cx), Step::Sm))
                        .rounded(theme::RADIUS)
                        .bg(t.canvas)
                        .border_1()
                        .border_color(t.border)
                        .font_family(mono)
                        .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                        .line_height(theme::font(theme::density(cx), TypeSize::Caption) * 1.5)
                        .child(body),
                )
                .into_any_element();
        }
        if tab == DocTab::Review {
            let originals = RefCell::new(Vec::new());
            let lookup = |text: &str| {
                let plain = plain_text::plain(cx, &SharedString::from(text.to_owned()));
                if let Some(original) = plain.original {
                    originals.borrow_mut().push(original.to_string());
                }
                plain.shown.to_string()
            };
            if let Some(shaped) = review_markdown(&file.text, tr(cx, TABLE, "Verdict"), tr(cx, TABLE, "No findings."), project.as_deref(), &lookup) {
                let text = project.as_deref().map_or_else(|| shaped.clone(), |root| link_markdown(&shaped, root));
                let originals = originals.into_inner();
                let tip = (!originals.is_empty()).then(|| originals.join("\n"));
                return div().id(("review-original", key))
                    .when(scrolls, |this| this.size_full())
                    .when_some(tip, |this, original| this.tooltip(tooltip_of(original)))
                    .child(div().id(("detail-review-scroll", key))
                        .when(scrolls, |this| this.size_full().px(theme::space(theme::density(cx), Step::Lg)).overflow_y_scroll())
                        .child(markdown_view(("doc-text", key), text.into(), project, cx)))
                    .into_any_element();
            }
        }
        let text = self.linked_text(key, tab, file, project.as_deref(), cx);
        div().id(("detail-doc-scroll", key))
            .when(scrolls, |this| this.size_full().px(theme::space(theme::density(cx), Step::Lg)).overflow_y_scroll())
            .child(markdown_view(("doc-text", key), text, project, cx))
            .into_any_element()
    }

    /// Demo only: puts the panel into a named state so it can be captured. Words join with `+`.
    fn apply_scene(&mut self, scene: &str, cx: &mut Context<Self>) {
        let words: Vec<&str> = scene.split('+').collect();
        let has = |word: &str| words.contains(&word);
        self.narrow = has("narrow");
        self.hold_reads = has("loading");
        for (word, tab) in [("report", DocTab::Report), ("verify", DocTab::Verify), ("review", DocTab::Review)] {
            if has(word) {
                self.tab = tab;
            }
        }
        let links = has("links");
        let files = links || has("files") || has("cut") || has("missing") || has("unreadable") || has("loading");
        let dir = std::env::temp_dir().join("chronos-detail-scene");
        if files {
            let _ = std::fs::create_dir_all(&dir);
        }
        self.state.update(cx, |app, _| {
            if has("waiting") {
                app.current = Some(1);
            }
            if has("blocked") {
                app.current = Some(2);
            }
            let unit_id = [("unit", "pdftext"), ("unreviewed", "d10_scorer"), ("pending", "causal_fix"), ("failed", "causal")]
                .iter()
                .find(|(word, _)| has(word))
                .map(|(_, id)| *id);
            let selection = app.current.and_then(|c| app.runs.get(c)).and_then(|run| {
                if has("lost") {
                    Some(Selection::Unit(9999))
                } else if has("module") {
                    run.modules.iter().position(|m| m.id == "read").map(Selection::Module)
                } else {
                    unit_id.and_then(|id| run.units.iter().position(|u| u.id == id)).map(Selection::Unit)
                }
            });
            if let Some(selection) = selection {
                app.selection = selection;
            }
            let selected = app.selection.clone();
            let Some(run) = app.current.and_then(|c| app.runs.get_mut(c)) else {
                return;
            };
            if has("interjection") {
                run.needs.push(Need {
                    kind: NeedKind::Interjection,
                    title: "Your message is waiting for the next step".into(),
                    note: "順便把 tests/test_pdftext.py 的頁序也驗一下".into(),
                });
            }
            if has("warning") {
                run.warnings.push("units.tsv could not be read; showing the last good copy.".into());
            }
            if has("long") {
                let long = "very_long_token_without_any_spaces_".repeat(12);
                run.decisions.push(long.clone().into());
                run.log.push(LogLine {
                    time: "09:52:00".into(),
                    source: long.clone().into(),
                    text: long.clone().into(),
                    level: LogLevel::Error,
                });
                run.needs.push(Need { kind: NeedKind::Blocked, title: long.clone().into(), note: long.clone().into() });
                for unit in &mut run.units {
                    unit.title = format!("{} {}", unit.title, "一個非常長的單元標題，用來檢查窄版面時是否正常換行與截斷。".repeat(3)).into();
                }
                for module in &mut run.modules {
                    module.purpose = format!("{} {}", module.purpose, "很長的用途說明。".repeat(12)).into();
                }
                if let Some(unit) = run.units.iter_mut().find(|u| u.id == "pdftext") {
                    let lines = format!("{long}\n$ {}\nFAILED tests/test_pdftext.py::test_tile - AssertionError: {}\n", "x".repeat(600), "錯誤訊息".repeat(90));
                    unit.files.verify = Some(TextSource::Inline(lines.repeat(4).into()));
                    let table = format!("# Very long heading {long}\n\nParagraph {long}\n\n```\n{long}\n```\n\n| a | b |\n|---|---|\n| {long} | {long} |\n");
                    unit.files.report = Some(TextSource::Inline(table.into()));
                }
            }
            if !files {
                return;
            }
            let write = |name: &str, body: &str| {
                let path = dir.join(name);
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&path, body);
                TextSource::Path(path)
            };
            if links {
                run.cwd = Some(dir.clone());
                for name in SCENE_CITED {
                    write(name, "# cited by the scene\n");
                }
            }
            let Selection::Unit(i) = selected else {
                return;
            };
            let Some(unit) = run.units.get_mut(i) else {
                return;
            };
            if has("files") || has("loading") || links {
                unit.files.brief = Some(write("brief.md", SCENE_BRIEF));
                unit.files.report = Some(write("report.md", SCENE_REPORT));
                unit.files.verify = Some(write("verify.log", SCENE_VERIFY));
                unit.files.review = Some(write("review.json", SCENE_REVIEW));
            }
            if has("cut") {
                let body = "2026-11-09 09:41:45 INFO  read_batch  screening 1,467 included, 878 excluded, 5,258 pending 測試資料\n".repeat(36_000);
                unit.files.report = Some(write("huge-report.md", &body));
                unit.files.verify = Some(write("huge-verify.log", &body));
            }
            if has("missing") {
                unit.files.brief = Some(TextSource::Path(dir.join("no-such-file.md")));
                unit.files.report = Some(TextSource::Path(dir.join("no-such-file.md")));
            }
            if has("unreadable") {
                unit.files.report = Some(TextSource::Path(dir.clone()));
            }
        });
    }
}

fn source_path(source: &TextSource) -> Option<SharedString> {
    match source {
        TextSource::Path(path) => Some(path.display().to_string().into()),
        TextSource::Inline(_) => None,
    }
}

const SCENE_BRIEF: &str = "GOAL\nModule m01-core passes its ACCEPT test: Shared infrastructure that every later module uses.\n\nSCOPE\n`hf6_study/hf6/core/` (`__init__.py`, `paths.py`, `legacy.py`), `hf6_study/data/manifest.json`\n(all paths relative to E:/codex/ML_RRAM; create parents as needed)\n\nVERIFY\npython -m pytest -q E:/codex/ML_RRAM/hf6_study/hf6/core\n\nCONTEXT\nLegacy sources to import read-only through `legacy.py`: tools/C31/V7/sealed_preflight.py, tools/C31/V7/guard.py.\n\nStudy-wide decisions:\n\n1. **Own directory, own repo.** The whole study lives in `ML_RRAM/hf6_study/`.\n2. **Python layout.** Package `hf6` at `hf6_study/hf6/`, one subpackage per module.\n";
const SCENE_REPORT: &str = "# 結果\n\n把頁面算圖改走快取，並補上版面測試。\n\n- 改動 `src/pdftext/render.py:42` 的 `render_page`，快取鍵加上 dpi\n- 新增 tests/test_pdftext.py::test_tile 與 tests/test_cache.py:17\n- 18 tests passed\n- SCOPE 之外沒有改動；C:/Windows/win.ini 與 ../outside/notes.md 不在專案內，不會變成連結\n\n```text\nrender_page(pdf, sha, page, cache, dpi=300)\n```\n\n詳見 [說明](https://example.com/notes)。\n";
const SCENE_VERIFY: &str = "$ python -m pytest tests/test_pdftext.py -q\r\n..................\t[100%]\r\n\u{1b}[32m18 passed\u{1b}[0m in 2.41s\r\n  File \"src/pdftext/render.py\", line 42, in render_page\r\nprogress 10%\rprogress 100%\n";
/// Files the scene's documents cite, created in its folder so the links lead somewhere.
const SCENE_CITED: [&str; 5] = [
    "src/pdftext/render.py",
    "tests/test_pdftext.py",
    "tests/test_cache.py",
    "tests/bridge_tools.rs",
    "tests/adoption_doc.rs",
];
const SCENE_REVIEW: &str = "{\"unit\":\"bridge-no-gemini\",\"verdict\":\"pass\",\"findings\":[{\"check\":\"untested\",\"severity\":\"minor\",\"location\":\"tests/bridge_tools.rs\",\"evidence\":\"bridge_status description not asserted\",\"fix\":\"assert description\"},{\"severity\":\"minor\",\"file\":\"tests/adoption_doc.rs\",\"text\":\"14/167 label not tied to figure\"}]}";

impl Render for Detail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.approval_cards = approvals::merge_cards(
            std::mem::take(&mut self.approval_cards),
            approvals::decided_cards(&self.state, cx),
        );
        for card in &self.approval_cards {
            let id = (card.action_id.clone(), card.version);
            if !self.approval_reasons.contains_key(&id) {
                let reason = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx));
                let card = card.clone();
                let state = self.state.clone();
                cx.subscribe(&reason, move |_, reason, event: &gpui_kit::component::input::InputEvent, cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::PressEnter { shift: false, .. }) {
                        let reason = reason.read(cx).value().to_string();
                        state.update(cx, |state, cx| {
                            approvals::submit(state, &card, super::ux::seams::Verdict::Reject { reason }, cx)
                        });
                    }
                    cx.notify();
                }).detach();
                self.approval_reasons.insert(id, reason);
            }
        }
        let cx: &Context<Self> = cx;
        let t = cx.tokens();
        let app = self.state.read(cx);
        let body = match app.run() {
            None => quiet_panel(IconName::Inbox, tr(cx, TABLE, "No wish is open."), None, &t, cx).into_any_element(),
            Some(run) => match pane_for(run, &app.selection) {
                Pane::Overview => self.overview(run, cx),
                Pane::Module(i) => self.module_page(run, i, cx),
                Pane::Unit(i) => self.unit_page(run, i, cx),
            },
        };
        div()
            .size_full()
            .when(self.narrow, |this| this.w(NARROW_WIDTH))
            .bg(t.surface)
            .text_color(t.text)
            .text_size(theme::font(theme::density(cx), TypeSize::Body))
            .overflow_hidden()
            .child(body)
    }
}

#[cfg(test)]
mod sessions_accept;

#[cfg(test)]
mod ux_accept;

#[cfg(test)]
mod accept;
