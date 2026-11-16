//! The Usage screen: what the work cost, which agent carried too much, and what to do about it.
use super::i18n::{self, tr};
use super::evolve::EvolvePanel;
use super::model::{panel_state, AppState, FeedKind, ModelCost, Note, PanelState, Run, RunStatus, Screen, Usage};
use super::{ornament, theme, viz};
use super::model::facade::{settings, usage as usage_data};
use super::components::{Alert, Button, ButtonVariant, EmptyState, Icon, IconColor, Select, Tag, Tabs, TextField, TagTone};
use super::theme::{Step, TypeSize};
use std::{cell::Cell, rc::Rc};
mod logic;
pub(in crate::desktop) mod wish_scope;
pub(in crate::desktop) mod compare;
#[cfg(test)] mod wish_scope_accept;
use gpui_kit::component::input::{InputState, InputEvent};
#[cfg(test)] mod accept;
use super::theme::{Tokened as _, Tokens};
use gpui_kit::base::{
    Table as BaseTable, TableBody as BaseBody, TableCell as BaseCell, TableHead as BaseHead,
    TableHeader as BaseHeader, TableRow as BaseRow,
};
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{h_flex, v_flex, IconName, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;

const TEXT: i18n::Table = &[
    ("All wishes", "全部願望"),
    ("Search wishes", "搜尋願望"),
    ("Compare with…", "比較…"),
    ("Incomplete", "資料不完整"),
    ("Difference", "差額"),
    ("Summary board", "摘要看板"),
    ("{input} in · {output} out", "輸入 {input} · 輸出 {output}"),
    ("1 call without usage", "1 次呼叫未回報用量"),
    ("{n} calls without usage", "{n} 次呼叫未回報用量"),
    ("No summary calls yet", "摘要尚無呼叫紀錄"),
    ("Loading usage", "正在載入用量"),
    ("Try again", "重試"),
    ("This run", "這次執行"),
    ("All runs", "全部執行"),
    ("1 run", "共 1 次執行"),
    ("{n} runs", "共 {n} 次執行"),
    (
        "Dollar figures are API-price equivalents. Subscription plans are not billed these amounts.",
        "金額是按 API 定價換算的等值金額，訂閱方案不會被收這筆錢。",
    ),
    ("Cost at API prices", "API 定價換算花費"),
    ("Input", "輸入"),
    ("Cached", "快取讀取"),
    ("Cached input", "快取輸入"),
    ("Cache writes", "快取寫入"),
    ("Total", "總計"),
    ("Some models are unpriced", "部分模型沒有定價"),
    ("Some amounts are unknown; the total is partial.", "部分金額未知；總額僅為部分金額。"),
    ("Unpriced models are excluded from the total.", "未定價的模型不計入總額。"),
    ("Output", "輸出"),
    ("Peak context", "上下文高峰"),
    ("{missing} of {runs} runs not reported", "{runs} 次中有 {missing} 次沒有金額"),
    ("Excludes Codex", "不含 Codex"),
    ("{ratio}× the {limit} line", "警戒線 {limit} 的 {ratio} 倍"),
    ("Under the {limit} line", "在警戒線 {limit} 以下"),
    ("Peak context per agent", "各 agent 的上下文高峰"),
    ("Warning line {limit}", "警戒線 {limit}"),
    (
        "Each bar is the largest context that agent carried. Past the line, every step re-reads too much.",
        "每條長度是該 agent 累積過的最大上下文；超過警戒線，代表每一步都要重讀太多內容。",
    ),
    ("No agent has reported its context size yet.", "還沒有 agent 回報上下文大小。"),
    ("{tokens} tokens at its largest", "最大時 {tokens} token"),
    ("Highest in {project}", "最高出現在 {project}"),
    ("Over the line in {over} of {seen} runs", "{seen} 次中有 {over} 次超過警戒線"),
    ("Warnings", "警告"),
    ("1 warning", "1 個警告"),
    ("{n} warnings", "{n} 個警告"),
    ("Nothing to fix. Every agent stayed under the line.", "沒有需要處理的事，每個 agent 都在警戒線內。"),
    ("Nothing to check yet.", "還沒有可檢查的資料。"),
    ("{agent}: context too large", "{agent}：上下文過大"),
    (
        "It reached {peak} tokens, {ratio} times the {limit} line. Every step re-reads all of it, so each step costs more than the last.",
        "累積到 {peak} token，是警戒線 {limit} 的 {ratio} 倍。每一步都會重讀整份上下文，所以越往後越貴。",
    ),
    ("Over the line in {over} of {seen} runs, so this is a pattern.", "{seen} 次中有 {over} 次超過，不是偶發。"),
    (
        "**What to do:** split the wish into smaller parts so a new agent takes over each one, and have it search large files instead of reading them whole.",
        "**建議：** 把願望拆成幾個較小的部分，讓每個部分由新的 agent 接手；大檔案用搜尋的，不要整份讀進來。",
    ),
    ("Cost by model", "各模型花費"),
    ("Cost by role", "各角色花費"),
    ("Model", "模型"),
    ("Role", "角色"),
    ("API cost", "API 花費"),
    ("Tokens only", "只有 token"),
    ("No model has reported usage yet.", "還沒有模型回報用量。"),
    ("Runs", "各次執行"),
    ("Newest first. Click a run to open it.", "最新的在最上面，點一列可開啟該次執行。"),
    ("Status", "狀態"),
    ("Project", "專案"),
    ("Wish", "願望"),
    ("Tokens", "Token"),
    ("Started", "開始時間"),
    ("Over the warning line", "超過警戒線"),
    ("No usage yet", "還沒有用量資料"),
    (
        "Cost and token figures appear here once a wish has run.",
        "許下願望並開始執行後，花費和 token 用量就會出現在這裡。",
    ),
    ("Make a wish", "許願"),
];

pub(super) use super::i18n::{role_key, role_name};

/// A ledger note worded with the same role names as the rest of the app.
pub(super) fn note_text(note: &Note, lang: i18n::Lang) -> String {
    note.text(lang)
}

/// The run's warnings for display: those it carries as text, then its ledger notes, each role
/// under its one name.
pub(super) fn warning_texts(run: &Run, lang: i18n::Lang) -> Vec<SharedString> {
    usage_data::warning_texts(run, lang)
}

mod metrics;
use metrics::*;
use metrics::Scope;

/// A table column: a fixed width, or the room left over.
#[derive(Clone, Copy)]
struct Col {
    width: Option<f32>,
    right: bool,
}

const fn grow() -> Col {
    Col { width: None, right: false }
}

const fn left(width: f32) -> Col {
    Col { width: Some(width), right: false }
}

const fn right(width: f32) -> Col {
    Col { width: Some(width), right: true }
}

const RUN_COLS: [Col; 7] = [left(144.), left(120.), grow(), right(88.), right(72.), right(104.), right(104.)];

fn sized<E: Styled>(element: E, col: Col, d: theme::Density) -> E {
    let element = element.flex().items_center().overflow_hidden().px(theme::space(d, Step::Sm)).text_size(theme::font(d, TypeSize::Body));
    let element = match col.width {
        Some(width) => element.w(px(width)).flex_none(),
        None => element.flex_1().min_w_0(),
    };
    if col.right {
        element.justify_end()
    } else {
        element
    }
}

fn header_row(t: Tokens, cols: &[Col], labels: &[&'static str], cx: &App) -> BaseHeader {
    BaseHeader::new("head").child(
        BaseRow::new("row", 1)
            .flex()
            .flex_row()
            .h(theme::row_height(theme::density(cx)))
            .border_b_1()
            .border_color(t.border)
            .text_color(t.muted)
            .children(cols.iter().zip(labels).enumerate().map(|(ix, (col, label))| {
                sized(BaseHead::new(("th", ix), ix + 1), *col, theme::density(cx)).text_size(theme::font(theme::density(cx), TypeSize::Caption)).child(tr(cx, TEXT, label))
            })),
    )
}

fn data_cell(ix: usize, col: Col, child: impl IntoElement, d: theme::Density) -> BaseCell {
    sized(BaseCell::new(("td", ix), ix + 1), col, d).child(child)
}

fn tooltip_text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| super::components::tooltip("usage-tooltip", text.clone(), None, window, cx)
}

fn panel(t: Tokens, d: theme::Density) -> Div {
    ornament::frame(&t, t.gold.opacity(super::components::FRAME_BORDER_OPACITY), t.surface)
        .flex().flex_col()
        .min_w_0()
        .gap(theme::space(d, Step::Md))
        .p(theme::space(d, Step::Lg))
}

fn panel_title(t: Tokens, text: &str) -> Div {
    ornament::section_label(&t, text)
}

fn tile(t: Tokens, d: theme::Density, label: &str, value: String, color: Hsla, note: Option<(String, Hsla)>) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .px(theme::space(d, Step::Lg))
        .py(theme::space(d, Step::Md))
        .gap(theme::space(d, Step::Xs))
        .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(label.to_owned()))
        .child(div().text_size(theme::font(d, TypeSize::Heading)).font_semibold().text_color(color).child(value))
        .child(
            div()
                .min_h(theme::space(d, Step::Lg))
                .text_size(theme::font(d, TypeSize::Caption))
                .text_color(note.as_ref().map_or(t.muted, |(_, color)| *color))
                .child(note.map_or(String::new(), |(text, _)| text)),
        )
}

