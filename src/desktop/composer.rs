//! The New wish dialog: choose a project, say what you want, start. Typing `@` in the wish offers
//! the project's files and folders, so a wish can name exactly what it is about.
use super::i18n::{fill, tr, Table};
use super::model::facade::{
    settings::Store,
    council::Members,
    work::{ask, Ask},
};
use super::model::{AppState, Screen, WishRequest};
use super::motion::{self, Driver};
use super::palette::{self, in_area, key_cap, marked, Area};
use super::components::{
    self, superswitch::{self, Activation}, Button, ButtonVariant, Icon, IconColor, TextArea,
    TextField, Toggle,
};
use super::theme::{self, Step, Tokened as _, TypeSize};
use gpui_kit::component::input::{
    Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp, OutdentInline, TextareaState,
};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, WindowExt as _};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

mod inputs;
mod render;
use inputs::*;
#[allow(unused_imports)]
pub(super) use inputs::{
    asks_before_discarding, glob, listing_from_files, mention_at, mention_insert,
    mention_span_for, parse_status, parse_turns, rank_paths, recent_projects,
    validate, walk, Blocked, FolderCheck, Head, IgnoreRules, Listing, PathHit, Ready,
};

const T: Table = &[
    ("On", "開啟"),
    ("Off", "關閉"),
    ("Fix the Codex parallel limit in Settings.", "請到設定修正 Codex 並行上限。"),
    ("{} rounds per phase · Every member is metered", "每階段 {} 輪 · 每位成員皆計量"),
    ("Rounds must be positive whole numbers.", "輪數必須是大於 0 的整數。"),
    ("Choose folder…", "選擇資料夾…"),
    ("Choose the project folder", "選擇專案資料夾"),
    ("Open recent project: {}", "開啟最近使用的專案：{}"),
    ("Show or hide advanced options", "顯示或隱藏進階選項"),
    ("Cancel", "取消"),
    ("Project folder", "專案資料夾"),
    ("No folder chosen yet", "尚未選擇資料夾"),
    ("Recent", "最近"),
    ("Checking this folder…", "正在檢查這個資料夾…"),
    ("branch", "分支"),
    ("detached at {head}", "分離於 {head}"),
    ("no commits yet", "還沒有提交"),
    ("No uncommitted changes", "沒有未提交的變更"),
    ("{n} uncommitted changes. Commit first so this can be undone.", "有 {n} 個未提交的變更。請先提交，之後才能復原。"),
    ("No commits yet. Commit first so this can be undone.", "還沒有任何提交。請先提交，之後才能復原。"),
    ("Not a git repository. You can still start, but changes cannot be undone with git.", "這不是 git 儲存庫。仍可開始，但無法用 git 復原變更。"),
    ("Could not read the git state: {error}", "讀不到 git 狀態：{error}"),
    ("This folder does not exist.", "這個資料夾不存在。"),
    ("Wish", "願望"),
    ("Say what you want done and how you will know it is done.", "說明你想完成什麼，以及怎樣算完成。"),
    ("Creative", "創意模式"),
    ("Let Chronos find one small, evidence-backed improvement.", "讓 Chronos 自己找一個有證據支持的小改進。"),
    ("Advanced", "進階"),
    ("Maximum turns", "最多回合數"),
    ("Maximum turns: {n}", "最多回合數：{n}"),
    ("No limit", "不限"),
    ("Leave blank for no limit.", "留空代表不限。"),
    ("Start", "開始"),
    ("Choose a project folder to start.", "請先選擇專案資料夾。"),
    ("Pick a folder that exists to start.", "請選擇存在的資料夾。"),
    ("Checking the folder first…", "正在檢查資料夾…"),
    ("Write your wish to start.", "請先寫下願望。"),
    ("Maximum turns must be a whole number above 0.", "最多回合數必須是大於 0 的整數。"),
    ("Not connected to a session, so this wish cannot start.", "目前沒有連上工作階段，無法開始這個願望。"),
    ("Advanced research", "高級研究"),
    (
        "Astra and Fable discuss the plan. Argon reviews in every round. Objections get a reply before the core rules.",
        "Astra 與 Fable 討論計畫。Argon 每輪都會審查。有異議時先答辯，再由核心裁決。",
    ),
    ("agy is not installed, so the council will run with fewer members: without Argon.", "沒有安裝 agy，議會會少一位成員：沒有 Argon。"),
    ("claude is not installed, so the council will run with fewer members: without Fable.", "沒有安裝 claude，議會會少一位成員：沒有 Fable。"),
    ("agy and claude are not installed, so the council will run with fewer members: Astra alone.", "沒有安裝 agy 和 claude，議會會少兩位成員：只剩 Astra。"),
    ("Discard this wish?", "要捨棄這個願望嗎？"),
    ("What you wrote will be lost.", "你寫的內容不會保留。"),
    ("Discard", "捨棄"),
    ("Keep writing", "繼續寫"),
    ("Type @ to point at a file or folder.", "輸入 @ 可以指向檔案或資料夾。"),
    ("Files in {}", "{} 裡的檔案"),
    ("Showing the first {} files.", "只列出前 {} 個檔案。"),
    ("Reading the project's files…", "正在讀取專案的檔案…"),
    ("No file or folder matches “{}”.", "沒有符合「{}」的檔案或資料夾。"),
    ("Choose a project folder first to point at its files.", "請先選擇專案資料夾，才能指向其中的檔案。"),
    ("The project's files could not be listed: {}", "無法列出專案的檔案：{}"),
];

