//! The Run screen: the wish, the stage rail, three resizable columns and the control bar,
//! plus what surrounds them: setup problems, no runs yet, and the summary when a run ends.
pub(super) mod board;
mod activity;
mod notices;
mod cards;
mod columns;
mod stages;
use stages::{stage_name, stage_rail};
mod details;
mod status;
mod adapter_status;
mod assembly;
use crate::desktop::components::{Button, ButtonVariant, Tag, Progress};
use crate::desktop::{data, layout};
use super::i18n::{fill, tr, translate, Lang, Table};
use super::model::{
    board_runs_with_prefs, needs_you, panel_state, AppState, Check, CheckStatus, NeedKind, Phase, Run,
    RunStatus, Screen, Selection, TextSource, UnitState, Usage, FeedKind,
};
use super::model::facade::{settings, usage, work};
use super::theme::{self, Density, Step, TypeSize, Tokened as _, Tokens};
use super::motion::{self, Pace};
use super::{ornament, todo::Todo};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{base::TestTextExt as _, *};
use gpui_kit::component::ElementExt as _;
use std::collections::HashSet;
use std::path::PathBuf;
const BOARD_CARD_SHARE: f32 = 0.30;
const LINE_HEIGHT_RATIO: f32 = 1.6;
const AUXILIARY_MAX_SHARE: f32 = 0.5;
const FIRST_DAY_BORDER_OPACITY: f32 = 0.3;
const BRIEF_WASH_OPACITY: f32 = 0.08;
const DETAIL_OVERVIEW_MIN: f32 = 315.0;
const FULL_TEST: &str = "Full test";
const UNKNOWN: &str = "—";
const LONG_TEXT_CHARS: usize = 20_000;
fn board_card_max_height(details_height: f32) -> f32 {
    if details_height.is_finite() && details_height >= 0.0 { details_height * BOARD_CARD_SHARE } else { 0.0 }
}
fn board_card_budget(details_height: f32) -> f32 {
    if details_height.is_finite() && details_height >= 0.0 {
        (details_height - DETAIL_OVERVIEW_MIN).max(0.0).min(board_card_max_height(details_height))
    } else { 0.0 }
}
/// Subtract the control bar's real height so layout does not depend on a fake height.
fn layout_height(details_height: f32, seam_installed: bool, padding: f32) -> f32 {
    let threshold = DETAIL_OVERVIEW_MIN + board::STRIP_ROW_HEIGHT;
    if seam_installed && details_height.is_finite() && details_height >= threshold {
        (details_height - f32::from(work::RUNNING_ENTRY_HEIGHT) - padding).max(threshold)
    } else { details_height }
}

#[derive(Debug, PartialEq)]
enum BoardMode { Card, Strip }

#[derive(Debug, PartialEq)]
struct BoardLayout {
    mode: BoardMode,
    visible: usize,
    max_height: f32,
    min_height: f32,
}

fn board_layout(details_height: f32, run_count: usize, needs_count: usize, padding: f32) -> Option<BoardLayout> {
    if run_count == 0 { return None; }
    let max_height = board_card_budget(details_height);
    let visible = board::compact_visible_count(run_count, max_height, padding);
    let min_height = 2.0 * padding + board::COMPACT_CARD_ESTIMATE
        + if visible < run_count { padding + board::MORE_ROW_HEIGHT } else { 0.0 };
    if max_height >= min_height {
        return Some(BoardLayout { mode: BoardMode::Card, visible, max_height, min_height });
    }
    if details_height < DETAIL_OVERVIEW_MIN + board::STRIP_ROW_HEIGHT || !details_height.is_finite() { return None; }
    if needs_count == 0 { return None; }
    Some(BoardLayout { mode: BoardMode::Strip, visible: 1, max_height: board::STRIP_ROW_HEIGHT, min_height: board::STRIP_ROW_HEIGHT })
}

mod text;
use text::TEXT;

#[derive(Clone, Copy, Debug)]
struct ChromeHeights { brief: Pixels, header: Pixels, rail: Pixels }

