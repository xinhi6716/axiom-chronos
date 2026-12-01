//! The Settings screen: environment checks, versions and the preferences that persist.
use super::i18n::{fill, tr, Table};
use super::model::{panel_state, AppState, Check, CheckStatus, FeedKind, PanelState, UnitState, Undoable};
use super::ornament;
use super::model::facade::settings::{self, BoardChoice, LanguageChoice, SettingPrior, Store, ThemeChoice};
use super::components::{Alert, Button, ButtonVariant, Icon, IconColor, ListRow, Notification, NotificationKind, TextField, Toggle};
use super::theme::{self, Density, Step, TypeSize};

// ux: begin modules
pub(in crate::desktop) mod storage;
pub(in crate::desktop) mod extreme;
// ux: end
mod logic;
mod spend;
pub(super) mod adapter;
pub(super) mod adapter_quota;
use super::theme::{Tokened as _, Tokens};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::component::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::*;
use std::path::PathBuf;
use std::time::Duration;

const T: Table = &[
    ("Codex parallel limit", "Codex 並行上限"),
    ("Codex parallel limit must be a positive whole number.", "Codex 並行上限須為正整數。"),
    ("Invalid limit: {} = {}. {}", "上限無效：{} = {}。{}"),
    ("Advanced research budgets", "進階研究預算"),
    ("No spend recorded yet.", "尚無花費紀錄。"),
    ("Spend unavailable.", "無法取得花費資料。"),
    ("unknown", "未知"),
    ("{} tokens", "{} 個 token"),
    ("Maximum council rounds", "每階段最多輪數"),
    ("Tokens and rounds must be positive whole numbers.", "Token 與輪數須為正整數。"),
    ("Saved for the next wish. Advanced research stays off until you turn it on.", "將套用於下一個願望；進階研究仍須自行開啟。"),
    ("Invalid budget: {} = {}. {}", "預算無效：{} = {}。{}"),
    // ux: begin storage label
    ("Storage…", "儲存空間…"),
    // ux: end
    ("Settings", "設定"),
    ("English", "English"),
    ("繁體中文", "繁體中文"),
    ("Claude Code", "Claude Code"),
    ("Codex", "Codex"),
    ("Check the environment and choose how Chronos looks.", "檢查環境，調整 Chronos 的語言與外觀。"),
    ("Environment", "環境檢查"),
    ("Re-check", "重新檢查"),
    ("Checking…", "檢查中…"),
    ("OK", "正常"),
    ("Warning", "注意"),
    ("Needs fixing", "需要修復"),
    ("Everything is ready", "一切就緒"),
    ("Ready. {} to look at when you have time.", "可以使用，另有 {} 項提醒。"),
    ("{} must be fixed before you can make a wish.", "有 {} 項必須先修復，才能許願。"),
    ("Checks have not run yet", "尚未執行檢查"),
    ("Results will appear here after the first check.", "完成第一次檢查後，結果會顯示在這裡。"),
    ("Install Claude Code, then run claude once to sign in.", "安裝 Claude Code，然後執行一次 claude 完成登入。"),
    ("Install the Codex CLI, then run codex once to sign in.", "安裝 Codex CLI，然後執行一次 codex 完成登入。"),
    (
        "Memory search needs SQLite 3.34 or later with FTS5. Reinstall Chronos.",
        "記憶搜尋需要 SQLite 3.34 以上版本並支援 FTS5，請重新安裝 Chronos。",
    ),
    (
        "Chronos could not write to its data folder. Check the folder's permissions, or set AXIOM_HOME to another folder.",
        "Chronos 無法寫入資料夾。請檢查資料夾權限，或用 AXIOM_HOME 指定其他資料夾。",
    ),
    (
        "Install PowerShell with: winget install --id Microsoft.PowerShell --exact --installer-type wix",
        "請用這個指令安裝 PowerShell：winget install --id Microsoft.PowerShell --exact --installer-type wix",
    ),
    ("Optional. Set up WSL so full test suites also run on Linux.", "非必要。設定 WSL 後，完整測試也會在 Linux 上跑。"),
    ("Optional. Chronos works without it.", "非必要，沒有它 Chronos 也能正常運作。"),
    ("Versions", "版本"),
    ("App", "應用程式"),
    ("Plugin", "外掛"),
    ("Does not match the app", "與應用程式不一致"),
    (
        "The plugin is {} but the app is {}. Install the same version of both.",
        "外掛是 {}，應用程式是 {}。請安裝相同版本。",
    ),
    ("Preferences", "偏好設定"),
    ("Language", "語言"),
    ("System", "跟隨系統"),
    ("Theme", "主題"),
    ("Light", "淺色"),
    ("Dark", "深色"),
    ("Reduce motion", "減少動態"),
    ("Turns off the particles and transitions.", "關閉粒子與過場動畫。"),
    ("Plain words", "白話翻譯"),
    ("Turns technical text into plain Traditional Chinese using Claude Haiku.", "使用 Claude Haiku 將技術文字轉成白話繁體中文。"),
    ("Summary board", "摘要看板"),
    ("luna", "luna"),
    ("Haiku", "Haiku"),
    ("Off", "關閉"),
    ("luna uses Codex quota, Haiku uses Claude quota, off costs nothing.", "luna 使用 Codex 額度，Haiku 使用 Claude 額度，關閉則不產生費用。"),
    ("Density", "密度"),
    ("Comfortable", "舒適"),
    ("Dense", "緊湊"),
    ("Mini window always on top", "迷你視窗永遠置頂"),
    ("Start at login", "登入時啟動"),
    ("Argon every round", "每輪皆使用 Argon"),
    ("Keeps the mini window above other windows.", "讓迷你視窗保持在其他視窗上方。"),
    ("Checking the environment…", "正在檢查環境…"),
    ("Try again", "再試一次"),
    ("Data folder", "資料存放位置"),
    ("Open", "開啟"),
    ("Settings could not be saved: {}", "無法儲存設定：{}"),
    ("Could not open the folder: {}", "無法開啟資料夾：{}"),
];