fn totals(summary: &Summary, cx: &App) -> Div {
    let t = cx.tokens();
    let limit = fmt_limit();
    let peak = summary.peak();
    let mut cost_notes = Vec::new();
    if summary.unpriced { cost_notes.push(tr(cx, TEXT, "Some models are unpriced").to_owned()); }
    if summary.incomplete { cost_notes.push(tr(cx, TEXT, "Some amounts are unknown; the total is partial.").to_owned()); }
    if summary.incomplete || summary.unpriced { cost_notes.push(tr(cx, TEXT, "Incomplete").to_owned()); }
    if summary.cost.missing > 0 {
        cost_notes.push(
            tr(cx, TEXT, "{missing} of {runs} runs not reported")
                .replace("{missing}", &summary.cost.missing.to_string())
                .replace("{runs}", &summary.runs.to_string()),
        );
    }
    let cost_note = (!cost_notes.is_empty()).then(|| cost_notes.join(" · "));
    let peak_note = (peak > 0).then(|| {
        if over_line(peak) {
            (
                tr(cx, TEXT, "{ratio}× the {limit} line")
                    .replace("{ratio}", &fmt_ratio(peak))
                    .replace("{limit}", &limit),
                t.fail,
            )
        } else {
            (tr(cx, TEXT, "Under the {limit} line").replace("{limit}", &limit), t.muted)
        }
    });
    let tiles = [
        tile(t, theme::density(cx), tr(cx, TEXT, "Cost at API prices"), fmt_dollars(summary.cost), t.gold, None),
        tile(t, theme::density(cx), tr(cx, TEXT, "Input"), fmt_count(summary.input, summary.token_reported[0], summary.token_missing[0]), t.text, None),
        tile(t, theme::density(cx), tr(cx, TEXT, "Cached"), fmt_count(summary.cached, summary.token_reported[1], summary.token_missing[1]), t.text, None),
        tile(t, theme::density(cx), tr(cx, TEXT, "Output"), fmt_count(summary.output, summary.token_reported[2], summary.token_missing[2]), t.text, None),
        tile(
            t,
            theme::density(cx),
            tr(cx, TEXT, "Peak context"),
            fmt_tokens(peak),
            if over_line(peak) { t.fail } else { t.text },
            peak_note,
        ),
    ];
    ornament::frame(&t, t.gold.opacity(super::components::FRAME_BORDER_OPACITY), t.surface)
        .flex().flex_col()
        .child(h_flex().children(tiles.into_iter().enumerate().map(|(ix, tile)| {
            tile.when(ix > 0, |tile| tile.border_l_1().border_color(t.border))
        })))
        .when_some(cost_note, |frame, note| frame.child(
            div().px(theme::space(theme::density(cx), Step::Lg))
                .text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(note),
        ))
        .child(
            h_flex()
                .gap(theme::space(theme::density(cx), Step::Sm))
                .px(theme::space(theme::density(cx), Step::Lg))
                .py(theme::space(theme::density(cx), Step::Sm))
                .border_t_1()
                .border_color(t.border)
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.muted)
                .child(div().id("usage-price-info").tooltip(tooltip_text(tr(cx, TEXT, "Dollar figures are API-price equivalents. Subscription plans are not billed these amounts."))).child(Icon::new("usage-info", IconName::Info, &t).size(Step::Lg).color(IconColor::Muted)))
                .child(tr(
                    cx,
                    TEXT,
                    "Dollar figures are API-price equivalents. Subscription plans are not billed these amounts.",
                )),
        )
}