fn caption_line(d: Density) -> Pixels {
    let height = (f32::from(theme::font(d, TypeSize::Caption)) * LINE_HEIGHT_RATIO).ceil();
    px(height)
}

fn chrome_heights(d: Density) -> ChromeHeights {
    ChromeHeights {
        brief: theme::row_height(d),
        header: theme::row_height(d) * 2.,
        rail: caption_line(d) * 2. + theme::space(d, Step::Sm) * 2.,
    }
}

fn focus_target(mode: settings::WindowMode) -> Option<settings::FocusPanel> {
    match mode { settings::WindowMode::Focus(panel) => Some(panel), _ => None }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FullTest {
    Passed,
    Failed,
    NotRun,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Clean,
    NotVerified,
    TestFailed,
    TestNotRun,
    NoUnits,
}

/// What a finished run actually achieved. Only a verified unit counts.
#[derive(Clone, Debug, PartialEq)]
struct Summary {
    verified: usize,
    total: usize,
    /// Indices into `Run::units`, the most urgent first.
    unverified: Vec<usize>,
    full_test: FullTest,
    full_test_note: Option<SharedString>,
    verdict: Verdict,
}

impl Summary {
    fn of(run: &Run) -> Self {
        let mut unverified: Vec<usize> = (0..run.units.len())
            .filter(|&i| run.units[i].state != UnitState::Verified)
            .collect();
        unverified.sort_by_key(|&i| urgency(run.units[i].state));
        let total = run.units.len();
        let test_stage = run.stages.iter().find(|s| s.name.eq_ignore_ascii_case(FULL_TEST));
        let full_test = match test_stage.map(|s| s.phase) {
            Some(Phase::Done) => FullTest::Passed,
            Some(Phase::Failed) => FullTest::Failed,
            Some(_) => FullTest::NotRun,
            None => FullTest::Unknown,
        };
        let verdict = if total == 0 {
            Verdict::NoUnits
        } else if !unverified.is_empty() {
            Verdict::NotVerified
        } else {
            match full_test {
                FullTest::Failed => Verdict::TestFailed,
                FullTest::NotRun => Verdict::TestNotRun,
                FullTest::Passed | FullTest::Unknown => Verdict::Clean,
            }
        };
        Self {
            verified: total - unverified.len(),
            total,
            unverified,
            full_test,
            full_test_note: test_stage.and_then(|s| s.note.clone()),
            verdict,
        }
    }

    fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.
        } else {
            self.verified as f32 / self.total as f32 * 100.
        }
    }

    fn headline(&self) -> (&'static str, Option<usize>) {
        match self.verdict {
            Verdict::Clean => ("Every unit is verified", None),
            Verdict::NotVerified if self.unverified.len() == 1 => ("1 unit is not verified", None),
            Verdict::NotVerified => ("{n} units are not verified", Some(self.unverified.len())),
            Verdict::TestFailed => ("Every unit is verified, but the full test failed", None),
            Verdict::TestNotRun => ("Every unit is verified, but the full test did not run", None),
            Verdict::NoUnits => ("No units were recorded for this wish", None),
        }
    }
}

fn urgency(state: UnitState) -> u8 {
    match state {
        UnitState::Failed => 0,
        UnitState::Built => 1,
        UnitState::Running => 2,
        UnitState::Pending => 3,
        UnitState::Verified => 4,
    }
}

/// The wish on one line. Bounded first, so a pasted document cannot stall text layout.
fn one_line(text: &str, limit: usize) -> SharedString {
    let start: String = text.trim_start().chars().take(limit).collect();
    start.split_whitespace().collect::<Vec<_>>().join(" ").into()
}

