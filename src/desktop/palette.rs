//! The command palette (Ctrl+K), the shortcuts overlay (?) and the one table every keyboard
//! shortcut is read from. Matching is pure; a large index is searched off the main thread, so
//! typing never waits on it.
use super::i18n::{fill, tr, translate, Lang, Table};
use super::components::{Cancel, Confirm, Icon, IconColor, MoveDown, MoveUp, PageDown, PageUp, TextField};
use super::model::facade::{
    settings::{FocusPanel, Store},
    work::{can_resume, offer, one_line},
};
use super::model::{clean_wish, AppState, GoalItem, Run, RunStatus, Screen, UnitState};
#[cfg(test)]
use super::model::*;
use super::motion::{self, Driver, Presence};
use super::data::FaultPanel;
use super::ornament;
use super::theme::{self, Step, Tokened as _, Tokens};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, StyledExt as _};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::sync::Arc;

gpui_kit::actions!(chronos, [NewWish, OpenPalette, ShowShortcuts, Undo, ToggleFocus, ToggleMini, ToggleDensity, ContextMenu]);

#[cfg(test)]
mod accept;
#[cfg(test)]
mod split_accept;
pub(super) mod menu;

pub(super) const T: Table = &[
    // --- research workspace (phase 9) ---
    ("Research workbench", "研究查核台"),
    // --- end research workspace (phase 9) ---
    // ux: begin commands
    ("Storage", "儲存空間"), ("Chat", "對話"), ("Quick task", "快速任務"), ("Plaza", "廣場討論"),
    ("Routine", "例行任務"),
    ("Usage for this wish", "這個願望的用量"), ("Compare usage", "比較用量"), ("Mark all read", "全部標為已讀"),
    ("Extreme mode on", "開啟極限模式"), ("Extreme mode off", "關閉極限模式"),
    // ux: end
    ("Search wishes, goals, modules, units and memory, or run a command", "搜尋願望、目標、模組、單元與記憶，或執行指令"),
    ("Command", "指令"),
    ("Wish", "願望"),
    ("Goal", "目標"),
    ("Module", "模組"),
    ("Unit", "單元"),
    ("Make a new wish", "許一個新願望"),
    ("Go to Run", "前往執行"),
    ("Go to Wishes", "前往願望"),
    ("Go to Memory", "前往記憶"),
    ("Go to Usage", "前往用量"),
    ("Go to Settings", "前往設定"),
    ("Switch to the light theme", "改用淺色主題"),
    ("Switch to the dark theme", "改用深色主題"),
    ("Show the interface in English", "介面改用英文（English）"),
    ("Show the interface in Traditional Chinese (繁體中文)", "介面改用繁體中文"),
    ("Stop the current wish", "停止目前的願望"),
    ("Resume the current wish", "接續目前的願望"),
    ("Resume the current wish now", "現在就接續目前的願望"),
    ("Keyboard shortcuts", "鍵盤快捷鍵"),
    ("Wishes · {}", "願望 · {}"),
    ("{} › Goals", "{} › 目標"),
    ("{} › Modules", "{} › 模組"),
    ("{} › {}", "{} › {}"),
    ("Memory · {}", "記憶 · {}"),
    ("Nothing matches “{}”.", "沒有符合「{}」的項目。"),
    ("Try fewer letters, or part of a word.", "試著少打幾個字，或只打詞的一部分。"),
    ("{} results", "{} 個結果"),
    ("Focus on the graph", "聚焦圖譜"),
    ("Focus on the checklist", "聚焦檢查清單"),
    ("Back to the full window", "返回完整視窗"),
    ("Mini window", "迷你視窗"),
    ("Switch between comfortable and dense spacing", "切換舒適與緊湊間距"),
    ("Keep the mini window on top", "讓迷你視窗保持最上層"),
    ("Undo the last change", "復原上一次變更"),
    ("Toggle focus mode", "切換聚焦模式"),
    ("Toggle mini window", "切換迷你視窗"),
    ("Open the context menu", "開啟內容選單"),
    ("Graph", "圖譜"),
    ("Column splitter", "欄位分隔線"),
    ("Menu", "選單"),
    ("Mini window shortcuts", "迷你視窗快捷鍵"),
    ("Move between nodes", "在節點之間移動"),
    ("Select the node", "選取節點"),
    ("Fit the graph", "縮放至完整圖譜"),
    ("Zoom in", "放大"),
    ("Zoom out", "縮小"),
    ("Reset zoom", "重設縮放"),
    ("Resize the checklist column", "調整檢查清單欄寬"),
    ("Resize the details column", "調整詳細資料欄寬"),
    ("Default column widths", "還原預設欄寬"),
    ("Move through the menu", "在選單中移動"),
    ("Choose the entry", "選取項目"),
    ("Close the menu", "關閉選單"),
    ("Back to the full app", "返回完整應用程式"),
    // Areas of the shortcut table.
    ("Anywhere", "任何地方"),
    ("Command palette", "指令面板"),
    ("New wish dialog", "許願對話框"),
    ("Wishes and Memory lists", "願望與記憶清單"),
    ("Checklist", "檢查清單"),
    ("Event log", "事件紀錄"),
    ("Message to the run", "給這次執行的訊息"),
    // What each shortcut does.
    ("Search and run commands", "搜尋與執行指令"),
    ("Show keyboard shortcuts", "顯示鍵盤快捷鍵"),
    ("Move between controls", "在控制項之間移動"),
    ("Move through the results", "在結果之間移動"),
    ("Move a page at a time", "一次移動一頁"),
    ("Go to the selected result", "前往選取的結果"),
    ("Close", "關閉"),
    ("Start the wish", "開始這個願望"),
    ("New line", "換行"),
    ("Point at a file or folder in the project", "指向專案裡的檔案或資料夾"),
    ("Choose in the file list", "在檔案清單中選擇"),
    ("Insert the chosen path", "插入選取的路徑"),
    ("Close the file list", "關閉檔案清單"),
    ("Close the dialog (asks before losing text)", "關閉對話框（有內容時會先詢問）"),
    ("File list after @", "輸入 @ 後的檔案清單"),
    ("Search the list", "搜尋清單"),
    ("From the search box, move into the list", "從搜尋框移到清單"),
    ("First or last row", "第一列或最後一列"),
    ("Delete the selected memory (asks first)", "刪除選取的記憶（會先詢問）"),
    ("Move through the checklist", "在檢查清單中移動"),
    ("Fold or unfold", "收合或展開"),
    ("Select it everywhere", "在各處選取這一項"),
    ("First or last item", "第一項或最後一項"),
    ("Clear the selection", "清除選取"),
    ("Scroll a line", "捲動一行"),
    ("Scroll a page", "捲動一頁"),
    ("Go to the oldest line", "跳到最早的一行"),
    ("Follow new lines", "跟隨最新的紀錄"),
    ("Close the log", "關閉紀錄"),
    ("Send", "送出"),
];

