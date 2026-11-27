use super::adapter::{Adapter, Command, ModeSource, View};
use super::*;
use crate::desktop::data::Source;
use crate::desktop::ux::seams::{ModeKind, ModeRef};

use crate::desktop::ux::seams::{PlazaAsk, PlazaSeat};

fn mentioned(text: &str, seats: &[PlazaSeat]) -> Vec<Speaker> {
    seats
        .iter()
        .filter(|s| {
            text.split_whitespace().any(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@')
                    .eq_ignore_ascii_case(&format!("@{}", name(s.member)))
            })
        })
        .map(|s| s.member)
        .collect()
}
fn transcript_source(source: ModeSource) -> impl Source<View> {
    crate::desktop::perf::TranscriptSource::new(source, "plaza", |view: &View| {
        view.plaza.messages.iter().map(|message| message.id).collect()
    })
}

pub struct PlazaPage {
    state: Entity<AppState>,
    window: AnyWindowHandle,
    pub(super) input: Entity<TextAreaState>,
    adapter: Adapter,
    pub(super) feed: Feed<View>,
    pending: bool,
    error: Option<String>,
    guard: PanelGuard,
    list: VirtualListHandle,
    list_keys: Vec<u64>,
}
impl PlazaPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_record(state, "plaza".into(), window, cx)
    }
    pub(super) fn with_record(
        state: Entity<AppState>,
        room: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = TextAreaState::new(window, cx);
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &TextAreaEvent, window, cx| {
                if *event == TextAreaEvent::Submit {
                    this.send(0, window, cx);
                }
                cx.notify();
            },
        )
        .detach();
        let adapter = Adapter::new(service(&state, cx), ModeRef::Plaza(room));
        let feed = Feed::spawn(
            "plaza.page",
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
    pub(super) fn send(&mut self, kind: u8, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value(cx).to_string();
        if self.pending || text.trim().is_empty() {
            return;
        }
        let snapshot = self.feed.snapshot();
        let seats = snapshot
            .value
            .as_ref()
            .map(|v| v.plaza.seats.as_slice())
            .unwrap_or_default();
        let ask = match kind {
            1 => PlazaAsk::Round { text },
            2 if seats.len() >= 3 => PlazaAsk::Debate {
                text,
                a: seats[0].member,
                b: seats[1].member,
                judge: seats[2].member,
            },
            2 => return,
            3 => PlazaAsk::Vote { question: text },
            _ => {
                let mentions = mentioned(&text, seats);
                PlazaAsk::Say { text, mentions }
            }
        };
        self.adapter.newest();
        self.dispatch(Command::Plaza(ask), false, cx);
    }
    pub(super) fn load_earlier(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.feed.snapshot().value {
            if let Some(first) = view.plaza.messages.first().filter(|_| view.plaza.older) {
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
        let draft = matches!(&command, Command::Plaza(_)).then(|| self.input.read(cx).value(cx));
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
impl Render for PlazaPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = *cx.global::<Lang>();
        let t = cx.tokens();
        let d = theme::density(cx);
        if service(&self.state, cx).is_none() {
            return unavailable_page(self.state.clone(), lang, "plaza-page", cx);
        }
        let snapshot = self.feed.snapshot();
        let view = snapshot.value.as_deref().cloned().unwrap_or_default();
        let mut body = v_flex()
            .id("plaza-page")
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
            .child(tr(lang, "Plaza"));
        let room = view.plaza;
        body = body.child(
            h_flex()
                .flex_wrap()
                .gap(theme::space(d, Step::Sm))
                .children(room.seats.iter().map(|seat| {
                    let spend = seat
                        .spent_usd
                        .map_or_else(|| "—".into(), |usd| format!("${usd:.2}"));
                    let active = room.speaker == Some(seat.member);
                    div()
                        .id(("plaza-seat-slot", seat.member as usize))
                        .child(div()
                            .id(if active { "plaza-speaker" } else { "plaza-seat-label" })
                            .test_support()
                            .border_1()
                            .rounded_full()
                            .border_color(if active { t.gold } else { transparent_black() })
                            .px(theme::space(d, Step::Xs))
                            .child(marked("plaza-seat", seat_label(seat.member))))
                        .child(marked("plaza-budget", spend))
                })),
        );
        if room.older {
            body = body.child(
                Button::new("action:plaza.earlier", tr(lang, "Load earlier"), &t)
                    .on_click(cx.listener(|this, _, _, cx| this.load_earlier(cx))),
            );
        }
        let pin = std::rc::Rc::new(
            cx.listener(|this, id: &u64, _, cx| this.dispatch(Command::Pin(*id), false, cx)),
        );
        let messages = room.messages;
        let keys: Vec<_> = messages.iter().map(|m| m.id).collect();
        if self.list_keys != keys {
            self.list = list_handle(messages.len(), cx);
            self.list_keys = keys;
        }

        body = body.child(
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
                .child(VirtualList::new(
                    "plaza-list",
                    self.list.clone(),
                    &t,
                    move |i| {
                        let m = &messages[i];
                        let id = m.id;
                        let pin = pin.clone();
                        h_flex()
                            .gap(theme::space(d, Step::Sm))
                            .overflow_hidden()
                            .child(div().flex_1().min_w_0().overflow_hidden().child(marked(
                                "plaza-message",
                                format!(
                                    "{} {}: {}",
                                    glyph(m.from),
                                    display_name(m.from, lang),
                                    m.text
                                ),
                            )))
                            .child(
                                Button::new(("pin", id as usize), tr(lang, "Pin"), &t)
                                    .on_click(move |_, w, cx| pin(&id, w, cx)),
                            )
                            .into_any_element()
                    },
                )),
        );
        if let Some(route) = room.last_route {
            body = body.child(marked("plaza-route-reason", route.reason));
        }
        if !room.pins.is_empty() {
            body = body.child(marked(
                "plaza-pins",
                room.pins
                    .into_iter()
                    .map(|p| p.text)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
        if self.input.read(cx).value(cx).ends_with('@') {
            body = body.child(h_flex().flex_wrap().children(room.seats.iter().map(|seat| {
                let member = seat.member;
                Button::new(("mention", member as usize), name(member), &t).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let text = this.input.read(cx).value(cx).to_string();
                        this.input.update(cx, |i, cx| {
                            i.set_value(format!("{}{} ", text, name(member)), window, cx)
                        });
                    },
                ))
            })));
        }
        body = body
            .child(TextArea::from_state("plaza-input", &self.input, &t, cx).rows(1, 3))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(theme::space(d, Step::Sm))
                    .children(
                        [
                            ("action:plaza.send", "Send", 0),
                            ("action:plaza.round", "Round", 1),
                            ("action:plaza.debate", "Debate", 2),
                            ("action:plaza.vote", "Vote", 3),
                        ]
                        .into_iter()
                        .map(|(id, label, kind)| {
                            Button::new(id, tr(lang, label), &t)
                                .disabled(self.pending)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.send(kind, window, cx)
                                }))
                        }),
                    )
                    .child(
                        Button::new("action:plaza.promote", tr(lang, "Make it a wish"), &t)
                            .disabled(self.pending)
                            .on_click(cx.listener(|this, _, _, cx| this.promote(cx))),
                    ),
            );
        body = body.children(error_notice(self.error.clone(), "plaza-error", &t));
        let state = self.guard.state("plaza.page", snapshot.state, cx);
        let content = body.into_any_element();
        div()
            .id("plaza-panel")
            .test_support()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                Panel::new("plaza.page", &state)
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
    fn plaza_attributes_exactly_one_transcript_append() {
        use crate::desktop::{data::Cursor, perf::tests::{assert_attributed, PerfLog}, ux::real::wiring};
        use crate::modes::plaza;
        use crate::modes::store::Transcript;
        let log = PerfLog::new();
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let session = plaza::open(home, None, &[], Default::default()).unwrap().session.id;
        let aliases = home.join("desktop/modes/aliases.json");
        std::fs::create_dir_all(aliases.parent().unwrap()).unwrap();
        std::fs::write(aliases, serde_json::json!({"plaza:plaza": session}).to_string()).unwrap();
        let adapter = Adapter::new(wiring::production(home, home).modes, ModeRef::Plaza("plaza".into()));
        let mut source = transcript_source(adapter.source.clone());
        let (_, cursor) = source.poll(Cursor(0)).unwrap();
        assert!(log.records().is_empty(), "the initial state is a baseline");
        let message = Transcript::open(home, &session).unwrap()
            .append("person", "text", "new transcript line", None, serde_json::Value::Null).unwrap();
        let (_, cursor) = source.poll(cursor).unwrap();
        source.poll(cursor).unwrap();
        assert_attributed(&log, "plaza", message.seq);
    }
    #[test]
    fn mentions_use_only_seated_members_and_whole_names() {
        let modes = FakeModes::new();
        let seats = modes.plaza("plaza").seats;
        assert_eq!(
            mentioned("@astra, @ARGON hello @Astral", &seats),
            vec![Speaker::Astra, Speaker::Argon]
        );
        assert!(mentioned("mail@Astra or @Astral", &seats).is_empty());
    }
}