/// The start of `text` and whether anything was cut off.
fn beginning(text: &str, limit: usize) -> (&str, bool) {
    match text.char_indices().nth(limit) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

fn cost_text(usd: Option<f64>) -> SharedString {
    match usd {
        Some(value) if value.is_finite() && value >= 0. => format!("${value:.2}").into(),
        _ => UNKNOWN.into(),
    }
}

fn unpriced_models(usage: &Usage) -> Vec<SharedString> {
    usage.unpriced()
}

fn required_failures(checks: &[Check]) -> Vec<&Check> {
    checks.iter().filter(|c| c.status == CheckStatus::Fail).collect()
}

fn fix_hint(check: &str) -> Option<&'static str> {
    match check {
        "claude" => Some("Install Claude Code and sign in with `claude`."),
        "codex" => Some("Install the Codex CLI and sign in."),
        "sqlite fts5" => Some("Memory needs SQLite 3.34 or later with FTS5."),
        "state" => Some("Make this folder writable, or set AXIOM_HOME to one that is."),
        "pwsh" => Some("Remove the Store build of PowerShell and install it with winget."),
        _ => None,
    }
}

/// The doctor appends its fix to the detail in English. The card shows the fix on its own line,
/// translated, so it is removed here rather than said twice.
fn without_fix<'a>(detail: &'a str, fix: Option<&str>) -> &'a str {
    fix.and_then(|fix| detail.strip_suffix(fix)).map_or(detail, str::trim_end)
}

fn counted(template: &'static str, count: usize, cx: &App) -> SharedString {
    tr(cx, TEXT, template).replace("{n}", &count.to_string()).into()
}

fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| crate::desktop::components::tooltip("run-tooltip", text.clone(), Some(theme::READ_WIDTH), window, cx)
}

pub(super) fn run_icon(name: IconName, size: Step, color: Hsla, t: &Tokens) -> impl IntoElement {
    use crate::desktop::components::{Icon, IconColor};
    let role = if color == t.ok { IconColor::Success } else if color == t.fail { IconColor::Danger }
        else if color == t.review { IconColor::Warning } else if color == t.run { IconColor::Info }
        else if color == t.muted || color == t.idle { IconColor::Muted } else { IconColor::Text };
    Icon::new("run-icon", name, t).size(size).color(role)
}
fn panel(id: &'static str, content: impl IntoElement) -> AnyElement {
    use crate::desktop::components::panel::{Panel, PanelState};
    let content = content.into_any_element();
    Panel::new(id, &PanelState::Ready).content(move |_, _| content).into_any_element()
}

fn cost_tooltip(usage: &Usage, cx: &App) -> SharedString {
    if usage.total_usd.is_none() {
        return tr(cx, TEXT, "This run has not reported a cost.").into();
    }
    let mut text = tr(cx, TEXT, "API-price equivalent. Subscription plans do not bill this.").to_string();
    let missing = unpriced_models(usage);
    if !missing.is_empty() {
        let names = missing.iter().map(|m| m.as_ref()).collect::<Vec<_>>().join(", ");
        text.push_str(&format!("\n{} {names}", tr(cx, TEXT, "Not included, no price reported:")));
    }
    text.into()
}

fn unit_icon(state: UnitState) -> IconName {
    match state {
        UnitState::Failed => IconName::CircleX,
        UnitState::Built => IconName::Eye,
        UnitState::Running => IconName::LoaderCircle,
        UnitState::Pending => IconName::Dash,
        UnitState::Verified => IconName::CircleCheck,
    }
}

fn stat(id: &'static str, label: &'static str, value: SharedString, tip: Option<SharedString>, cx: &App) -> impl IntoElement {
    let t = cx.tokens();
    v_flex()
        .id(id)
        .flex_none()
        .items_end()
        .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, TEXT, label)))
        .child(div().text_size(theme::font(theme::density(cx), TypeSize::Body)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(value.clone()).test_text(value))
        .when_some(tip, |this, tip| this.tooltip(tooltip(tip)))
}

fn tinted_tag(color: Hsla, t: &Tokens) -> Tag {
    const TAG_FILL: f32 = 0.13;
    const TAG_BORDER: f32 = 0.38;
    Tag::new("run-tag", "", t).custom(color.opacity(TAG_FILL), color, color.opacity(TAG_BORDER))
}

