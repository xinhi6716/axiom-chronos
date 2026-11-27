//! Every run, newest first: filter, search, open. Filtering and sorting are pure and sit apart from drawing.
use super::i18n::{tr, Lang, Table};
use super::model::{
    panel_state, AppState, Check, CheckStatus, FeedKind, MenuAction, MenuTarget,
    PanelState, Run, RunStatus, Screen, UnitState,
};
use super::{motion, ornament, theme};
use crate::desktop::model::facade::{keys, settings, usage, work};
use crate::desktop::data::faults::{self, Fault};
use crate::desktop::components::panel::Panel;
use crate::desktop::components::{
    keys as component_keys, notify, tooltip, Button, ButtonVariant, EmptyState,
    Icon, IconButton, IconColor, ListItem, Notification, NotificationKind,
    TextField, VirtualList, VirtualListHandle,
};
use super::theme::{Step, TypeSize};
use super::motion::{Driver, Pace};
pub(crate) mod read_state;
#[cfg(test)] mod read_state_accept;
mod logic;
mod row;
mod render;
use row::WishRow;
#[cfg(test)] mod accept;
#[cfg(test)] mod split_accept;
use super::theme::Tokened as _;
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::input::{InputEvent, InputState, MoveDown};
use gpui_kit::component::list::{ListDelegate, ListState};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::{
    h_flex, v_flex, IconName, IndexPath,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cmp::Reverse;
use std::rc::Rc;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use gpui_kit::base::ElementExt as _;

gpui_kit::actions!(chronos_lists, [FocusSearch]);

const T: Table = &[
    ("Unread", "未讀"),
    ("Archived", "封存"),
    ("Mark all read", "全部標為已讀"),
    ("Usage", "用量"),
    ("Wishes", "願望"),
    ("Loading wishes", "正在載入願望"),
    ("Try again", "再試一次"),
    ("All", "全部"),
    ("Status", "狀態"),
    ("Project", "專案"),
    ("Wish", "願望"),
    ("Cost", "費用"),
    ("Started", "開始時間"),
    ("Search wishes and projects", "搜尋願望或專案"),
    ("More actions", "更多動作"),
    ("Copy session id", "複製工作階段 ID"),
    ("Session id copied", "已複製工作階段 ID"),
    ("No wishes yet", "還沒有許過願"),
    (
        "Every wish you make appears here with its status, progress and cost.",
        "許下的每個願望都會列在這裡，附上狀態、進度與費用。",
    ),
    ("Make a wish", "許個願"),
    ("No matching wishes", "沒有符合的願望"),
    (
        "Search looks in the wish text and the project name.",
        "搜尋範圍是願望內容與專案名稱。",
    ),
    ("Clear search", "清除搜尋"),
    ("No wishes are running", "目前沒有進行中的願望"),
    ("Nothing needs you right now", "目前沒有需要你處理的願望"),
    ("No finished wishes yet", "還沒有完成的願望"),
    ("Show all", "顯示全部"),
    (
        "Wishes that match this filter will appear here.",
        "符合這個篩選條件的願望會出現在這裡。",
    ),
    ("This needs attention", "這筆資料需要留意"),
];

pub use crate::desktop::model::facade::work::WishFilter as Filter;

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Running => "Running",
            Filter::NeedsYou => "Needs you",
            Filter::Done => "Done",
        }
    }

    fn empty_title(self) -> &'static str {
        match self {
            Filter::All => "No wishes yet",
            Filter::Running => "No wishes are running",
            Filter::NeedsYou => "Nothing needs you right now",
            Filter::Done => "No finished wishes yet",
        }
    }
}

/// Lowercased search terms; a row must contain all of them.
pub(super) use crate::desktop::model::facade::work::{search_terms, matches_terms};

fn run_matches(run: &Run, terms: &[String]) -> bool {
    matches_terms(&[&run.wish, &run.project], terms)
}

