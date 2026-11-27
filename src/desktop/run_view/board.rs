//! A factual overview and the latest model-written summary for each open run.
use super::super::i18n::{fill, tr, translate, Lang, Table};
use super::super::model::{board_facts, board_runs_with_prefs, AppState, BoardEntry, BoardFacts, BoardStatus, Run, RunStatus};
use super::banner::{wish_decision, wish_decision_with};
use super::super::ornament;
use crate::desktop::model::facade::{work as plain_text, settings};
use super::{run_icon, Button, ButtonVariant};
use super::super::theme::{self, Step, Tokened as _, TypeSize};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::{h_flex, v_flex, IconName};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const TEXT: Table = &[
    ("{} of {} verified", "已驗收 {} / {}"),
    ("no plan yet", "尚無計畫"),
    ("{} running", "{} 個進行中"),
    ("{} failed", "{} 個失敗"),
    ("needs you", "需要你處理"),
    ("Blocked", "已卡住"),
    ("just now", "剛剛"),
    ("{} min ago", "{} 分鐘前"),
    ("{} h ago", "{} 小時前"),
    ("{} d ago", "{} 天前"),
    ("Updating — last written {}", "更新中 — 上次撰寫於{}"),
    ("Writing the summary…", "正在撰寫摘要…"),
    ("Could not update ({}) — last written {}", "無法更新（{}）— 上次撰寫於{}"),
    ("Could not write the summary ({})", "無法撰寫摘要（{}）"),
    ("Summary up to date", "摘要已更新"),
    ("Writing", "撰寫中"),
    ("Failed", "失敗"),
    ("Off", "已關閉"),
    ("Nothing is running", "目前沒有執行中的工作"),
    ("+{} more", "另有 {} 個"),
    ("{} — {}", "{}，接下來：{}"),
    (", ", "，"),
    ("{}.", "{}。"),
    ("Waiting for the batch to finish; nothing needed from you now", "等待批次完成，目前無須操作"),
];

pub(super) fn facts_sentence(f: &BoardFacts, lang: Lang) -> String {
    let status = if f.status == RunStatus::Blocked && !f.needs_you { "Blocked" } else { f.status.label() };
    let mut parts = vec![translate(lang, TEXT, status).to_owned()];
    parts.push(if f.total == 0 {
        translate(lang, TEXT, "no plan yet").to_owned()
    } else {
        fill(translate(lang, TEXT, "{} of {} verified"), &[&f.verified.to_string(), &f.total.to_string()])
    });
    if f.running > 0 {
        parts.push(fill(translate(lang, TEXT, "{} running"), &[&f.running.to_string()]));
    }
    if f.failed > 0 {
        parts.push(fill(translate(lang, TEXT, "{} failed"), &[&f.failed.to_string()]));
    }
    if f.needs_you { parts.push(translate(lang, TEXT, "needs you").to_owned()); }
    fill(translate(lang, TEXT, "{}."), &[&parts.join(translate(lang, TEXT, ", "))])
}

pub(super) fn age_text(age_s: i64, lang: Lang) -> String {
    let (key, n) = if age_s < 60 { return translate(lang, TEXT, "just now").to_owned(); }
        else if age_s < 3600 { ("{} min ago", age_s / 60) }
        else if age_s < 86400 { ("{} h ago", age_s / 3600) }
        else { ("{} d ago", age_s / 86400) };
    fill(translate(lang, TEXT, key), &[&n.to_string()])
}

#[derive(Debug, PartialEq)]
pub(super) struct BoardLines {
    pub(super) facts: String,
    pub(super) recent: Option<String>,
    pub(super) next: Option<String>,
    pub(super) note: Option<String>,
}

