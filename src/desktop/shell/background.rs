use super::Shell;
use crate::desktop::{
    components::DialogFrame,
    data::FaultPanel,
    i18n::{fill, tr, translate, Lang, Table},
    model::*,
    motion, settings::{self, WindowMode},
    theme::{self, Tokened as _, TypeSize},
    ux::seams::{BackgroundService, KeepAlive},
};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    notification::{Notification, NotificationType},
    Disableable as _, Icon, IconName, WindowExt as _,
};
use gpui_kit::*;
use std::{collections::HashMap, time::Duration};


#[derive(Debug, PartialEq, Eq)]
pub enum ClosePlan {
    CloseNow,
    Continue { sessions: Vec<String> },
    AskStop { sessions: Vec<String> },
}
pub fn close_plan(running_here: &[String], bg: Option<&dyn BackgroundService>) -> ClosePlan {
    if running_here.is_empty() {
        ClosePlan::CloseNow
    } else if bg.is_some_and(|bg| matches!(bg.status(), KeepAlive::Available)) {
        ClosePlan::Continue {
            sessions: running_here.to_vec(),
        }
    } else {
        ClosePlan::AskStop {
            sessions: running_here.to_vec(),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct CloseCopy {
    pub title: String,
    pub description: String,
    pub confirm: String,
    pub cancel: String,
}
const BACKGROUND_COPY: Table = &[
    ("Work continues in the background", "工作會在背景繼續"),
    ("\"{}\" keeps working in the background after the window closes. Reopen Chronos to see it again.", "視窗關閉後，「{}」會在背景繼續。重新開啟 Chronos 即可回到這裡。"),
    ("{} wishes keep working in the background after the window closes. Reopen Chronos to see them again.", "視窗關閉後，{} 個願望會在背景繼續。重新開啟 Chronos 即可回到這裡。"),
    ("Close window", "關閉視窗"), ("Keep window open", "保持開啟"),
];
pub fn close_copy(plan: &ClosePlan, wishes: &[String], lang: Lang) -> Option<CloseCopy> {
    let ClosePlan::Continue { sessions } = plan else {
        return None;
    };
    let t = |key| translate(lang, BACKGROUND_COPY, key);
    let description = if sessions.len() == 1 {
        fill(t("\"{}\" keeps working in the background after the window closes. Reopen Chronos to see it again."), &[wishes.first().map(String::as_str).unwrap_or("")])
    } else {
        fill(t("{} wishes keep working in the background after the window closes. Reopen Chronos to see them again."), &[&sessions.len().to_string()])
    };
    Some(CloseCopy {
        title: t("Work continues in the background").into(),
        description,
        confirm: t("Close window").into(),
        cancel: t("Keep window open").into(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::ux::seams::FakeBackground;
    use std::prelude::v1::test;
    #[test]
    fn plans_and_copy() {
        let ids = vec!["s".to_string()];
        let yes = FakeBackground::new(true);
        let no = FakeBackground::new(false);
        assert_eq!(close_plan(&[], Some(&yes)), ClosePlan::CloseNow);
        for bg in [None, Some(&no as &dyn BackgroundService)] {
            assert_eq!(
                close_plan(&ids, bg),
                ClosePlan::AskStop {
                    sessions: ids.clone()
                }
            );
        }
        let plan = close_plan(&ids, Some(&yes));
        assert_eq!(close_copy(&plan, &["Wish".into()], Lang::En).unwrap().description, "\"Wish\" keeps working in the background after the window closes. Reopen Chronos to see it again.");
        assert_eq!(
            close_copy(&plan, &["願望".into()], Lang::ZhTw)
                .unwrap()
                .description,
            "視窗關閉後，「願望」會在背景繼續。重新開啟 Chronos 即可回到這裡。"
        );
        let en = close_copy(&plan, &["Wish".into()], Lang::En).unwrap();
        assert_eq!(
            (en.title.as_str(), en.confirm.as_str(), en.cancel.as_str()),
            (
                "Work continues in the background",
                "Close window",
                "Keep window open"
            )
        );
        let zh = close_copy(&plan, &["願望".into()], Lang::ZhTw).unwrap();
        assert_eq!(
            (zh.title.as_str(), zh.confirm.as_str(), zh.cancel.as_str()),
            ("工作會在背景繼續", "關閉視窗", "保持開啟")
        );
        let plural = ClosePlan::Continue {
            sessions: vec!["a".into(), "b".into()],
        };
        assert_eq!(close_copy(&plural, &[], Lang::En).unwrap().description, "2 wishes keep working in the background after the window closes. Reopen Chronos to see them again.");
        assert_eq!(
            close_copy(&plural, &[], Lang::ZhTw).unwrap().description,
            "視窗關閉後，2 個願望會在背景繼續。重新開啟 Chronos 即可回到這裡。"
        );
    }
}

pub(super) const T: Table = &[
    ("Needs you: {}", "需要你：{}"),
    ("Waiting on batch: {}", "等待批次：{}"),
    ("Finished: {}", "已結束：{}"),
    ("{} of {} units verified", "已驗收 {} / {} 個單元"),
    ("Open", "開啟"),
    ("A wish is still running", "還有願望在進行"),
    (
        "\"{}\" is still running. Closing the window stops it; you can resume it later.",
        "「{}」還在進行。關閉視窗會停止它，之後可以接續。",
    ),
    (
        "{} wishes are still running. Closing the window stops them; you can resume them later.",
        "有 {} 個願望還在進行。關閉視窗會停止它們，之後可以接續。",
    ),
    ("Quit Chronos?", "要結束 Chronos 嗎？"),
    (
        "Running wishes will stop. You can resume them later.",
        "進行中的願望會停止，之後可以接續。",
    ),
    ("Keep working", "繼續工作"),
    ("Stop and close", "停止並關閉"),
    ("Stopping…", "正在停止…"),
    ("Stop and quit", "停止並結束"),
    ("The wish could not start", "願望無法開始"),
    ("Your message was not delivered", "你的訊息沒有送達"),
    ("The wish was not stopped", "願望沒有停止"),
    ("The wish did not resume", "願望沒有接續"),
    ("The memory was not deleted", "記憶沒有刪除"),
    ("The correction was not saved", "更正沒有儲存"),
    ("The runs could not be refreshed", "無法更新執行狀態"),
    ("The environment could not be checked", "無法檢查環境"),
    ("A wish stopped with an error", "有個願望因錯誤而停止"),
    ("Some saved data could not be read", "有些儲存的資料讀不到"),
    ("The connection to the engine stopped", "與引擎的連線已中斷"),
    (
        "Nothing was changed. Check Settings, then try again.",
        "沒有任何變更。請到設定檢查後再試一次。",
    ),
    (
        "The run did not receive it. Check that it is still going, then send it again.",
        "這次執行沒有收到。請確認它還在進行，再送一次。",
    ),
    (
        "It may still be working. Try again, or stop it where it was started.",
        "它可能還在工作。請再試一次，或到啟動它的地方停止。",
    ),
    (
        "It is still stopped. Read the details, then try again.",
        "它仍然是停止的。請看詳細內容後再試一次。",
    ),
    ("It is still stored. Try again.", "它還在，請再試一次。"),
    (
        "The old text is still in use. Try again.",
        "仍在使用舊的內容，請再試一次。",
    ),
    (
        "What you see may be out of date.",
        "畫面上的內容可能不是最新的。",
    ),
    (
        "The results shown may be out of date.",
        "顯示的結果可能不是最新的。",
    ),
    (
        "Open it to see how far it got. It can be resumed.",
        "打開來看看進行到哪裡，之後可以接續。",
    ),
    (
        "The rest of the app keeps working; the affected panel may be incomplete.",
        "其他功能不受影響，相關面板可能不完整。",
    ),
    (
        "Nothing will update any more. Restart Chronos.",
        "畫面不會再更新，請重新啟動 Chronos。",
    ),
    ("Copy details", "複製詳細內容"),
];

const ENGINE_DEADLINE_SECS: u64 = 5;
const STOP_DEADLINE_SECS: u64 = 10;
const ALERT_ICON_SIZE: f32 = 20.0;

/// How long closing the window waits for the desktop to detach.
const ENGINE_DEADLINE: Duration = Duration::from_secs(ENGINE_DEADLINE_SECS);
/// How long a local stop waits for the runs to report that they stopped.
pub(super) const STOP_DEADLINE: Duration = Duration::from_secs(STOP_DEADLINE_SECS);
pub(super) const TOAST_MESSAGE_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Blocked,
    Waiting,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunAlert {
    pub session: SharedString,
    pub kind: AlertKind,
}

/// Records each run's status and returns the runs that just entered a state worth telling the
/// user about. A run seen for the first time is a baseline, so opening the app announces nothing.
pub fn run_alerts(seen: &mut HashMap<SharedString, RunStatus>, runs: &[Run]) -> Vec<RunAlert> {
    let mut alerts = vec![];
    for run in runs {
        let before = seen.insert(run.session.clone(), run.status);
        if before.is_none_or(|status| status == run.status) {
            continue;
        }
        let kind = match run.status {
            RunStatus::Active | RunStatus::LimitWait => continue,
            RunStatus::Blocked | RunStatus::Interrupted => AlertKind::Blocked,
            RunStatus::Waiting => AlertKind::Waiting,
            RunStatus::Done => AlertKind::Finished,
        };
        alerts.push(RunAlert {
            session: run.session.clone(),
            kind,
        });
    }
    alerts
}

/// What the Wishes badge counts.
pub fn needs_user(run: &Run) -> bool {
    crate::desktop::model::needs_you(run)
}

/// Hosted wishes that are still working.
pub fn running_here(runs: &[Run]) -> Vec<&Run> {
    runs.iter()
        .filter(|run| run.hosted && matches!(run.status, RunStatus::Active | RunStatus::LimitWait))
        .collect()
}

pub(crate) enum StopStep {
    CloseNow,
    StopThenWait { sessions: Vec<SharedString> },
}

pub(crate) fn stop_step(state: &AppState) -> StopStep {
    let sessions: Vec<_> = running_here(&state.runs)
        .iter()
        .map(|run| run.session.clone())
        .collect();
    if sessions.is_empty() || state.backend.is_none() {
        StopStep::CloseNow
    } else {
        StopStep::StopThenWait { sessions }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn stop_complete(state: &AppState, targets: &[SharedString], waited: Duration) -> bool {
    waited >= STOP_DEADLINE
        || running_here(&state.runs)
            .iter()
            .all(|run| !targets.contains(&run.session))
}

pub(crate) fn service_backed(state: &AppState) -> bool {
    state.backend.is_some()
        && state
            .service_background
            .as_ref()
            .and_then(|marker| marker.upgrade())
            .zip(state.ux.seams.background.as_ref())
            .is_some_and(|(installed, current)| std::sync::Arc::ptr_eq(&installed, current))
}

pub(crate) fn close_plan_for(state: &AppState, sessions: &[String]) -> ClosePlan {
    let plan = close_plan(sessions, state.ux.seams.background.as_deref());
    if service_backed(state) && matches!(plan, ClosePlan::Continue { .. }) {
        ClosePlan::CloseNow
    } else {
        plan
    }
}

/// The registered close prompt, isolated so a failed render keeps the dialog and offers Retry.
fn close_prompt(frame: DialogFrame) -> impl IntoElement {
    div().id("dialog.close.prompt").w_full().child(FaultPanel::new("dialog.close.prompt", frame)).test_support()
}

pub(super) fn clipped(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

pub(super) fn open_session(state: &Entity<AppState>, session: &str, cx: &mut App) {
    state.update(cx, |state, cx| {
        if let Some(index) = state
            .runs
            .iter()
            .position(|run| run.session.as_ref() == session)
        {
            state.open_run(index, cx);
        }
    });
}

pub(super) fn detach(state: &AppState) {
    if let Some(backend) = state.backend.as_deref() {
        backend.shutdown(ENGINE_DEADLINE);
    }
}

pub(super) fn request_service_quit(state: &mut AppState) -> bool {
    let result = state
        .backend
        .as_ref()
        .map(|backend| backend.quit_service(true));
    match result {
        Some(Ok(())) => true,
        Some(Err(error)) => {
            state.report(crate::desktop::model::Action::Engine, None, error.message);
            false
        }
        None => {
            state.report(
                crate::desktop::model::Action::Engine,
                None,
                "Not connected to the engine.",
            );
            false
        }
    }
}

struct NeedsYouToast;
struct ErrorToast;

impl Shell {
    pub(super) fn state_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let screen = state.view;
        let started: Vec<_> = state
            .runs
            .iter()
            .filter(|run| run.hosted && !self.seen.contains_key(&run.session))
            .filter_map(|run| run.cwd.clone())
            .collect();
        let alerts = run_alerts(&mut self.seen, &state.runs);
        let viewing = (screen == Screen::Run)
            .then(|| state.run().map(|run| run.session.clone()))
            .flatten();
        let newly_viewed = viewing.clone().filter(|_| viewing != self.viewing);
        let stale: Vec<SharedString> = self
            .toasts
            .iter()
            .filter(|session| {
                newly_viewed.as_ref() == Some(*session)
                    || state
                        .runs
                        .iter()
                        .any(|run| run.session == **session && run.status == RunStatus::Active)
            })
            .cloned()
            .collect();
        let quit_requested = state.feeds.quit_requested;
        let all_stopped = running_here(&state.runs).is_empty();
        let errors: Vec<AppError> = state
            .errors
            .iter()
            .filter(|error| error.id > self.errors_shown)
            .cloned()
            .collect();

        self.viewing = viewing;
        settings::remember_screen(screen, cx);
        for path in started {
            settings::remember_project(path, cx);
        }
        for session in stale {
            self.toasts.remove(&session);
            window.remove_notification1::<NeedsYouToast>(session, cx);
        }
        self.show_alerts(alerts, window, cx);
        self.show_errors(errors, window, cx);
        if quit_requested {
            self.show_requested_quit(window, cx);
        }
        if self.stopping && all_stopped {
            self.finish_close(window, cx);
        }
        cx.notify();
    }

    fn show_alerts(&mut self, alerts: Vec<RunAlert>, window: &mut Window, cx: &mut Context<Self>) {
        if alerts.is_empty() {
            return;
        }
        for alert in alerts {
            if let Some(toast) = self.toast_for(&alert, cx) {
                self.toasts.insert(alert.session);
                window.push_notification(toast, cx);
            }
        }
        if self.may_flash && !window.is_window_active() {
            window.request_attention();
        }
    }

    fn show_errors(&mut self, errors: Vec<AppError>, window: &mut Window, cx: &mut Context<Self>) {
        for error in errors {
            self.errors_shown = error.id;
            let advice = tr(cx, T, error.action.advice());
            let raw = error.message.clone();
            let copy = tr(cx, T, "Copy details");
            window.push_notification(
                Notification::new()
                    .id1::<ErrorToast>(error.id as usize)
                    .with_type(NotificationType::Error)
                    .title(tr(
                        cx,
                        T,
                        if error.message.starts_with("mini window: ") {
                            "The mini window could not open"
                        } else {
                            error.action.headline()
                        },
                    ))
                    .message(clipped(
                        &format!("{advice} {}", error.message),
                        TOAST_MESSAGE_CHARS,
                    ))
                    .action(move |_, _, cx| {
                        let raw = raw.clone();
                        Button::new("copy-error").label(copy).on_click(cx.listener(
                            move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(raw.to_string()));
                            },
                        ))
                    }),
                cx,
            );
        }
    }

    fn toast_for(&self, alert: &RunAlert, cx: &App) -> Option<Notification> {
        let run = self
            .state
            .read(cx)
            .runs
            .iter()
            .find(|run| run.session == alert.session)?;
        let need = || {
            run.needs.first().map(|need| {
                if need.title.is_empty() {
                    need.note.clone()
                } else {
                    need.title.clone()
                }
            })
        };
        let (kind, title, message) = match alert.kind {
            AlertKind::Blocked => (
                NotificationType::Warning,
                tr(cx, T, "Needs you: {}"),
                need().unwrap_or_else(|| run.wish.clone()),
            ),
            AlertKind::Waiting => (
                NotificationType::Info,
                tr(cx, T, "Waiting on batch: {}"),
                need().unwrap_or_else(|| run.wish.clone()),
            ),
            AlertKind::Finished => {
                let verified = run.count(UnitState::Verified).to_string();
                let total = run.units.len().to_string();
                let summary: SharedString = if run.units.is_empty() {
                    run.wish.clone()
                } else {
                    fill(tr(cx, T, "{} of {} units verified"), &[&verified, &total]).into()
                };
                let kind = if run.verified_end() {
                    NotificationType::Success
                } else {
                    NotificationType::Warning
                };
                (kind, tr(cx, T, "Finished: {}"), summary)
            }
        };
        let (state, session, open) = (self.state.clone(), alert.session.clone(), tr(cx, T, "Open"));
        let id = session.clone();
        let d = theme::density(cx);
        Some(
            Notification::new()
                .id1::<NeedsYouToast>(id)
                .with_type(kind)
                .title(fill(title, &[run.project.as_ref()]))
                .content(move |_, _, _| {
                    div()
                        .w_full()
                        .text_size(theme::font(d, TypeSize::Body))
                        .truncate()
                        .child(message.clone())
                        .into_any_element()
                })
                .action(move |_, _, cx| {
                    let (state, session) = (state.clone(), session.clone());
                    Button::new("open-run").label(open).on_click(cx.listener(
                        move |note, _, window, cx| {
                            open_session(&state, &session, cx);
                            note.dismiss(window, cx);
                        },
                    ))
                }),
        )
    }

    pub(super) fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.stopping {
            return false;
        }
        // ux: begin background close
        let state = self.state.read(cx);
        let running = running_here(&state.runs);
        let sessions: Vec<String> = running.iter().map(|r| r.session.to_string()).collect();
        let wishes: Vec<String> = running.iter().map(|r| r.wish.to_string()).collect();
        let plan = close_plan_for(state, &sessions);
        match plan {
            ClosePlan::CloseNow => {
                self.end_engine(cx);
                settings::remember_window(window.window_bounds(), cx);
                return true;
            }
            ClosePlan::AskStop { .. } => self.ask_window_close(window, cx),
            ClosePlan::Continue { .. } => {
                self.ask_background_close(plan, wishes, window, cx)
            }
        }
        // ux: end
        false
    }

    pub(super) fn show_requested_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let requested = self.state.update(cx, |state, _| {
            std::mem::take(&mut state.feeds.quit_requested)
        });
        if requested {
            self.ask_before_close(window, cx);
        }
    }

    // ux: begin background close
    fn ask_background_close(
        &mut self,
        plan: ClosePlan,
        wishes: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking_close && window.has_active_dialog(cx) {
            return;
        }
        let ClosePlan::Continue { ref sessions } = plan else {
            return;
        };
        let sessions = sessions.clone();
        let Some(bg) = self.state.read(cx).ux.seams.background.clone() else {
            self.ask_window_close(window, cx);
            return;
        };
        let copy = close_copy(&plan, &wishes, *cx.global::<Lang>()).unwrap();
        self.asking_close = true;
        let shell = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let t = cx.tokens();
            let closed = shell.clone();
            let confirm = shell.clone();
            let cancel = shell.clone();
            let bg = bg.clone();
            let sessions = sessions.clone();
            let description = copy.description.clone();
            alert
                .entrance(motion::DIALOG_ENTRANCE)
                .title(copy.title.clone())
                .footer(close_prompt(DialogFrame::new("dialog.close.frame", &t).child(
                    div()
                        .id("close-keeps-working")
                        .test_support()
                        .child(description.clone().test_text(description)),
                ).footer(
                    DialogFooter::new()
                        .child(
                            div().id("action:dialog.close.cancel").test_support().child(Button::new("keep-open")
                                .label(copy.cancel.clone())
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = cancel.update(cx, |s, cx| s.keep_open(window, cx));
                                })),
                        )
                        .child(
                            div().id("action:dialog.close.confirm").test_support().child(theme::gold_leaf(Button::new("close-window"), &t)
                                .label(copy.confirm.clone())
                                .on_click(move |_, window, cx| {
                                    if bg.detach(&sessions).is_ok() {
                                        settings::remember_window(window.window_bounds(), cx);
                                        window.remove_window();
                                    } else {
                                        window.close_dialog(cx);
                                        let _ = confirm.update(cx, |s, cx| {
                                            s.asking_close = false;
                                            s.ask_window_close(window, cx);
                                        });
                                    }
                                })),
                        ),
                )))
                .centered()
                .on_close(move |_, window, cx| {
                    let _ = closed.update(cx, |s, cx| s.keep_open(window, cx));
                })
        });
    }

    /// The background-close prompt closed with the window kept: the mode chosen under it applies
    /// now, as after the quit prompt (AM-2026-12-01-248 G5).
    fn keep_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking_close = false;
        self.apply_wanted(window, cx);
    }
    // ux: end

    fn ask_before_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_close_dialog(true, window, cx);
    }

    fn ask_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_close_dialog(false, window, cx);
    }

    pub(super) fn show_close_dialog(
        &mut self,
        service_quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking_close && window.has_active_dialog(cx) {
            return;
        }
        if self.applied_mode == WindowMode::Mini && self.can_control_main_window(cx) {
            window.activate_window();
        }
        self.asking_close = true;
        let shell = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let Some(view) = shell.upgrade() else { return alert };
            let t = cx.tokens();
            let this = view.read(cx);
            let stopping = this.stopping;
            let state = this.state.read(cx);
            let running = running_here(&state.runs);
            let description = if service_quit {
                tr(cx, T, "Running wishes will stop. You can resume them later.").to_owned()
            } else { match running.as_slice() {
                [run] => fill(
                    tr(cx, T, "\"{}\" is still running. Closing the window stops it; you can resume it later."),
                    &[&clipped(&run.wish, 60)],
                ),
                runs => fill(
                    tr(cx, T, "{} wishes are still running. Closing the window stops them; you can resume them later."),
                    &[&runs.len().to_string()],
                ),
            }};
            let title = if service_quit { tr(cx, T, "Quit Chronos?") } else { tr(cx, T, "A wish is still running") };
            let stop_label = if stopping { tr(cx, T, "Stopping…") } else if service_quit { tr(cx, T, "Stop and quit") } else { tr(cx, T, "Stop and close") };
            let keep_label = tr(cx, T, "Keep working");
            let (keep, stop, closed) = (shell.clone(), shell.clone(), shell.clone());
            alert
                .entrance(motion::DIALOG_ENTRANCE)
                .icon(Icon::new(IconName::TriangleAlert).size(px(ALERT_ICON_SIZE)).text_color(t.review))
                .title(title.test_text(title))
                .footer(close_prompt(DialogFrame::new("dialog.close.frame", &t).child(description).footer(
                    DialogFooter::new()
                        .child(
                            div().id("action:dialog.close.confirm").test_support().child(Button::new(if service_quit { "stop-and-quit" } else { "stop-and-close" })
                                .danger()
                                .outline()
                                .accessibility_label(stop_label)
                                .child(stop_label.test_text(stop_label))
                                .loading(stopping)
                                .on_click(move |_, window, cx| {
                                    let _ = stop.update(cx, |shell, cx| shell.stop_and_close(service_quit, window, cx));
                                })),
                        )
                        .child(
                            div().id("action:dialog.close.cancel").test_support().child(theme::gold_leaf(Button::new("keep-working"), &t)
                                .accessibility_label(keep_label)
                                .child(keep_label.test_text(keep_label))
                                .disabled(stopping)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = keep.update(cx, |shell, cx| shell.dismiss_quit(window, cx));
                                })),
                        ),
                )))
                .centered()
                .on_ok(move |_, _, _| !stopping)
                .on_cancel(move |_, _, _| !stopping)
                .on_close(move |_, window, cx| {
                    let _ = closed.update(cx, |shell, cx| shell.dismiss_quit(window, cx));
                })
        });
    }

    fn dismiss_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking_close = false;
        let was_mini = self.applied_mode == WindowMode::Mini;
        self.apply_wanted(window, cx);
        if was_mini && self.applied_mode == WindowMode::Mini && self.can_control_main_window(cx) {
            window.minimize_window();
        }
    }

    fn stop_and_close(&mut self, service_quit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.stopping {
            return;
        }
        if !service_quit {
            let sessions = match stop_step(self.state.read(cx)) {
                StopStep::CloseNow => {
                    self.finish_close(window, cx);
                    return;
                }
                StopStep::StopThenWait { sessions } => sessions,
            };
            self.state.update(cx, |state, _| {
                sessions.iter().for_each(|session| state.stop(session))
            });
            self.stopping = true;
            self.stop_deadline = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(STOP_DEADLINE).await;
                let _ = this.update_in(cx, |this, window, cx| this.finish_close(window, cx));
            }));
            window.refresh();
            return;
        }
        self.stopping = true;
        let success = self.state.update(cx, |state, cx| {
            let success = request_service_quit(state);
            if !success {
                cx.notify();
            }
            success
        });
        if success {
            self.finish_close(window, cx);
        } else {
            self.stopping = false;
        }
    }

    fn end_engine(&self, cx: &mut Context<Self>) {
        detach(self.state.read(cx));
    }

    pub(super) fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_engine(cx);
        if let Some(handle) = self.mini.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        settings::remember_window(window.window_bounds(), cx);
        window.remove_window();
    }
}