/// How many runs each of [`Filter::ALL`] holds, within the current search.
pub fn filter_counts(runs: &[Run], terms: &[String]) -> [usize; 4] {
    work::filter_counts(runs, terms)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `(month, day, hour, minute)` of a start time written like "Nov 3, 05:15".
fn parse_started(started: &str) -> Option<(u8, u8, u8, u8)> {
    let (month, rest) = started.trim().split_once(' ')?;
    let (day, time) = rest.split_once(',')?;
    let (hour, minute) = time.trim().split_once(':')?;
    let month = MONTHS.iter().position(|name| *name == month)? as u8 + 1;
    Some((
        month,
        day.trim().parse().ok()?,
        hour.parse().ok()?,
        minute.parse().ok()?,
    ))
}

/// A start time carries no year, so a month later than the current one is from last year.
fn started_key(started: &str, this_month: u8) -> Option<(bool, u8, u8, u8, u8)> {
    let (month, day, hour, minute) = parse_started(started)?;
    Some((month <= this_month, month, day, hour, minute))
}

/// Indices into `runs` of the rows to show, newest first. Times that cannot be read go last, in their given order.
pub fn visible_runs(runs: &[Run], filter: Filter, terms: &[String], this_month: u8) -> Vec<usize> {
    let mut rows: Vec<usize> = (0..runs.len())
        .filter(|&i| filter.admits(runs[i].status) && run_matches(&runs[i], terms))
        .collect();
    rows.sort_by_cached_key(|&i| Reverse(started_key(&runs[i].started, this_month)));
    rows
}

/// Runs grouped in ledger order, preserving the order supplied within each state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunGroup {
    pub status: RunStatus,
    pub runs: Vec<usize>,
}

pub const GROUP_ORDER: [RunStatus; 6] = [
    RunStatus::Blocked, RunStatus::Active, RunStatus::Waiting,
    RunStatus::LimitWait, RunStatus::Interrupted, RunStatus::Done,
];