/// Up to this many entries are ranked on the main thread; more are ranked in the background.
const MENTION_SYNC: usize = 4000;
const MENTION_ROW_H: f32 = 30.;
const MENTION_ROWS: f32 = 7.5;
const WISH_H: f32 = 132.;
const DIALOG_W: f32 = 640.;
const RESEARCH_CARD_MIN_H: f32 = 84.;
const TURNS_INPUT_W: f32 = 96.;
const DEMO_MIN_WIDTH: f32 = 1100.;
const DEMO_MIN_HEIGHT: f32 = 700.;
const DEMO_RESEARCH_DELAY_MS: u64 = 1500;
/// The list's header, footer and padding, which sit outside its scrolling rows.
const MENTION_CHROME: f32 = 84.;
/// Kept between the list and the window's bottom edge.
const MENTION_EDGE: f32 = 12.;

/// How tall the list's rows may be when `room` is the window space below the wish box: the usual
/// height, cut down to what fits, but never less than one row so the list stays usable.
fn mention_rows_height(room: f32) -> f32 {
    (room - MENTION_CHROME - MENTION_EDGE).clamp(MENTION_ROW_H, MENTION_ROW_H * MENTION_ROWS)
}

/// Stores a fresh measurement of the room below the wish box, and says whether it differs from
/// the one the list was last drawn with, so a redraw is needed. Sub-pixel jitter does not count.
fn note_room(room: &Cell<f32>, measured: f32) -> bool {
    if (room.get() - measured).abs() < 0.5 {
        return false;
    }
    room.set(measured);
    true
}