pub(super) fn board_lines(run: &Run, entry: Option<&BoardEntry>, now_unix: i64, lang: Lang, decision: Option<&str>) -> BoardLines {
    let facts = BoardFacts { needs_you: false, ..board_facts(run) };
    let mut lines = BoardLines {
        facts: decision.map_or_else(|| facts_sentence(&facts, lang), str::to_owned),
        recent: None, next: None, note: None,
    };
    // A Waiting run with no decision keeps the writer's summary and note; only its next step
    // becomes this clause. With no entry, or an Off entry, the clause is the only line after the facts.
    let waiting = (run.status == RunStatus::Waiting && decision.is_none())
        .then(|| translate(lang, TEXT, "Waiting for the batch to finish; nothing needed from you now").to_owned());
    lines.next = waiting.clone();
    let Some(entry) = entry else { return lines; };
    if matches!(entry.status, BoardStatus::Off) { return lines; }
    if let Some(text) = &entry.text {
        let localize = |text: &str| crate::desktop::model::facade::work::board_sentence(text, lang).unwrap_or(text).to_owned();
        lines.recent = Some(localize(&text.recent));
        lines.next = waiting.or_else(|| text.next.as_deref().map(localize));
    }
    lines.note = match (&entry.status, &entry.text) {
        (BoardStatus::Writing, Some(text)) => Some(fill(translate(lang, TEXT, "Updating — last written {}"), &[&age_text(now_unix.saturating_sub(text.written_unix), lang)])),
        (BoardStatus::Writing, None) => Some(translate(lang, TEXT, "Writing the summary…").to_owned()),
        (BoardStatus::Failed(msg), Some(text)) => Some(fill(translate(lang, TEXT, "Could not update ({}) — last written {}"), &[msg.as_ref(), &age_text(now_unix.saturating_sub(text.written_unix), lang)])),
        (BoardStatus::Failed(msg), None) => Some(fill(translate(lang, TEXT, "Could not write the summary ({})"), &[msg.as_ref()])),
        _ => None,
    };
    lines
}

#[derive(Debug, PartialEq)]
pub(super) struct CardParts {
    pub(super) facts: String,
    pub(super) recent: Option<String>,
    pub(super) next: Option<String>,
    pub(super) note: Option<String>,
    pub(super) tip: Option<String>,
}

pub(super) fn board_line(lines: &BoardLines, lang: Lang) -> String {
    match (lines.recent.as_deref(), lines.next.as_deref()) {
        (Some(recent), Some(next)) => {
            let next = if lang == Lang::ZhTw { next.strip_prefix("下一步：").unwrap_or(next) } else { next };
            fill(translate(lang, TEXT, "{} — {}"), &[recent.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '。' | ',' | '，' | ';' | '；' | '!' | '！' | '?' | '？')), next])
        },
        (Some(recent), None) => recent.to_owned(),
        (None, Some(next)) => next.to_owned(),
        (None, None) => String::new(),
    }
}

pub(super) fn line_with_note(line: &str, note: Option<&str>) -> String {
    match note {
        Some(note) if line.is_empty() => note.to_owned(),
        Some(note) => format!("{line} · {note}"),
        None => line.to_owned(),
    }
}

/// A need title in plain words, under the same cache key the banner uses.
pub(super) fn shown(cx: &App) -> impl Fn(&SharedString) -> String + '_ {
    move |title: &SharedString| plain_text::plain(cx, title).shown.to_string()
}

pub(crate) fn compact_line(state: &AppState, index: usize, cx: &App) -> String {
    let run = &state.runs[index];
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| i64::try_from(time.as_secs()).unwrap_or(i64::MAX));
    let lang = *cx.global::<Lang>();
    if let Some(decision) = wish_decision_with(state, run, lang, &shown(cx)) {
        return decision;
    }
    let lines = board_lines(run, state.board.get(&run.session), now, lang, None);
    let line = plain_text::plain(cx, &SharedString::from(board_line(&lines, lang))).shown;
    let note = lines.note.map(|note| plain_text::plain(cx, &SharedString::from(note)).shown);
    line_with_note(&line, note.as_deref())
}

pub(super) fn card_parts(lines: &BoardLines, compact: bool, lang: Lang) -> CardParts {
    CardParts {
        facts: lines.facts.clone(),
        recent: if compact { None } else { lines.recent.clone() },
        next: if compact { let line = line_with_note(&board_line(lines, lang), lines.note.as_deref()); (!line.is_empty()).then_some(line) } else { lines.next.clone() },
        note: if compact { None } else { lines.note.clone() },
        tip: if compact { Some(std::iter::once(lines.facts.as_str()).chain(lines.recent.as_deref()).chain(lines.next.as_deref()).chain(lines.note.as_deref()).collect::<Vec<_>>().join("\n")) } else { None },
    }
}

pub(super) const COMPACT_CARD_ESTIMATE: f32 = 64.0;
pub(super) const MORE_ROW_HEIGHT: f32 = 20.0;
pub(super) const STRIP_ROW_HEIGHT: f32 = 24.0;

fn facts_belong_in_header(compact: bool, unread: bool) -> bool {
    compact && unread
}

#[::core::prelude::v1::test]
fn review_compact_board_card_reserves_a_line_for_the_summary() {
    assert!(facts_belong_in_header(true, true), "the unread control and two body lines exceed the compact card");
    assert!(!facts_belong_in_header(false, true));
}

pub(super) fn cards_that_fit(card_heights: &[f32], budget: f32) -> usize {
    if card_heights.is_empty() { return 0; }
    let budget = if budget.is_nan() { 0.0 } else { budget };
    let mut total = 0.0;
    let mut count = 0;
    for &height in card_heights {
        if !height.is_finite() || height < 0.0 || total + height > budget { break; }
        total += height;
        count += 1;
    }
    count.max(1)
}