pub fn group_runs(runs: &[Run], visible: &[usize]) -> Vec<RunGroup> {
    GROUP_ORDER.into_iter().filter_map(|status| {
        let indices: Vec<_> = visible.iter().copied().filter(|&i| runs[i].status == status).collect();
        (!indices.is_empty()).then_some(RunGroup { status, runs: indices })
    }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerRow {
    Divider { status: RunStatus, count: usize },
    Card(usize),
}

pub fn ledger_rows(groups: &[RunGroup]) -> Vec<LedgerRow> {
    groups.iter().flat_map(|group| {
        std::iter::once(LedgerRow::Divider { status: group.status, count: group.runs.len() })
            .chain(group.runs.iter().copied().map(LedgerRow::Card))
    }).collect()
}

/// Move over cards only, clamping at either end. With no current card, start at the first.
pub fn step_cards(rows: &[LedgerRow], from: Option<usize>, step: isize) -> Option<usize> {
    let cards: Vec<_> = rows.iter().filter_map(|row| match row {
        LedgerRow::Card(index) => Some(*index),
        LedgerRow::Divider { .. } => None,
    }).collect();
    if cards.is_empty() { return None; }
    let current = from.and_then(|index| cards.iter().position(|&i| i == index)).unwrap_or(0);
    Some(cards[current.saturating_add_signed(step).min(cards.len() - 1)])
}

fn index_path(groups: &[RunGroup], index: usize) -> Option<IndexPath> {
    groups.iter().enumerate().find_map(|(section, group)| {
        group.runs.iter().position(|&i| i == index).map(|row| IndexPath::new(row).section(section))
    })
}

fn selected_index(groups: &[RunGroup], runs: &[Run], session: Option<&SharedString>) -> Option<usize> {
    logic::selected_index(groups, runs, session)
}

/// The start time as the interface language writes it; anything unreadable stays as written.
pub fn started_label(started: &SharedString, lang: Lang) -> SharedString {
    work::started_label(started, lang)
}

/// `verified / total`, or "—" before there is anything to verify.
pub fn progress_label(verified: usize, total: usize) -> String {
    if total == 0 {
        "—".to_owned()
    } else {
        format!("{verified} / {total}")
    }
}

pub fn cost_label(usd: Option<f64>) -> String {
    usd.map_or_else(|| "—".to_owned(), |usd| format!("${usd:.2}"))
}

pub fn can_resume(status: RunStatus) -> bool { work::can_resume(status) }
pub(super) use crate::desktop::model::facade::work::one_line;

/// The check that stops new wishes, if any: only a missing or signed-out `claude` or `codex` does.
pub fn wish_blocker(checks: &[Check]) -> Option<&Check> {
    checks.iter().find(|check| {
        check.status == CheckStatus::Fail && matches!(check.name.as_ref(), "claude" | "codex")
    })
}

fn this_month() -> u8 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_secs().min(i64::MAX as u64) as i64;
    usage::log_stamp(secs, 0)
        .get(4..6)
        .and_then(|month| month.parse().ok())
        .unwrap_or(12)
}

/// A centered explanation with an optional action, for lists with nothing to show.
pub(super) fn empty_state(
    icon: IconName,
    title: &'static str,
    description: impl Into<SharedString>,
    action: Option<AnyElement>,
    table: Table,
    cx: &App,
) -> EmptyState {
    let t = cx.tokens();
    EmptyState::new("wishes-empty", tr(cx, table, title), &t)
        .icon(Icon::new("wishes-empty-icon", icon, &t).color(IconColor::Muted))
        .description(description.into())
        .when_some(action, |this, action| this.action(action))
}

/// Compatibility entry points for callers not yet migrated to facade keys.
pub(super) fn bind_list_keys(context: &'static str, cx: &mut App) { keys::bind_list_keys(context, cx); }
pub(super) fn select_row<D: ListDelegate>(list: &Entity<ListState<D>>, row: usize, window: &mut Window, cx: &mut App) {
    keys::select_row(list, row, window, cx);
}

const PAGE_ROWS: usize = 10;
fn text_line_height(d: theme::Density, size: TypeSize) -> Pixels {
    theme::font(d, size) + theme::space(d, Step::Xs) * 2.0
}
/// Resolve the two-line title against its actual cell width. Virtual rows also
/// receive unconstrained intrinsic measurements; those must not replace the
/// ellipsised text. Reuse GPUI's font-aware wrapping, including CJK boundaries.
fn wish_title(text: SharedString, line_height: Pixels) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let runs = [style.to_run(text.len())];
            let (display, _) = cx.text_system().line_wrapper(style.font(), font_size)
                .truncate_wrapped_line(text, bounds.size.width, 2, "…", &runs, TruncateFrom::End);
            let mut title = div().w(bounds.size.width)
                .child(display.clone().test_text(display)).into_any_element();
            title.layout_as_root(size(bounds.size.width.into(), AvailableSpace::MinContent), window, cx);
            title.prepaint_at(bounds.origin, window, cx);
            title
        },
        |_, mut title, window, cx| title.paint(window, cx),
    ).w_full().h(line_height * 2.0)
}
fn row_height(d: theme::Density) -> Pixels {
    text_line_height(d, TypeSize::Body) * 2.0 + text_line_height(d, TypeSize::Caption)
        + theme::space(d, Step::Xs) * 5.0
}
fn column_width(d: theme::Density, n: f32) -> Pixels { theme::space(d, Step::Xxl) * n }

fn cell(width: Pixels) -> Div {
    div().flex_none().w(width).min_w_0()
}

pub(crate) fn glyph_state(status: RunStatus, verified_end: bool) -> UnitState {
    work::glyph_state(status, verified_end)
}

fn menu_runner(state: Entity<AppState>) -> Rc<dyn Fn(MenuAction, MenuTarget, &mut Window, &mut App)> {
    Rc::new(move |action, target, window, cx| {
        let effect = { let state = state.read(cx); if !state.menu_allowed(&target, action) { return; } logic::resolve(&state.runs, &target, action) };
        match effect {
            Some(logic::RowEffect::Open(index)) => state.update(cx, |state, cx| state.open_run(index, cx)),
            Some(logic::RowEffect::Resume(index)) => state.update(cx, |state, cx| { state.open_run(index, cx); state.resume_current(None, cx); }),
            Some(logic::RowEffect::Folder(path)) if path.is_dir() => crate::desktop::targets::place::open_with_system(&path, cx),
            Some(logic::RowEffect::Copy(session)) => { cx.write_to_clipboard(ClipboardItem::new_string(session)); notify(window, cx, Notification::new("wish-session-copied", tr(cx, T, "Session id copied"), NotificationKind::Success, &cx.tokens())); },
            _ => {}
        }
    })
}