fn status_pill(run: &Run, cx: &App) -> impl IntoElement {
    let t = cx.tokens();
    let clean = Summary::of(run).verdict == Verdict::Clean;
    let (word, color, icon) = match run.status {
        RunStatus::Active => (run.status.label(), t.run, IconName::LoaderCircle),
        RunStatus::Waiting | RunStatus::LimitWait => (run.status.label(), t.review, IconName::Pause),
        RunStatus::Interrupted | RunStatus::Blocked => (run.status.label(), t.fail, IconName::CircleAlert),
        RunStatus::Done if clean => (run.status.label(), t.ok, IconName::CircleCheck),
        RunStatus::Done => ("Ended, needs attention", t.review, IconName::TriangleAlert),
    };
    div().id("run-status").tooltip(tooltip(tr(cx, TEXT, word))).child(tinted_tag(color, &t).child(
        h_flex()
            .gap(theme::space(theme::density(cx), Step::Xs))
            .items_center()
            .child(run_icon(icon, Step::Md, t.text, &t))
            .child(tr(cx, TEXT, word)),
    ))
}

/// How the top line should look: calm when Chronos is simply working, urgent when it needs a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Working,
    Waiting,
    NeedsYou,
    Finished,
    Unsettled,
}

/// The one sentence at the top of the Run screen: what is happening, whether the person must act,
/// and what comes next. `key` is an English template in `TEXT`, `args` fill its `{}` slots.
#[derive(Clone, Debug, PartialEq)]
struct Brief {
    key: &'static str,
    args: Vec<String>,
    tone: Tone,
}

impl Brief {
    fn plain(key: &'static str, tone: Tone) -> Self {
        Self { key, args: vec![], tone }
    }

    fn text(&self, lang: Lang) -> String {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        fill(translate(lang, TEXT, self.key), &args)
    }
}

fn clipped_title(text: &str) -> String {
    const LIMIT: usize = 80;
    let line = text.lines().next().unwrap_or("").trim();
    match line.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    }
}

/// Reads only what the run reports. A state it cannot tell apart gets the plainest true sentence.
fn blocked_brief_title(title: work::Plain) -> (String, Option<SharedString>) {
    (clipped_title(&title.shown), title.original)
}

fn attention_title(title: work::Plain) -> (SharedString, SharedString) {
    let tooltip = title.original.unwrap_or_else(|| title.shown.clone());
    (title.shown, tooltip)
}