pub(super) fn compact_visible_count(count: usize, height: f32, spacing: f32) -> usize {
    let heights: Vec<_> = (0..count).map(|i| COMPACT_CARD_ESTIMATE + if i == 0 { 0.0 } else { spacing }).collect();
    let budget = height - 2.0 * spacing;
    let all = cards_that_fit(&heights, budget);
    if all == count { all } else { cards_that_fit(&heights, budget - spacing - MORE_ROW_HEIGHT) }
}

pub(super) fn more_text(hidden: usize, lang: Lang) -> String {
    fill(translate(lang, TEXT, "+{} more"), &[&hidden.to_string()])
}

pub(super) fn hidden_names(projects: &[String], visible: usize) -> String {
    projects.get(visible..).unwrap_or_default().join("\n")
}

pub(super) fn card_tooltip(entry: Option<&BoardEntry>, lang: Lang) -> SharedString {
    let key = match entry.map(|entry| &entry.status) {
        Some(BoardStatus::Idle) => "Summary up to date",
        Some(BoardStatus::Writing) => "Writing",
        Some(BoardStatus::Failed(_)) => "Failed",
        Some(BoardStatus::Off) | None => "Off",
    };
    translate(lang, TEXT, key).into()
}

fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| crate::desktop::components::tooltip("board-tooltip", text.clone(), Some(theme::READ_WIDTH), window, cx)
}

pub(super) fn strip_decisions(state: &AppState, runs: &[usize], lang: Lang, show: &dyn Fn(&SharedString) -> String) -> Vec<String> {
    runs.iter().filter_map(|&i| {
        let run = &state.runs[i];
        // The banner already gives the selected wish's decision.
        if state.run().is_some_and(|selected| selected.session == run.session) { return None; }
        wish_decision_with(state, run, lang, show).map(|decision| format!("{} · {decision}", run.project))
    }).collect()
}

/// The "+N more" tooltip: each hidden wish's project, with its decision when it has one.
pub(super) fn more_names(state: &AppState, runs: &[usize], visible: usize, lang: Lang, show: &dyn Fn(&SharedString) -> String) -> String {
    let projects: Vec<_> = runs.iter().map(|&i| {
        let run = &state.runs[i];
        wish_decision_with(state, run, lang, show).map_or_else(|| run.project.to_string(), |decision| format!("{} · {decision}", run.project))
    }).collect();
    hidden_names(&projects, visible)
}

pub(super) fn board_strip(decisions: &[String], cx: &App) -> AnyElement {
    let t = cx.tokens();
    let d = theme::density(cx);
    let text = decisions.join("  /  ");
    let tip = SharedString::from(decisions.join("\n"));
    div().id("board-strip").h(px(STRIP_ROW_HEIGHT)).flex().flex_none().w_full().min_w_0().items_center().px(theme::space(d, Step::Xs))
        .tooltip(tooltip(tip)).child(div().flex_1().min_w_0().truncate().text_size(theme::font(d, TypeSize::Body)).text_color(t.text).child(text.clone().test_text(text))).test_support().into_any_element()
}

pub(super) fn board_with_hover(state: &AppState, compact: bool, limit: Option<usize>, lift: &dyn Fn(&SharedString) -> f32, hover: std::rc::Rc<dyn Fn(SharedString, bool, &mut App)>, cx: &App) -> AnyElement {
    let mark_read = std::rc::Rc::new(|run: Run, cx: &mut App| {
        settings::Store::edit(cx, |settings| plain_text::change_mark(&run, &mut settings.ux, plain_text::ReadAction::MarkRead));
        cx.refresh_windows();
    });
    board_with_hover_and_mark_read(state, compact, limit, lift, hover, mark_read, cx)
}