const CHECK_NAME_WIDTH: Pixels = super::components::LOG_LEVEL_WIDTH;

// Compare the current choice before calling a setter: reselecting must not save or add undo.
fn record(state: &Entity<AppState>, current: SettingPrior, choice: SettingPrior, cx: &mut App, setter: impl FnOnce(&mut App) -> SettingPrior) {
    if let Some(undo) = logic::record_if_changed(current, choice, || setter(cx)) {
        state.update(cx, |s, cx| { s.record_undo(undo); cx.notify(); });
    }
}
fn tooltip_text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| super::components::tooltip("settings-tooltip", text.clone(), None, window, cx)
}

const UNKNOWN: &str = "—";
const LOGIN_START_ID: &str = "login-start";
/// How long Re-check stays busy when the check list does not change.
const RECHECK_TIMEOUT: Duration = super::components::PENDING_TIMEOUT;
/// With no backend nothing will answer, so the button only acknowledges the press.
const RECHECK_ACKNOWLEDGE: Duration = super::components::LOG_SETTLE;

fn check_glyph(status: CheckStatus) -> UnitState {
    match status {
        CheckStatus::Ok => UnitState::Verified,
        CheckStatus::Warn => UnitState::Built,
        CheckStatus::Fail => UnitState::Failed,
    }
}

fn status_word(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Ok => "OK",
        CheckStatus::Warn => "Warning",
        CheckStatus::Fail => "Needs fixing",
    }
}

fn fix_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "claude" => "Install Claude Code, then run claude once to sign in.",
        "codex" => "Install the Codex CLI, then run codex once to sign in.",
        "sqlite fts5" => "Memory search needs SQLite 3.34 or later with FTS5. Reinstall Chronos.",
        "state" => "Chronos could not write to its data folder. Check the folder's permissions, or set AXIOM_HOME to another folder.",
        "pwsh" => "Install PowerShell with: winget install --id Microsoft.PowerShell --exact --installer-type wix",
        "linux" => "Optional. Set up WSL so full test suites also run on Linux.",
        "codegraph" => "Optional. Chronos works without it.",
        _ => return None,
    })
}

/// Most urgent first, keeping the order within each level.
fn by_urgency(checks: &[Check]) -> Vec<Check> {
    let rank = |check: &Check| match check.status {
        CheckStatus::Fail => 0,
        CheckStatus::Warn => 1,
        CheckStatus::Ok => 2,
    };
    let mut sorted = checks.to_vec();
    sorted.sort_by_key(rank);
    sorted
}

fn count(checks: &[Check], status: CheckStatus) -> usize {
    checks.iter().filter(|check| check.status == status).count()
}

/// The version inside a tool's output, such as `0.159.3` in `codex-cli 0.159.3`.
fn version_in(detail: &str) -> Option<&str> {
    detail
        .split_whitespace()
        .map(|word| word.trim_start_matches('v').trim_end_matches(|c: char| !c.is_ascii_alphanumeric()))
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'))
}

/// A failed check's text is an error message, so it says nothing about a version.
fn version_of(checks: &[Check], name: &str) -> Option<String> {
    let check = checks.iter().find(|check| check.name.eq_ignore_ascii_case(name))?;
    if check.status == CheckStatus::Fail {
        return None;
    }
    version_in(&check.detail).map(str::to_owned)
}

#[derive(Debug, PartialEq, Eq)]
struct Versions {
    app: String,
    plugin: Option<String>,
    claude: Option<String>,
    codex: Option<String>,
}

impl Versions {
    fn from_checks(checks: &[Check]) -> Self {
        Self {
            app: env!("CARGO_PKG_VERSION").to_owned(),
            plugin: version_of(checks, "plugin"),
            claude: version_of(checks, "claude"),
            codex: version_of(checks, "codex"),
        }
    }

    /// Only a version that is known can disagree.
    fn plugin_mismatch(&self) -> bool {
        self.plugin.as_ref().is_some_and(|plugin| *plugin != self.app)
    }
}

fn snapshot(checks: &[Check]) -> Vec<(SharedString, CheckStatus, SharedString)> {
    checks.iter().map(|check| (check.name.clone(), check.status, check.detail.clone())).collect()
}

struct Recheck {
    before: Vec<(SharedString, CheckStatus, SharedString)>,
    _timeout: Task<()>,
}