fn brief_of(run: &Run) -> Brief {
    let working = |key| Brief::plain(key, Tone::Working);
    match run.status {
        RunStatus::Active => {
            let building = run.count(UnitState::Running);
            if building == 1 {
                return working("Building 1 unit. Nothing needs you for now; it is checked once it is built.");
            }
            if building > 1 {
                return Brief {
                    key: "Building {} units. Nothing needs you for now; each is checked once it is built.",
                    args: vec![building.to_string()],
                    tone: Tone::Working,
                };
            }
            match run.stages.iter().find(|s| s.phase == Phase::Running).map(|s| s.name.as_ref()) {
                Some("Astra") => working("Astra is planning. Nothing needs you for now; building starts once the plan is reviewed."),
                Some("Critic") => working("The plan is being reviewed. Nothing needs you for now; the work is split into modules next."),
                Some("Architect") => working("The plan is being split into modules. Nothing needs you for now; building starts next."),
                Some("Build") => working("Getting the next units ready. Nothing needs you for now."),
                Some("Full test") => working("Running the full test. Nothing needs you for now; it decides whether the wish counts as finished."),
                Some("Memory") => working("Writing down what was learned. Nothing needs you for now; the report comes next."),
                Some("Report") => working("Writing the report. Nothing needs you for now; it will be here when it is done."),
                _ if run.units.is_empty() => working("Chronos is starting. Nothing needs you for now."),
                _ => working("Chronos is working. Nothing needs you for now."),
            }
        }
        RunStatus::Waiting => Brief::plain(
            "A background batch is running. Nothing needs you for now; you will be told when it finishes, and waiting uses no model quota.",
            Tone::Waiting,
        ),
        RunStatus::LimitWait => Brief::plain(
            "The usage limit was reached. Nothing needs you; it continues by itself when the limit resets.",
            Tone::Waiting,
        ),
        RunStatus::Interrupted => Brief::plain(
            "The session stopped before it finished. Resume it to continue where it left off.",
            Tone::NeedsYou,
        ),
        RunStatus::Blocked => match run.needs.iter().find(|n| n.kind != NeedKind::Interjection) {
            Some(need) if !clipped_title(&need.title).is_empty() => Brief {
                key: "Stopped and waiting for you: {}. Deal with it, then resume.",
                args: vec![clipped_title(&need.title)],
                tone: Tone::NeedsYou,
            },
            _ => Brief::plain("Stopped and waiting for you. Read the note below, then resume.", Tone::NeedsYou),
        },
        RunStatus::Done => {
            let summary = Summary::of(run);
            if run.verified_end() {
                return Brief {
                    key: "Finished: all {} units are verified and the full test passed. Nothing is left for you to do.",
                    args: vec![summary.total.to_string()],
                    tone: Tone::Finished,
                };
            }
            let unsettled = |key| Brief::plain(key, Tone::Unsettled);
            match summary.verdict {
                Verdict::NotVerified if summary.unverified.len() == 1 => {
                    unsettled("Ended with 1 unit not verified. Read the summary, then decide what to do next.")
                }
                Verdict::NotVerified => Brief {
                    key: "Ended with {} units not verified. Read the summary, then decide what to do next.",
                    args: vec![summary.unverified.len().to_string()],
                    tone: Tone::Unsettled,
                },
                Verdict::TestFailed => {
                    unsettled("Ended: every unit is verified, but the full test failed. Read the summary before relying on it.")
                }
                Verdict::NoUnits => unsettled("Ended with no units recorded, so nothing is confirmed as built."),
                Verdict::TestNotRun | Verdict::Clean => unsettled(
                    "Ended: every unit is verified, but the full test has no passing result. Read the summary before relying on it.",
                ),
            }
        }
    }
}

/// The first-day checklist. Every item is read from state the app already holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FirstDay {
    tools: bool,
    signed_in: bool,
    project: bool,
    wish: bool,
}

impl FirstDay {
    /// `has_project` is whether a project folder has been chosen before, outside any run.
    fn of(checks: &[Check], runs: &[Run], has_project: bool) -> Self {
        let tool = |name: &str| checks.iter().find(|c| c.name.eq_ignore_ascii_case(name));
        let pair = [tool("claude"), tool("codex")];
        let found = |c: Option<&Check>| c.is_some_and(|c| !c.detail.contains("not on PATH"));
        let tools = pair.iter().all(|c| found(*c));
        let signed_in = tools && pair.iter().all(|c| c.is_some_and(|c| c.status != CheckStatus::Fail));
        Self {
            tools,
            signed_in,
            project: has_project || runs.iter().any(|r| r.cwd.is_some()),
            wish: runs.iter().any(|r| r.status == RunStatus::Done),
        }
    }

    fn complete(self) -> bool {
        self.items().iter().all(|(_, done, _)| *done)
    }

    fn done_count(self) -> usize {
        self.items().iter().filter(|(_, done, _)| *done).count()
    }

    /// Label, ticked, and what ticking it means.
    fn items(self) -> [(&'static str, bool, &'static str); 4] {
        [
            ("Tools found", self.tools, "Claude Code and Codex are both installed."),
            ("Signed in", self.signed_in, "Neither tool reports a sign-in problem."),
            ("A project is chosen", self.project, "A project folder has been used with Chronos."),
            ("First wish finished", self.wish, "A wish has run to its end."),
        ]
    }
}

fn column(content: impl IntoElement) -> Div {
    div().size_full().min_w_0().overflow_hidden().child(content)
}

fn scene_setup_checks() -> Vec<Check> {
    vec![
        Check {
            name: "claude".into(),
            status: CheckStatus::Fail,
            detail: "not on PATH. Install Claude Code and sign in with `claude`.".into(),
        },
        Check {
            name: "codex".into(),
            status: CheckStatus::Fail,
            detail: "codex failed: not logged in".into(),
        },
        Check {
            name: "codegraph".into(),
            status: CheckStatus::Warn,
            detail: "Not installed (optional)".into(),
        },
    ]
}

