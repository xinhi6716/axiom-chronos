use super::adapter::{Adapter, Command, ModeSource, View};
use super::*;
use crate::desktop::data::Source;
use crate::desktop::ux::seams::{ModeKind, ModeRef};

fn transcript_source(source: ModeSource) -> impl Source<View> {
    crate::desktop::perf::TranscriptSource::new(source, "chat", |view: &View| {
        view.chat.messages.iter().map(|message| message.id).collect()
    })
}

pub struct ChatPage {
    state: Entity<AppState>,
    window: AnyWindowHandle,
    input: Entity<TextAreaState>,
    adapter: Adapter,
    feed: Feed<View>,
    pending: bool,
    error: Option<String>,
    guard: PanelGuard,
    list: VirtualListHandle,
    list_keys: Vec<u64>,
}
impl ChatPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let thread = crate::desktop::perf::fixture_target("chat").unwrap_or_else(|| unique("chat"));
        Self::with_record(state, thread, window, cx)
    }
    fn with_record(
        state: Entity<AppState>,
        thread: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = TextAreaState::new(window, cx);
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &TextAreaEvent, window, cx| {
                if *event == TextAreaEvent::Submit {
                    this.send(window, cx);
                }
            },
        )
        .detach();
        let adapter = Adapter::new(service(&state, cx), ModeRef::Chat(thread));
        let feed = Feed::spawn(
            "chat.page",
            transcript_source(adapter.source.clone()),
            crate::desktop::components::POLL_INTERVAL,
            cx,
        );
        feed.observe(cx);
        Self {
            window: window.window_handle(),
            state,
            input,
            adapter,
            feed,
            pending: false,
            error: None,
            guard: PanelGuard::default(),
            list: list_handle(0, cx),
            list_keys: Vec::new(),
        }
    }
    fn send(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value(cx).to_string();
        if self.pending || text.trim().is_empty() {
            return;
        }
        self.adapter.newest();
        self.dispatch(Command::Chat(text), false, cx);
    }
    fn load_earlier(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.feed.snapshot();
        if let Some(view) = snapshot.value {
            if let Some(first) = view.chat.messages.first().filter(|_| view.chat.older) {
                self.adapter.earlier(first.id);
                self.feed.retry();
                cx.notify();
            }
        }
    }
    fn promote(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Command::Handoff, true, cx);
    }
    fn dispatch(&mut self, command: Command, promote: bool, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let draft = matches!(&command, Command::Chat(_)).then(|| self.input.read(cx).value(cx));
        let window = self.window;
        let ticket = self.adapter.submit(command);
        self.pending = true;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_spawn(async move { adapter::settle(&ticket) })
                .await;
            if state == crate::desktop::data::TicketState::Applied {
                if let Some(draft) = draft {
                    let _ = cx.update(|cx| {
                        cx.update_window(window, |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                if this.input.read(cx).value(cx) == draft {
                                    this.input.update(cx, |i, cx| i.set_value("", window, cx));
                                }
                            });
                        })
                    });
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.error = adapter::failure(&state);
                this.feed.retry();
                if promote && this.error.is_none() {
                    let context = this.adapter.handoff.lock().unwrap().take();
                    if let Some(context) = context {
                        this.state.update(cx, |s, cx| {
                            s.ux.composer_prefill = Some(context);
                            s.open_mode(ModeKind::QuickTask, None, cx);
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for ChatPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = *cx.global::<Lang>();
        let t = cx.tokens();
        let d = theme::density(cx);
        if service(&self.state, cx).is_none() {
            return unavailable_page(self.state.clone(), lang, "chat-page", cx);
        }
        let snapshot = self.feed.snapshot();
        let view = snapshot.value.as_deref().cloned().unwrap_or_default();
        let mut body = v_flex()
            .id("chat-page")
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
            .child(tr(lang, "Chat"));
        if view.chat.older {
            body = body.child(
                Button::new("action:chat.earlier", tr(lang, "Load earlier"), &t)
                    .on_click(cx.listener(|this, _, _, cx| this.load_earlier(cx))),
            );
        }
        let messages = view.chat.messages;
        let keys: Vec<_> = messages.iter().map(|m| m.id).collect();
        if self.list_keys != keys {
            self.list = list_handle(messages.len(), cx);
            self.list_keys = keys;
        }

        let handle = self.list.clone();
        body = body
            .child(
                div()
                    .grid()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                        if this.list.offset() <= 0.
                            && event
                                .delta
                                .pixel_delta(theme::row_height(theme::density(cx)))
                                .y
                                > Pixels::ZERO
                        {
                            this.load_earlier(cx);
                        }
                    }))
                    .child(VirtualList::new("chat-list", handle, &t, move |i| {
                        let m = &messages[i];
                        marked(
                            "chat-message",
                            format!(
                                "{} {}: {}",
                                glyph(m.from),
                                display_name(m.from, lang),
                                m.text
                            ),
                        )
                        .into_any_element()
                    })),
            )
            .child(TextArea::from_state("chat-input", &self.input, &t, cx).rows(1, 3))
            .child(
                Button::new("action:chat.send", tr(lang, "Send"), &t)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
            )
            .child(
                Button::new("action:chat.promote", tr(lang, "Make it a quick task"), &t)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, _, _, cx| this.promote(cx))),
            );
        body = body.children(error_notice(self.error.clone(), "chat-error", &t));
        let state = self.guard.state("chat.page", snapshot.state, cx);
        let content = body.into_any_element();
        div()
            .id("chat-panel")
            .test_support()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                Panel::new("chat.page", &state)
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
    fn chat_attributes_exactly_one_transcript_append() {
        use crate::desktop::{data::Cursor, perf::tests::{assert_attributed, PerfLog}, ux::real::wiring};
        use crate::modes::chat::Chat;
        use crate::modes::store::Transcript;
        let log = PerfLog::new();
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let session = Chat::open(home, None, &[], Default::default()).unwrap().session.id;
        let aliases = home.join("desktop/modes/aliases.json");
        std::fs::create_dir_all(aliases.parent().unwrap()).unwrap();
        std::fs::write(aliases, serde_json::json!({"chat:chat-fixture": session}).to_string()).unwrap();
        let adapter = Adapter::new(wiring::production(home, home).modes, ModeRef::Chat("chat-fixture".into()));
        let mut source = transcript_source(adapter.source.clone());
        let (_, cursor) = source.poll(Cursor(0)).unwrap();
        assert!(log.records().is_empty(), "the initial state is a baseline");
        let message = Transcript::open(home, &session).unwrap()
            .append("person", "message", "new transcript line", None, serde_json::Value::Null).unwrap();
        let (_, cursor) = source.poll(cursor).unwrap();
        source.poll(cursor).unwrap();
        assert_attributed(&log, "chat", message.seq);
    }

    #[test]
    fn chat_handoff_preserves_both_sides_for_the_quick_request() {
        let modes = FakeModes::new();
        modes.chat_send("thread", "Investigate this").unwrap();
        let context = modes.handoff(&ModeRef::Chat("thread".into())).unwrap();
        let request = crate::desktop::ux::seams::QuickRequest {
            cwd: None,
            text: "Fix it".into(),
            review: false,
            context: Some(context.clone()),
        };
        let id = modes.quick_start(&request).unwrap();
        assert_eq!(
            modes.quick(&id).unwrap().request.context.as_deref(),
            Some(context.as_str())
        );
        assert!(context.contains("Investigate this"));
        assert!(context.contains("identify the next step"));
    }
}