pub struct DoctorView {
    state: Entity<AppState>,
    data_folder: crate::base::Res<PathBuf>,
    recheck: Option<Recheck>,
    budget_inputs: [Entity<InputState>;1],
    codex_limit: Entity<InputState>,
    // ux: begin storage page
    storage_page: Option<Entity<storage::StoragePage>>,
    page_feed: super::data::Feed<adapter::SettingsSnapshot>,
    panic_pending: bool,
    // ux: end
}

fn data_folder_label(folder: &crate::base::Res<PathBuf>, isolated: bool) -> String {
    if isolated {
        return "~/.axiom".into();
    }
    folder.as_ref().map_or_else(ToString::to_string, |path| path.display().to_string())
}

impl DoctorView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            let done = this.recheck.as_ref().is_some_and(|recheck| recheck.before != snapshot(&state.read(cx).checks));
            if done {
                this.recheck = None;
            }
            this.follow_screen(cx);
            cx.notify();
        })
        .detach();
        cx.observe_global::<Store>(|this, cx| this.follow_screen(cx)).detach();
        let rounds = Store::current(cx).council_budgets.rounds.clone();
        let budget_inputs = [cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(rounds, window, cx);
            input
        })];
        cx.subscribe(&budget_inputs[0], |_, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                Store::edit(cx, |s| s.council_budgets.set(logic::ROUNDS_INDEX, value));
                cx.notify();
            }
        }).detach();
        let value = Store::current(cx).codex_max_parallel.clone();
        let codex_limit = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(value, window, cx);
            input
        });
        cx.subscribe(&codex_limit, |_, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                Store::edit(cx, |s| s.codex_max_parallel = value);
                cx.notify();
            }
        }).detach();
        // ux: begin initialize policy
        state.update(cx, |state, cx| extreme::install_policy(state, cx));
        let data_folder = settings::axiom_home();
        let page_feed = super::data::Feed::spawn("settings.page", adapter::SettingsSource(data_folder.clone(), state.read(cx).ux.seams.turn_policy.clone()), super::components::POLL_INTERVAL, cx);
        page_feed.observe(cx);
        page_feed.set_active(logic::settings_shown(state.read(cx), Store::current(cx).mode));
        Self { state, data_folder, recheck: None, budget_inputs, codex_limit, storage_page: None, page_feed, panic_pending: false }
        // ux: end
    }

    /// The settings feed polls only while Settings is drawn, which the screen, an open page and the
    /// window mode decide, so this runs on every AppState and Store change.
    fn follow_screen(&self, cx: &App) {
        self.page_feed.set_active(logic::settings_shown(self.state.read(cx), Store::current(cx).mode));
    }

    fn start_recheck(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let before = snapshot(&state.checks);
        let wait = if state.backend.is_some() { RECHECK_TIMEOUT } else { RECHECK_ACKNOWLEDGE };
        self.state.update(cx, |state, cx| state.recheck(cx));
        let timeout = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.recheck = None;
                cx.notify();
            });
        });
        self.recheck = Some(Recheck { before, _timeout: timeout });
        cx.notify();
    }

    fn open_data_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.data_folder.clone();
        cx.spawn_in(window, async move |_, cx| {
            let made = cx.background_spawn(async move {
                let path = folder.map_err(|e| e.to_string())?;
                adapter::ensure_folder(&path).map_err(|e| e.to_string())?;
                Ok::<_, String>(path)
            }).await;
            let _ = cx.update(|window, cx| match made {
                Ok(path) => crate::desktop::targets::place::open_with_system(&path, cx),
                Err(error) => {
                    let message = fill(tr(cx, T, "Could not open the folder: {}"), &[&error]);
                    let t = cx.tokens();
                    super::components::notify(window, cx, Notification::new("folder-error", message, NotificationKind::Warning, &t));
                }
            });
        })
        .detach();
    }

    fn environment(&self, checks: &[Check], panel: &PanelState, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let checking = self.recheck.is_some();
        let failed = count(checks, CheckStatus::Fail);
        let warned = count(checks, CheckStatus::Warn);
        let (summary, color): (String, Hsla) = if checks.is_empty() {
            (tr(cx, T, "Checks have not run yet").into(), t.muted)
        } else if failed > 0 {
            (fill(tr(cx, T, "{} must be fixed before you can make a wish."), &[&failed.to_string()]), t.fail)
        } else if warned > 0 {
            (fill(tr(cx, T, "Ready. {} to look at when you have time."), &[&warned.to_string()]), t.muted)
        } else {
            (tr(cx, T, "Everything is ready").into(), t.ok)
        };
        let recheck = Button::new("recheck", if checking { tr(cx, T, "Checking…") } else { tr(cx, T, "Re-check") }, &t)
                .variant(ButtonVariant::Secondary)
                .leading_icon(IconName::RefreshCw)
                .loading(checking)
                .on_click(cx.listener(|this, _, _, cx| this.start_recheck(cx)));
        let d = theme::density(cx);
        let rows = || v_flex().children(by_urgency(checks).iter().enumerate().map(|(index, check)| check_row(index, check, cx)));
        let retry_state = self.state.clone();
        let retry = || Button::new("retry-checks", tr(cx, T, "Try again"), &t).variant(ButtonVariant::Secondary)
            .on_click(move |_, _, cx| retry_state.update(cx, |state, cx| state.retry(FeedKind::Checks, cx)));
        let body = match logic::checks_view(panel) {
            logic::ChecksView::Loading => div().py(theme::space(d, Step::Lg)).text_size(theme::font(d, TypeSize::Body))
                .text_color(t.muted).child(tr(cx, T, "Checking the environment…")).into_any_element(),
            logic::ChecksView::Empty => ornament::empty_state(&t, tr(cx, T, "Checks have not run yet").into(), tr(cx, T, "Results will appear here after the first check.").into()).into_any_element(),
            logic::ChecksView::Ready => rows().into_any_element(),
            logic::ChecksView::Failed(message) => v_flex().gap(theme::space(d, Step::Sm)).child(ornament::stale_note(&t, message)).child(retry()).into_any_element(),
            logic::ChecksView::Stale(message) => v_flex().gap(theme::space(d, Step::Sm)).child(ornament::stale_note(&t, message)).child(retry()).child(rows()).into_any_element(),
        };
        card(&t, tr(cx, T, "Environment"), Some(recheck.into_any_element()), d)
            .when(matches!(panel, PanelState::Ready | PanelState::Stale(_)), |this| this.child(div().text_size(theme::font(d, TypeSize::Body)).text_color(color).pb(theme::space(d, Step::Xs)).child(summary)))
            .child(body)
    }

    fn versions(&self, checks: &[Check], cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let versions = Versions::from_checks(checks);
        let mismatch = versions.plugin_mismatch().then(|| {
            fill(
                tr(cx, T, "The plugin is {} but the app is {}. Install the same version of both."),
                &[versions.plugin.as_deref().unwrap_or(UNKNOWN), &versions.app],
            )
        });
        let d = theme::density(cx);
        card(&t, tr(cx, T, "Versions"), None, d)
            .child(version_row(&t, d, tr(cx, T, "App"), Some(versions.app.clone()), None))
            .child(version_row(
                &t, d,
                tr(cx, T, "Plugin"),
                versions.plugin.clone(),
                mismatch.is_some().then(|| tr(cx, T, "Does not match the app")),
            ))
            .child(version_row(&t, d, tr(cx, T, "Claude Code"), versions.claude.clone(), None))
            .child(version_row(&t, d, tr(cx, T, "Codex"), versions.codex.clone(), None))
            .when_some(mismatch, |this, message| this.child(div().pt(theme::space(d, Step::Sm)).child(Alert::new("version-mismatch", tr(cx, T, "Warning"), message, &t).tone(super::components::TagTone::Warning))))
    }

    fn budgets(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let rounds = &Store::current(cx).council_budgets.rounds;
        let error = (!logic::valid_rounds(rounds)).then(|| fill(tr(cx, T, "Invalid budget: {} = {}. {}"), &[
            tr(cx, T, "Maximum council rounds"), &format!("{rounds:?}"), tr(cx, T, "Tokens and rounds must be positive whole numbers."),
        ]));
        let snapshot = self.page_feed.snapshot();
        let (rows, status) = match snapshot.value.as_ref().map(|s| s.spend.as_deref()) {
            Some(Ok(rows)) => (rows, rows.is_empty().then_some("No spend recorded yet.")),
            _ => (&[][..], Some("Spend unavailable.")),
        };
        card(&t, tr(cx, T, "Advanced research budgets"), None, d)
            .when_some(status, |this, message| this.child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted)
                .child(tr(cx, T, message))))
            .children(rows.iter().enumerate().map(|(i, row)| {
                let dollars = if row.dollars == spend::UNKNOWN { tr(cx, T, "unknown") } else { &row.dollars };
                let count = if row.tokens == spend::UNKNOWN { tr(cx, T, "unknown") } else { &row.tokens };
                let tokens = fill(tr(cx, T, "{} tokens"), &[count]);
                ListRow::new(("council-spend", i), row.member.clone(), &t)
                    .child(h_flex().gap(theme::space(d, Step::Sm)).text_size(theme::font(d, TypeSize::Body)).text_color(t.muted)
                        .child(dollars.to_owned()).child(tokens))
            }))
            .child(preference_row(&t, d, tr(cx, T, "Maximum council rounds"), None,
                div().w(super::components::SETTINGS_FIELD_WIDTH).child(TextField::new(("council-budget", logic::ROUNDS_INDEX), &self.budget_inputs[0], &t))))
            .child(div().text_size(theme::font(d,TypeSize::Caption)).text_color(t.muted).child(tr(cx,T,"Saved for the next wish. Advanced research stays off until you turn it on.")))
            .when_some(error,|this,error|this.child(div().id("council-budget-error").text_size(theme::font(d,TypeSize::Caption)).text_color(t.fail).child(error.clone().test_text(error)).test_support()))
    }

    fn preferences(&self, reduce_motion: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let prefs = Store::current(cx);
        let limit_error = prefs.codex_limit().err().map(|e| fill(tr(cx, T, "Invalid limit: {} = {}. {}"), &[e.variable, &format!("{:?}", e.value), tr(cx, T, e.reason)]));
        let languages = [("lang-system", tr(cx, T, "System"), LanguageChoice::System), ("lang-zh", tr(cx, T, "繁體中文"), LanguageChoice::ZhTw), ("lang-en", tr(cx, T, "English"), LanguageChoice::English)];
        let themes = [("theme-system", tr(cx, T, "System"), ThemeChoice::System), ("theme-light", tr(cx, T, "Light"), ThemeChoice::Light), ("theme-dark", tr(cx, T, "Dark"), ThemeChoice::Dark)];
        let boards = [("board-luna", tr(cx, T, "luna"), BoardChoice::Luna), ("board-haiku", tr(cx, T, "Haiku"), BoardChoice::Haiku), ("board-off", tr(cx, T, "Off"), BoardChoice::Off)];
        let densities = [("density-comfortable", tr(cx, T, "Comfortable"), Density::Comfortable), ("density-dense", tr(cx, T, "Dense"), Density::Dense)];
        let folder: SharedString = data_folder_label(&self.data_folder, super::targets::place::installed(cx).is_some()).into();
        let error = Store::last_error(cx).map(|error| fill(tr(cx, T, "Settings could not be saved: {}"), &[&error]));
        card(&t, tr(cx, T, "Preferences"), None, d)
            // ux: begin storage and extreme preferences
            .when(self.state.read(cx).ux.seams.storage.is_some(), |this| this.child(div().id("settings-storage-label").test_support().child(Button::new("settings-storage", tr(cx, T, "Storage…"), &t).accessibility_label(tr(cx, T, "Storage…")).on_click({
                let state = self.state.clone(); move |_, _, cx| state.update(cx, |s, cx| s.open_page(super::ux::Page::Storage, cx))
            }).test_text(tr(cx, T, "Storage…")))))
            // ux: end
            .child(preference_row(&t, d, tr(cx, T, "Codex parallel limit"), None,
                div().w(super::components::SETTINGS_FIELD_WIDTH).child(TextField::new("codex-parallel-limit", &self.codex_limit, &t))))
            .when_some(limit_error, |this, error| this.child(div().id("codex-parallel-error").text_size(theme::font(d, TypeSize::Caption)).text_color(t.fail).child(error.clone().test_text(error)).test_support()))
            .child(preference_row(&t, d, tr(cx, T, "Language"), None,
                h_flex().id("language").children(languages.map(|(id, label, choice)| {
                    let state = self.state.clone();
                    segment(id, label, choice == prefs.language, cx).on_click(move |_, window, cx| {
                        record(&state, SettingPrior::Language(Store::current(cx).language), SettingPrior::Language(choice), cx, |cx| settings::set_language(choice, window, cx));
                    })
                }))))
            .child(preference_row(&t, d, tr(cx, T, "Theme"), None,
                h_flex().id("theme").children(themes.map(|(id, label, choice)| {
                    let state = self.state.clone();
                    segment(id, label, choice == prefs.theme, cx).on_click(move |_, window, cx| {
                        record(&state, SettingPrior::Theme(Store::current(cx).theme), SettingPrior::Theme(choice), cx, |cx| settings::set_theme(choice, window, cx));
                    })
                }))))
            .child(preference_row(&t, d, tr(cx, T, "Summary board"), Some(tr(cx, T, "luna uses Codex quota, Haiku uses Claude quota, off costs nothing.")),
                h_flex().id("board").children(boards.map(|(id, label, choice)| {
                    let state = self.state.clone();
                    segment(id, label, choice == prefs.board, cx).on_click(move |_, _, cx| {
                        record(&state, SettingPrior::Board(Store::current(cx).board), SettingPrior::Board(choice), cx, |cx| settings::set_board(choice, cx));
                    })
                }))))
            .child(preference_row(&t, d, tr(cx, T, "Density"), None,
                h_flex().id("density").children(densities.map(|(id, label, choice)| {
                    let state = self.state.clone();
                    segment(id, label, choice == prefs.density, cx).on_click(move |_, _, cx| {
                        record(&state, SettingPrior::Density(Store::current(cx).density), SettingPrior::Density(choice), cx, |cx| settings::set_density(choice, cx));
                    })
                }))))
            .child(preference_row(&t, d, tr(cx, T, "Argon every round"), None, {
                let home = self.data_folder.clone();
                let state = self.state.clone();
                let feed = self.page_feed.clone();
                Toggle::new("argon-every-round", tr(cx, T, "Argon every round"), &t).switch_only()
                    .checked(self.page_feed.snapshot().value.as_ref().is_some_and(|s| s.argon))
                    .on_change(move |on, _, cx| {
                        let home = home.clone(); let state = state.clone(); let feed = feed.clone();
                        cx.spawn(async move |cx| {
                            let result = cx.background_spawn(async move { home.and_then(|home| adapter::set_argon(&home, on)) }).await;
                            let _ = cx.update(|cx| {
                                state.update(cx, |state, cx| {
                                    if let Err(error) = result { state.report(super::model::Action::Engine, None, error.message); }
                                    cx.notify();
                                });
                                feed.retry();
                            });
                        }).detach();
                    })
            }))
            .child(preference_row(&t, d, tr(cx, T, "Start at login"), None, {
                let state = self.state.clone();
                Toggle::new(LOGIN_START_ID, tr(cx, T, "Start at login"), &t).switch_only()
                    .checked(settings::login_start(self.state.read(cx)))
                    .on_change(move |on, _, cx| state.update(cx, |state, cx| { settings::set_login_start(state, on); cx.notify(); }))
            }))
            .child(preference_row(&t, d, tr(cx, T, "Mini window always on top"), Some(tr(cx, T, "Keeps the mini window above other windows.")), {
                let state = self.state.clone();
                Toggle::new("mini-on-top", tr(cx, T, "Mini window always on top"), &t).switch_only().checked(prefs.mini_on_top).on_change(move |on, _, cx| {
                    record(&state, SettingPrior::MiniOnTop(Store::current(cx).mini_on_top), SettingPrior::MiniOnTop(on), cx, |cx| settings::set_mini_on_top(on, cx));
                })
            }))
            .child(preference_row(&t, d, tr(cx, T, "Reduce motion"), Some(tr(cx, T, "Turns off the particles and transitions.")), {
                let state = self.state.clone();
                Toggle::new("reduce-motion", tr(cx, T, "Reduce motion"), &t).switch_only().checked(reduce_motion).on_change(move |on, _, cx| {
                    record(&state, SettingPrior::ReduceMotion(Some(state.read(cx).reduce_motion)), SettingPrior::ReduceMotion(Some(on)), cx, |cx| settings::set_reduce_motion(on, &state, cx));
                })
            }))
            .child(preference_row(&t, d, tr(cx, T, "Plain words"), Some(tr(cx, T, "Turns technical text into plain Traditional Chinese using Claude Haiku.")), {
                let state = self.state.clone();
                Toggle::new("plain-words", tr(cx, T, "Plain words"), &t).switch_only().checked(prefs.plain_words).on_change(move |on, _, cx| {
                    record(&state, SettingPrior::PlainWords(Store::current(cx).plain_words), SettingPrior::PlainWords(on), cx, |cx| adapter::set_plain_words(on, cx));
                })
            }))
            .child(v_flex().gap(theme::space(d, Step::Xs)).pt(theme::space(d, Step::Sm))
                .child(div().text_size(theme::font(d, TypeSize::Body)).child(tr(cx, T, "Data folder")))
                .child(h_flex().gap(theme::space(d, Step::Sm)).child(div().id("data-folder").flex_1().min_w_0()
                    .text_size(theme::font(d, TypeSize::Body)).text_color(t.muted).truncate()
                    .tooltip({ let folder = folder.clone(); move |window, cx| super::components::tooltip("folder-tip", folder.clone(), None, window, cx) }).child(folder))
                    .child(Button::new("open-data-folder", tr(cx, T, "Open"), &t).leading_icon(IconName::FolderOpen)
                        .on_click(cx.listener(|this, _, window, cx| this.open_data_folder(window, cx))))))
            .when_some(error, |this, message| this.child(div().pt(theme::space(d, Step::Sm)).child(Alert::new("save-failed", tr(cx, T, "Warning"), message, &t).tone(super::components::TagTone::Warning))))
    }

}