fn current_run(state: &mut AppState) -> Option<&mut Run> {
    state.current.and_then(|i| state.runs.get_mut(i))
}

/// Puts the demo data into a state worth capturing. Scenes for this screen start with `run-`.
fn apply_scene(state: &mut AppState, scene: &str) {
    let finished = state.runs.iter().position(|r| r.status == RunStatus::Done);
    let with_status = |state: &AppState, status| state.runs.iter().position(|r| r.status == status);
    match scene {
        "run-done" => state.current = finished,
        "run-waiting" => state.current = with_status(state, RunStatus::Waiting),
        "run-blocked" => state.current = with_status(state, RunStatus::Blocked),
        "run-setup" => state.checks.extend(scene_setup_checks()),
        "run-setup-empty" => {
            state.runs.clear();
            state.current = None;
            state.checks.extend(scene_setup_checks());
        }
        "run-none" => state.current = None,
        "run-select-unit" => state.selection = Selection::Unit(1),
        "run-first-day" => {
            state.runs.retain(|r| r.status != RunStatus::Done);
            state.current = state.runs.iter().position(|r| r.status == RunStatus::Active).or(Some(0));
            state.checks.iter_mut().filter(|c| c.name.as_ref() == "codex").for_each(|c| {
                c.status = CheckStatus::Fail;
                c.detail = "codex failed: not logged in".into();
            });
        }
        "run-first-day-empty" => {
            state.runs.clear();
            state.current = None;
        }
        "run-partial" | "run-partial-graph" => {
            state.current = finished;
            let Some(run) = current_run(state) else { return };
            for (unit, new) in run.units.iter_mut().zip([
                UnitState::Failed,
                UnitState::Built,
                UnitState::Pending,
                UnitState::Running,
                UnitState::Verified,
            ]) {
                unit.state = new;
            }
            for stage in run.stages.iter_mut().filter(|s| s.name == FULL_TEST) {
                stage.phase = Phase::Failed;
                stage.note = Some("3 failed, 409 passed".into());
            }
            run.usage.total_usd = None;
            run.report = Some(TextSource::Path("Z:\\no-such-folder\\report.md".into()));
            run.warnings = vec![
                "Could not read reports/review_causal.md".into(),
                "A background worker was stopped before it wrote its result, so its unit stays unverified.".into(),
            ];
        }
        "run-long" | "run-long-open" => {
            let Some(run) = current_run(state) else { return };
            let paragraph = "把整個資料管線重新整理：先盤點所有來源檔案與它們的欄位定義，標出缺值與單位不一致的地方，\
                再把清理步驟寫成可以重跑的腳本，最後為每一步補上測試與說明文件，確保任何人都能從頭重建同樣的結果。";
            run.wish = (0..18).map(|_| paragraph).collect::<Vec<_>>().join("\n\n").into();
            run.project = "a-project-with-a-remarkably-long-folder-name-that-keeps-going-and-going-past-any-reasonable-width".into();
            run.cwd = Some("E:\\codex\\a-very-long-path\\that-goes-on\\and-on\\for-many-levels\\of-nesting\\project".into());
            run.hosted = false;
            for stage in &mut run.stages {
                stage.note = Some("a rather long note that cannot possibly fit".into());
            }
        }
        "run-sparse" => {
            let Some(run) = current_run(state) else { return };
            run.wish = "".into();
            run.project = "".into();
            run.cwd = None;
            run.started = "".into();
            run.elapsed = None;
            run.usage = Usage::default();
            run.stages.clear();
            run.goals.clear();
            run.modules.clear();
            run.units.clear();
            run.report = None;
            run.status = RunStatus::Done;
        }
        _ => {}
    }
}