pub(super) fn board_with_hover_and_mark_read(state: &AppState, compact: bool, limit: Option<usize>, lift: &dyn Fn(&SharedString) -> f32, hover: std::rc::Rc<dyn Fn(SharedString, bool, &mut App)>, mark_read: std::rc::Rc<dyn Fn(Run, &mut App)>, cx: &App) -> AnyElement {
    let t = cx.tokens();
    let d = theme::density(cx);
    let lang = *cx.global::<Lang>();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| i64::try_from(time.as_secs()).unwrap_or(i64::MAX));
    let runs = board_runs(state, &settings::Store::current(cx).ux, lang);
    let mut list = v_flex().gap(theme::space(d, Step::Sm)).w_full()
        .when(!compact, |this| this.max_w(theme::READ_WIDTH));
    if runs.is_empty() {
        return list.child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted).child(tr(cx, TEXT, "Nothing is running"))).into_any_element();
    }
    let visible = limit.unwrap_or(runs.len()).min(runs.len());
    let show = shown(cx);
    for &index in &runs[..visible] {
        let run = &state.runs[index];
        let entry = state.board.get(&run.session);
        let decision = wish_decision_with(state, run, lang, &show);
        let mut lines = board_lines(run, entry, now, lang, decision.as_deref());
        for text in [&mut lines.recent, &mut lines.next].into_iter().flatten() {
            *text = plain_text::plain(cx, &SharedString::from(text.as_str())).shown.to_string();
        }
        let CardParts { facts, recent, next, note, tip } = card_parts(&lines, compact, lang);
        let tip = tip.map(|text| plain_text::plain(cx, &SharedString::from(text)).shown);
        let (icon, color) = match entry.map(|entry| &entry.status) {
            Some(BoardStatus::Idle) => (IconName::CircleCheck, t.ok),
            Some(BoardStatus::Writing) => (IconName::LoaderCircle, t.run),
            Some(BoardStatus::Failed(_)) => (IconName::CircleX, t.fail),
            Some(BoardStatus::Off) | None => (IconName::Dash, t.muted),
        };
        let sentence = |text: String, muted: bool| div().min_w_0().text_size(theme::font(d, TypeSize::Body))
            .text_color(if muted { t.muted } else { t.text }).when(compact, |this| this.truncate().line_height(theme::space(d, Step::Lg))).child(text.clone().test_text(text));
        let key = run.session.clone();
        let on_hover = hover.clone();
        let mark_run = run.clone();
        let on_mark_read = mark_read.clone();
        let unread = plain_text::is_unread(run, &settings::Store::current(cx).ux);
        let facts_in_header = decision.is_none() && facts_belong_in_header(compact, unread);
        let card = ornament::raised_card(&t, lift(&run.session), 0.0)
            .id(("board-row", index))
            .when_some(tip, |this, tip| this.tooltip(tooltip(tip)))
            .on_hover(move |inside: &bool, _, cx| on_hover(key.clone(), *inside, cx))
            .w_full().p(if compact { theme::space(d, Step::Xs) } else { theme::space(d, Step::Sm) })
            .when(compact, |this| this.h(px(COMPACT_CARD_ESTIMATE)).flex_none())
            .child(v_flex().gap(if compact { theme::space(d, Step::Xs) / 2.0 } else { theme::space(d, Step::Xs) }).min_w_0()
                .child(h_flex().gap(theme::space(d, Step::Sm)).items_center()
                    .child(div().flex_1().min_w_0().text_size(theme::font(d, TypeSize::Label)).text_color(t.text)
                        .when(compact, |this| this.truncate().line_height(theme::space(d, Step::Lg)))
                        .child(if facts_in_header { format!("{} · {}", run.project, facts).into() } else { run.project.clone() }))
                    .when(unread, |this| this.child(Button::new("run-mark-read", plain_text::action_label(plain_text::ReadAction::MarkRead, lang), &t).on_click(move |_, _, cx| { cx.stop_propagation(); on_mark_read(mark_run.clone(), cx); })))
                    .child(div().id(("board-status", index)).tooltip(tooltip(card_tooltip(entry, lang)))
                        .child(run_icon(icon, Step::Lg, color, &t))))
                .when(!facts_in_header, |this| this.child(sentence(facts, false)))
                .when_some(recent, |this, text| this.child(sentence(text, false)))
                .when_some(next.filter(|_| !compact || decision.is_none()), |this, text| this.child(sentence(text, false)))
                .when_some(note, |this, text| this.child(sentence(text, true))));
        list = list.child(card);
    }
    if visible < runs.len() {
        let names = more_names(state, &runs, visible, lang, &show);
        list = list.child(div().id("board-more").h(px(MORE_ROW_HEIGHT)).flex_none()
            .text_size(theme::font(d, TypeSize::Body)).text_color(t.muted)
            .tooltip(tooltip(names)).child(more_text(runs.len() - visible, lang)));
    }
    list.into_any_element()
}

pub(in crate::desktop) fn board_runs(state: &AppState, prefs: &crate::desktop::ux::prefs::UxPrefs, lang: Lang) -> Vec<usize> {
    let mut runs = board_runs_with_prefs(state, prefs);
    for (i, run) in state.runs.iter().enumerate() {
        if run.status != RunStatus::Done && !runs.contains(&i) && wish_decision(state, run, lang).is_some() {
            runs.push(i);
        }
    }
    runs.sort_by_key(|&i| wish_decision(state, &state.runs[i], lang).is_none());
    runs
}
