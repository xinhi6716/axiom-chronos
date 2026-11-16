//! The control bar at the foot of the Run screen: what this run offers right now, and its event log.
mod interjection;
mod render;
mod dialogs;
#[cfg(test)]
mod interjection_accept;

use super::i18n::{tr, translate, Lang, Table};
use super::model::{AppState, Backend, LogLevel, LogLine, NeedKind, RunStatus, Selection, TextSource, UnitState, WishRequest, YOU};
use super::components::{self, DialogFrame, Button, ButtonVariant, Icon, IconButton, IconColor, Kbd, TextArea, TextAreaEvent, TextAreaState};
use super::motion;
use super::theme::{self, Step, Tokened as _, Tokens, TypeSize};
use crate::base::Res;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) const RUNNING_ENTRY_HEIGHT: Pixels = super::model::facade::work::RUNNING_ENTRY_HEIGHT;

const T: Table = &[
    ("Stop", "停止"),
    ("Resume", "接續"),
    ("Report", "報告"),
    ("Open in editor", "用編輯器開啟"),
    ("Copy", "複製"),
    ("Open folder", "開啟資料夾"),
    ("Waiting on usage limit", "等待用量額度恢復"),
    ("Waiting on batch", "等待批次"),
    ("Needs you", "需要你"),
    ("Done", "完成"),
    ("Send", "送出"),
    ("send", "送出"),
    ("new line", "換行"),
    ("Add to the work, ask a question, or say stop", "補充要求、提問，或叫它停下來"),
    ("Reply to Chronos (optional)", "回覆 Chronos（可不填）"),
    ("Resume now", "立即接續"),
    ("Resuming…", "正在接續…"),
    ("Stopping…", "正在停止…"),
    ("Stop this wish?", "要停止這個願望嗎？"),
    ("It can be resumed later.", "之後可以接續。"),
    ("Keep running", "繼續執行"),
    ("Make another wish", "再許一個願望"),
    ("View report", "查看報告"),
    ("This run did not write a report", "這次執行沒有產生報告"),
    ("Started in terminal: view only", "在終端機啟動：僅供檢視"),
    ("To interject or stop it, use the terminal it runs in.", "要插話或停止，請到執行它的終端機。"),
    ("Chronos needs you before it can continue.", "Chronos 需要你才能繼續。"),
    ("Chronos continues when the batch finishes.", "批次完成後 Chronos 會繼續。"),
    ("Verified {done} of {total}", "已驗收 {done} / {total}"),
    ("{n} not verified", "{n} 個尚未驗收"),
    ("No wish selected. Press Ctrl+N to make one.", "尚未選擇願望。按 Ctrl+N 許願。"),
    ("Not connected to a session, so nothing was sent. Your text is still here.", "目前沒有連上工作階段，沒有送出任何內容。文字還留著。"),
    ("Not connected to a session, so it was not stopped.", "目前沒有連上工作階段，沒有停止。"),
    ("Not connected to a session, so it was not resumed.", "目前沒有連上工作階段，沒有接續。"),
    ("No answer from the session yet. You can try again.", "工作階段還沒有回應，可以再試一次。"),
    ("You", "你"),
    ("It continues by itself when the limit resets.", "額度恢復後會自動繼續。"),
    ("Event log", "事件紀錄"),
    ("Show the event log", "顯示事件紀錄"),
    ("Hide the event log", "隱藏事件紀錄"),
    ("All", "全部"),
    ("Info", "資訊"),
    ("OK", "成功"),
    ("Warnings", "警告"),
    ("Errors", "錯誤"),
    ("Jump to latest", "跳到最新"),
    ("{n} new", "{n} 則新紀錄"),
    ("No events yet.", "還沒有事件。"),
    ("No events at this level.", "這個等級沒有事件。"),
    ("Close", "關閉"),
    ("Reading the report…", "正在讀取報告…"),
    ("Could not read the report: {error}", "讀不到報告：{error}"),
    ("Only the beginning is shown: the report is longer.", "報告太長，只顯示開頭。"),
    ("About {}: ", "關於 {}："),
    ("goal {}", "目標 {}"),
    ("module {}", "模組 {}"),
    ("unit {}", "單元 {}"),
];