fn card(t: &Tokens, title: &'static str, action: Option<AnyElement>, d: Density) -> Stateful<Div> {
    ornament::frame(t, t.border, t.surface)
        .id(title)
        .flex()
        .flex_col()
        .p(theme::space(d, Step::Lg))
        .gap(theme::space(d, Step::Xs))
        .child(
            h_flex()
                .justify_between()
                .gap(theme::space(d, Step::Sm))
                .child(ornament::section_label(t, title).flex_1().min_w_0())
                .children(action),
        )
}

/// One option of a segmented choice. The chosen one is filled, so it reads without relying on hue.
fn segment(id: &'static str, label: &'static str, chosen: bool, cx: &App) -> Button {
    let t = cx.tokens();
    Button::new(id, label, &t).selected(chosen).variant(if chosen { ButtonVariant::Primary } else { ButtonVariant::Secondary })
}

fn check_row(index: usize, check: &Check, cx: &App) -> AnyElement {
    let t = cx.tokens();
    let d = theme::density(cx);
    let color = t.check(check.status);
    let hint = (check.status != CheckStatus::Ok).then(|| fix_hint(&check.name)).flatten();
    let detail = check.detail.clone();
    v_flex()
        .py(theme::space(d, Step::Sm))
        .gap(theme::space(d, Step::Xs))
        .when(index != 0, |row| row.border_t_1().border_color(t.border.opacity(super::components::FRAME_BORDER_OPACITY)))
        .child(
            h_flex()
                .gap(theme::space(d, Step::Sm))
                .child(div().id(("check-status", index)).tooltip(tooltip_text(tr(cx, T, status_word(check.status)))).child(ornament::glyph(check_glyph(check.status), f32::from(theme::font(d, TypeSize::Title)), color, 0.0)))
                .child(div().w(CHECK_NAME_WIDTH).flex_shrink_0().text_size(theme::font(d, TypeSize::Body)).truncate().child(check.name.clone()))
                .child(
                    div()
                        .id(("check-detail", index))
                        .flex_1()
                        .min_w_0()
                        .text_size(theme::font(d, TypeSize::Body))
                        .text_color(t.muted)
                        .truncate()
                        .tooltip({
                            let detail = detail.clone();
                            move |window, cx| super::components::tooltip("check-detail-tip", detail.clone(), None, window, cx)
                        })
                        .child(detail),
                )
                .child(div().flex_shrink_0().text_size(theme::font(d, TypeSize::Caption)).text_color(color).child(tr(cx, T, status_word(check.status)))),
        )
        .when_some(hint, |this, hint| {
            this.child(div().pl(theme::space(d, Step::Xl)).text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, hint)))
        })
        .into_any_element()
}

