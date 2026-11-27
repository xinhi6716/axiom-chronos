use super::adapter::{Adapter, Command, View};
use super::*;
use crate::desktop::ux::seams::{ModeKind, ModeRef};

use crate::desktop::ux::seams::{QuickRequest, QuickStep};
pub struct QuickTaskPage {
    state: Entity<AppState>,
    pub(super) input: Entity<TextAreaState>,
    adapter: Adapter,
    pub(super) feed: Feed<View>,
    pending: bool,
    error: Option<String>,
    guard: PanelGuard,
    review: bool,
    context: Option<String>,
}
impl QuickTaskPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = TextAreaState::new(window, cx);
        cx.subscribe_in(&input, window, |this, _, event: &TextAreaEvent, _, cx| {
            if *event == TextAreaEvent::Submit {
                this.start(cx);
            }
            cx.notify();
        })
        .detach();
        let mut context = state.update(cx, |s, _| s.ux.composer_prefill.take());
        if state.read(cx).scene.as_deref() == Some("capture") {
            if let Some(draft) = context.take() {
                input.update(cx, |input, cx| input.set_value(draft, window, cx));
            }
        }
        let adapter = Adapter::new(service(&state, cx), ModeRef::Quick(String::new()));
        let feed = Feed::spawn(
            "quick.page",
            adapter.source.clone(),
            crate::desktop::components::POLL_INTERVAL,
            cx,
        );
        feed.observe(cx);
        Self {
            state,
            input,
            adapter,
            feed,
            pending: false,
            error: None,
            guard: PanelGuard::default(),
            review: false,
            context,
        }
    }
    pub(super) fn start(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value(cx).to_string();
        if self.pending || self.adapter.quick_started() || text.trim().is_empty() {
            return;
        }
        let request = QuickRequest {
            cwd: self.state.read(cx).run().and_then(|r| r.cwd.clone()),
            text,
            review: self.review,
            context: self.context.clone(),
        };
        self.dispatch(Command::Quick(request), false, cx);
    }
    fn promote(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Command::Handoff, true, cx);
    }
    fn dispatch(&mut self, command: Command, promote: bool, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let ticket = self.adapter.submit(command);
        self.pending = true;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_spawn(async move { adapter::settle(&ticket) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.error = adapter::failure(&state);
                this.feed.retry();
                if promote && this.error.is_none() {
                    let context = this.adapter.handoff.lock().unwrap().take();
                    if let Some(context) = context {
                        this.state
                            .update(cx, |s, cx| s.open_mode(ModeKind::Wish, Some(context), cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for QuickTaskPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = *cx.global::<Lang>();
        let t = cx.tokens();
        let d = theme::density(cx);
        if service(&self.state, cx).is_none() {
            return unavailable_page(self.state.clone(), lang, "quick-page", cx);
        }
        let snapshot = self.feed.snapshot();
        let view = snapshot.value.as_deref().cloned().unwrap_or_default();
        let mut body = v_flex()
            .id("quick-page")
            .test_support()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .p(theme::space(d, Step::Md))
            .gap(theme::space(d, Step::Sm))
            .text_color(t.text)
            .text_size(theme::font(d, TypeSize::Body))
            .child(back_button(self.state.clone(), lang, &t))
            .child(tr(lang, "Quick task"));
        if let Some(task) = view.quick {
            let (stage, detail) = match task.step {
                QuickStep::Queued => ("Queued", None),
                QuickStep::Building => ("Building", None),
                QuickStep::Verifying => ("Verifying", None),
                QuickStep::Reviewing => ("Reviewing", None),
                QuickStep::Done { summary } => ("Done", Some(summary)),
                QuickStep::Failed { reason } => ("Failed", Some(reason)),
            };
            let mut rows = vec![
                ("quick-request", task.request.text),
                ("quick-step", tr(lang, stage).into()),
            ];
            if task.request.review {
                rows.push(("quick-review", tr(lang, "Review").into()));
            }
            if let Some(detail) = detail {
                rows.push(("quick-result", detail));
            }
            body = body.child(
                div()
                    .grid()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .child(VirtualList::new(
                        "quick-list",
                        list_handle(rows.len(), cx),
                        &t,
                        move |i| marked(rows[i].0, rows[i].1.clone()).into_any_element(),
                    )),
            );
        } else {
            body = body.child(TextArea::from_state("quick-input", &self.input, &t, cx).rows(3, 5));
        }
        body = body.child(
            h_flex()
                .flex_wrap()
                .gap(theme::space(d, Step::Sm))
                .child(
                    Button::new("action:quick.start", tr(lang, "Start"), &t)
                        .variant(crate::desktop::components::ButtonVariant::Primary)
                        .disabled(self.pending || self.adapter.quick_started() || self.input.read(cx).value(cx).trim().is_empty())
                        .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                )
                .child(
                    Button::new("action:quick.review", tr(lang, "Review"), &t)
                        .selected(self.review)
                        .disabled(self.pending)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.review = !this.review;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("action:quick.promote", tr(lang, "Make it a wish"), &t)
                        .disabled(self.pending)
                        .on_click(cx.listener(|this, _, _, cx| this.promote(cx))),
                ),
        );
        body = body.children(error_notice(self.error.clone(), "quick-error", &t));
        let state = self.guard.state("quick.page", snapshot.state, cx);
        let content = body.into_any_element();
        div()
            .id("quick-panel")
            .test_support()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                Panel::new("quick.page", &state)
                    .retry(cx.listener(|this, _, _, cx| {
                        this.guard.retried();
                        this.feed.retry();
                        cx.notify();
                    }))
                    .content(move |_, _| content),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::ux::seams::{FakeModes, ModeEngine};
    use std::prelude::v1::test;

    #[test]
    fn reviewed_quick_task_reaches_done_and_hands_off_its_request() {
        let modes = FakeModes::new();
        let request = QuickRequest {
            cwd: None,
            text: "Verify change".into(),
            review: true,
            context: Some("Prior chat".into()),
        };
        let id = modes.quick_start(&request).unwrap();
        for expected in [
            QuickStep::Building,
            QuickStep::Verifying,
            QuickStep::Reviewing,
        ] {
            modes.step_quick(&id);
            assert_eq!(modes.quick(&id).unwrap().step, expected);
        }
        modes.step_quick(&id);
        assert!(matches!(
            modes.quick(&id).unwrap().step,
            QuickStep::Done { .. }
        ));
        assert_eq!(modes.handoff(&ModeRef::Quick(id)).unwrap(), "Verify change");
    }
}