const LOG_HEIGHT: Pixels = components::tokens::LOG_HEIGHT;
const PENDING_TIMEOUT: Duration = components::tokens::PENDING_TIMEOUT;
const REPORT_LIMIT: usize = 256 * 1024;

pub(super) use super::model::facade::work::{Primary, Entry, ReportOffer, Offer, offer};

pub(super) fn sendable(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()).then_some(text)
}

/// The source column: the engine does not know the language, so its "You" is translated here.
pub(super) fn source_label(source: &SharedString, cx: &App) -> SharedString {
    let lang = *cx.global::<Lang>();
    if source.as_ref() == YOU {
        tr(cx, T, YOU).into()
    } else {
        source_name(lang, source)
    }
}

/// A role id such as `chronos:dispatcher` reads as the role's one name; any other source (a tool
/// or unit name) is shown as reported.
pub(super) fn source_name(lang: Lang, source: &SharedString) -> SharedString {
    super::i18n::role_name(lang, source)
}

/// What a person's message is about: the selected module or unit, and the goal it serves.
#[allow(unused_imports)]
pub(super) use super::model::facade::work::{Subject, subject_of, address_line, address_text};

/// The box's new text: the address first, then whatever the person had already typed. The
/// `inserted` address is the one this box was last given; only that exact text is taken off the
/// front, so a second click replaces the first, while words the person typed are never cut, even
/// when they look like an address.
pub(super) fn addressed_draft(draft: &str, address: &str, inserted: Option<&str>) -> String {
    let rest = inserted.filter(|prefix| !prefix.is_empty()).and_then(|prefix| draft.strip_prefix(prefix)).unwrap_or(draft);
    format!("{address}{rest}")
}

fn you_line(text: &str, time: SharedString, you: &'static str) -> LogLine {
    LogLine {
        time,
        source: you.into(),
        text: text.to_owned().into(),
        level: LogLevel::Info,
    }
}

#[cfg(test)]
fn clock(local_secs: i64) -> String {
    let day = local_secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

pub(super) fn now_clock() -> SharedString {
    super::model::facade::work::now_clock()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    All,
    Info,
    Ok,
    Warn,
    Error,
}

impl Level {
    fn admits(self, level: LogLevel) -> bool {
        match self {
            Self::All => true,
            Self::Info => level == LogLevel::Info,
            Self::Ok => level == LogLevel::Ok,
            Self::Warn => level == LogLevel::Warn,
            Self::Error => level == LogLevel::Error,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Info => "Info",
            Self::Ok => "OK",
            Self::Warn => "Warnings",
            Self::Error => "Errors",
        }
    }
}

const LEVELS: [Level; 5] = [Level::All, Level::Info, Level::Ok, Level::Warn, Level::Error];

/// What a change in the run's log means for the rows already on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogChange {
    Same,
    Append,
    Rebuild,
}

fn log_change(same_session: bool, seen: usize, now: usize) -> LogChange {
    match (same_session, now.cmp(&seen)) {
        (false, _) | (true, std::cmp::Ordering::Less) => LogChange::Rebuild,
        (true, std::cmp::Ordering::Equal) => LogChange::Same,
        (true, std::cmp::Ordering::Greater) => LogChange::Append,
    }
}

struct LogPanel {
    open: bool,
    level: Level,
    rows: Vec<LogLine>,
    list: ListState,
    seen: usize,
    session: Option<SharedString>,
    unread: usize,
    focus: FocusHandle,
}

impl LogPanel {
    fn new(cx: &mut App) -> Self {
        let list = ListState::new(0, ListAlignment::Top, components::tokens::LOG_OVERSCAN);
        list.set_follow_mode(FollowMode::Tail);
        Self {
            open: false,
            level: Level::All,
            rows: vec![],
            list,
            seen: 0,
            session: None,
            unread: 0,
            focus: cx.focus_handle(),
        }
    }