const CHART_NAME: f32 = 152.;
const CHART_VALUE: f32 = 92.;
const CHART_GAP: f32 = 12.;
const CHART_LABEL: f32 = 20.;

fn context_tooltip(row: &ContextRow, all_runs: bool, cx: &App) -> String {
    let mut lines = vec![
        logic::role_tip(*cx.global::<i18n::Lang>(), &row.agent, &row.ids),
        tr(cx, TEXT, "{tokens} tokens at its largest").replace("{tokens}", &with_commas(row.peak)),
    ];
    if all_runs && row.runs_seen > 1 {
        lines.push(tr(cx, TEXT, "Highest in {project}").replace("{project}", &row.project));
        lines.push(
            tr(cx, TEXT, "Over the line in {over} of {seen} runs")
                .replace("{over}", &row.runs_over.to_string())
                .replace("{seen}", &row.runs_seen.to_string()),
        );
    }
    lines.join("\n")
}

fn context_row(ix: usize, row: &ContextRow, _scale: f32, all_runs: bool, cx: &App) -> impl IntoElement {
    let t = cx.tokens();
    h_flex().id(("usage-context", ix)).min_w_0().justify_between()
        .h(theme::row_height(theme::density(cx))).gap(theme::space(theme::density(cx), Step::Md))
        .tooltip(tooltip_text(context_tooltip(row, all_runs, cx)))
        .text_size(theme::font(theme::density(cx), TypeSize::Body))
        .text_color(if over_line(row.peak) { t.fail } else { t.muted })
        .child(div().min_w_0().truncate().child(role_name(*cx.global::<i18n::Lang>(), &row.agent)))
        .child(fmt_tokens(row.peak)).test_support()
}

fn context_panel(summary: &Summary, all_runs: bool, cx: &App) -> Div {
    let t = cx.tokens();
    let d = theme::density(cx);
    let mut content = panel(t, d).child(panel_title(t, tr(cx, TEXT, "Peak context per agent")));
    if summary.contexts.is_empty() {
        return content.child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted)
            .child(tr(cx, TEXT, "No agent has reported its context size yet.")));
    }
    let mut peaks = viz::Series::new(summary.contexts.len());
    let mut warning = viz::Series::new(summary.contexts.len());
    for (index, row) in summary.contexts.iter().enumerate() {
        peaks.push(index as i64, row.peak as f64);
        warning.push(index as i64, CONTEXT_WARNING_TOKENS as f64);
    }
    let spec = viz::ChartSpec { kind: viz::ChartKind::Bar, series: vec![
        (tr(cx, TEXT, "Peak context").to_owned(), peaks),
        (tr(cx, TEXT, "Warning line {limit}").replace("{limit}", &fmt_limit()), warning),
    ] };
    content = content.child(viz::chart("usage-context-chart", &spec, &t, d));
    content.children(summary.contexts.iter().enumerate().map(|(ix, row)| context_row(ix, row, 1., all_runs, cx)))
}

fn warning_alert(ix: usize, warning: &Warning, all_runs: bool, cx: &App) -> Alert {
    let t = cx.tokens();
    match warning {
        Warning::ContextTooLarge { agent, peak, runs_seen, runs_over } => {
            let mut why = tr(
                cx,
                TEXT,
                "It reached {peak} tokens, {ratio} times the {limit} line. Every step re-reads all of it, so each step costs more than the last.",
            )
            .replace("{peak}", &fmt_tokens(*peak))
            .replace("{ratio}", &fmt_ratio(*peak))
            .replace("{limit}", &fmt_limit());
            if all_runs && *runs_over > 1 {
                why.push(' ');
                why.push_str(
                    &tr(cx, TEXT, "Over the line in {over} of {seen} runs, so this is a pattern.")
                        .replace("{over}", &runs_over.to_string())
                        .replace("{seen}", &runs_seen.to_string()),
                );
            }
            let body = format!(
                "{why}\n\n{}",
                tr(
                    cx,
                    TEXT,
                    "**What to do:** split the wish into smaller parts so a new agent takes over each one, and have it search large files instead of reading them whole.",
                ),
            );
            Alert::new(("usage-warning", ix), tr(cx, TEXT, "{agent}: context too large").replace("{agent}", &role_name(*cx.global::<i18n::Lang>(), agent)), body, &t).tone(TagTone::Warning)
        }
        Warning::Reported { project, text } => {
            let message = if all_runs { format!("{project}: {text}") } else { text.to_string() };
            Alert::new(("usage-warning", ix), tr(cx, TEXT, "Warnings"), message, &t).tone(TagTone::Warning)
        }
        Warning::Ledger { project, note } => {
            let text = note_text(note, *cx.global::<i18n::Lang>());
            let message = if all_runs { format!("{project}: {text}") } else { text };
            Alert::new(("usage-warning", ix), tr(cx, TEXT, "Warnings"), message, &t).tone(TagTone::Warning)
        }
    }
}