fn version_row(t: &Tokens, d: Density, name: &'static str, version: Option<String>, problem: Option<&'static str>) -> impl IntoElement {
    h_flex()
        .h(theme::row_height(d))
        .justify_between()
        .text_size(theme::font(d, TypeSize::Body))
        .child(div().text_color(t.muted).child(name))
        .child(
            h_flex()
                .gap(theme::space(d, Step::Xs))
                .when_some(problem, |this, problem| {
                    this.text_color(t.review)
                        .child(div().id("version-warning-icon").tooltip(tooltip_text(problem)).child(Icon::new("version-warning", IconName::TriangleAlert, t).size(Step::Md).color(IconColor::Warning)))
                        .child(div().text_size(theme::font(d, TypeSize::Caption)).child(problem))
                })
                .child(version.unwrap_or_else(|| UNKNOWN.to_owned())),
        )
}

fn preference_row(t: &Tokens, d: Density, name: &'static str, description: Option<&'static str>, control: impl IntoElement) -> impl IntoElement {
    h_flex()
        .id(name)
        .test_support()
        .w_full()
        .items_center()
        .py(theme::space(d, Step::Xs))
        .gap(theme::space(d, Step::Lg))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(theme::font(d, TypeSize::Body)).child(name))
                .when_some(description, |this, text| this.child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(text))),
        )
        .child(div().flex_shrink_0().child(control))
}