    fn rebuild(&mut self, session: Option<SharedString>, lines: &[LogLine]) {
        self.session = session;
        self.seen = lines.len();
        self.unread = 0;
        let level = self.level;
        self.rows = lines.iter().filter(|l| level.admits(l.level)).cloned().collect();
        self.list.reset(self.rows.len());
        self.list.set_follow_mode(FollowMode::Tail);
    }

    fn append(&mut self, lines: &[LogLine]) {
        let before = self.rows.len();
        let level = self.level;
        self.rows.extend(lines[self.seen..].iter().filter(|l| level.admits(l.level)).cloned());
        self.seen = lines.len();
        let added = self.rows.len() - before;
        if added > 0 {
            self.list.splice(before..before, added);
            if !self.list.is_following_tail() {
                self.unread += added;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notice {
    NotSent,
    NotStopped,
    NotResumed,
    NoAnswer,
}

impl Notice {
    fn text(self) -> &'static str {
        match self {
            Self::NotSent => "Not connected to a session, so nothing was sent. Your text is still here.",
            Self::NotStopped => "Not connected to a session, so it was not stopped.",
            Self::NotResumed => "Not connected to a session, so it was not resumed.",
            Self::NoAnswer => "No answer from the session yet. You can try again.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingKind {
    Stopping,
    Resuming,
}

struct Pending {
    kind: PendingKind,
    status: RunStatus,
}

enum ReportText {
    Loading,
    Ready { text: SharedString, cut: bool },
    Failed(String),
}

struct ReportView {
    path: Option<PathBuf>,
    text: ReportText,
}

fn cut_report(mut text: String) -> (String, bool) {
    if text.len() <= REPORT_LIMIT {
        return (text, false);
    }
    let mut end = REPORT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

fn read_report(path: &Path) -> Result<(String, bool), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(cut_report(String::from_utf8_lossy(&bytes).into_owned()))
}

pub(super) use super::model::facade::work::{Ask, ask};

struct Facts {
    offer: Offer,
    status: RunStatus,
    session: SharedString,
    need: Option<(SharedString, SharedString)>,
    verified: usize,
    total: usize,
    cost: Option<f64>,
    log_lines: usize,
}

pub struct Control {
    state: Entity<AppState>,
    input: Entity<TextAreaState>,
    session: Option<SharedString>,
    entry: Entry,
    drafts: HashMap<SharedString, String>,
    /// The address this box was last given, so a later one can replace exactly that.
    inserted: Option<String>,
    notice: Option<Notice>,
    pending: Option<Pending>,
    pending_timeout: Option<Task<()>>,
    /// The newest entry of `AppState::errors` this bar has looked at.
    errors_seen: u64,
    log: LogPanel,
    report: Option<ReportView>,
    _subscriptions: Vec<Subscription>,
}

impl Control {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = TextAreaState::new(window, cx);
        input.update(cx, |input, cx| { input.set_rows(2, cx); input.set_submit_on_enter(true, cx); });
        let subscriptions = vec![
            cx.observe_in(&state, window, |this, _, window, cx| this.sync(window, cx)),
            cx.subscribe_in(&input, window, |this, _, event: &TextAreaEvent, window, cx| match event {
                TextAreaEvent::Change => {
                    this.notice = None;
                    cx.notify();
                }
                TextAreaEvent::Submit => this.submit(window, cx),
            }),
        ];
        cx.defer_in(window, |this, window, cx| {
            this.sync(window, cx);
            this.apply_scene(window, cx);
        });
        Self {
            log: LogPanel::new(cx),
            state,
            input,
            session: None,
            entry: Entry::Hidden,
            drafts: HashMap::new(),
            inserted: None,
            notice: None,
            pending: None,
            pending_timeout: None,
            errors_seen: 0,
            report: None,
            _subscriptions: subscriptions,
        }
    }

    fn facts(&self, cx: &App) -> Option<Facts> {
        let run = self.state.read(cx).run()?;
        Some(Facts {
            offer: offer(run.status, run.hosted, run.cwd.is_some(), run.report.is_some()),
            status: run.status,
            session: run.session.clone(),
            need: run
                .needs
                .iter()
                .find(|n| n.kind != NeedKind::Interjection)
                .map(|n| (n.title.clone(), n.note.clone())),
            verified: run.count(UnitState::Verified),
            total: run.units.len(),
            cost: run.usage.total_usd,
            log_lines: run.log.len(),
        })
    }

    /// Follows the model: keeps drafts per run, the placeholder per state, and clears finished requests.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let facts = self.facts(cx);
        let session = facts.as_ref().map(|f| f.session.clone());
        let state = self.state.read(cx);
        let failed = state
            .errors
            .iter()
            .any(|e| e.id > self.errors_seen && e.session.is_some() && e.session == self.session);
        let renamed = match (&self.session, &session) {
            (Some(old), Some(new)) => state.renames.get(new) == Some(old),
            _ => false,
        };
        self.errors_seen = state.next_error;
        if failed {
            self.pending = None;
            self.pending_timeout = None;
        }
        if renamed {
            self.session = session;
        } else if session != self.session {
            let draft = self.input.read(cx).value(cx);
            if let Some(old) = self.session.take() {
                if draft.trim().is_empty() {
                    self.drafts.remove(&old);
                } else {
                    self.drafts.insert(old, draft.to_string());
                }
            }
            let restored = session.as_ref().and_then(|s| self.drafts.get(s)).cloned().unwrap_or_default();
            self.input.update(cx, |s, cx| s.set_value(restored, window, cx));
            self.inserted = None;
            self.session = session;
            self.notice = None;
            self.pending = None;
            self.pending_timeout = None;
        }
        let entry = facts.as_ref().map_or(Entry::Hidden, |f| f.offer.entry);
        if entry != self.entry {
            self.entry = entry;
            let placeholder = match entry {
                Entry::Reply => tr(cx, T, "Reply to Chronos (optional)"),
                _ => tr(cx, T, "Add to the work, ask a question, or say stop"),
            };
            self.input.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
        if let (Some(pending), Some(facts)) = (&self.pending, &facts) {
            if pending.status != facts.status {
                self.pending = None;
                self.pending_timeout = None;
            }
        }
        if self.log.open {
            self.sync_log(cx);
        }
        self.take_address(window, cx);
        cx.notify();
    }

    /// Opens the box for the message the details panel asked for, ahead of anything typed.
    fn take_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = self.state.read(cx).address.clone() else { return };
        if self.session.as_ref() != Some(&address.session) {
            return;
        }
        self.state.update(cx, |state, _| state.address = None);
        if self.entry != Entry::Interjection {
            return;
        }
        let text = addressed_draft(&self.input.read(cx).value(cx), &address.text, self.inserted.as_deref());
        self.inserted = Some(address.text.to_string());
        self.input.update(cx, |input, cx| input.set_value(text, window, cx));
        self.input.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn sync_log(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let Some(run) = state.run() else {
            self.log.rebuild(None, &[]);
            return;
        };
        let same = self.log.session.as_ref() == Some(&run.session);
        match log_change(same, self.log.seen, run.log.len()) {
            LogChange::Same => {}
            LogChange::Append => self.log.append(&run.log),
            LogChange::Rebuild => self.log.rebuild(Some(run.session.clone()), &run.log),
        }
    }

    fn toggle_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log.open = !self.log.open;
        if self.log.open {
            self.log.session = None;
            self.sync_log(cx);
            self.log.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn set_level(&mut self, level: Level, cx: &mut Context<Self>) {
        self.log.level = level;
        self.log.session = None;
        self.sync_log(cx);
        cx.notify();
    }

    fn connected(&self, cx: &App) -> bool {
        self.state.read(cx).backend.is_some()
    }

    fn append_you(&mut self, text: &str, cx: &mut Context<Self>) {
        let line = you_line(text, now_clock(), tr(cx, T, "You"));
        self.state.update(cx, |s, _| {
            if let Some(run) = s.current.and_then(|i| s.runs.get_mut(i)) {
                run.log.push(line);
            }
        });
    }

    fn clear_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.inserted = None;
        if let Some(session) = &self.session {
            self.drafts.remove(session);
        }
    }

    /// Enter in the text box: sends an interjection, or resumes with the reply that was typed.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.facts(cx).map(|f| f.offer.entry) {
            Some(Entry::Interjection) => self.send(window, cx),
            Some(Entry::Reply) if sendable(&self.input.read(cx).value(cx)).is_some() => self.resume(window, cx),
            _ => {}
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value(cx);
        let Some(message) = sendable(&text) else { return };
        if self.pending.is_some() {
            return;
        }
        if !self.connected(cx) {
            self.notice = Some(Notice::NotSent);
            cx.notify();
            return;
        }
        self.append_you(message, cx);
        self.state.update(cx, |s, cx| s.interject(message, cx));
        self.clear_input(window, cx);
        cx.notify();
    }

    fn wait_for(&mut self, kind: PendingKind, status: RunStatus, cx: &mut Context<Self>) {
        self.pending = Some(Pending { kind, status });
        self.pending_timeout = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PENDING_TIMEOUT).await;
            let _ = this.update(cx, |this, cx| {
                this.pending = None;
                this.notice = Some(Notice::NoAnswer);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn ask_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let view = cx.entity().downgrade();
        ask(
            Ask {
                title: tr(cx, T, "Stop this wish?"),
                detail: tr(cx, T, "It can be resumed later."),
                confirm: tr(cx, T, "Stop"),
                back: tr(cx, T, "Keep running"),
                danger: true,
                focus_confirm: true,
            },
            window,
            cx,
            move |_, cx| {
                let _ = view.update(cx, |this, cx| this.stop(cx));
            },
        );
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.connected(cx) {
            self.notice = Some(Notice::NotStopped);
            cx.notify();
            return;
        }
        let status = self.facts(cx).map_or(RunStatus::Active, |f| f.status);
        self.wait_for(PendingKind::Stopping, status, cx);
        self.state.update(cx, |s, cx| s.stop_current(cx));
    }

    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(facts) = self.facts(cx) else { return };
        if self.pending.is_some() {
            return;
        }
        if !self.connected(cx) {
            self.notice = Some(Notice::NotResumed);
            cx.notify();
            return;
        }
        let text = self.input.read(cx).value(cx);
        let reply = (facts.offer.entry == Entry::Reply).then(|| sendable(&text)).flatten();
        if let Some(reply) = reply {
            self.append_you(reply, cx);
        }
        self.wait_for(PendingKind::Resuming, facts.status, cx);
        self.state.update(cx, |s, cx| s.resume_current(reply, cx));
        if facts.offer.entry == Entry::Reply {
            self.clear_input(window, cx);
        }
    }

    fn open_folder(&self, cx: &mut App) {
        let cwd = self.state.read(cx).run().and_then(|r| r.cwd.clone());
        if let Some(cwd) = cwd {
            cx.open_with_system(&cwd);
        }
    }

    fn open_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.state.read(cx).run().and_then(|r| r.report.clone()) else { return };
        match source {
            TextSource::Inline(text) => {
                self.report = Some(ReportView {
                    path: None,
                    text: ReportText::Ready { text, cut: false },
                });
            }
            TextSource::Path(path) => {
                self.report = Some(ReportView {
                    path: Some(path.clone()),
                    text: ReportText::Loading,
                });
                let read = cx.background_spawn(async move { read_report(&path) });
                cx.spawn(async move |this, cx| {
                    let result = read.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(report) = &mut this.report {
                            report.text = match result {
                                Ok((text, cut)) => ReportText::Ready { text: text.into(), cut },
                                Err(error) => ReportText::Failed(error),
                            };
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _window, cx| {
            view.update(cx, |this, cx| {
        let dialog = dialog.entrance(motion::DIALOG_ENTRANCE);
        let d = theme::density(cx);
        let t = cx.tokens();
        let Some(report) = &this.report else { return dialog };
        let path = report.path.clone();
        let copied = match &report.text {
            ReportText::Ready { text, .. } => Some(text.clone()),
            _ => None,
        };
        let body: AnyElement = match &report.text {
            ReportText::Loading => div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted).child(tr(cx, T, "Reading the report…")).into_any_element(),
            ReportText::Failed(error) => div()
                .text_size(theme::font(d, TypeSize::Body))
                .text_color(t.fail)
                .child(tr(cx, T, "Could not read the report: {error}").replace("{error}", error))
                .into_any_element(),
            ReportText::Ready { text, cut } => v_flex()
                .gap(theme::space(d, Step::Sm))
                .text_size(theme::font(d, TypeSize::Body))
                .child(div().child(text.clone()))
                .when(*cut, |this| {
                    this.child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.review).child(tr(cx, T, "Only the beginning is shown: the report is longer.")))
                })
                .into_any_element(),
        };
        dialog
            .max_w(theme::READ_WIDTH)
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .title(div().text_size(theme::font(d, TypeSize::Title)).child(tr(cx, T, "Report")))
            .child(body)
            .footer(
                h_flex().gap(theme::space(d, Step::Sm))
                    .when_some(path, |this, path| {
                        this.child(
                            Button::new("report-open", tr(cx, T, "Open in editor"), &t)
                                .leading_icon(IconName::ExternalLink)
                                .on_click(move |_, _, cx| cx.open_with_system(&path)),
                        )
                    })
                    .child(
                        Button::new("report-copy", tr(cx, T, "Copy"), &t)
                            .leading_icon(IconName::Copy)
                            .disabled(copied.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(text) = &copied {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                                }
                            }),
                    )
                    .child(
                        Button::new("report-close", tr(cx, T, "Close"), &t).gold_leaf()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
            })
        });
    }

    /// Demo only: puts the bar into a named state so it can be captured.
    fn apply_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = self.state.read(cx).scene.clone() else { return };
        let scene = scene.strip_suffix("-min").map_or(scene.as_str(), |base| {
            window.resize(size(components::tokens::WINDOW_WIDTH, components::tokens::WINDOW_HEIGHT));
            base
        });
        let select = |status: RunStatus, this: &mut Self, cx: &mut Context<Self>| {
            this.state.update(cx, |s, cx| {
                if let Some(i) = s.runs.iter().position(|r| r.status == status) {
                    s.open_run(i, cx);
                }
            });
        };
        match scene {
            "control-dialog" => {
                self.state.update(cx, |state, _| state.scene = None);
                open_control_dialog(&self.state, window, cx);
            }
            "blocked" => select(RunStatus::Blocked, self, cx),
            "waiting" => select(RunStatus::Waiting, self, cx),
            "done" => select(RunStatus::Done, self, cx),
            "report" => {
                select(RunStatus::Done, self, cx);
                self.sync(window, cx);
                self.open_report(window, cx);
            }
            "view-only" => self.state.update(cx, |s, cx| {
                s.runs[0].hosted = false;
                cx.notify();
            }),
            "stop" => self.ask_stop(window, cx),
            "typing" => self.input.update(cx, |s, cx| s.set_value("先把 causal 的那個失敗修好，再繼續後面的單元。", window, cx)),
            "send-failed" => {
                self.input.update(cx, |s, cx| s.set_value("先把 causal 的那個失敗修好，再繼續後面的單元。", window, cx));
                self.send(window, cx);
            }
            "sent" => {
                self.state.update(cx, |s, _| s.backend = Some(Box::new(SceneBackend)));
                self.input.update(cx, |s, cx| s.set_value("先把 causal 的那個失敗修好。", window, cx));
                self.send(window, cx);
                self.toggle_log(window, cx);
            }
            "stopping" => {
                self.state.update(cx, |s, _| s.backend = Some(Box::new(SceneBackend)));
                self.stop(cx);
            }
            "log" => self.toggle_log(window, cx),
            "log-follow" | "log-paused" => {
                self.grow_log(120, cx);
                self.toggle_log(window, cx);
                let paused = scene == "log-paused";
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(components::tokens::LOG_SETTLE).await;
                    let _ = this.update(cx, |this, cx| {
                        if paused {
                            this.log.list.scroll_by(-components::tokens::LOG_SCROLL_BACK);
                        }
                        cx.notify();
                    });
                    for _ in 0..4 {
                        cx.background_executor().timer(components::tokens::POLL_INTERVAL).await;
                        let _ = this.update(cx, |this, cx| this.grow_log(3, cx));
                    }
                })
                .detach();
            }
            _ => {}
        }
    }

    fn grow_log(&mut self, count: usize, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            let Some(run) = s.current.and_then(|i| s.runs.get_mut(i)) else { return };
            for _ in 0..count {
                let n = run.log.len();
                run.log.push(LogLine {
                    time: format!("10:{:02}:{:02}", n / 60 % 60, n % 60).into(),
                    source: "read_batch".into(),
                    text: format!("Line {n}: screened another batch of papers and kept the page references").into(),
                    level: if n % 11 == 0 { LogLevel::Warn } else if n % 17 == 0 { LogLevel::Error } else { LogLevel::Info },
                });
            }
            cx.notify();
        });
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

struct SceneBackend;

impl Backend for SceneBackend {
    fn start_wish(&self, _request: WishRequest) -> Res<()> {
        Ok(())
    }
    fn interject(&self, _session: &str, _text: &str) -> Res<()> {
        Ok(())
    }
    fn stop(&self, _session: &str) -> Res<()> {
        Ok(())
    }
    fn resume(&self, _session: &str, _note: Option<&str>) -> Res<()> {
        Ok(())
    }
    fn delete_memory(&self, _id: i64) -> Res<()> {
        Ok(())
    }
    fn correct_memory(&self, _id: i64, _text: &str) -> Res<()> {
        Ok(())
    }
    fn refresh(&self) -> Res<()> {
        Ok(())
    }
    fn recheck(&self) -> Res<()> {
        Ok(())
    }
    fn follow(&self, _session: &str) -> Res<()> {
        Ok(())
    }
}

fn escape_entry_tab(event: &KeyDownEvent, next: impl FnOnce()) -> bool {
    let modifiers = event.keystroke.modifiers;
    if event.keystroke.key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform {
        next();
        true
    } else {
        false
    }
}

impl Render for Control {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = theme::density(cx);
        let t: Tokens = cx.tokens();
        let facts = self.facts(cx);
        let body = match &facts {
            None => h_flex()
                .size_full()
                .text_size(theme::font(d, TypeSize::Body))
                .text_color(t.muted)
                .child(tr(cx, T, "No wish selected. Press Ctrl+N to make one."))
                .into_any_element(),
            Some(f) => match f.offer.primary {
                Some(Primary::Send) => self.render_running(f, window, cx),
                Some(Primary::StopOnly) => self.render_limit_wait(f, cx),
                Some(Primary::Resume) => self.render_blocked(f, window, cx),
                Some(Primary::ResumeNow) => self.render_waiting(f, window, cx),
                Some(Primary::AnotherWish) => self.render_done(f, cx),
                None if f.status == RunStatus::Active && self.state.read(cx).ux.seams.interjections.is_some() => h_flex().size_full().justify_between().child(interjection::open_button(self.state.clone(), f.session.clone(), cx)).child(self.log_toggle(f.log_lines, cx)).into_any_element(),
                None => self.render_view_only(f, cx),
            },
        };
        let log = (self.log.open && facts.is_some()).then(|| self.render_log(window, cx));
        DialogFrame::new("dialog.control.panel", &t).child(div()
            .size_full()
            .relative()
            .px(theme::space(d, Step::Md))
            .py(theme::space(d, Step::Sm))
            .bg(t.surface)
            .border_t_1()
            .border_color(t.border)
            .child(body)
            .children(log.map(deferred)))
    }
}

pub(crate) fn open_control_dialog(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    dialogs::open_control_dialog(state, window, cx);
}

pub(crate) fn open_interjection_dialog(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let session = state.read(cx).run().map(|run| run.session.clone());
    if let Some(session) = session {
        interjection::open(state.clone(), session, window, cx);
    }
}

#[cfg(test)]
#[path = "control/accept.rs"]
mod tests;