fn warnings_panel(summary: &Summary, all_runs: bool, cx: &App) -> Div {
    let t = cx.tokens();
    panel(t, theme::density(cx))
        .child(panel_title(t, tr(cx, TEXT, "Warnings")))
        .when(summary.warnings.is_empty(), |panel| {
            panel.child(
                h_flex()
                    .id("usage-warning-clear")
                    .tooltip(tooltip_text(tr(cx, TEXT, if summary.contexts.is_empty() { "Nothing to check yet." } else { "Nothing to fix. Every agent stayed under the line." })))
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .items_start()
                    .text_size(theme::font(theme::density(cx), TypeSize::Body))
                    .text_color(t.muted)
                    .when(!summary.contexts.is_empty(), |line| {
                        line.child(Icon::new("usage-healthy", IconName::CircleCheck, &t).size(Step::Lg).color(IconColor::Success))
                    })
                    .child(tr(
                        cx,
                        TEXT,
                        if summary.contexts.is_empty() {
                            "Nothing to check yet."
                        } else {
                            "Nothing to fix. Every agent stayed under the line."
                        },
                    )).test_support(),
            )
        })
        .child(div().flex().flex_wrap().gap(theme::space(theme::density(cx), Step::Md)).children(summary.warnings.iter().enumerate().map(|(ix, warning)| {
            let tip: SharedString = match warning {
                Warning::ContextTooLarge { agent, .. } => format!("{}\n{}", i18n::role_tooltip(*cx.global::<i18n::Lang>(), agent), tr(cx, TEXT, "{agent}: context too large").replace("{agent}", &role_name(*cx.global::<i18n::Lang>(), agent))).into(),
                Warning::Reported { text, .. } => text.clone(),
                Warning::Ledger { note, .. } => note_text(note, *cx.global::<i18n::Lang>()).into(),
            };
            div().id(("usage-warning-tip", ix)).tooltip(tooltip_text(tip)).flex().flex_1().min_w(theme::READ_WIDTH / 2.).child(warning_alert(ix, warning, all_runs, cx)).test_support()
        })))
}

fn cost_table(id: &'static str, name_label: &'static str, rows: &[CostRow], cx: &App) -> BaseTable {
    let t = cx.tokens();
    let lang = *cx.global::<i18n::Lang>();
    let roles = name_label == "Role";
    let shown = |row: &CostRow| -> (SharedString, SharedString) {
        if roles {
            (role_name(lang, &row.name), logic::role_tip(lang, &row.name, &row.ids).into())
        } else {
            (logic::model_label(&row.name).into(), row.name.clone())
        }
    };
    let cols = if roles {
        vec![grow(), Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }]
    } else {
        vec![grow(), Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }]
    };
    let labels: &[&str] = if roles { &[name_label, "API cost", "Input", "Cached", "Output"] }
        else { &[name_label, "Input", "Cached input", "Cache writes", "Output", "Total", "API cost"] };
    BaseTable::new(id)
        .row_count(rows.len() + 1)
        .column_count(cols.len())
        .child(header_row(t, &cols, labels, cx))
        .child(BaseBody::new("body").children(rows.iter().enumerate().map(|(ix, row)| {
            let (name, tip) = shown(row);
            let values = [row.input, row.cached, row.cache_write, row.output, row.total];
            let token = |i: usize| fmt_count(values[i], row.reported[i], row.missing[i]);
            let mut cells: Vec<AnyElement> = vec![data_cell(0, cols[0],
                h_flex().id(("name", ix)).gap(theme::space(theme::density(cx), Step::Sm)).min_w_0().tooltip(tooltip_text(tip))
                    .child(div().min_w_0().truncate().child(name))
                    .when(row.tokens_only(), |name| name.child(Tag::new(("tokens-only", ix), tr(cx, TEXT, "Tokens only"), &t))), theme::density(cx)).into_any_element()];
            let cost = |i: usize| data_cell(i, cols[i], div().min_w_0().truncate().text_color(if row.usd.known.is_some() { t.text } else { t.muted }).child(fmt_dollars(row.usd)), theme::density(cx)).into_any_element();
            if roles { cells.push(cost(1)); }
            let indices: &[usize] = if roles { &[0, 1, 3] } else { &[0, 1, 2, 3, 4] };
            for &index in indices {
                let col = cells.len();
                cells.push(data_cell(col, cols[col], div().min_w_0().truncate().text_color(t.muted).child(token(index)), theme::density(cx)).into_any_element());
            }
            if !roles { cells.push(cost(6)); }
            BaseRow::new(("tr", ix), ix + 2).flex().flex_row().h(theme::row_height(theme::density(cx)))
                .when(ix > 0, |this| this.border_t_1().border_color(t.border.opacity(super::components::FRAME_BORDER_OPACITY)))
                .children(cells)
        })))
}

fn cost_panel(id: &'static str, title: &'static str, name_label: &'static str, rows: &[CostRow], unpriced: bool, cx: &App) -> Div {
    let t = cx.tokens();
    panel(t, theme::density(cx))
        .flex_1()
        .child(panel_title(t, tr(cx, TEXT, title)))
        .map(|panel| {
            if rows.is_empty() {
                panel.child(div().text_size(theme::font(theme::density(cx), TypeSize::Body)).text_color(t.muted).child(tr(cx, TEXT, "No model has reported usage yet.")))
            } else {
                panel.child(cost_table(id, name_label, rows, cx))
            }
        })
        .when(name_label == "Model" && unpriced, |panel| {
            panel.child(
                div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted)
                    .child(format!("{} · {}", tr(cx, TEXT, "Unpriced models are excluded from the total."), tr(cx, TEXT, "Incomplete"))),
            )
        })
}

#[derive(Clone, PartialEq)]
struct WishChoice { id: SharedString, label: SharedString }
fn usage_sessions(state: &AppState) -> Vec<usage_data::UsageSession> {
    let mut sessions = Vec::new();
    for run in &state.runs {
        let metadata = state.ux.usage_sessions.iter().find(|s| s.session == run.session);
        let wish = state.ux.wish_ids.get(&run.session).filter(|w| !w.is_empty()).cloned()
            .or_else(|| metadata.map(|s| s.wish.clone()).filter(|w| !w.is_empty())).unwrap_or_else(|| run.session.clone());
        sessions.push(usage_data::UsageSession {
            wish, session: run.session.clone(), label: run.wish.clone(), usage: run.usage.clone(),
            complete: metadata.map_or(run.status == RunStatus::Done, |s| s.complete), started_at: run.started_at,
        });
    }
    sessions.extend(state.ux.usage_sessions.iter().filter(|s| !state.runs.iter().any(|run| run.session == s.session)).cloned());
    sessions
}

