use super::*;
use crate::{
    base::{Failure, Res},
    desktop::{
        data::{Cursor, Delta, Outbox, Source},
        ux::seams::{RoutineRow, RoutineSeam},
    },
};
use gpui_kit::component::scroll::ScrollableElement as _;

#[cfg(test)]
#[path = "../../ux/real/routines_accept.rs"]
mod routines_accept;

#[derive(Clone)]
struct RoutineSource(Option<Arc<dyn RoutineSeam>>);
impl Source<Vec<RoutineRow>> for RoutineSource {
    fn poll(&mut self, cursor: Cursor) -> Res<(Delta<Vec<RoutineRow>>, Cursor)> {
        let service = self
            .0
            .as_ref()
            .ok_or_else(|| Failure::new("unavailable", "Routine service unavailable"))?;
        Ok((Delta::Replace(service.list()?), cursor))
    }
}
enum Action {
    Put(RoutineRow),
    Enable(String, bool),
    Retry(String),
    Remove(String),
}
pub struct RoutinePage {
    state: Entity<AppState>,
    id: Entity<TextAreaState>,
    wish: Entity<TextAreaState>,
    schedule: Entity<TextAreaState>,
    editing: Option<RoutineRow>,
    feed: Feed<Vec<RoutineRow>>,
    outbox: Outbox<Action>,
    pending: bool,
    error: Option<String>,
    guard: PanelGuard,
}
impl RoutinePage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let service = state.read(cx).ux.seams.routines.clone();
        let feed = Feed::spawn(
            "routine.page",
            RoutineSource(service.clone()),
            crate::desktop::components::POLL_INTERVAL,
            cx,
        );
        feed.observe(cx);
        let outbox = Outbox::with_max_attempts(
            move |action: &Action, _| {
                let Some(service) = &service else {
                    return crate::desktop::data::Outcome::Refused(
                        "Routine service unavailable".into(),
                    );
                };
                adapter::outcome(match action {
                    Action::Put(row) => service.put(row),
                    Action::Enable(id, on) => service.set_enabled(id, *on),
                    Action::Retry(id) => service.retry(id),
                    Action::Remove(id) => service.remove(id),
                })
            },
            1,
        );
        let schedule = TextAreaState::new(window, cx);
        schedule.update(cx, |input, cx| input.set_value("every 60 min", window, cx));
        Self {
            state,
            id: TextAreaState::new(window, cx),
            wish: TextAreaState::new(window, cx),
            schedule,
            editing: None,
            feed,
            outbox,
            pending: false,
            error: None,
            guard: PanelGuard::default(),
        }
    }
    fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.error = None;
        let enabled_change = match &action {
            Action::Enable(id, on) => Some((id.clone(), *on)),
            _ => None,
        };
        let removed = match &action {
            Action::Remove(id) => Some(id.clone()),
            _ => None,
        };
        let ticket = self.outbox.submit(action, unique("routine-action"));
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { adapter::settle(&ticket) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.error = adapter::failure(&result);
                if this.error.is_none() {
                    if removed
                        .as_ref()
                        .is_some_and(|id| this.editing.as_ref().is_some_and(|row| &row.id == id))
                    {
                        this.editing = None;
                    }
                    if let Some((id, on)) = enabled_change {
                        if let Some(row) = this.editing.as_mut().filter(|row| row.id == id) {
                            row.enabled = on;
                        }
                    }
                }
                this.feed.retry();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let id: String = self.id.read(cx).value(cx).trim().into();
        let row = RoutineRow {
            enabled: self
                .editing
                .as_ref()
                .filter(|row| row.id == id)
                .is_some_and(|r| r.enabled),
            id,
            name: self.wish.read(cx).value(cx).to_string(),
            schedule: self.schedule.read(cx).value(cx).trim().into(),
            next_run_ms: None,
            last_run_ms: None,
            last_outcome: None,
            last_error: None,
        };
        self.dispatch(Action::Put(row), cx);
    }
    fn edit(&mut self, row: Option<RoutineRow>, window: &mut Window, cx: &mut Context<Self>) {
        let id = row.as_ref().map(|r| r.id.as_str()).unwrap_or("");
        let wish = row.as_ref().map(|r| r.name.as_str()).unwrap_or("");
        let schedule = row
            .as_ref()
            .map(|r| r.schedule.as_str())
            .unwrap_or("every 60 min");
        self.id
            .update(cx, |i, cx| i.set_value(id.to_owned(), window, cx));
        self.wish
            .update(cx, |i, cx| i.set_value(wish.to_owned(), window, cx));
        self.schedule
            .update(cx, |i, cx| i.set_value(schedule.to_owned(), window, cx));
        self.editing = row;
        cx.notify();
    }
}
fn copy(lang: Lang, en: &'static str, zh: &'static str) -> &'static str {
    if lang == Lang::ZhTw {
        zh
    } else {
        en
    }
}
fn timestamp(ms: Option<i64>) -> String {
    ms.map(|ms| {
        format!(
            "{} UTC",
            crate::desktop::model::facade::usage::log_stamp(ms.div_euclid(1000), 0)
        )
    })
    .unwrap_or_else(|| "—".into())
}
impl Render for RoutinePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = *cx.global::<Lang>();
        let t = cx.tokens();
        let d = theme::density(cx);
        let snapshot = self.feed.snapshot();
        let rows = snapshot.value.as_deref().cloned().unwrap_or_default();
        let pending = self.pending;
        let mut body = v_flex()
            .id("routine-content")
            .test_support()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .p(theme::space(d, Step::Md))
            .gap(theme::space(d, Step::Sm))
            .text_color(t.text)
            .text_size(theme::font(d, TypeSize::Body))
            .child(back_button(self.state.clone(), lang, &t))
            .child(copy(lang, "Routines", "例行任務"))
            .child(copy(lang, "Routine ID", "任務識別碼"))
            .child(TextArea::from_state("routine-id", &self.id, &t, cx).rows(1, 1))
            .child(copy(lang, "Wish", "願望"))
            .child(TextArea::from_state("routine-wish", &self.wish, &t, cx).rows(1, 3))
            .child(copy(lang, "Schedule (every N min)", "排程（every N min）"))
            .child(TextArea::from_state("routine-schedule", &self.schedule, &t, cx).rows(1, 1))
            .child(
                h_flex()
                    .gap(theme::space(d, Step::Sm))
                    .child(
                        Button::new("action:routine.save", copy(lang, "Save", "儲存"), &t)
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        Button::new(
                            "action:routine.new",
                            copy(lang, "New routine", "新增任務"),
                            &t,
                        )
                        .disabled(pending)
                        .on_click(cx.listener(|this, _, w, cx| this.edit(None, w, cx))),
                    ),
            );
        let mut list = v_flex().gap(theme::space(d, Step::Sm));
        if rows.is_empty() {
            list = list.child(copy(lang, "No routines configured", "尚未設定例行任務"));
        }
        for row in rows {
            let id = row.id.clone();
            let retry_id = id.clone();
            let remove_id = id.clone();
            let on = !row.enabled;
            let next = timestamp(row.next_run_ms);
            let last = timestamp(row.last_run_ms);
            let outcome = match row.last_outcome.as_deref() {
                Some("launched") => copy(lang, "launched", "已啟動"),
                Some("denied") => copy(lang, "denied", "已拒絕"),
                Some("failed") => copy(lang, "failed", "失敗"),
                Some(other) => other,
                None => "—",
            };
            let status = format!(
                "{} · {} · {}: {next} · {}: {last} · {outcome}",
                row.id,
                row.schedule,
                copy(lang, "Next", "下次"),
                copy(lang, "Last", "上次")
            );
            let retryable = matches!(row.last_outcome.as_deref(), Some("failed" | "denied"));
            let error = row.last_error.clone();
            let title = row.name.clone();
            list = list.child(
                v_flex()
                    .id(SharedString::from(format!("routine-row:{id}")))
                    .test_support()
                    .gap(theme::space(d, Step::Xs))
                    .child(title.clone().test_text(title))
                    .child(marked("routine-status", status))
                    .children(error_notice(error, "routine-launch-error", &t))
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Xs))
                            .child(
                                Button::new(
                                    SharedString::from(format!("action:routine.edit:{id}")),
                                    copy(lang, "Configure", "設定"),
                                    &t,
                                )
                                .disabled(pending)
                                .on_click(cx.listener(
                                    move |this, _, w, cx| this.edit(Some(row.clone()), w, cx),
                                )),
                            )
                            .child(
                                Button::new(
                                    SharedString::from(format!("action:routine.enable:{id}")),
                                    if on {
                                        copy(lang, "Enable", "啟用")
                                    } else {
                                        copy(lang, "Disable", "停用")
                                    },
                                    &t,
                                )
                                .disabled(pending)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.dispatch(Action::Enable(id.clone(), on), cx)
                                    },
                                )),
                            )
                            .child(
                                Button::new(
                                    SharedString::from(format!("action:routine.retry:{retry_id}")),
                                    copy(lang, "Retry", "重試"),
                                    &t,
                                )
                                .disabled(pending || !retryable)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.dispatch(Action::Retry(retry_id.clone()), cx)
                                    },
                                )),
                            )
                            .child(
                                Button::new(
                                    SharedString::from(format!(
                                        "action:routine.remove:{remove_id}"
                                    )),
                                    copy(lang, "Remove", "移除"),
                                    &t,
                                )
                                .disabled(pending)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.dispatch(Action::Remove(remove_id.clone()), cx)
                                    },
                                )),
                            ),
                    ),
            );
        }
        body = body.children(error_notice(self.error.clone(), "routine-error", &t));
        let state = self.guard.state("routine.page", snapshot.state, cx);
        let content = list.into_any_element();
        div()
            .id("routine.page")
            .test_support()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                body.child(
                    Panel::new("routine.page", &state)
                        .retry(cx.listener(|this, _, _, cx| {
                            this.guard.retried();
                            this.feed.retry();
                            cx.notify();
                        }))
                        .content(move |_, _| content),
                ),
            )
            .into_any_element()
    }
}