pub struct RunView {
    state: Entity<AppState>,
    todo: Entity<Todo>,
    mesh: AnyView,
    detail: AnyView,
    control: AnyView,
    column_widths: Option<settings::ColumnWidths>,
    active_column: usize,
    status_store: Option<PathBuf>,
    status_feed: Option<data::Feed<serde_json::Value>>,
    seen_alerts: HashSet<String>,
    columns_focus: FocusHandle,
    columns_shown: bool,
    restored: bool,
    /// The run the transient state below belongs to.
    viewing: Option<SharedString>,
    wish_open: bool,
    report_open: bool,
    hidden_summaries: HashSet<SharedString>,
    glows: motion::Glows<SharedString>,
    hovered: Option<SharedString>,
    overview_height: std::rc::Rc<std::cell::Cell<f32>>, columns_width: std::rc::Rc<std::cell::Cell<f32>>, panes_at: std::rc::Rc<std::cell::Cell<(f32, f32)>>, overview_snap: crate::desktop::layout::snap::Snap,
    assembly: Option<assembly::Playing>, played: std::collections::HashSet<SharedString>,
}

impl RunView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if cx.try_global::<layout::persist::LayoutState>().is_none() {
            if let Ok(home) = settings::axiom_home() {
                layout::persist::init(&home, cx);
            }
        }
        cx.observe(&state, |this, _, cx| {
            if this.state.read(cx).view != Screen::Run { this.columns_shown = false; }
            this.settle_first_day(cx);
            cx.notify();
        })
        .detach();
        let scene = state.read(cx).scene.clone().unwrap_or_default();
        state.update(cx, |s, _| apply_scene(s, &scene));
        match scene.as_ref() {
            "run-focus-graph" => { settings::set_mode(settings::WindowMode::Focus(settings::FocusPanel::Graph), cx); }
            "run-focus-checklist" => { settings::set_mode(settings::WindowMode::Focus(settings::FocusPanel::Checklist), cx); }
            _ => {}
        }
        cx.observe_global::<settings::Store>(|_, cx| cx.notify()).detach();
        let viewing = state.read(cx).run().map(|r| r.session.clone());
        let this = Self {
            todo: cx.new(|cx| Todo::new(state.clone(), window, cx)),
            mesh: super::targets::run::mesh_view(state.clone(), window, cx),
            detail: super::targets::run::detail_view(state.clone(), window, cx),
            control: super::targets::run::control_view(state.clone(), window, cx),
            column_widths: None,
            active_column: 0,
            status_store: None,
            status_feed: None,
            seen_alerts: HashSet::new(),
            columns_focus: cx.focus_handle().tab_stop(true),
            columns_shown: false,
            restored: false,
            hidden_summaries: viewing.iter().filter(|_| scene.ends_with("-graph")).cloned().collect(),
            viewing,
            wish_open: scene.ends_with("-open"),
            report_open: false,
            glows: motion::Glows::new(Pace::Glow),
            hovered: None,
            overview_height: std::rc::Rc::new(std::cell::Cell::new(0.0)), columns_width: std::rc::Rc::new(std::cell::Cell::new(0.0)), panes_at: Default::default(), overview_snap: crate::desktop::layout::snap::Snap::whole_or_absent(), assembly: None, played: Default::default(),
            state,
        };
        this.settle_first_day(cx);
        this
    }

    fn first_day(&self, cx: &App) -> FirstDay {
        let state = self.state.read(cx);
        FirstDay::of(&state.checks, &state.runs, settings::has_recent_project(cx))
    }

    /// Once every item is ticked the list is retired for good, through the settings store.
    fn settle_first_day(&self, cx: &mut App) {
        if !settings::first_day_done(cx) && self.first_day(cx).complete() {
            settings::finish_first_day(cx);
        }
    }

    /// The checklist, or nothing once it has been completed.
    fn first_day_card(&self, cx: &App) -> Option<AnyElement> {
        if settings::first_day_done(cx) {
            return None;
        }
        let t = cx.tokens();
        let day = self.first_day(cx);
        let count = fill(tr(cx, TEXT, "{} of {} done"), &[&day.done_count().to_string(), "4"]);
        Some(
            h_flex()
                .id("first-day")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_x(theme::space(theme::density(cx), Step::Xl))
                .gap_y(theme::space(theme::density(cx), Step::Xs))
                .px(theme::space(theme::density(cx), Step::Lg))
                .py(theme::space(theme::density(cx), Step::Sm))
                .rounded(theme::RADIUS)
                .bg(t.surface)
                .border_1()
                .border_color(t.gold.opacity(FIRST_DAY_BORDER_OPACITY))
                .child(
                    h_flex()
                        .gap(theme::space(theme::density(cx), Step::Sm))
                        .items_baseline()
                        .child(ornament::section_label(&t, tr(cx, TEXT, "Your first day with Chronos")))
                        .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(count)),
                )
                .children(day.items().into_iter().enumerate().map(|(i, (label, done, meaning))| {
                    let tip = if done { meaning } else { "Not yet." };
                    h_flex()
                        .id(("first-day-item", i))
                        .gap(theme::space(theme::density(cx), Step::Sm))
                        .items_center()
                        .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                        .text_color(if done { t.muted } else { t.text })
                        .child(if done {
                            run_icon(IconName::CircleCheck, Step::Md, t.ok, &t).into_any_element()
                        } else {
                            div().size(theme::font(theme::density(cx), TypeSize::Caption)).m(theme::RADIUS_SMALL / 2.0).rounded_full().border_1().border_color(t.muted).into_any_element()
                        })
                        .child(tr(cx, TEXT, label))
                        .tooltip(tooltip(tr(cx, TEXT, tip)))
                }))
                .into_any_element(),
        )
    }

    /// The top line: what is happening, whether anything is needed, and what follows.
    fn brief(&self, run: &Run, cx: &App) -> impl IntoElement {
        let t = cx.tokens();
        let mut brief = brief_of(run);
        let mut full_brief = brief.clone();
        let original = if run.status == RunStatus::Blocked && !brief.args.is_empty() {
            run.needs.iter().find(|n| n.kind != NeedKind::Interjection).and_then(|need| {
                let plain = work::plain(cx, &need.title);
                full_brief.args[0] = plain.shown.to_string();
                let (arg, original) = blocked_brief_title(plain);
                brief.args[0] = arg;
                original
            })
        } else {
            None
        };
        let (icon, color) = match brief.tone {
            Tone::Working => (IconName::LoaderCircle, t.run),
            Tone::Waiting => (IconName::Pause, t.review),
            Tone::NeedsYou => (IconName::CircleAlert, t.fail),
            Tone::Finished => (IconName::CircleCheck, t.ok),
            Tone::Unsettled => (IconName::TriangleAlert, t.review),
        };
        let text = brief.text(*cx.global::<Lang>());
        let full_text = full_brief.text(*cx.global::<Lang>());
        let tip = original.map_or_else(|| full_text.clone(), |original| format!("{full_text}\n{original}"));
        h_flex()
            .id("run-brief")
            .flex_none()
            .w_full()
            .items_center()
            .gap(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Xl))
            .py(theme::space(theme::density(cx), Step::Sm))
            .bg(color.opacity(BRIEF_WASH_OPACITY))
            .border_b_1()
            .border_color(t.border)
            .child(run_icon(icon, Step::Lg, color, &t))
            .child(
                div().id("run-brief-text").min_w_0().max_w(theme::READ_WIDTH).truncate().text_size(theme::font(theme::density(cx), TypeSize::Body)).font_weight(FontWeight::MEDIUM).text_color(t.text)
                    .tooltip(tooltip(tip)).child(text.clone().test_text(text)),
            )
    }
}

#[cfg(test)]
use stages::{stage_key, stage_tip, StageState, STAGE_NAMES};

#[cfg(test)]
use columns::{restored_widths, step_widths, CHECKLIST_RANGE, CHECKLIST_WIDTH, DETAILS_RANGE, DETAILS_WIDTH, GRAPH_MIN};

#[cfg(test)]
mod source_tests;
#[cfg(test)]
use source_tests::production_source;

#[cfg(test)]
mod accept;
#[cfg(test)]
mod tests;