pub struct WishesView {
    state: Entity<AppState>,
    search: Entity<InputState>,
    placeholder: &'static str,
    filter: Filter,
    query: SharedString,
    terms: Vec<String>,
    counts: [usize; 4],
    groups: Vec<RunGroup>,
    rows: Vec<LedgerRow>,
    row_keys: Vec<SharedString>,
    row_views: HashMap<SharedString, Entity<WishRow>>,
    list: VirtualListHandle,
    heights: Vec<f32>,
    selected_session: Option<SharedString>,
    focus: FocusHandle,
    focus_pending: Rc<Cell<bool>>,
    hover_glows: motion::Glows<SharedString>,
    select_glows: motion::Glows<SharedString>,
    hovered: HashSet<SharedString>,
    on_screen: bool,
    restore: logic::Restore,
    saved_selected: Option<String>,
    saved_scroll: f32,
    last_scroll: f32,
    bounds: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    viewport: Rc<Cell<Bounds<Pixels>>>,
    painted_scroll: Rc<Cell<f32>>,
    panel_guard: logic::PanelGuard,
    slow: Option<(u64, u64, bool)>,
    slow_generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl WishesView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if state.read(cx).scene.as_deref() == Some("many") {
            state.update(cx, |state, _| fill_for_stress(state));
        }
        component_keys::bind_list("WishList", cx);
        cx.bind_keys([
            KeyBinding::new("ctrl-f", FocusSearch, Some("WishesScreen")),
            KeyBinding::new("shift-f10", keys::ContextMenu, Some("WishList")),
            KeyBinding::new("menu", keys::ContextMenu, Some("WishList")),
        ]);
        let memory = settings::view_memory(cx, "wishes");
        if memory.sort.is_some() { settings::remember_view("wishes", |v| v.sort = None, cx); }
        let (filter, query) = logic::decode(memory.filter.as_deref());
        let placeholder = tr(cx, T, "Search wishes and projects");
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).clean_on_escape());
        search.update(cx, |search, cx| search.set_value(query.clone(), window, cx));
        let subscriptions = vec![
            cx.observe_in(&state, window, Self::on_state_changed),
            cx.subscribe_in(&search, window, Self::on_search_event),
            cx.observe_global_in::<theme::Density>(window, |view, window, cx| view.apply(false, window, cx)),
        ];
        let on_screen = state.read(cx).view == Screen::Wishes;
        let mut view = Self {
            state, search, placeholder, filter, terms: search_terms(&query), query: query.into(),
            counts: [0; 4], groups: Vec::new(), rows: Vec::new(), row_keys: Vec::new(), row_views: HashMap::new(), heights: Vec::new(),
            list: VirtualListHandle::uniform(0, 1.), selected_session: None, focus: cx.focus_handle(),
            focus_pending: Rc::new(Cell::new(on_screen)),
            hover_glows: motion::Glows::new(Pace::Glow), select_glows: motion::Glows::new(Pace::Glow),
            hovered: HashSet::new(), on_screen, restore: logic::Restore::default(),
            saved_selected: memory.selected, saved_scroll: logic::scroll(memory.scroll), last_scroll: 0.,
            bounds: Rc::new(RefCell::new(HashMap::new())), viewport: Rc::new(Cell::new(Bounds::default())),
            painted_scroll: Rc::new(Cell::new(0.)), panel_guard: logic::PanelGuard::default(),
            slow: None, slow_generation: 0, _subscriptions: subscriptions,
        };
        view.apply(false, window, cx);
        view
    }

    fn on_state_changed(&mut self, _: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) {
        let on_screen = self.state.read(cx).view == Screen::Wishes;
        if on_screen {
            self.apply(false, window, cx);
            if !self.on_screen { self.focus_pending.set(true); }
        }
        self.on_screen = on_screen;
        cx.notify();
    }

    fn on_search_event(&mut self, input: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                let value = input.read(cx).value();
                let capped: String = value.chars().take(120).collect();
                if value.as_ref() != capped { self.search.update(cx, |search, cx| search.set_value(capped.clone(), window, cx)); }
                if logic::cancels_restore(self.filter, self.filter, &self.query, &capped) {
                    self.query = capped.into();
                    self.terms = search_terms(&self.query);
                    self.restore.cancel();
                    self.remember_filter(cx);
                    self.apply(true, window, cx);
                }
            }
            InputEvent::PressEnter { .. } => self.focus_list(window, cx),
            _ => {}
        }
    }

    fn selected(&self, cx: &App) -> Option<usize> {
        let session = self.selected_session.as_ref()?;
        self.state.read(cx).runs.iter().position(|run| &run.session == session)
    }

    fn apply(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let runs = &state.runs;
        let panel = panel_state(&state.feeds.runs, runs.is_empty());
        let prefs = &settings::Store::current(cx).ux;
        self.counts = [0; 4];
        for run in runs.iter().filter(|run| work::visible(run, prefs, prefs.read_filter) && run_matches(run, &self.terms)) {
            for (count, filter) in self.counts.iter_mut().zip(Filter::ALL) { *count += usize::from(filter.admits(run.status)); }
        }
        let visible: Vec<_> = visible_runs(runs, self.filter, &self.terms, this_month()).into_iter()
            .filter(|&index| work::visible(&runs[index], prefs, prefs.read_filter)).collect();
        let groups = group_runs(runs, &visible);
        let restoring = self.restore.take(&panel);
        let desired = if restoring { self.saved_selected.as_ref().map(|s| SharedString::from(s.clone())) }
            else if reset { None } else { self.selected_session.clone() };
        let next = selected_index(&groups, runs, desired.as_ref()).map(|index| runs[index].session.clone());
        let restored = restoring && desired.is_some() && desired == next;
        let rows = ledger_rows(&groups);
        let row_keys = logic::row_keys(&rows, runs);
        let valid: HashSet<_> = runs.iter().map(|run| run.session.clone()).collect();
        if matches!(panel, PanelState::Ready | PanelState::Stale(_) | PanelState::Empty)
            && prefs.read.keys().any(|session| !valid.contains(session.as_str()))
        {
            settings::Store::edit(cx, |settings| logic::retain_read_marks(&mut settings.ux, &valid));
        }
        self.hover_glows.retain(|session| valid.contains(session));
        self.select_glows.retain(|session| valid.contains(session));
        self.hovered.retain(|session| valid.contains(session));
        let d = theme::density(cx);
        let heights: Vec<_> = rows.iter().map(|row| f32::from(match row {
            LedgerRow::Divider { .. } => theme::row_height(d), LedgerRow::Card(_) => row_height(d),
        })).collect();
        let old_offset = self.list.offset();
        let changed = self.rows != rows || self.heights != heights;
        if changed || reset {
            self.list = VirtualListHandle::variable(heights.clone());
            self.heights = heights;
            if !reset { self.restore_offset(old_offset); }
        }
        self.rows = rows;
        self.row_keys = row_keys;
        self.groups = groups;
        let previous = std::mem::replace(&mut self.selected_session, next);
        if restoring {
            if restored { self.restore_offset(self.saved_scroll); }
            else { self.saved_selected = None; }
        }
        if self.restore.done() && (previous != self.selected_session || restoring || reset) {
            self.remember_selection(cx);
        }
        cx.notify();
        let _ = window;
    }

    fn restore_offset(&mut self, offset: f32) {
        self.list = logic::restored_list(self.heights.clone(), offset);
    }

    fn remember_selection(&self, cx: &mut App) {
        let selected = self.selected_session.as_ref().map(ToString::to_string);
        if settings::view_memory(cx, "wishes").selected != selected {
            settings::remember_view("wishes", |v| v.selected = selected, cx);
        }
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.state.read(cx).runs.get(index) else { return };
        self.selected_session = Some(run.session.clone());
        self.focus_list(window, cx);
        self.remember_selection(cx);
        cx.notify();
    }

    fn reveal_selected(&mut self, cx: &App) {
        let Some(index) = self.selected(cx) else { return };
        if let Some(row) = self.rows.iter().position(|row| *row == LedgerRow::Card(index)) {
            self.list.scroll_to(row, VirtualList::framed_rows_height(self.viewport.get().size.height));
        }
    }

    fn remember_filter(&self, cx: &mut Context<Self>) {
        let encoded = logic::encode(self.filter, &self.query);
        let memory = settings::view_memory(cx, "wishes");
        if memory.filter.as_deref() != Some(&encoded) || memory.sort.is_some() {
            settings::remember_view("wishes", |v| { v.filter = Some(encoded); v.sort = None; }, cx);
        }
    }
    fn set_filter(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        if !logic::cancels_restore(self.filter, filter, &self.query, &self.query) { return; }
        self.filter = filter;
        self.restore.cancel();
        self.remember_filter(cx);
        self.apply(true, window, cx);
    }
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !logic::cancels_restore(self.filter, self.filter, &self.query, "") { self.focus_search(&FocusSearch, window, cx); return; }
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.query = SharedString::default(); self.terms.clear(); self.restore.cancel();
        self.remember_filter(cx); self.apply(true, window, cx); self.focus_search(&FocusSearch, window, cx);
    }
    fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus.focus(window, cx); }
    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) { self.search.read(cx).focus_handle(cx).focus(window, cx); }
    fn move_selection(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = step_cards(&self.rows, self.selected(cx), step) {
            self.select(index, window, cx); self.reveal_selected(cx);
        }
    }
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected(cx) { self.state.update(cx, |state, cx| state.open_run(index, cx)); }
        let _ = window;
    }

    fn cursor_menu_position(&self, session: &SharedString) -> Option<Point<Pixels>> {
        if (self.list.offset() - self.painted_scroll.get()).abs() > 0.5 { return None; }
        let bounds = self.bounds.borrow().get(session).copied()?.intersect(&self.viewport.get());
        (bounds.size.width > Pixels::default() && bounds.size.height > Pixels::default()).then(|| bounds.center())
    }
    fn open_cursor_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) { return; }
        let Some(session) = self.selected_session.clone() else { return };
        cx.stop_propagation();
        let target_visible = self.cursor_menu_position(&session).is_some();
        let view = cx.weak_entity();
        let dispatch = move |window: &mut Window, cx: &mut App| {
            let Some(view) = view.upgrade() else { return };
            let Some(position) = ({
                let view = view.read(cx);
                if view.focus.is_focused(window) && view.selected_session.as_ref() == Some(&session) {
                    view.cursor_menu_position(&session)
                } else {
                    None
                }
            }) else { return };
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right, position, click_count: 1, ..Default::default()
            }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Right, position, click_count: 1, ..Default::default()
            }), cx);
        };
        if target_visible {
            window.defer(cx, dispatch);
        } else {
            self.reveal_selected(cx);
            window.on_next_frame(move |window, _| window.on_next_frame(dispatch));
        }
    }
}

fn fill_for_stress(state: &mut AppState) {
    let base = std::mem::take(&mut state.runs);
    state.runs = (0..6000)
        .map(|i| {
            let mut run = base[i % base.len()].clone();
            run.wish = format!("{} #{i}", run.wish).into();
            run.started = format!(
                "{} {}, {:02}:{:02}",
                MONTHS[i % 11],
                i % 28 + 1,
                i % 24,
                i % 60
            )
            .into();
            run
        })
        .collect();
    state.current = Some(0);
}


#[cfg(test)]
#[path = "wishes/unit_accept.rs"]
mod tests;
