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
#[cfg(test)] mod accept;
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
            Some(logic::RowEffect::Folder(path)) if path.is_dir() => cx.open_with_system(&path),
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

struct WishRow {
    owner: WeakEntity<WishesView>,
    row: LedgerRow,
    _subscription: Subscription,
}
impl Render for WishRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner.update(cx, |view, cx| match self.row {
            LedgerRow::Divider { status, count } => {
                let label = format!("{} {count}", tr(cx, T, status.label()));
                h_flex().h(theme::row_height(theme::density(cx))).items_center()
                    .child(ornament::section_label(&cx.tokens(), &label)).into_any_element()
            }
            LedgerRow::Card(index) => view.render_item(index, window, cx)
                .unwrap_or_else(|| div().into_any_element()),
        }).unwrap_or_else(|_| div().into_any_element())
    }
}

impl WishesView {
    fn render_item(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = cx.tokens();
        let lang = *cx.global::<Lang>();
        let run = self.state.read(cx).runs.get(index)?;
        let selected = self.selected(cx) == Some(index);
        let focused = selected && self.focus.is_focused(window);
        let (verified, total) = (run.count(UnitState::Verified), run.units.len());
        let status = run.status;
        let verified_end = run.verified_end();
        let full_wish = run.wish.clone();
        let wish = one_line(&run.wish);
        let project = run.project.clone();
        let place = run
            .cwd
            .as_ref()
            .map_or_else(|| project.clone(), |cwd| cwd.display().to_string().into());
        let started = started_label(&run.started, lang);
        let cost = run.usage.total_usd;
        let warnings = usage::warning_texts(run, lang);
        let warning = (!warnings.is_empty()).then(|| warnings.iter().map(|text| text.as_ref()).collect::<Vec<_>>().join("\n"));
        let session = run.session.clone();
        let usage_wish = self.state.read(cx).ux.wish_ids.get(&session)
            .filter(|id| !id.is_empty()).cloned().unwrap_or_else(|| session.clone());
        let usage_state = self.state.clone();
        let unread = work::is_unread(run, &settings::Store::current(cx).ux);
        let mark_state = self.state.clone();
        let mark_session = session.clone();
        let context_session = session.clone();
        let target = MenuTarget::Run(session.clone());
        let state = self.state.clone();
        let runner = menu_runner(state.clone());
        let context_target = target.clone();
        let context_state = state.clone();
        let context_runner = runner.clone();
        let d = theme::density(cx);
        let reduce = cx.reduce_motion();
        let hovered = self.hovered.contains(&session);
        let mut frames = Driver::new(reduce, cx);
        self.hover_glows.set(&session, if hovered { 1.0 } else { 0.0 }, frames.now(), reduce);
        self.select_glows.set(&session, if selected { 1.0 } else { 0.0 }, frames.now(), reduce);
        let (lift, glow, ring) = logic::levels(selected, hovered, focused, self.hover_glows.value(&session, &mut frames), self.select_glows.value(&session, &mut frames), reduce);
        frames.finish(window);
        let name = format!("{} {project} {wish}", tr(cx, T, status.label()));
        let hover_session = session.clone();
        let bounds_session = session.clone();
        let bounds = self.bounds.clone();
        let meta = logic::row_meta(run);
        let h = row_height(d);
        let narrow = super::layout::Breakpoint::of(f32::from(window.viewport_size().width)) == super::layout::Breakpoint::Narrow;
        let mark_label = work::action_label(work::ReadAction::MarkRead, lang);
        let mark = move |_: &ClickEvent, _: &mut Window, cx: &mut App| { cx.stop_propagation(); work::mark_read(&mark_state, &mark_session, cx); };
        let mark_button = if narrow {
            IconButton::new("run-mark-read", IconName::Check, mark_label, &t).variant(ButtonVariant::Ghost).on_click(mark).into_any_element()
        } else {
            Button::new("run-mark-read", mark_label, &t).variant(ButtonVariant::Ghost).on_click(mark).into_any_element()
        };
        let usage_label = tr(cx, T, "Usage");
        let usage = move |_: &ClickEvent, _: &mut Window, cx: &mut App| { cx.stop_propagation(); usage_state.update(cx, |state, cx| state.show_usage_for(Some(usage_wish.clone()), cx)); };
        let usage_button = if narrow {
            IconButton::new("wish-usage", IconName::ChartPie, usage_label, &t).variant(ButtonVariant::Ghost).on_click(usage).into_any_element()
        } else {
            Button::new("wish-usage", usage_label, &t).variant(ButtonVariant::Ghost).on_click(usage).into_any_element()
        };

        Some(
            div().id(("wish-item", index)).role(Role::ListItem).aria_label(name)
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, window, cx| view.select(index, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |view, _, window, cx| view.select(index, window, cx)))
                .on_click(cx.listener(move |view, _, _, cx| view.state.update(cx, |state, cx| state.open_run(index, cx))))
                .h(h)
                .py(theme::space(d, Step::Xs))
                .px(theme::space(d, Step::Xs))
                .cursor_pointer()
                .child(
                    div().id(session).size_full()
                        .context_menu(move |menu, _, cx| {
                            let menu = keys::context_menu(menu, context_target.clone(), context_state.clone(), context_runner.clone(), cx);
                            keys::append_read_actions(menu, context_session.clone(), context_state.clone(), cx)
                        })
                        .child(
                            ornament::raised_card(&t, lift, glow)
                                .id(("wish-row", index))
                                .flex().items_center()
                                .relative().top(-theme::space(d, Step::Xs) * (lift * 0.5)).w_full().h(h - theme::space(d, Step::Xs) * 2.0)
                                .text_color(t.text)
                                .shadow({ let mut shadows = ornament::raised_card_shadows(&t, lift, glow); if ring { shadows.extend(theme::focus_ring(&t)); } shadows })
                                .px(theme::space(d, Step::Md)).gap(theme::space(d, Step::Sm))
                                .on_prepaint(move |rect, _, _| { bounds.borrow_mut().insert(bounds_session.clone(), rect); })
                                .on_hover(cx.listener(move |list, inside: &bool, _, cx| { if *inside { list.hovered.insert(hover_session.clone()); } else { list.hovered.remove(&hover_session); } cx.notify(); }))
                                .when(unread, |this| this.child(div().id("unread-dot").size(theme::space(d, Step::Sm)).rounded_full().bg(t.gold)))
                                .child(ornament::glyph(glyph_state(status, verified_end), f32::from(theme::font(d, TypeSize::Heading)), t.outcome(status, verified_end), 0.0))
                                .child(cell(column_width(d, 3.0)).when_some(ornament::progress_ring(&t, verified, total, f32::from(theme::space(d, Step::Xl))), |this, ring| {
                                    let count: SharedString = progress_label(verified, total).into();
                                    this.child(
                                        h_flex().flex_none().gap(theme::space(d, Step::Xs))
                                            .child(div().id(("wish-progress-ring", index)).child(ring).test_support())
                                            .child(
                                                div().id(("wish-progress-count", index))
                                                    .text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted)
                                                    .font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
                                                    .role(Role::Label).aria_label(count.clone())
                                                    .child(count.clone().test_text(count))
                                                    .test_support(),
                                            ),
                                    )
                                }))
                                .child(
                                    cell(column_width(d, 4.0))
                                        .id(("wish-project", index)).overflow_hidden()
                                        .child(ListItem::new(("wish-project-open", index), project, &t)
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                cx.stop_propagation();
                                                view.state.update(cx, |state, cx| state.open_run(index, cx));
                                            })))
                                        .tooltip(move |window, cx| {
                                            tooltip("wish-place-tip", place.clone(), None, window, cx)
                                        }),
                                )
                                .child(
                                    v_flex().flex_1().min_w_0().gap(theme::space(d, Step::Xs))
                                        .child(h_flex().min_w_0().items_start().gap(theme::space(d, Step::Xs))
                                            .child(div().id(("wish-text", index)).flex_1().min_w_0().whitespace_normal().line_clamp(2).text_ellipsis().text_size(theme::font(d, TypeSize::Body)).line_height(text_line_height(d, TypeSize::Body)).text_color(t.text).child(wish_title(wish, text_line_height(d, TypeSize::Body)))
                                                .tooltip(move |window, cx| tooltip("wish-title-tip", full_wish.clone(), None, window, cx)))
                                            .when_some(warning, |this, warning| this.child(div().id(("wish-warning", index)).flex_none().text_color(t.review)
                                                .child(Icon::new(("wish-warning-icon", index), IconName::TriangleAlert, &t).size(Step::Md).color(IconColor::Warning))
                                                .tooltip(move |window, cx| tooltip("wish-warning-tip", warning.clone(), None, window, cx)))))
                                        .child(div().w_full().truncate().text_size(theme::font(d, TypeSize::Caption)).line_height(text_line_height(d, TypeSize::Caption)).text_color(t.muted).child(meta.clone().test_text(meta))),
                                )
                                .child(
                                    cell(column_width(d, 2.25))
                                        .text_right()
                                        .text_size(theme::font(d, TypeSize::Body))
                                        .text_color(t.muted)
                                        .child(cost_label(cost)),
                                )
                                .child(
                                    cell(column_width(d, 3.25))
                                        .text_right()
                                        .text_size(theme::font(d, TypeSize::Caption))
                                        .text_color(t.muted)
                                        .truncate()
                                        .child(started.clone()),
                                )
                                .when(unread, |this| this.child(mark_button))
                                .child(usage_button)
                                .child(
                                    cell(theme::TARGET_MIN).child(
                                        div().id(("wish-menu", index)).test_support()
                                            .child(IconButton::new("wish-menu-trigger", IconName::Ellipsis, tr(cx, T, "More actions"), &t)
                                                .variant(ButtonVariant::Ghost)
                                                .on_click(cx.listener(move |view, _, window, cx| {
                                                    cx.stop_propagation();
                                                    view.select(index, window, cx);
                                                    view.open_cursor_menu(window, cx);
                                                }))),
                                    ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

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
            self.list.scroll_to(row, f32::from(self.viewport.get().size.height));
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

    fn filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        h_flex().gap(theme::space(theme::density(cx), Step::Xs))
            .children(Filter::ALL.into_iter().zip(self.counts).enumerate().map(|(i, (filter, count))| {
                Button::new(("wish-filter", i), format!("{} {count}", tr(cx, T, filter.label())), &t)
                    .variant(ButtonVariant::Ghost).selected(filter == self.filter)
                    .on_click(cx.listener(move |view, _, window, cx| view.set_filter(filter, window, cx)))
            }))
    }
    fn read_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use super::ux::ReadFilter;
        let current = settings::Store::current(cx).ux.read_filter;
        let state = self.state.clone();
        let t = cx.tokens();
        h_flex().id("wishes-read-filter").gap(theme::space(theme::density(cx), Step::Xs))
            .children([(ReadFilter::All, "All"), (ReadFilter::Unread, "Unread"), (ReadFilter::Archived, "Archived")].into_iter().enumerate().map(|(i, (filter, label))| {
                let state = state.clone();
                Button::new(("wishes-read-tab", i), tr(cx, T, label), &t).variant(ButtonVariant::Ghost).selected(current == filter)
                    .on_click(move |_, _, cx| work::set_read_filter(&state, filter, cx))
            }))
    }
    fn read_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || event.keystroke.modifiers != Modifiers::default() { return; }
        let Some(index) = self.selected(cx) else { return };
        let run = &self.state.read(cx).runs[index];
        let session = run.session.clone();
        let actions = work::read_actions(run, &settings::Store::current(cx).ux);
        let action = match event.keystroke.key.as_str() { "r" => actions[0], "e" => actions[1], _ => return };
        work::apply_read_action(&self.state, &session, action, cx);
        cx.stop_propagation();
    }
    fn nothing_yet(&self, cx: &mut Context<Self>) -> EmptyState {
        let blocker = wish_blocker(&self.state.read(cx).checks).map(|check| SharedString::from(format!("{}: {}", check.name, check.detail)));
        let state = self.state.clone();
        let button = Button::new("wishes-empty-make-wish", tr(cx, T, "Make a wish"), &cx.tokens()).gold_leaf()
            .leading_icon(IconName::Plus).disabled(blocker.is_some())
            .on_click(move |_, _, cx| state.update(cx, |state, cx| state.set_composing(true, cx)));
        let action = v_flex().items_center().gap(theme::space(theme::density(cx), Step::Sm)).child(button)
            .when_some(blocker, |this, reason| this.child(div().text_color(cx.tokens().review).child(reason))).into_any_element();
        empty_state(IconName::Inbox, "No wishes yet", tr(cx, T, "Every wish you make appears here with its status, progress and cost."), Some(action), T, cx)
    }
    fn nothing_matches(&self, cx: &mut Context<Self>) -> EmptyState {
        if self.terms.is_empty() {
            let action = Button::new("wishes-show-all", tr(cx, T, "Show all"), &cx.tokens())
                .on_click(cx.listener(|view, _, window, cx| {
                    work::set_read_filter(&view.state, super::ux::ReadFilter::All, cx);
                    view.set_filter(Filter::All, window, cx); view.apply(true, window, cx); view.focus_list(window, cx);
                })).into_any_element();
            let title = if settings::Store::current(cx).ux.read_filter == super::ux::ReadFilter::All { self.filter.empty_title() } else { "No matching wishes" };
            empty_state(IconName::Inbox, title, tr(cx, T, "Wishes that match this filter will appear here."), Some(action), T, cx)
        } else {
            let action = Button::new("wishes-clear-search", tr(cx, T, "Clear search"), &cx.tokens())
                .on_click(cx.listener(|view, _, window, cx| view.clear_search(window, cx))).into_any_element();
            empty_state(IconName::Search, "No matching wishes", tr(cx, T, "Search looks in the wish text and the project name."), Some(action), T, cx)
        }
    }

    fn cursor_menu_position(&self, session: &SharedString) -> Option<Point<Pixels>> {
        if (self.list.offset() - self.painted_scroll.get()).abs() > 0.5 { return None; }
        let bounds = self.bounds.borrow().get(session).copied()?.intersect(&self.viewport.get());
        (bounds.size.width > Pixels::default() && bounds.size.height > Pixels::default()).then(|| bounds.center())
    }
    fn dispatch_cursor_menu(&mut self, session: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.selected_session.as_ref() != Some(&session) { return; }
        let Some(position) = self.cursor_menu_position(&session) else { return };
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Right, position, click_count: 1, ..Default::default() }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Right, position, click_count: 1, ..Default::default() }), cx);
    }
    fn open_cursor_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) { return; }
        let Some(session) = self.selected_session.clone() else { return };
        cx.stop_propagation();
        if self.cursor_menu_position(&session).is_some() {
            cx.defer_in(window, move |view, window, cx| view.dispatch_cursor_menu(session, window, cx));
        } else {
            self.reveal_selected(cx);
            cx.on_next_frame(window, move |_, window, cx| cx.on_next_frame(window, move |view, window, cx| view.dispatch_cursor_menu(session, window, cx)));
        }
    }
    fn retry_note(&self, message: SharedString, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.clone();
        h_flex().w_full().items_center().gap(theme::space(theme::density(cx), Step::Sm))
            .child(ornament::stale_note(&cx.tokens(), message))
            .child(Button::new("wishes-retry", tr(cx, T, "Try again"), &cx.tokens()).variant(ButtonVariant::Ghost)
                .on_click(move |_, _, cx| state.update(cx, |state, cx| state.retry(FeedKind::Runs, cx))))
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> VirtualList {
        let range = self.list.visible_range(self.list.offset(), f32::from(window.viewport_size().height), 1);
        let owner = cx.entity();
        let mut visible = HashSet::new();
        let views: HashMap<_, _> = range.map(|index| {
            let row = self.rows[index].clone();
            let key = self.row_keys[index].clone();
            visible.insert(key.clone());
            let view = self.row_views.entry(key).or_insert_with(|| cx.new(|cx| WishRow {
                owner: owner.downgrade(), row: row.clone(),
                _subscription: cx.observe(&owner, |_, _, cx| cx.notify()),
            }));
            if view.read(cx).row != row { view.update(cx, |view, cx| { view.row = row; cx.notify(); }); }
            (index, view.clone())
        }).collect();
        self.row_views.retain(|key, _| visible.contains(key));
        VirtualList::new("wishes-rows", self.list.clone(), &cx.tokens(), move |index| {
            views.get(&index).map(|view| view.clone().into_any_element()).unwrap_or_else(|| div().into_any_element())
        })
    }

    fn list_panel_state(&mut self, panel: &PanelState, window: &mut Window, cx: &mut Context<Self>) -> crate::desktop::components::panel::PanelState {
        let fault = faults::active("wishes.list", cx);
        if let Some(Fault::Slow { ms }) = &fault {
            if !self.slow.is_some_and(|(delay, _, _)| delay == *ms) {
                self.slow_generation = self.slow_generation.wrapping_add(1);
                let generation = self.slow_generation;
                self.slow = Some((*ms, generation, *ms == 0));
                if *ms > 0 {
                    let delay = std::time::Duration::from_millis(*ms);
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        let _ = this.update_in(cx, |this, _, cx| {
                            if let Some((_, current, elapsed)) = this.slow.as_mut() {
                                if *current == generation { *elapsed = true; cx.notify(); }
                            }
                        });
                    }).detach();
                }
            }
        } else { self.slow = None; }
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis().min(i64::MAX as u128) as i64;
        self.panel_guard.state(panel, fault.as_ref(), self.slow.is_some_and(|(_, _, elapsed)| elapsed), now_ms)
    }
}