mod search;
mod shortcuts;
pub(super) use search::*;
#[allow(unused_imports)]
pub(super) use shortcuts::{global_bindings, in_area, key_cap, keys_of, overlay_rows, Area, Global, Shortcut, SHORTCUTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Overlay {
    Closed,
    Search,
    Shortcuts,
}

pub(super) enum PaletteEvent {
    Chose(Target),
}

const ROW_H: f32 = 40.;
const VISIBLE_ROWS: f32 = 10.5;
const SCRIM_ALPHA: f32 = 0.72;
const PANEL_OFFSET: f32 = 14.;
const PALETTE_TOP: f32 = 72.;
const PALETTE_WIDTH: f32 = 780.;
const PALETTE_WIDTH_RATIO: f32 = 0.92;
const SHORTCUTS_WIDTH: f32 = 860.;
const SHORTCUTS_WIDTH_RATIO: f32 = 0.94;
const PANEL_PADDING: f32 = 10.;
const ROW_RADIUS: f32 = 3.;
const ROW_MARK_TOP: f32 = 9.;
const ROW_MARK_WIDTH: f32 = 2.;
const ROW_MARK_HEIGHT: f32 = 22.;
const ROW_GLYPH_SLOT: f32 = 16.;
const STATUS_DIAMETER: f32 = 7.;
const DETAIL_MIN_WIDTH: f32 = 40.;
const PLACE_MAX_WIDTH: f32 = 210.;
const SHORTCUT_ROW_HEIGHT: f32 = 26.;
const PALETTE_KEYS: &str = "ChronosPalette > Input";
/// Room for the kind word: two Chinese characters, or "Command".
const KIND_W: f32 = 58.;
const SHORTCUTS_TOP: f32 = 48.;
/// The overlay's frame, padding and title above and below its list.
const SHORTCUTS_CHROME: f32 = 150.;
const PAGE: isize = 8;

pub struct Palette {
    state: Entity<AppState>,
    query: Entity<InputState>,
    overlay: Overlay,
    items: Arc<Vec<Item>>,
    hits: Vec<Hit>,
    /// The query the shown results answer.
    answered: String,
    selected: usize,
    scroll: ScrollHandle,
    searching: Option<Task<()>>,
    focus: FocusHandle,
    /// Where the keyboard was before the overlay opened, to give it back on close.
    restore: Option<FocusHandle>,
    /// The selected result while the index is rebuilt, so a refresh does not move the selection.
    keep: Option<Target>,
    /// Opens with the soft spring and leaves quickly; while leaving, `ghost` is what is drawn.
    presence: Presence,
    ghost: Overlay,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.bind_keys([
            KeyBinding::new("up", MoveUp, Some(PALETTE_KEYS)),
            KeyBinding::new("down", MoveDown, Some(PALETTE_KEYS)),
            KeyBinding::new("pageup", PageUp, Some(PALETTE_KEYS)),
            KeyBinding::new("pagedown", PageDown, Some(PALETTE_KEYS)),
            KeyBinding::new("enter", Confirm, Some(PALETTE_KEYS)),
            KeyBinding::new("shift-enter", Confirm, Some(PALETTE_KEYS)),
            KeyBinding::new("ctrl-enter", Confirm, Some(PALETTE_KEYS)),
            KeyBinding::new("escape", Cancel, Some(PALETTE_KEYS)),
        ]);
        let query = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            // The input reports Change only for committed text, so an IME word being composed never searches.
            cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh(cx);
                }
            }),
            cx.observe_in(&state, window, |this, _, _, cx| {
                if this.overlay == Overlay::Search {
                    this.reindex(cx);
                }
            }),
        ];
        Self {
            state,
            query,
            overlay: Overlay::Closed,
            items: Arc::new(vec![]),
            hits: vec![],
            answered: String::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            searching: None,
            focus: cx.focus_handle(),
            restore: None,
            keep: None,
            presence: Presence::default(),
            ghost: Overlay::Closed,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn overlay(&self) -> Overlay {
        self.overlay
    }

    fn remember_focus(&mut self, window: &Window, cx: &App) {
        if self.overlay == Overlay::Closed {
            self.restore = window.focused(cx);
        }
    }

    pub(super) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_focus(window, cx);
        self.overlay = Overlay::Search;
        self.ghost = Overlay::Search;
        self.presence.show(motion::now(cx));
        let placeholder = tr(cx, T, "Search wishes, goals, modules, units and memory, or run a command");
        self.query.update(cx, |query, cx| {
            query.set_value("", window, cx);
            query.set_placeholder(placeholder, window, cx);
            query.focus(window, cx);
        });
        self.answered.clear();
        self.selected = 0;
        self.reindex(cx);
        cx.notify();
    }

    pub(super) fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_focus(window, cx);
        self.overlay = Overlay::Shortcuts;
        self.ghost = Overlay::Shortcuts;
        self.presence.show(motion::now(cx));
        self.searching = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Closed {
            return;
        }
        self.overlay = Overlay::Closed;
        self.presence.hide(motion::now(cx));
        self.searching = None;
        if let Some(handle) = self.restore.take() {
            handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Demo only: types a query as a person would.
    pub(super) fn type_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |query, cx| query.set_value(text.to_owned(), window, cx));
        self.refresh(cx);
    }

    /// Demo only: presses Enter on the selected result.
    pub(super) fn choose_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(self.selected, window, cx);
    }

    fn reindex(&mut self, cx: &mut Context<Self>) {
        let lang = *cx.global::<Lang>();
        let dark = cx.theme().is_dark();
        self.keep = self.selected_target();
        let items = Arc::new(index(self.state.read(cx), lang, dark, &Store::current(cx).ux));
        // The shown results index the old list until the search answers, so they move with it now.
        self.hits = remap_hits(&self.items, &self.hits, &items);
        self.selected = self.selected.min(self.hits.len().saturating_sub(1));
        self.items = items;
        self.run_search(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.run_search(cx);
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let text = self.query.read(cx).value().to_string();
        let items = self.items.clone();
        if items.len() <= SYNC_LIMIT {
            // A search still running for an older list or query must not answer over this one.
            self.searching = None;
            let hits = search(&items, &text, LIMIT);
            self.show(hits, text, cx);
            return;
        }
        // Dropping the previous task cancels it, so only the newest query is answered.
        self.searching = Some(cx.spawn(async move |this, cx| {
            let query = text.clone();
            let hits = cx.background_spawn(async move { search(&items, &query, LIMIT) }).await;
            let _ = this.update(cx, |this, cx| this.show(hits, text, cx));
        }));
    }

    /// Takes new results. A refresh of the same query keeps the selected result where it is.
    fn show(&mut self, hits: Vec<Hit>, query: String, cx: &mut Context<Self>) {
        let kept = self.keep.take().filter(|_| query == self.answered);
        self.hits = hits;
        self.selected = kept
            .and_then(|target| self.hits.iter().position(|hit| self.items.get(hit.item).is_some_and(|item| item.target == target)))
            .unwrap_or(0);
        self.answered = query;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn items_target(&self, item: usize) -> Option<Target> {
        self.items.get(item).map(|item| item.target.clone())
    }

    fn selected_target(&self) -> Option<Target> {
        self.hits.get(self.selected).and_then(|hit| self.items_target(hit.item))
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.hits.len() as isize;
        if count == 0 {
            return;
        }
        let next = self.selected as isize + by;
        self.selected = if by.abs() == 1 { next.rem_euclid(count) } else { next.clamp(0, count - 1) } as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.hits.get(ix).and_then(|hit| self.items_target(hit.item)) else { return };
        self.close(window, cx);
        cx.emit(PaletteEvent::Chose(target));
    }

    /// The dimmed window behind an overlay. While the overlay leaves it is only drawn: it takes no
    /// clicks and has its own id, so nothing mistakes it for an open overlay.
    fn scrim(&self, id: &'static str, level: f32, live: bool, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let alpha = SCRIM_ALPHA * level.clamp(0.0, 1.0);
        div()
            .id(if live { id } else { "overlay-leaving" })
            .absolute()
            .inset_0()
            .bg(t.canvas.opacity(alpha))
            .flex()
            .flex_col()
            .items_center()
            .when(live, |this| {
                this.occlude().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            })
    }

    /// The overlay's panel as it opens or leaves: it fades and settles down into place.
    fn panel_motion(panel: Div, level: f32) -> Div {
        let remaining = 1.0 - level;
        let opacity = level.clamp(0.0, 1.0);
        panel.relative().top(px(-PANEL_OFFSET * remaining)).opacity(opacity)
    }

    fn finish(element: Stateful<Div>, live: bool) -> AnyElement {
        // Lets the headless keyboard tests see the overlay; nothing without `test-support`.
        if live {
            element.test_support().into_any_element()
        } else {
            element.into_any_element()
        }
    }

    fn result_row(&self, ix: usize, hit: &Hit, t: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let item = &self.items[hit.item];
        let selected = ix == self.selected;
        let mark = if selected { t.gold } else { t.text };
        let title_color = if selected { t.gold } else { t.text };
        let lead: AnyElement = match (item.unit_state, item.status, item.icon) {
            (Some(state), _, _) => ornament::glyph(state, 14., t.unit(state), 0.0).into_any_element(),
            (_, Some((status, verified)), _) => div().size(px(STATUS_DIAMETER)).rounded_full().bg(t.outcome(status, verified)).into_any_element(),
            (_, _, Some(icon)) => Icon::new("result-icon", icon.name(), t).size(Step::Lg).color(IconColor::Muted).into_any_element(),
            _ => div().into_any_element(),
        };
        let id = if selected {
            ElementId::from("action:palette.choose")
        } else {
            ElementId::from(("palette-row", ix))
        };
        let row = h_flex()
            .id(id)
            .relative()
            .flex_none()
            .h(px(ROW_H))
            .px_3()
            .gap_3()
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .when(selected, |this| this.bg(t.raised))
            .hover(|this| this.bg(t.raised))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(ix, window, cx)))
            .when(selected, |this| {
                this.child(div().absolute().left_0().top(px(ROW_MARK_TOP)).w(px(ROW_MARK_WIDTH)).h(px(ROW_MARK_HEIGHT)).bg(t.gold))
            })
            .child(div().w(px(ROW_GLYPH_SLOT)).flex_none().flex().justify_center().child(lead))
            .child(
                div()
                    .w(px(KIND_W))
                    .flex_none()
                    .text_xs()
                    .text_color(t.muted)
                    .child(tr(cx, T, item.kind.label())),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink(0.1)
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(title_color)
                            .child(marked(item.title.clone(), &hit.title_marks, mark)),
                    )
                    .when(!item.detail.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_1()
                                .min_w(px(DETAIL_MIN_WIDTH))
                                .truncate()
                                .text_xs()
                                .text_color(t.muted)
                                .child(marked(item.detail.clone(), &hit.detail_marks, t.text)),
                        )
                    }),
            )
            .when(!item.place.is_empty(), |this| {
                this.child(
                    div()
                        .max_w(px(PLACE_MAX_WIDTH))
                        .flex_none()
                        .truncate()
                        .text_xs()
                        .text_color(t.muted)
                        .child(item.place.clone()),
                )
            })
            .when_some(item.keys, |this, keys| this.child(div().flex_none().child(key_cap(keys))));
        Self::finish(row, selected)
    }

    /// The palette's own keys, from the table. Paging is left to the overlay, to keep one line.
    fn hints(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let shown = in_area(Area::Palette).filter(|shortcut| !shortcut.keys.contains(&"pageup"));
        h_flex().gap_3().flex_wrap().children(shown.map(|shortcut| {
            h_flex()
                .gap_1()
                .children(shortcut.keys.iter().map(|&keys| key_cap(keys)))
                .child(div().pl_1().text_xs().text_color(t.muted).child(tr(cx, T, shortcut.does)))
        }))
    }

    fn render_search(&mut self, level: f32, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let rows: Vec<AnyElement> = self
            .hits
            .clone()
            .iter()
            .filter(|hit| hit.item < self.items.len())
            .enumerate()
            .map(|(ix, hit)| self.result_row(ix, hit, &t, cx).into_any_element())
            .collect();
        let query = self.answered.trim().to_owned();
        let count = fill(tr(cx, T, "{} results"), &[&self.hits.len().to_string()]);
        let body: AnyElement = if rows.is_empty() {
            v_flex()
                .id("palette.results")
                .test_support()
                .py_6()
                .gap_1()
                .items_center()
                .child(div().text_sm().text_color(t.text).child(fill(tr(cx, T, "Nothing matches “{}”."), &[&query])))
                .child(div().text_xs().text_color(t.muted).child(tr(cx, T, "Try fewer letters, or part of a word.")))
                .into_any_element()
        } else {
            div()
                .id("palette.results")
                .test_support()
                .max_h(px(ROW_H * VISIBLE_ROWS))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .py_1()
                .children(rows)
                .into_any_element()
        };
        let shortcuts_keys = keys_of(Global::Shortcuts);
        let scrim = self.scrim("palette-scrim", level, live, &t, cx)
            .child(
                Self::panel_motion(div(), level)
                    .mt(px(PALETTE_TOP))
                    .w(px(PALETTE_WIDTH))
                    .max_w(relative(PALETTE_WIDTH_RATIO))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        ornament::frame(&t, t.border, t.surface)
                            .p(px(PANEL_PADDING))
                            .child(
                                v_flex()
                                    .p_1()
                                    .gap_1()
                                    .key_context("ChronosPalette")
                                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                                        cx.stop_propagation();
                                        this.step(-1, cx);
                                    }))
                                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                                        cx.stop_propagation();
                                        this.step(1, cx);
                                    }))
                                    .capture_action(cx.listener(|this, _: &PageUp, _, cx| {
                                        cx.stop_propagation();
                                        this.step(-PAGE, cx);
                                    }))
                                    .capture_action(cx.listener(|this, _: &PageDown, _, cx| {
                                        cx.stop_propagation();
                                        this.step(PAGE, cx);
                                    }))
                                    .capture_action(cx.listener(|this, _: &Confirm, window, cx| {
                                        cx.stop_propagation();
                                        this.choose(this.selected, window, cx);
                                    }))
                                    .capture_action(cx.listener(|this, _: &Cancel, window, cx| {
                                        cx.stop_propagation();
                                        this.close(window, cx);
                                    }))
                                    .child(
                                        h_flex().gap_2()
                                            .child(Icon::new("search-icon", IconName::Search, &t).color(IconColor::Muted))
                                            .child(div().flex_1().min_w_0().child(TextField::new("palette-query", &self.query, &t))),
                                    )
                                    .child(div().h(theme::ornament_tokens::DIVIDER_LINE_HEIGHT).bg(t.border))
                                    .child(FaultPanel::new("palette.results", body))
                                    .child(div().h(theme::ornament_tokens::DIVIDER_LINE_HEIGHT).bg(t.border))
                                    .child(
                                        h_flex()
                                            .pt_1()
                                            .px_1()
                                            .gap_4()
                                            .justify_between()
                                            .child(self.hints(cx))
                                            .child(
                                                h_flex()
                                                    .gap_3()
                                                    .flex_none()
                                                    .child(div().text_xs().text_color(t.muted).child(count))
                                                    .child(
                                                        h_flex()
                                                            .gap_1()
                                                            .child(key_cap(shortcuts_keys))
                                                            .child(div().pl_1().text_xs().text_color(t.muted).child(tr(cx, T, "Keyboard shortcuts"))),
                                                    ),
                                            ),
                                    ),
                            ),
                    ),
            );
        Self::finish(scrim, live)
    }

    fn area_section(&self, area: Area, rows: &[(&'static [&'static str], &'static str)], cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        v_flex()
            .gap_0p5()
            .child(div().pb_1().text_xs().font_semibold().text_color(t.muted).child(tr(cx, T, area.title())))
            .children(rows.iter().map(|&(keys, does)| {
                h_flex()
                    .min_h(px(SHORTCUT_ROW_HEIGHT))
                    .gap_3()
                    .justify_between()
                    .child(div().text_sm().text_color(t.text).child(tr(cx, T, does)))
                    .child(h_flex().flex_none().gap_1().children(keys.iter().map(|&keys| key_cap(keys))))
            }))
    }

    fn render_shortcuts(&mut self, level: f32, live: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        // The list scrolls only when the window is too short to show it whole.
        let room = (f32::from(window.viewport_size().height) - SHORTCUTS_TOP - SHORTCUTS_CHROME).max(160.);
        let sections = overlay_rows();
        let column = |areas: &[(Area, Vec<(&'static [&'static str], &'static str)>)], this: &Self, cx: &mut Context<Self>| {
            v_flex().flex_1().min_w_0().gap_5().children(areas.iter().map(|(area, rows)| this.area_section(*area, rows, cx)).collect::<Vec<_>>())
        };
        let middle = sections.len() / 2;
        let left = column(&sections[..middle], self, cx);
        let right = column(&sections[middle..], self, cx);
        let scrim = self.scrim("shortcuts-scrim", level, live, &t, cx)
            .child(
                Self::panel_motion(div(), level)
                    .mt(px(SHORTCUTS_TOP))
                    .w(px(SHORTCUTS_WIDTH))
                    .max_w(relative(SHORTCUTS_WIDTH_RATIO))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        ornament::frame(&t, t.border, t.surface)
                            .p(px(PANEL_PADDING))
                            .child(
                                v_flex()
                                    .id("shortcuts")
                                    .track_focus(&self.focus)
                                    .key_context("ChronosShortcuts")
                                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                                        if event.keystroke.key == "escape" {
                                            cx.stop_propagation();
                                            this.close(window, cx);
                                        }
                                    }))
                                    .px_5()
                                    .py_4()
                                    .gap_3()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .child(div().text_base().font_semibold().text_color(t.text).child(tr(cx, T, "Keyboard shortcuts")))
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .child(key_cap("escape"))
                                                    .child(div().pl_1().text_xs().text_color(t.muted).child(tr(cx, T, "Close"))),
                                            ),
                                    )
                                    .child(ornament::divider(&t, 0.0))
                                    .child(
                                        div().id("shortcuts-body").max_h(px(room)).overflow_y_scroll().child(
                                            h_flex().items_start().gap_10().child(left).child(right),
                                        ),
                                    ),
                            ),
                    ),
            );
        Self::finish(scrim, live)
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let reduce = motion::capture_motion_reduced(state.reduce_motion, state.scene.as_deref(), motion::is_frozen(cx));
        let mut motion = Driver::new(reduce, cx);
        let level = motion.level(&self.presence);
        // A closed overlay is still drawn, without taking input, until it has faded out.
        let (overlay, live) = match self.overlay {
            Overlay::Closed if self.presence.visible(motion.now(), reduce) => (self.ghost, false),
            overlay => (overlay, true),
        };
        let element = match overlay {
            Overlay::Closed => div().into_any_element(),
            Overlay::Search => self.render_search(level, live, cx),
            Overlay::Shortcuts => self.render_shortcuts(level, live, window, cx),
        };
        motion.finish(window);
        element
    }
}

#[cfg(test)]
mod tests;