pub struct Composer {
    state: Entity<AppState>,
    wish: Entity<TextareaState>,
    // ux:begin composer-panel-field
    panel: panel::OptimizerPanel,
    // ux:end composer-panel-field
    turns: Entity<InputState>,
    choose_focus: FocusHandle,
    open: bool,
    invoker: Option<FocusHandle>,
    folder: Option<PathBuf>,
    check: FolderCheck,
    probe: Option<Task<()>>,
    creative: bool,
    research: Activation,
    /// Which council members this machine can run; `None` until the background look finishes.
    members: Option<Members>,
    members_probe: Option<Task<()>>,
    advanced: bool,
    not_connected: bool,
    files: Files,
    files_task: Option<Task<()>>,
    mention: Option<Mention>,
    mention_task: Option<Task<()>>,
    mention_scroll: ScrollHandle,
    /// Window space below the wish box, measured when it was last drawn.
    mention_room: Rc<Cell<f32>>,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let wish = cx.new(|cx| {
            let mut wish = TextareaState::new(window, cx);
            wish.set_rows(6, cx);
            wish
        });
        // ux:begin composer-panel-init
        let panel = panel::OptimizerPanel::new(window, cx);
        // ux:end composer-panel-init
        let turns = cx.new(|cx| InputState::new(window, cx).validate(|text, _| text.chars().all(|c| c.is_ascii_digit())));
        let changed = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| {
            if matches!(event, InputEvent::Change) {
                this.not_connected = false;
                cx.notify();
            }
        };
        let subscriptions = vec![
            cx.observe_in(&state, window, |this, _, window, cx| this.sync(window, cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                if this.open && window.is_window_active() {
                    this.recheck(cx);
                }
            }),
            cx.subscribe_in(&wish, window, move |this, _, event, _, cx| {
                changed(this, event, cx);
                match event {
                    InputEvent::Change => this.update_mention(cx),
                    InputEvent::Blur => this.close_mention(cx),
                    _ => {}
                }
            }),
            cx.subscribe_in(&turns, window, move |this, _, event, _, cx| changed(this, event, cx)),
            // Moving the cursor by mouse or arrow keys changes no text, but it can leave the `@word`
            // or enter another, so the list follows the cursor too.
            cx.observe_in(&wish, window, |this, wish, window, cx| {
                if this.mention.is_some() && wish.read(cx).focus_handle(cx).is_focused(window) {
                    this.update_mention(cx);
                }
            }),
        ];
        cx.defer_in(window, |this, window, cx| this.apply_scene(window, cx));
        Self {
            choose_focus: cx.focus_handle(),
            state,
            wish,
            // ux:begin composer-panel-store
            panel,
            // ux:end composer-panel-store
            turns,
            open: false,
            invoker: None,
            folder: None,
            check: FolderCheck::Idle,
            probe: None,
            creative: false,
            research: Activation::default(),
            members: None,
            members_probe: None,
            advanced: false,
            not_connected: false,
            files: Files::None,
            files_task: None,
            mention: None,
            mention_task: None,
            mention_scroll: ScrollHandle::new(),
            mention_room: Rc::new(Cell::new(f32::MAX)),
            _subscriptions: subscriptions,
        }
    }

    // Audit walk (decision 59): Esc, Cancel and Start return focus to the control that opened New wish.
    /// `AppState::composing` is the only truth about whether the dialog is up.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composing = self.state.read(cx).composing;
        if composing == self.open {
            return;
        }
        self.open = composing;
        if composing {
            self.invoker = window.focused(cx);
            self.reset(window, cx);
            self.show(window, cx);
        } else {
            window.close_all_dialogs(cx);
            if let Some(handle) = self.invoker.take() {
                handle.focus(window, cx);
            }
        }
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Every new wish starts with the council off; it is never carried over or remembered.
        self.research = Activation::default();
        self.creative = false;
        self.look_for_members(cx);
        self.advanced = false;
        self.not_connected = false;
        self.close_mention(cx);
        // Read the files again each time the dialog opens: they change between wishes.
        self.files = Files::None;
        let (wish_hint, turns_hint) = (
            tr(cx, T, "Say what you want done and how you will know it is done."),
            tr(cx, T, "No limit"),
        );
        // ux:begin composer-prefill
        self.panel.reset();
        let prefill = self.state.update(cx, |s, _| s.ux.composer_prefill.take()).unwrap_or_default();
        // ux:end composer-prefill
        self.wish.update(cx, |s, cx| {
            // ux:begin composer-prefill-value
            s.set_value(prefill, window, cx);
            // ux:end composer-prefill-value
            s.set_placeholder(wish_hint, window, cx);
        });
        self.turns.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_placeholder(turns_hint, window, cx);
        });
        let folder = self.state.read(cx).run().and_then(|r| r.cwd.clone());
        self.set_folder(folder, cx);
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let first = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            view.update(cx, |this, cx| {
                if first.replace(false) {
                    this.focus_first(window, cx);
                }
                // Frames are asked for only while the activation plays; once it settles, none.
                let mut frames = Driver::new(this.state.read(cx).reduce_motion, cx);
                frames.keep(this.research.wants_frame(frames.now(), frames.reduce()));
                frames.finish(window);
                let invoking = cx.entity().downgrade();
                dialog
                    .w(px(DIALOG_W))
                    .overlay_closable(false)
                    .on_ok(|_, _, _| false)
                    .on_cancel(move |_, window, cx| {
                        let _ = invoking.update(cx, |this, cx| this.cancel(window, cx));
                        false
                    })
                    .entrance(motion::DIALOG_ENTRANCE)
                    .title(div().id("composer-title").child(tr(cx, T, "New wish")).test_support())
                    .child(this.dialog_body(cx))
                    .footer(this.footer(cx))
            })
        });
    }

    /// Looks on a background thread, so a slow PATH never holds the dialog.
    fn look_for_members(&mut self, cx: &mut Context<Self>) {
        self.members = None;
        let probe = cx.background_spawn(async { Members::detect() });
        self.members_probe = Some(cx.spawn(async move |this, cx| {
            let found = probe.await;
            let _ = this.update(cx, |this, cx| {
                this.members = Some(found);
                cx.notify();
            });
        }));
    }

    fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder.is_some() {
            self.wish.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.choose_focus.focus(window, cx);
        }
    }

    fn set_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.folder = folder;
        self.recheck(cx);
        self.load_files(cx);
    }

    /// Reads the chosen folder's files in the background, once per folder.
    fn load_files(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            self.files = Files::None;
            self.files_task = None;
            return;
        };
        if matches!(&self.files, Files::Loading(f) | Files::Ready(f, _) | Files::Failed(f, _) if *f == folder) {
            return;
        }
        self.files = Files::Loading(folder.clone());
        let probe = cx.background_spawn({
            let folder = folder.clone();
            async move { list_files(&folder) }
        });
        self.files_task = Some(cx.spawn(async move |this, cx| {
            let found = probe.await;
            let _ = this.update(cx, |this, cx| {
                if !matches!(&this.files, Files::Loading(f) if *f == folder) {
                    return;
                }
                this.files = match found {
                    Ok(listing) => Files::Ready(folder, Arc::new(listing)),
                    Err(error) => Files::Failed(folder, error),
                };
                this.rank_mention(cx);
                cx.notify();
            });
        }));
    }

    /// Follows the text and cursor of the wish box: opens, narrows or closes the `@` list.
    fn update_mention(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let wish = self.wish.read(cx);
            (wish.value().to_string(), wish.cursor())
        };
        let Some((_, query)) = mention_at(&text, cursor) else {
            self.close_mention(cx);
            return;
        };
        if self.mention.as_ref().is_some_and(|m| m.query == query) {
            return;
        }
        let keep = self.mention.as_ref().and_then(|m| m.listing.clone());
        self.mention = Some(Mention { query: query.to_owned(), hits: vec![], listing: keep, selected: 0 });
        self.load_files(cx);
        self.rank_mention(cx);
        cx.notify();
    }

    fn close_mention(&mut self, cx: &mut Context<Self>) {
        self.mention_task = None;
        if self.mention.take().is_some() {
            cx.notify();
        }
    }

    /// Ranks the files for the current `@word`; a big project is ranked off the main thread and
    /// only the newest word's answer is kept.
    fn rank_mention(&mut self, cx: &mut Context<Self>) {
        let (Some(mention), Files::Ready(_, listing)) = (&self.mention, &self.files) else { return };
        let (listing, query) = (listing.clone(), mention.query.clone());
        if listing.entries.len() <= MENTION_SYNC {
            let hits = rank_paths(&listing.entries, &query, MENTION_LIMIT);
            self.take_hits(&query, listing, hits, cx);
            return;
        }
        self.mention_task = Some(cx.spawn(async move |this, cx| {
            let (ranked, word) = (listing.clone(), query.clone());
            let hits = cx.background_spawn(async move { rank_paths(&ranked.entries, &word, MENTION_LIMIT) }).await;
            let _ = this.update(cx, |this, cx| this.take_hits(&query, listing, hits, cx));
        }));
    }

    fn take_hits(&mut self, query: &str, listing: Arc<Listing>, hits: Vec<PathHit>, cx: &mut Context<Self>) {
        let Some(mention) = self.mention.as_mut().filter(|m| m.query == query) else { return };
        mention.hits = hits;
        mention.listing = Some(listing);
        mention.selected = 0;
        self.mention_scroll.scroll_to_item(0);
        cx.notify();
    }

    fn mention_open(&self) -> bool {
        self.mention.as_ref().is_some_and(|m| !m.hits.is_empty())
    }

    fn step_mention(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(mention) = self.mention.as_mut() else { return };
        let count = mention.hits.len() as isize;
        if count == 0 {
            return;
        }
        mention.selected = (mention.selected as isize + by).rem_euclid(count) as usize;
        self.mention_scroll.scroll_to_item(mention.selected);
        cx.notify();
    }

    /// Puts the chosen path where the `@word` was. Returns false when there was nothing to insert,
    /// so the key can do what it normally does.
    fn accept_mention(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mention) = &self.mention else { return false };
        let Some(listing) = &mention.listing else { return false };
        let Some(hit) = mention.hits.get(index.unwrap_or(mention.selected)) else { return false };
        let path = listing.entries[hit.entry].clone();
        let (text, cursor) = {
            let wish = self.wish.read(cx);
            (wish.value().to_string(), wish.cursor())
        };
        let Some(span) = mention_span_for(&text, cursor, &mention.query) else {
            self.close_mention(cx);
            return false;
        };
        let insert = mention_insert(&path, text[span.end..].starts_with(char::is_whitespace));
        self.close_mention(cx);
        self.wish.update(cx, |wish, cx| {
            wish.set_selected_range(span, cx);
            wish.replace(insert, window, cx);
            wish.focus(window, cx);
        });
        cx.notify();
        true
    }

    fn recheck(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            self.check = FolderCheck::Idle;
            self.probe = None;
            cx.notify();
            return;
        };
        self.check = FolderCheck::Checking;
        let probe = cx.background_spawn(async move { check_folder(&folder) });
        self.probe = Some(cx.spawn(async move |this, cx| {
            let found = probe.await;
            let _ = this.update(cx, |this, cx| {
                this.check = found;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !super::targets::place::focus(cx) {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr(cx, T, "Choose the project folder").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_folder(Some(folder), cx);
                this.focus_first(window, cx);
            });
        })
        .detach();
    }

    fn research_rounds(cx: &App) -> Result<u64, &'static str> {
        Store::current(cx)
            .council_budgets
            .rounds
            .parse::<std::num::NonZeroU64>()
            .map(std::num::NonZeroU64::get)
            .map_err(|_| "Rounds must be positive whole numbers.")
    }

    fn verdict(&self, cx: &App) -> Result<Ready, &'static str> {
        if Store::current(cx).codex_limit().is_err() {
            return Err(Blocked::BadCodexLimit.reason());
        }
        if self.research.is_on() {
            Self::research_rounds(cx)?;
        }
        validate(self.folder.is_some(), &self.check, &self.wish.read(cx).value(), &self.turns.read(cx).value())
            .map_err(Blocked::reason)
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Ok(ready) = self.verdict(cx) else { return };
        let Some(cwd) = self.folder.clone() else { return };
        if self.state.read(cx).backend.is_none() {
            self.not_connected = true;
            cx.notify();
            return;
        }
        let request = WishRequest {
            cwd,
            wish: ready.wish,
            creative: self.creative,
            max_turns: ready.max_turns,
            advanced_research: self.research.is_on(),
            council_budgets: None,
            codex_max_parallel: Store::current(cx).codex_limit().ok(),
        };
        self.state.update(cx, |s, cx| {
            s.set_view(Screen::Run, cx);
            s.start_wish(request, cx);
        });
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if asks_before_discarding(&self.wish.read(cx).value()) {
            let state = self.state.clone();
            ask(
                Ask {
                    title: tr(cx, T, "Discard this wish?"),
                    detail: tr(cx, T, "What you wrote will be lost."),
                    confirm: tr(cx, T, "Discard"),
                    back: tr(cx, T, "Keep writing"),
                    danger: true,
                    focus_confirm: false,
                },
                window,
                cx,
                move |_, cx| state.update(cx, |s, cx| s.set_composing(false, cx)),
            );
        } else {
            self.state.update(cx, |s, cx| s.set_composing(false, cx));
        }
    }

    /// Demo only: opens the dialog in a named state so it can be captured.
    fn apply_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = self.state.read(cx).scene.clone() else { return };
        let Some(scene) = scene.strip_prefix("compose") else { return };
        let scene = scene.strip_suffix("-min").map_or(scene, |base| {
            window.resize(size(px(DEMO_MIN_WIDTH), px(DEMO_MIN_HEIGHT)));
            base
        });
        self.state.update(cx, |s, _| s.composing = true);
        self.sync(window, cx);
        let wish = "把文件匯整改成背景批次，保留每一頁的引用。";
        let fill = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.wish.update(cx, |s, cx| s.set_value(wish, window, cx));
        };
        match scene {
            "-no-folder" => self.set_folder(None, cx),
            "-ready" => fill(self, window, cx),
            "-dirty" => {
                fill(self, window, cx);
                self.probe = None;
                self.check = FolderCheck::Repo { head: Head::Branch("sample-edits".into()), changes: 3 };
            }
            "-clean" => {
                fill(self, window, cx);
                self.probe = None;
                self.check = FolderCheck::Repo { head: Head::Branch("main".into()), changes: 0 };
            }
            "-not-git" => {
                fill(self, window, cx);
                self.probe = None;
                self.check = FolderCheck::NotRepo;
            }
            "-missing" => {
                fill(self, window, cx);
                self.probe = None;
                self.check = FolderCheck::Missing;
            }
            "-advanced" => {
                fill(self, window, cx);
                self.advanced = true;
                self.turns.update(cx, |s, cx| s.set_value("40", window, cx));
            }
            "-bad-turns" => {
                fill(self, window, cx);
                self.advanced = true;
                self.turns.update(cx, |s, cx| s.set_value("0", window, cx));
            }
            "-discard" => {
                fill(self, window, cx);
                self.cancel(window, cx);
            }
            "-research" => {
                // Shows the dialog off for a moment, then turns the switch on as a click would.
                fill(self, window, cx);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(DEMO_RESEARCH_DELAY_MS)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.research.set(true, motion::now(cx));
                        cx.notify();
                    });
                })
                .detach();
            }
            "-research-short" => {
                fill(self, window, cx);
                self.members_probe = None;
                self.members = Some(Members { fable: true, argon: false });
                self.research.set(true, motion::now(cx));
            }
            "-research-reduced" => {
                fill(self, window, cx);
                self.state.update(cx, |s, _| s.reduce_motion = true);
                self.research.set(true, motion::now(cx));
            }
            held if held.starts_with("-research-at-") => {
                fill(self, window, cx);
                if let Ok(ms) = held["-research-at-".len()..].parse::<u32>() {
                    self.research.hold(ms as f32 / 1000.0);
                }
            }
            "-at" => {
                let text = "讓指令面板先列出名稱完全相同的結果，參考 @desk";
                let folder = demo_mention_folder();
                let entries = ["desktop/", "desktop/layout.md", "desktop/notes.md"];
                self.folder = Some(folder.clone());
                self.probe = None;
                self.files_task = None;
                self.check = FolderCheck::Repo { head: Head::Branch("main".into()), changes: 0 };
                self.files = Files::Ready(folder, Arc::new(Listing {
                    entries: entries.into_iter().map(str::to_owned).collect(),
                    truncated: false,
                }));
                self.wish.update(cx, |s, cx| {
                    s.set_value(text, window, cx);
                    s.set_selected_range(text.len()..text.len(), cx);
                });
                self.update_mention(cx);
            }
            "-not-connected" => {
                fill(self, window, cx);
                self.probe = None;
                self.check = FolderCheck::Repo { head: Head::Branch("main".into()), changes: 0 };
                self.start(cx);
            }
            "" => {}
            _ => {}
        }
        cx.notify();
    }
}

fn demo_mention_folder() -> PathBuf {
    PathBuf::from("/demo/sample-lab")
}

impl Render for Composer {
    /// The dialog lives in the window's dialog layer; the shell only mounts this view while composing.
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

// ux:begin composer-mods
mod templates;
mod adapter;
#[cfg(test)]
use adapter::git;
mod optimizer;
mod github;
mod mode_picker;
mod panel;
#[cfg(test)]
mod ux_accept;
// ux:end composer-mods

#[cfg(test)]
mod tests;