impl Render for WishesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let placeholder = tr(cx, T, "Search wishes and projects");
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.search.update(cx, |search, cx| search.set_placeholder(placeholder, window, cx));
        }
        let state = self.state.read(cx);
        let no_runs = state.runs.is_empty();
        let panel = panel_state(&state.feeds.runs, no_runs);
        let list_panel_state = self.list_panel_state(&panel, window, cx);
        let view = logic::screen_state(&panel);
        let no_rows = self.groups.is_empty();
        let viewport = self.viewport.clone();
        let focus_pending = self.focus_pending.clone();
        let focus = self.focus.clone();
        let painted_scroll = self.painted_scroll.clone();
        let bounds = self.bounds.clone();
        let offset = self.list.offset();
        if self.restore.done() && (offset - self.last_scroll).abs() > 1.0 {
            self.last_scroll = offset;
            settings::remember_view("wishes", |v| v.scroll = logic::scroll(offset), cx);
        }
        let body = v_flex().w_full().max_w(theme::READ_WIDTH * 2.0).flex_1().min_h_0().gap(theme::space(d, Step::Md))
            .when(view == logic::ScreenState::Loading, |this| this.child(empty_state(IconName::Inbox, "Loading wishes", "", None, T, cx)))
            .when(matches!(view, logic::ScreenState::Failed | logic::ScreenState::Stale), |this| {
                let message = match &panel { PanelState::Failed(message) | PanelState::Stale(message) => message.clone(), _ => unreachable!() };
                this.child(self.retry_note(message, cx))
            })
            .when(matches!(view, logic::ScreenState::Empty | logic::ScreenState::Ready | logic::ScreenState::Stale), |this| {
                this.when(no_runs, |this| this.child(self.nothing_yet(cx)))
                    .when(!no_runs, |this| this
                        .child(h_flex().flex_none().justify_between().gap(theme::space(d, Step::Md))
                            .child(self.filter_bar(cx))
                            .child(div().w(column_width(d, 9.0)).flex_shrink(1.)
                                .capture_action(cx.listener(|view, _: &MoveDown, window, cx| { view.focus_list(window, cx); cx.stop_propagation(); }))
                                .child(TextField::new("wishes-search", &self.search, &t))))
                        .child(self.read_filter_bar(cx))
                        .when(no_rows, |this| this.child(self.nothing_matches(cx)))
                        .when(!no_rows, |this| this.child(div().key_context("WishList").track_focus(&self.focus)
                            .on_action(cx.listener(|view, _: &component_keys::MoveUp, window, cx| view.move_selection(-1, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::MoveDown, window, cx| view.move_selection(1, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::First, window, cx| view.move_selection(isize::MIN, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::Last, window, cx| view.move_selection(isize::MAX, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::PageUp, window, cx| view.move_selection(-(PAGE_ROWS as isize), window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::PageDown, window, cx| view.move_selection(PAGE_ROWS as isize, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::Confirm, window, cx| view.confirm(window, cx)))
                            .on_action(cx.listener(|view, _: &keys::ContextMenu, window, cx| view.open_cursor_menu(window, cx)))
                            .on_key_down(cx.listener(Self::read_key))
                            .on_action(|_: &component_keys::Cancel, _, cx| cx.stop_propagation())
                            .grid().grid_cols(1).grid_rows(1)
                            .flex_1().min_h_0().min_w_0().w_full().overflow_hidden()
                            .on_prepaint(move |rect, window, cx| {
                                viewport.set(rect); bounds.borrow_mut().clear(); painted_scroll.set(offset);
                                if focus_pending.replace(false) { focus.focus(window, cx); }
                            })
                            .child(self.render_list(window, cx)))))
            });
        let make_state = self.state.clone();
        let read_state = self.state.clone();
        let blocked = wish_blocker(&self.state.read(cx).checks).is_some();
        v_flex().key_context("WishesScreen").on_action(cx.listener(Self::focus_search))
            .size_full().min_h_0().pt(theme::space(d, Step::Lg)).px(theme::space(d, Step::Xl)).gap(theme::space(d, Step::Lg))
            .child(h_flex().flex_wrap().gap(theme::space(d, Step::Sm)).justify_between().flex_none()
                .child(ornament::page_title(&t, tr(cx, T, "Wishes")).id("wishes-page-title"))
                .child(h_flex().gap(theme::space(d, Step::Xs))
                    .child(div().id("action:wishes.make-wish").test_support().child(
                        Button::new("wishes-make-wish", tr(cx, T, "Make a wish"), &t).gold_leaf().disabled(blocked)
                            .on_click(move |_, _, cx| make_state.update(cx, |state, cx| state.set_composing(true, cx)))))
                    .child(div().id("action:wishes.mark-all-read").test_support().child(
                        Button::new("wishes-mark-all-read", tr(cx, T, "Mark all read"), &t).variant(ButtonVariant::Ghost)
                            .on_click(move |_, _, cx| work::mark_all_read(&read_state, cx))))))
            .child(div().id("wishes.list").test_support().flex().flex_col().flex_1().min_h_0().w_full().overflow_hidden().child(
                Panel::new("wishes.list", &list_panel_state)
                    .retry(cx.listener(|view, _, _, cx| {
                        view.panel_guard.retry();
                        view.slow = None;
                        view.state.update(cx, |state, cx| state.retry(FeedKind::Runs, cx));
                        cx.notify();
                    }))
                    .content(move |_, _| body.into_any_element())))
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