pub struct UsageView {
    state: Entity<AppState>,
    evolve: Entity<EvolvePanel>,
    searches: [Entity<InputState>; 2],
    queries: [String; 2],
    choices: Vec<WishChoice>,
    scope: Scope,
    row_focus: Vec<FocusHandle>,
    warning_focus: FocusHandle,
    warnings_expanded: bool,
    selected: Option<String>,
    saved_scroll: f32,
    restore: logic::Restore,
    scroll: ScrollHandle,
    last_scroll: Rc<Cell<f32>>,
    scroll_ready: Rc<Cell<bool>>,
    restore_pending: Rc<Cell<bool>>,
}

impl UsageView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let scene = state.read(cx).scene.clone().unwrap_or_default();
        if scene.contains("usage-min") {
            window.resize(size(super::components::WINDOW_WIDTH, super::components::WINDOW_HEIGHT));
        } else if scene.contains("usage-tall") {
            window.resize(size(super::components::WINDOW_WIDTH, super::components::WINDOW_HEIGHT + theme::READ_WIDTH));
        }
        if scene.contains("usage-blank") {
            state.update(cx, |state, _| {
                if let Some(run) = state.current.and_then(|index| state.runs.get_mut(index)) {
                    run.usage = Usage::default();
                }
            });
        }
        let (saved_scope, selected, saved_scroll) = logic::decode(&settings::view_memory(cx, "usage"));
        let can_this = state.read(cx).current.is_some_and(|i| i < state.read(cx).runs.len());
        let initial_scope = saved_scope.unwrap_or(if scene.contains("usage-all") { Scope::AllRuns } else { Scope::ThisRun });
        let initial_scope = if initial_scope == Scope::ThisRun && !can_this { Scope::AllRuns } else { initial_scope };
        let evolve = cx.new(|cx| EvolvePanel::new(state.clone(), window, cx));
        let choices = Self::choices(&usage_sessions(state.read(cx)), cx);
        let searches = std::array::from_fn(|index| {
            let placeholder = tr(cx, TEXT, "Search wishes");
            let input = cx.new(|cx| InputState::new(window, cx).clean_on_escape().placeholder(placeholder));
            cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { this.queries[index] = input.read(cx).value().to_string(); cx.notify(); }
            }).detach();
            input
        });
        Self {
            state,
            evolve, searches, queries: Default::default(), choices,
            scope: initial_scope,
            row_focus: Vec::new(), warning_focus: cx.focus_handle(), warnings_expanded: false, selected, saved_scroll, restore: logic::Restore::default(), scroll: ScrollHandle::new(),
            last_scroll: Rc::new(Cell::new(saved_scroll)), scroll_ready: Rc::new(Cell::new(false)), restore_pending: Rc::new(Cell::new(false)),
        }
    }

    fn choices(sessions: &[usage_data::UsageSession], cx: &App) -> Vec<WishChoice> {
        let mut choices: Vec<_> = std::iter::once(WishChoice { id: "".into(), label: tr(cx, TEXT, "All wishes").into() })
            .chain(wish_scope::wishes(sessions).into_iter().map(|(id, label)| WishChoice { id, label })).collect();
        let prefs = &settings::Store::current(cx).ux;
        for id in [prefs.usage_wish.as_ref(), prefs.usage_compare.as_ref()].into_iter().flatten() {
            if !id.is_empty() && !choices.iter().any(|c| c.id.as_ref() == id) {
                choices.push(WishChoice { id: id.clone().into(), label: id.clone().into() });
            }
        }
        choices
    }
    fn sync_pickers(&mut self, sessions: &[usage_data::UsageSession], _: &mut Window, cx: &mut Context<Self>) {
        self.choices = Self::choices(sessions, cx);
    }

    fn scope_bar(&self, cx: &App) -> Div {
        let t = cx.tokens();
        let mut bar = h_flex().w_full().gap(theme::space(theme::density(cx), Step::Md));
        for index in 0..2 {
            let query = self.queries[index].trim().to_lowercase();
            let selected = if index == 0 { &settings::Store::current(cx).ux.usage_wish } else { &settings::Store::current(cx).ux.usage_compare };
            let choices: Vec<_> = self.choices.iter().filter(|choice| choice.id.is_empty()
                || selected.as_deref() == Some(choice.id.as_ref())
                || choice.label.to_lowercase().contains(&query) || choice.id.to_lowercase().contains(&query)).cloned().collect();
            let current = selected.as_ref().and_then(|id| choices.iter().position(|choice| choice.id.as_ref() == id)).unwrap_or(0);
            let mut picker = Select::new(("usage-picker", index), &t).selected(current);
            for (option, choice) in choices.iter().enumerate() {
                let label = if index == 1 && option == 0 { tr(cx, TEXT, "Compare with…").into() } else { choice.label.clone() };
                picker = picker.option(("usage-option", option), label);
            }
            let state = self.state.clone();
            picker = picker.on_select(move |option, _, cx| {
                if let Some(choice) = choices.get(option) {
                    let value = (!choice.id.is_empty()).then(|| choice.id.clone());
                    state.update(cx, |state, cx| if index == 0 { state.show_usage_for(value, cx); } else { state.set_usage_compare(value, cx); });
                }
            });
            bar = bar.child(v_flex().id(if index == 0 { "usage-wish-picker" } else { "usage-compare" }).flex_1().min_w_0()
                .child(TextField::new(("usage-search", index), &self.searches[index], &t)).child(picker));
        }
        bar
    }

    fn warning_summary(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let label = logic::warning_summary_text(count, |key| tr(cx, TEXT, key));
        h_flex()
            .id("usage-warnings-summary")
            .role(Role::Button).aria_label(label.clone()).aria_expanded(self.warnings_expanded)
            .min_h(theme::TARGET_MIN)
            .gap(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Sm))
            .border_1().border_color(t.border)
            .cursor_pointer()
            .text_size(theme::font(theme::density(cx), TypeSize::Body)).text_color(t.text)
            .hover(|this| this.bg(t.raised))
            .focus_visible(|this| this.bg(t.raised).border_color(t.gold).shadow(theme::focus_ring(&t)))
            .on_click(cx.listener(|this, _, _, cx| { this.warnings_expanded = !this.warnings_expanded; cx.notify(); }))
            .child(Icon::new("usage-warning-toggle", if self.warnings_expanded { IconName::ChevronDown } else { IconName::ChevronRight }, &t).size(Step::Lg))
            .child(label)
            .test_support().track_focus(&self.warning_focus.clone().tab_stop(true))
    }

    fn scope_tabs(&self, scope: Scope, can_show_run: bool, cx: &mut Context<Self>) -> Tabs {
        let t = cx.tokens();
        Tabs::new("usage-scope", &t)
            .selected_index(if scope == Scope::ThisRun { 0 } else { 1 })
            .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                if *ix == 0 && !can_show_run { return; }
                let next = if *ix == 0 { Scope::ThisRun } else { Scope::AllRuns };
                if this.scope != next {
                    this.scope = next; this.restore.cancel(); this.restore_pending.set(false); if !this.scroll_ready.get() { this.last_scroll.set(logic::scroll(-f32::from(this.scroll.offset().y))); } this.scroll_ready.set(true);
                    let sort = logic::encode(next, None, 0.).sort;
                    if settings::view_memory(cx, "usage").sort != sort { settings::remember_view("usage", |v| v.sort = sort, cx); }
                    cx.notify();
                }
            }))
            .item("usage-this-run", tr(cx, TEXT, "This run"))
            .item("usage-all-runs", tr(cx, TEXT, "All runs"))
    }

    fn run_table(&self, rows: &[RunRow], current: Option<usize>, cx: &mut Context<Self>) -> BaseTable {
        let t = cx.tokens();
        BaseTable::new("usage-runs")
            .row_count(rows.len() + 1)
            .column_count(RUN_COLS.len())
            .child(header_row(t, &RUN_COLS, &["Status", "Project", "Wish", "API cost", "Tokens", "Peak context", "Started"], cx))
            .child(BaseBody::new("body").children(rows.iter().zip(&self.row_focus).enumerate().map(|(ix, (row, focus))| {
                let index = row.index;
                let session = self.state.read(cx).runs[index].session.to_string();
                let over = over_line(row.peak);
                let is_current = current == Some(index);
                BaseRow::new(("tr", ix), ix + 2)
                    .flex()
                    .flex_row()
                    .h(theme::row_height(theme::density(cx)))
                    .cursor_pointer()
                    .track_focus(&focus.clone().tab_stop(true))
                    .border_l_2()
                    .border_color(if is_current { t.gold } else { transparent_black() })
                    .when(is_current, |this| this.bg(t.raised.opacity(super::components::FRAME_BORDER_OPACITY)))
                    .hover(|this| this.bg(t.raised))
                    .focus_visible(|this| this.bg(t.raised).border_color(t.gold).shadow(theme::focus_ring(&t)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.restore.cancel(); this.restore_pending.set(false); if !this.scroll_ready.get() { this.last_scroll.set(logic::scroll(-f32::from(this.scroll.offset().y))); } this.scroll_ready.set(true);
                        this.selected = Some(session.clone());
                        if settings::view_memory(cx, "usage").selected.as_deref() != Some(session.as_str()) { let selected = session.clone(); settings::remember_view("usage", |v| v.selected = Some(selected), cx); }
                        this.state.update(cx, |state, cx| state.open_run(index, cx)); cx.notify();
                    }))
                    .child(data_cell(
                        0,
                        RUN_COLS[0],
                        h_flex()
                            .min_w_0()
                            .gap(theme::space(theme::density(cx), Step::Xs))
                            .child(div().size_2().rounded_full().flex_shrink_0().bg(t.outcome(row.status, row.verified_end)))
                            .child(div().min_w_0().truncate().text_color(t.text).child(tr(cx, TEXT, row.label))), theme::density(cx)))
                    .child(data_cell(1, RUN_COLS[1], div().min_w_0().truncate().text_color(t.text).child(row.project.clone()), theme::density(cx)))
                    .child(data_cell(
                        2,
                        RUN_COLS[2],
                        div()
                            .id(("wish", ix))
                            .min_w_0()
                            .truncate()
                            .text_color(t.muted)
                            .tooltip(tooltip_text(row.wish.clone()))
                            .child(row.wish.clone()), theme::density(cx)))
                    .child(data_cell(3, RUN_COLS[3], div().text_color(t.text).child(fmt_dollars(Dollars { known: row.cost, missing: usize::from(row.cost_incomplete) })), theme::density(cx)))
                    .child(data_cell(4, RUN_COLS[4], div().text_color(t.muted).child(fmt_count(row.tokens, row.tokens_reported, row.tokens_missing)), theme::density(cx)))
                    .child(data_cell(
                        5,
                        RUN_COLS[5],
                        h_flex()
                            .id(("usage-run-peak", ix))
                            .tooltip(tooltip_text(tr(cx, TEXT, "Over the warning line")))
                            .gap(theme::space(theme::density(cx), Step::Xs))
                            .text_color(if over { t.fail } else { t.muted })
                            .when(over, |peak| peak.child(Icon::new("usage-context-warning", IconName::TriangleAlert, &t).size(Step::Md).color(IconColor::Warning)))
                            .child(fmt_tokens(row.peak)), theme::density(cx)))
                    .child(data_cell(6, RUN_COLS[6], div().min_w_0().truncate().text_color(t.muted).child(row.started.clone()), theme::density(cx)))
            })))
    }

    fn retry_note(&self, message: SharedString, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.clone();
        let t = cx.tokens();
        h_flex().w_full().items_center().gap(theme::space(theme::density(cx), Step::Sm))
            .child(ornament::stale_note(&cx.tokens(), message))
            .child(Button::new("usage-retry", tr(cx, TEXT, "Try again"), &t).variant(ButtonVariant::Ghost)
                .on_click(move |_, _, cx| state.update(cx, |state, cx| state.retry(FeedKind::Usage, cx))))
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> Div {
        let state = self.state.clone();
        let t = cx.tokens();
        v_flex().size_full().items_center().justify_center().p(theme::space(theme::density(cx), Step::Xl))
            .child(EmptyState::new("usage-empty", tr(cx, TEXT, "No usage yet"), &t)
                .description(tr(cx, TEXT, "Cost and token figures appear here once a wish has run."))
                .action(h_flex().gap(theme::space(theme::density(cx), Step::Md))
                    .child(div().id("action:usage.make-wish").test_support().child(
                        Button::new("usage-make-wish", tr(cx, TEXT, "Make a wish"), &t).gold_leaf()
                            .on_click(move |_, _, cx| state.update(cx, |state, cx| state.set_composing(true, cx)))))
                    .child(self.evolve.clone())))
    }

}

