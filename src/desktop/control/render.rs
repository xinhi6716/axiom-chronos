use super::*;
impl Control {
    pub(super) fn log_toggle(&self, log_lines: usize, cx: &mut Context<Self>) -> Button {
        let open = self.log.open;
        Button::new("control-log", format!("{} {log_lines}", tr(cx, T, "Event log")), &cx.tokens())
            .variant(ButtonVariant::Ghost)
            .leading_icon(if open { IconName::ChevronDown } else { IconName::ChevronUp })
            .tooltip(tr(cx, T, if open { "Hide the event log" } else { "Show the event log" }))
            .selected(open)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_log(window, cx)))
    }

    pub(super) fn folder_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("control-folder", tr(cx, T, "Open folder"), &cx.tokens())
            .variant(ButtonVariant::Ghost)
            .leading_icon(IconName::FolderOpen)
            .on_click(cx.listener(|this, _, _, cx| this.open_folder(cx)))
    }

    pub(super) fn hints(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = theme::density(cx);
        let t = cx.tokens();
        h_flex()
            .gap(theme::space(d, Step::Sm))
            .text_size(theme::font(d, TypeSize::Caption))
            .text_color(t.muted)
            .child(Kbd::new("enter-key", &t).key("Enter"))
            .child(tr(cx, T, "send"))
            .child(div().w(theme::space(d, Step::Sm)))
            .child(Kbd::new("shift-enter-key", &t).key("Shift").key("Enter"))
            .child(tr(cx, T, "new line"))
    }

    pub(super) fn notice_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let d = theme::density(cx);
        let t = cx.tokens();
        let notice = self.notice?;
        Some(
            h_flex()
                .gap(theme::space(d, Step::Sm))
                .text_size(theme::font(d, TypeSize::Caption))
                .text_color(t.fail)
                .child(Icon::new("notice-icon", IconName::CircleAlert, &t).size(Step::Sm).color(IconColor::Danger))
                .child(tr(cx, T, notice.text())),
        )
    }

    pub(super) fn entry_box(&self, height: Pixels, cx: &App) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .h(height)
            .capture_key_down(|event, window, cx| {
                escape_entry_tab(event, || {
                    cx.stop_propagation();
                    window.focus_next(cx);
                });
            })
            .child(TextArea::from_state("control-entry", &self.input, &cx.tokens(), cx))
    }

    pub(super) fn resume_button(&self, id: &'static str, label: &'static str, window: &Window, cx: &mut Context<Self>) -> Button {
        let _ = window;
        let resuming = matches!(&self.pending, Some(p) if p.kind == PendingKind::Resuming);
        Button::new(id, if resuming { tr(cx, T, "Resuming…") } else { tr(cx, T, label) }, &cx.tokens())
            .gold_leaf().leading_icon(IconName::Play)
            .loading(resuming)
            .disabled(self.pending.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.resume(window, cx)))
    }

    pub(super) fn stop_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let stopping = matches!(&self.pending, Some(p) if p.kind == PendingKind::Stopping);
        let t = cx.tokens();
        let label = if stopping { tr(cx, T, "Stopping…") } else { tr(cx, T, "Stop") };
        let button = if self.in_dialog { Button::new("action:dialog.control.stop", label, &t) } else { Button::new("action:run.control.stop", label, &t) };
        button
            .variant(ButtonVariant::Ghost).leading_icon(IconName::Square)
            .loading(stopping)
            .disabled(self.pending.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.ask_stop(window, cx)))
    }

    pub(super) fn render_limit_wait(&mut self, facts: &Facts, cx: &mut Context<Self>) -> AnyElement {
        let d = theme::density(cx);
        let t = cx.tokens();
        h_flex()
            .size_full()
            .justify_between()
            .gap(theme::space(d, Step::Md))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(theme::space(d, Step::Sm))
                    .child(Icon::new("limit-icon", IconName::Pause, &t).size(Step::Lg).color(IconColor::Warning))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().text_size(theme::font(d, TypeSize::Body)).child(tr(cx, T, "Waiting on usage limit")))
                            .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "It continues by itself when the limit resets."))),
                    ),
            )
            .child(h_flex().gap(theme::space(d, Step::Xs)).child(self.log_toggle(facts.log_lines, cx)).child(self.stop_button(cx)))
            .into_any_element()
    }

    pub(super) fn render_running(&mut self, facts: &Facts, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.state.read(cx).ux.seams.interjections.is_some() {
            return h_flex().size_full().justify_between().child(interjection::open_button(self.state.clone(), facts.session.clone(), cx)).child(h_flex().gap(theme::space(theme::density(cx), Step::Xs)).child(self.log_toggle(facts.log_lines, cx)).child(self.stop_button(cx))).into_any_element();
        }
        let d = theme::density(cx);
        let blank = sendable(&self.input.read(cx).value(cx)).is_none();
        let label = tr(cx, T, "Send");
        let tokens = cx.tokens();
        let send = if self.in_dialog {
            Button::new("action:dialog.control.send", label, &tokens)
        } else {
            Button::new("action:run.control.send", label, &tokens)
        };
        let _ = window;
        v_flex()
            .size_full()
            .gap(theme::space(d, Step::Sm))
            .child(
                h_flex()
                    .justify_between()
                    .child(match self.notice_line(cx) {
                        Some(notice) => notice.into_any_element(),
                        None => self.hints(cx).into_any_element(),
                    })
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Xs))
                            .child(interjection::open_button(self.state.clone(), facts.session.clone(), cx))
                            .child(self.log_toggle(facts.log_lines, cx))
                            .child(self.stop_button(cx)),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_end()
                    .gap(theme::space(d, Step::Sm))
                    .child(self.entry_box(RUNNING_ENTRY_HEIGHT, cx))
                    .child(
                        send.gold_leaf().leading_icon(IconName::ArrowUp).launches()
                            .disabled(blank || self.pending.is_some())
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_view_only(&mut self, facts: &Facts, cx: &mut Context<Self>) -> AnyElement {
        let d = theme::density(cx);
        let t = cx.tokens();
        h_flex()
            .size_full()
            .justify_between()
            .gap(theme::space(d, Step::Md))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(theme::space(d, Step::Sm))
                    .child(Icon::new("terminal-icon", IconName::SquareTerminal, &t).size(Step::Lg).color(IconColor::Muted))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().text_size(theme::font(d, TypeSize::Body)).child(tr(cx, T, "Started in terminal: view only")))
                            .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "To interject or stop it, use the terminal it runs in."))),
                    ),
            )
            .child(self.log_toggle(facts.log_lines, cx))
            .into_any_element()
    }

    pub(super) fn need_header(&mut self, facts: &Facts, icon: IconName, fallback_title: &'static str, fallback_note: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let d = theme::density(cx);
        let t = cx.tokens();
        let (title, note) = facts.need.clone().unwrap_or_else(|| (tr(cx, T, fallback_title).into(), tr(cx, T, fallback_note).into()));
        let tip = note.clone();
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(theme::space(d, Step::Sm))
            .child(Icon::new("need-icon", icon, &t).size(Step::Xl).color(IconColor::Warning))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(theme::font(d, TypeSize::Body)).truncate().child(title))
                    .child(
                        div()
                            .id("control-note")
                            .text_size(theme::font(d, TypeSize::Caption))
                            .text_color(t.muted)
                            .truncate()
                            .tooltip(move |window, cx| components::tooltip("control-tooltip", tip.clone(), None, window, cx))
                            .child(note),
                    ),
            )
    }

    pub(super) fn render_blocked(&mut self, facts: &Facts, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.state.read(cx).ux.seams.interjections.is_some() {
            let d = theme::density(cx);
            let header = self.need_header(facts, IconName::TriangleAlert, "Needs you", "Chronos needs you before it can continue.", cx);
            return h_flex().size_full().gap(theme::space(d, Step::Sm)).child(header)
                .child(interjection::open_button(self.state.clone(), facts.session.clone(), cx))
                .when(facts.offer.open_folder, |bar| bar.child(self.folder_button(cx)))
                .child(self.log_toggle(facts.log_lines, cx))
                .child(self.resume_button("control-resume", "Resume", window, cx)).into_any_element();
        }
        let d = theme::density(cx);
        let header = self.need_header(facts, IconName::TriangleAlert, "Needs you", "Chronos needs you before it can continue.", cx);
        v_flex()
            .size_full()
            .gap(theme::space(d, Step::Sm))
            .child(
                h_flex()
                    .justify_between()
                    .gap(theme::space(d, Step::Md))
                    .child(header)
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Xs))
                            .child(interjection::open_button(self.state.clone(), facts.session.clone(), cx))
                            .when(facts.offer.open_folder, |this| this.child(self.folder_button(cx)))
                            .child(self.log_toggle(facts.log_lines, cx)),
                    ),
            )
            .when_some(self.notice_line(cx), |this, notice| this.child(notice))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_end()
                    .gap(theme::space(d, Step::Sm))
                    .child(self.entry_box(components::tokens::ENTRY_HEIGHT, cx))
                    .child(self.resume_button("control-resume", "Resume", window, cx)),
            )
            .into_any_element()
    }

    pub(super) fn render_waiting(&mut self, facts: &Facts, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = theme::density(cx);
        let header = self.need_header(facts, IconName::LoaderCircle, "Waiting on batch", "Chronos continues when the batch finishes.", cx);
        v_flex()
            .size_full()
            .gap(theme::space(d, Step::Sm))
            .child(
                h_flex()
                    .flex_1()
                    .justify_between()
                    .gap(theme::space(d, Step::Md))
                    .child(header)
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Sm))
                            .child(self.log_toggle(facts.log_lines, cx))
                            .child(self.resume_button("control-resume-now", "Resume now", window, cx)),
                    ),
            )
            .when_some(self.notice_line(cx), |this, notice| this.child(notice))
            .into_any_element()
    }

    pub(super) fn render_done(&mut self, facts: &Facts, cx: &mut Context<Self>) -> AnyElement {
        let d = theme::density(cx);
        let t = cx.tokens();
        let unverified = facts.total.saturating_sub(facts.verified);
        let summary = tr(cx, T, "Verified {done} of {total}")
            .replace("{done}", &facts.verified.to_string())
            .replace("{total}", &facts.total.to_string());
        let cost = facts.cost.map_or("—".to_owned(), |c| format!("${c:.2}"));
        h_flex()
            .size_full()
            .justify_between()
            .gap(theme::space(d, Step::Md))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(theme::space(d, Step::Sm))
                    .child(Icon::new("done-icon", IconName::CircleCheck, &t).size(Step::Lg).color(IconColor::Success))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().text_size(theme::font(d, TypeSize::Body)).child(tr(cx, T, "Done")))
                            .child(
                                h_flex()
                                    .gap(theme::space(d, Step::Sm))
                                    .text_size(theme::font(d, TypeSize::Caption))
                                    .text_color(t.muted)
                                    .child(summary)
                                    .when(unverified > 0, |this| {
                                        this.child(div().text_color(t.review).child(tr(cx, T, "{n} not verified").replace("{n}", &unverified.to_string())))
                                    })
                                    .child(cost),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap(theme::space(d, Step::Xs))
                    .when(facts.offer.open_folder, |this| this.child(self.folder_button(cx)))
                    .when(facts.offer.report != ReportOffer::Hidden, |this| {
                        let ready = facts.offer.report == ReportOffer::Ready;
                        this.child(
                            Button::new("control-report", tr(cx, T, "View report"), &t)
                                .variant(ButtonVariant::Ghost).leading_icon(IconName::FileText)
                                .disabled(!ready)
                                .when(!ready, |b| b.tooltip(tr(cx, T, "This run did not write a report")))
                                .on_click(cx.listener(|this, _, window, cx| this.open_report(window, cx))),
                        )
                    })
                    .child(self.log_toggle(facts.log_lines, cx))
                    .child(div().w(theme::space(d, Step::Xs)))
                    .child(
                        Button::new("control-another", tr(cx, T, "Make another wish"), &t)
                            .gold_leaf().leading_icon(IconName::Plus)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.update(cx, |s, cx| s.set_composing(true, cx));
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_log_row(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = theme::density(cx);
        let Some(line) = self.log.rows.get(ix).cloned() else { return div().into_any_element() };
        let t = cx.tokens();
        let mono = cx.theme().mono_font_family.clone();
        let source = line.source.clone();
        let text = if matches!(line.source.as_ref(), YOU | "你") {
            crate::desktop::model::facade::work::Plain { shown: line.text.clone(), original: None }
        } else {
            crate::desktop::model::facade::work::plain(cx, &line.text)
        };
        h_flex()
            .id(("log-row", ix))
            .w_full()
            .items_start()
            .gap(theme::space(d, Step::Sm))
            .px(theme::space(d, Step::Md))
            .py(theme::space(d, Step::Xs))
            .text_size(theme::font(d, TypeSize::Caption))
            .hover(|this| this.bg(t.raised))
            .child(div().w(components::tokens::LOG_TIME_WIDTH).flex_none().text_color(t.muted).font_family(mono).child(line.time.clone()))
            .child(
                div().id(("log-level-icon", ix)).pt(theme::space(d, Step::Xs))
                    .tooltip({
                        let label = tr(cx, T, match line.level {
                            LogLevel::Info => "Info", LogLevel::Ok => "OK",
                            LogLevel::Warn => "Warnings", LogLevel::Error => "Errors",
                        });
                        move |window, cx| components::tooltip("control-level-tooltip", label, None, window, cx)
                    })
                    .child(Icon::new(("level-icon", ix), level_icon(line.level), &t).size(Step::Sm).color(match line.level { LogLevel::Info => IconColor::Info, LogLevel::Ok => IconColor::Success, LogLevel::Warn => IconColor::Warning, LogLevel::Error => IconColor::Danger })),
            )
            .child(
                div()
                    .id(("log-source", ix))
                    .w(components::tokens::LOG_LEVEL_WIDTH)
                    .flex_none()
                    .truncate()
                    .text_color(t.muted)
                    .tooltip(move |window, cx| components::tooltip("control-tooltip", source.clone(), None, window, cx))
                    .child(source_label(&line.source, cx)),
            )
            .child(
                div().id(("log-text", ix)).flex_1().min_w_0().text_color(t.text)
                    .when_some(text.original, |this, original| {
                        this.tooltip(move |window, cx| components::tooltip("control-tooltip", original.clone(), None, window, cx))
                    })
                    .child(text.shown),
            )
            .into_any_element()
    }

    pub(super) fn render_log(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = theme::density(cx);
        let t = cx.tokens();
        if self.log.list.is_following_tail() {
            self.log.unread = 0;
        }
        let run = self.state.read(cx).run();
        let counts: [usize; 5] = std::array::from_fn(|i| {
            run.map_or(0, |r| r.log.iter().filter(|l| LEVELS[i].admits(l.level)).count())
        });
        let empty = self.log.rows.is_empty();
        let empty_text = if counts[0] == 0 { "No events yet." } else { "No events at this level." };
        let focused = self.log.focus.is_focused(window);
        let unread = self.log.unread;
        let paused = !self.log.list.is_following_tail() && !empty;
        let levels = LEVELS.iter().enumerate().map(|(i, &level)| {
            Button::new(("log-level", i), format!("{} {}", tr(cx, T, level.label()), counts[i]), &t)
                .variant(ButtonVariant::Ghost)
                .selected(self.log.level == level)
                .on_click(cx.listener(move |this, _, _, cx| this.set_level(level, cx)))
        });
        let list = list(self.log.list.clone(), cx.processor(Self::render_log_row)).size_full();
        v_flex()
            .id("control-log-panel")
            .track_focus(&self.log.focus.clone().tab_stop(true))
            .absolute()
            .left_0()
            .right_0()
            .bottom_full()
            .h(LOG_HEIGHT)
            .bg(t.surface)
            .border_1()
            .border_color(if focused { t.gold } else { t.border })
            .rounded_t(theme::RADIUS)
            .shadow_lg()
            .occlude()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.log_key(event, cx)))
            .child(
                h_flex()
                    .justify_between()
                    .gap(theme::space(d, Step::Md))
                    .px(theme::space(d, Step::Md))
                    .py(theme::space(d, Step::Sm))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Md))
                            .child(div().text_size(theme::font(d, TypeSize::Title)).child(tr(cx, T, "Event log")))
                            .child(h_flex().gap(theme::space(d, Step::Xs)).children(levels)),
                    )
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Sm))
                            .when(paused, |this| {
                                this.child(
                                    Button::new("log-latest", if unread > 0 {
                                            format!("{} · {}", tr(cx, T, "Jump to latest"), tr(cx, T, "{n} new").replace("{n}", &unread.to_string()))
                                        } else {
                                            tr(cx, T, "Jump to latest").to_owned()
                                        }, &t).gold_leaf().leading_icon(IconName::ArrowDown)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.log.list.set_follow_mode(FollowMode::Tail);
                                            this.log.unread = 0;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                IconButton::new("log-close", IconName::Close, tr(cx, T, "Hide the event log"), &t)
                                    .variant(ButtonVariant::Ghost)
                                    .tooltip(tr(cx, T, "Hide the event log"))
                                    .on_click(cx.listener(|this, _, window, cx| this.toggle_log(window, cx))),
                            ),
                    ),
            )
            .child(if empty {
                h_flex()
                    .flex_1()
                    .justify_center()
                    .text_size(theme::font(d, TypeSize::Body))
                    .text_color(t.muted)
                    .child(tr(cx, T, empty_text))
                    .into_any_element()
            } else {
                div()
                    .id("control-log-list")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .py(theme::space(d, Step::Xs))
                    .child(list)
                    .vertical_scrollbar(&self.log.list)
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(super) fn log_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        const LINE: f32 = 24.;
        const PAGE: f32 = 240.;
        match event.keystroke.key.as_str() {
            "up" => self.log.list.scroll_by(px(-LINE)),
            "down" => self.log.list.scroll_by(px(LINE)),
            "pageup" => self.log.list.scroll_by(px(-PAGE)),
            "pagedown" => self.log.list.scroll_by(px(PAGE)),
            "home" => self.log.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: Pixels::default() }),
            "end" => {
                self.log.list.set_follow_mode(FollowMode::Tail);
                self.log.unread = 0;
            }
            "escape" => self.log.open = false,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