impl Render for DoctorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // ux: begin storage routing
        if self.state.read(cx).ux.page == Some(super::ux::Page::Storage) {
            let page = self.storage_page.get_or_insert_with(|| cx.new(|cx| storage::StoragePage::new(self.state.clone(), cx)));
            return page.clone().into_any_element();
        }
        self.storage_page = None;
        // ux: end
        let t = cx.tokens();
        let state = self.state.read(cx);
        let checks = state.checks.clone();
        let reduce_motion = state.reduce_motion;
        let panel = panel_state(&state.feeds.checks, checks.is_empty());
        let d = theme::density(cx);
        let columns = logic::settings_columns(window.viewport_size().width);
        let cards = logic::split(columns).into_iter().map(|column| {
            let children = column.into_iter().map(|card| match card {
                logic::Card::Environment => self.environment(&checks, &panel, cx).into_any_element(),
                logic::Card::Versions => self.versions(&checks, cx).into_any_element(),
                logic::Card::Budgets => self.budgets(cx).into_any_element(),
                logic::Card::Preferences => self.preferences(reduce_motion, cx).into_any_element(),
            }).collect::<Vec<_>>();
            v_flex().w_full().min_w_0().gap(theme::space(d, Step::Xl)).children(children)
        }).collect::<Vec<_>>();
        let span = crate::desktop::layout::grid::SECESSION_COLUMNS / u8::try_from(cards.len().max(1)).unwrap_or(1);
        let cards = cards.into_iter().enumerate().map(|(i, column)| crate::desktop::layout::grid::span(i, span, column));
        let content = div().id("settings.page").test_support().w_full().child(
            v_flex().w_full().max_w(theme::READ_WIDTH * if columns == 1 { 1.5 } else { 2.5 })
                .p(theme::space(d, Step::Xl)).gap(theme::space(d, Step::Xl))
                .child(v_flex().gap(theme::space(d, Step::Xs))
                    .child(ornament::page_title(&t, tr(cx, T, "Settings")))
                    .child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted).child(tr(cx, T, "Check the environment and choose how Chronos looks."))))
                .child(extreme::settings_row(Store::current(cx).ux.extreme, self.page_feed.snapshot().value.as_ref().and_then(|s| s.fast_cost), *cx.global::<super::i18n::Lang>(), &t, d, {
                    let state = self.state.clone(); std::rc::Rc::new(move |on, _, cx| state.update(cx, |s, cx| s.set_extreme(on, cx)))
                }))
                .child(crate::desktop::layout::grid::eight_row("settings-grid", d).children(cards)),
        )
        // ux: begin storage routing return
        .into_any_element();
        let active = super::data::faults::active("settings.page", cx) == Some(super::data::faults::Fault::Panic);
        if active { self.panic_pending = true; }
        let mut state = self.page_feed.snapshot().state;
        if self.panic_pending && !active {
            state = super::components::panel::PanelState::Failed { reason: "Panel rendering failed".into() };
        }
        let outer_id = if matches!(state, super::components::panel::PanelState::Ready) && !active { "settings" } else { "settings.page" };
        div().id(outer_id).test_support().size_full().overflow_y_scrollbar().child(super::components::panel::Panel::new("settings.page", &state)
            .retry(cx.listener(|this, _, _, cx| { this.panic_pending = false; this.page_feed.retry(); cx.notify(); }))
            .content(move |_, _| content))
            .into_any_element()
        // ux: end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Named, because the glob above also brings in gpui's own `test` macro.
    use std::prelude::v1::test;

    fn check(name: &'static str, status: CheckStatus, detail: &'static str) -> Check {
        Check { name: name.into(), status, detail: detail.into() }
    }

    #[test]
    fn review_settings_hides_the_isolated_home_path() {
        let folder = Ok(PathBuf::from("sample-test-home").join("private-segment"));
        assert!(!data_folder_label(&folder, true).contains("private-segment"),
            "isolated Settings must not display its private home path");
        assert!(data_folder_label(&folder, false).contains("private-segment"));
    }

    #[test]
    fn check_glyphs_match_statuses_and_are_distinct() {
        let ok = check_glyph(CheckStatus::Ok);
        let warn = check_glyph(CheckStatus::Warn);
        let fail = check_glyph(CheckStatus::Fail);
        assert_eq!(ok, UnitState::Verified);
        assert_eq!(warn, UnitState::Built);
        assert_eq!(fail, UnitState::Failed);
        assert_ne!(ok, warn);
        assert_ne!(ok, fail);
        assert_ne!(warn, fail);
    }

    #[test]
    fn versions_are_read_out_of_tool_output() {
        assert_eq!(version_in("2.1.317 (Claude Code)"), Some("2.1.317"));
        assert_eq!(version_in("codex-cli 0.159.3"), Some("0.159.3"));
        assert_eq!(version_in("v1.0.0"), Some("1.0.0"));
        assert_eq!(version_in("1.2.3-beta.1 (build)"), Some("1.2.3-beta.1"));
        assert_eq!(version_in("0.9.4, installed"), Some("0.9.4"));
        assert_eq!(version_in("not on PATH"), None);
        assert_eq!(version_in(""), None);
    }

    #[test]
    fn a_version_comes_only_from_a_check_that_did_not_fail() {
        let checks = [
            check("Claude", CheckStatus::Ok, "2.1.317 (Claude Code)"),
            check("codex", CheckStatus::Fail, "codex 0.1.0 crashed"),
        ];
        assert_eq!(version_of(&checks, "claude").as_deref(), Some("2.1.317"));
        assert_eq!(version_of(&checks, "codex"), None);
        assert_eq!(version_of(&checks, "plugin"), None);
    }

    #[test]
    fn unknown_versions_never_count_as_a_mismatch() {
        let unknown = Versions { app: "1.0.0".into(), plugin: None, claude: None, codex: None };
        assert!(!unknown.plugin_mismatch());
        let same = Versions { plugin: Some("1.0.0".into()), ..unknown };
        assert!(!same.plugin_mismatch());
        let different = Versions { plugin: Some("0.9.4".into()), ..same };
        assert!(different.plugin_mismatch());
    }

    #[test]
    fn the_app_version_is_always_known() {
        let versions = Versions::from_checks(&[]);
        assert_eq!(versions.app, env!("CARGO_PKG_VERSION"));
        assert_eq!((versions.plugin, versions.claude, versions.codex), (None, None, None));
    }

    #[test]
    fn problems_come_first_and_keep_their_order() {
        let checks = [
            check("a", CheckStatus::Ok, ""),
            check("b", CheckStatus::Warn, ""),
            check("c", CheckStatus::Fail, ""),
            check("d", CheckStatus::Ok, ""),
            check("e", CheckStatus::Fail, ""),
        ];
        let names: Vec<_> = by_urgency(&checks).iter().map(|c| c.name.to_string()).collect();
        assert_eq!(names, ["c", "e", "b", "a", "d"]);
    }

    #[test]
    fn a_changed_check_is_visible_in_the_snapshot() {
        let before = snapshot(&[check("claude", CheckStatus::Fail, "missing")]);
        assert_eq!(before, snapshot(&[check("claude", CheckStatus::Fail, "missing")]));
        assert_ne!(before, snapshot(&[check("claude", CheckStatus::Ok, "2.1.317")]));
    }

    #[test]
    fn every_translation_key_used_here_exists() {
        let source = include_str!("doctor.rs");
        let used = regex::Regex::new(r#"tr\(cx, T, "((?:[^"\\]|\\.)*)"\)"#).unwrap();
        for capture in used.captures_iter(source) {
            assert!(T.iter().any(|(en, _)| *en == &capture[1]), "missing translation: {}", &capture[1]);
        }
        for status in [CheckStatus::Ok, CheckStatus::Warn, CheckStatus::Fail] {
            assert!(T.iter().any(|(en, _)| *en == status_word(status)));
        }
        for name in ["claude", "codex", "sqlite fts5", "state", "pwsh", "linux", "codegraph"] {
            let hint = fix_hint(name).unwrap();
            assert!(T.iter().any(|(en, _)| *en == hint), "missing translation: {hint}");
        }
    }
}

#[cfg(test)]
mod accept;

#[cfg(test)] mod ux_accept;