impl Render for UsageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let state = self.state.read(cx);
        let panel_state = panel_state(&state.feeds.usage, state.runs.is_empty());
        let screen = logic::screen_state(&panel_state, !state.runs.is_empty());
        if screen == logic::ScreenState::Loading { return ornament::empty_state(&t, tr(cx, TEXT, "Loading usage").into(), "".into()).size_full().into_any_element(); }
        if let PanelState::Failed(message) = &panel_state { return v_flex().size_full().p(theme::space(theme::density(cx), Step::Xl)).child(self.retry_note(message.clone(), cx)).into_any_element(); }
        if screen == logic::ScreenState::Empty { return self.render_empty(cx).into_any_element(); }
        let mut clear_saved_selection = false;
        let mut session_present = self.selected.as_ref().map(|id| state.runs.iter().any(|run| run.session.as_ref() == id));
        if self.restore.pending() && !state.runs.is_empty() && matches!(panel_state, PanelState::Ready) && session_present == Some(false) {
            self.selected = None;
            session_present = None;
            clear_saved_selection = true;
        }
        if let Some(offset) = self.restore.take(&panel_state, !state.runs.is_empty(), session_present, self.saved_scroll) {
            let handle = self.scroll.clone(); let ready = self.scroll_ready.clone(); let pending = self.restore_pending.clone();
            pending.set(true);
            cx.on_next_frame(window, move |_, window, cx| cx.on_next_frame(window, move |_, _, cx| {
                if pending.replace(false) {
                    let mut point = handle.offset(); point.y = -px(offset); handle.set_offset(point);
                    cx.notify();
                    ready.set(true);
                }
            }));
        }
        if state.runs.is_empty() {
            if clear_saved_selection && settings::view_memory(cx, "usage").selected.is_some() { settings::remember_view("usage", |v| v.selected = None, cx); }
            let mut empty = v_flex().size_full();
            if let PanelState::Stale(message) = &panel_state { empty = empty.child(self.retry_note(message.clone(), cx)); }
            return empty.child(self.render_empty(cx)).into_any_element();
        }
        let current = state.current.filter(|index| *index < state.runs.len());
        let sessions = usage_sessions(state);
        let wish = settings::Store::current(cx).ux.usage_wish.clone();
        let other = settings::Store::current(cx).ux.usage_compare.clone();
        let scope = if wish.is_some() || current.is_none() { Scope::AllRuns } else { self.scope };
        let scoped_sessions: Vec<_> = sessions.iter().filter(|s| scope == Scope::AllRuns || current.is_some_and(|i| state.runs[i].session == s.session)).cloned().collect();
        let aggregate = wish_scope::aggregate(&scoped_sessions, wish.as_deref());
        let selected_sessions = wish_scope::unique(&scoped_sessions, wish.as_deref());
        let selected_runs: Vec<Run> = selected_sessions.iter().filter_map(|s| state.runs.iter().find(|r| r.session == s.session).cloned()).collect();
        let mut summary = summarize(&selected_runs);
        for session in &selected_sessions {
            if !selected_runs.iter().any(|run| run.session == session.session) {
                add_usage_details(&mut summary, &session.usage);
            }
        }
        sort_costs(&mut summary.roles);
        summary.runs = aggregate.sessions;
        summary.cost = Dollars { known: aggregate.total_usd, missing: selected_sessions.iter().filter(|s| wish_scope::is_incomplete(s)).count() };
        summary.unpriced |= selected_sessions.iter().any(|s| !s.usage.unpriced().is_empty());
        summary.incomplete |= aggregate.incomplete;
        for row in &mut summary.roles {
            if row.usd.missing > 0 || selected_sessions.iter().any(|s| s.usage.roles.is_empty()) { row.usd.known = None; }
        }
        summary.models.clear();
        for m in &aggregate.models {
            add_cost(&mut summary.models, &m.model, m.usd, [m.input, m.cached, m.cache_write, m.output, m.total]);
        }
        sort_costs(&mut summary.models);
        let mut rows = run_rows(&state.runs);
        let ids: std::collections::HashSet<_> = selected_sessions.iter().map(|s| s.session.clone()).collect();
        let mut seen = std::collections::HashSet::new();
        rows.retain(|r| ids.contains(&state.runs[r.index].session) && seen.insert(state.runs[r.index].session.clone()));
        let subtitle: SharedString = match (scope, current) {
            (Scope::ThisRun, Some(index)) => format!("{} · {}", state.runs[index].project, state.runs[index].wish.split_whitespace().collect::<Vec<_>>().join(" ")).into(),
            _ if wish.is_some() => aggregate.label.clone(),
            _ if aggregate.sessions == 1 => tr(cx, TEXT, "1 run").into(),
            _ => tr(cx, TEXT, "{n} runs").replace("{n}", &aggregate.sessions.to_string()).into(),
        };
        while self.row_focus.len() < rows.len() {
            self.row_focus.push(cx.focus_handle());
        }
        let highlight = self.selected.as_ref().and_then(|id| state.runs.iter().position(|run| run.session.as_ref() == id)).or(current);
        if clear_saved_selection && settings::view_memory(cx, "usage").selected.is_some() { settings::remember_view("usage", |v| v.selected = None, cx); }
        let board_text = logic::board_text(logic::board_line(settings::board_tokens(cx)), |key| tr(cx, TEXT, key), fmt_tokens);
        let compact = logic::one_column_order(logic::cost_columns(f32::from(window.viewport_size().width)));
        let wide = !compact;
        let handle = self.scroll.clone(); let last = self.last_scroll.clone(); let ready = self.scroll_ready.clone();
        let all_runs = scope == Scope::AllRuns;
        let comparison = other.as_deref().map(|b| compare::compare(&sessions, wish.as_deref(), Some(b)));
        self.sync_pickers(&sessions, window, cx);
        let has_roles = !summary.roles.is_empty();
        v_flex()
            .size_full()
            .id("usage-scroll").overflow_y_scroll().track_scroll(&self.scroll)
            .on_prepaint(move |_, _, cx| { if ready.get() { let value = logic::scroll(-f32::from(handle.offset().y)); if (value - last.get()).abs() > 1. { last.set(value); settings::remember_view("usage", |v| v.scroll = value, cx); } } })
            .child(
                v_flex()
                    .w_full()
                    .max_w(logic::page_cap())
                    .mx_auto()
                    .p(theme::space(theme::density(cx), Step::Xl))
                    .gap(theme::space(theme::density(cx), Step::Lg))
                    .child(
                        h_flex()
                            .justify_between()
                            .gap(theme::space(theme::density(cx), Step::Lg))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap(theme::space(theme::density(cx), Step::Xs))
                                    .child(ornament::page_title(&t, tr(cx, TEXT, "Usage")))
                                    .child(div().truncate().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(subtitle)),
                            )
                            .child(h_flex().gap(theme::space(theme::density(cx), Step::Md)).flex_none().when(wish.is_none(), |bar| bar.child(self.scope_tabs(scope, current.is_some(), cx))).child(self.evolve.clone())
                                .child(Button::new("action:usage.make-wish", tr(cx, TEXT, "Make a wish"), &t).gold_leaf()
                                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |state, cx| state.set_composing(true, cx)))))),
                    )
                    .when(matches!(panel_state, PanelState::Stale(_)), |view| { if let PanelState::Stale(message) = &panel_state { view.child(self.retry_note(message.clone(), cx)) } else { view } })
                    .child(self.scope_bar(cx))
                    .when(aggregate.incomplete, |view| view.child(div().text_color(t.muted).child(tr(cx, TEXT, "Incomplete"))))
                    .when_some(comparison, |view, (a, b, delta)| {
                        let cols = [grow(), right(140.)];
                        let label = if wish.is_none() { SharedString::from(tr(cx, TEXT, "All wishes")) } else { a.label.clone() };
                        let values = [
                            (label, fmt_cost(a.total_usd), a.incomplete),
                            (b.label.clone(), fmt_cost(b.total_usd), b.incomplete),
                            (SharedString::from(tr(cx, TEXT, "Difference")), delta.map_or_else(|| UNKNOWN.to_owned(), |d| if d < 0. { format!("−{}", fmt_usd(-d)) } else { fmt_usd(d) }), false),
                        ];
                        view.child(panel(t, theme::density(cx)).child(
                            BaseTable::new("usage-compare-table").row_count(4).column_count(2)
                                .child(header_row(t, &cols, &["Wish", "API cost"], cx))
                                .child(BaseBody::new("body").children(values.into_iter().enumerate().map(|(i, (label, value, incomplete))| {
                                    BaseRow::new(("comparison", i), i + 2).flex().flex_row().h(theme::row_height(theme::density(cx)))
                                        .child(data_cell(0, cols[0], h_flex().gap(theme::space(theme::density(cx), Step::Sm)).child(label.clone().test_text(label)).when(incomplete, |v| v.child(tr(cx, TEXT, "Incomplete").test_text(tr(cx, TEXT, "Incomplete")))), theme::density(cx)))
                                        .child(data_cell(1, cols[1], div().child(value.clone().test_text(value)), theme::density(cx)))
                                })))
                        ))
                    })
                    .child(totals(&summary, cx))
                    .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(format!("{} · {}", tr(cx, TEXT, "Summary board"), board_text)))
                    .when(wide, |view| view.child(context_panel(&summary, all_runs, cx)).child(warnings_panel(&summary, all_runs, cx)))
                    .when(compact && !summary.warnings.is_empty(), |view| {
                        view.child(v_flex().gap(theme::space(theme::density(cx), Step::Sm))
                            .child(self.warning_summary(summary.warnings.len(), cx))
                            .when(self.warnings_expanded, |group| group.child(warnings_panel(&summary, all_runs, cx))))
                    })
                    .child(
                        div().flex().when(wide && has_roles, |v| v.flex_row()).when(!wide || !has_roles, |v| v.flex_col())
                            .gap(theme::space(theme::density(cx), Step::Lg))
                            .child(cost_panel("usage-models", "Cost by model", "Model", &summary.models, summary.unpriced, cx))
                            .when(has_roles, |this| this.child(cost_panel("usage-roles", "Cost by role", "Role", &summary.roles, false, cx))),
                    )
                    .when(compact, |view| view.child(context_panel(&summary, all_runs, cx)))
                    .child(
                        panel(t, theme::density(cx))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .gap(theme::space(theme::density(cx), Step::Lg))
                                    .child(panel_title(t, tr(cx, TEXT, "Runs")))
                                    .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, TEXT, "Newest first. Click a run to open it."))),
                            )
                            .child(self.run_table(&rows, highlight, cx)),
                    ),
            )
            .test_support().into_any_element()
    }
}

#[cfg(test)]
mod tests;
