use super::*;
use gpui_kit::component::ElementExt as _;

#[cfg(debug_assertions)]
struct BuiltEventRows(std::rc::Rc<std::cell::Cell<usize>>);

#[cfg(debug_assertions)]
impl Global for BuiltEventRows {}

#[cfg(debug_assertions)]
impl crate::desktop::model::AppState {
    #[doc(hidden)]
    pub fn observe_detail_event_rows(cx: &mut App) -> std::rc::Rc<std::cell::Cell<usize>> {
        let rows = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.set_global(BuiltEventRows(rows.clone()));
        rows
    }
}

impl Detail {
    pub(super) fn back_button(&self, cx: &App) -> Button {
        Button::new("detail-back", tr(cx, TABLE, "Overview"), &cx.tokens())
            .variant(ButtonVariant::Ghost)

            .tooltip(tr(cx, TABLE, "Back to overview"))
            .leading_icon(IconName::ChevronLeft)

            .on_click(self.go(Selection::None))
    }

    pub(super) fn comment_button(&self, run: &Run, cx: &Context<Self>) -> Option<Button> {
        let app = self.state.read(cx);
        let subject = crate::desktop::control::subject_of(run, &app.selection)?;
        let state = self.state.clone();
        Some(Button::new("detail-comment", tr(cx, TABLE, "Comment on this item"), &cx.tokens())
            .variant(ButtonVariant::Ghost)
            .leading_icon(IconName::ArrowUp)

            .tooltip(tr(cx, TABLE, "Opens the message box with this item named at the start."))
            .on_click(move |_, _, cx| {
                let text = crate::desktop::control::address_text(&subject, cx);
                state.update(cx, |s, cx| s.address_interjection(text, cx));
            }))
    }

    pub(super) fn overview(&mut self, run: &Run, cx: &Context<Self>) -> AnyElement {
        let density = theme::density(cx);
        let row_height = theme::row_height(density) + theme::space(density, Step::Sm);
        if std::mem::take(&mut self.event_log_changed) {
            self.event_viewport.sync(&run.session, &run.log, row_height);
        }
        let session = run.session.clone();
        let render_row = cx.processor(move |this, index, _, cx| {
            let Some(run) = this.state.read(cx).run().filter(|run| run.session == session) else {
                return div().into_any_element();
            };
            if index == 0 {
                this.overview_header(run, cx).into_any_element()
            } else {
                div().w_full().child(this.event_item(run, index, cx)).on_prepaint(this.overview_snap.marker()).into_any_element()
            }
        });
        let padding = theme::space(density, Step::Lg);
        self.event_viewport.settle_reveal(padding);
        let shown = self.overview_snap.begin();
        let full = self.overview_snap.available();
        let region = self.overview_snap.clone();
        let list = self.event_viewport.element(row_height, padding, render_row);
        div().id("overview-region").size_full()
            .child(div().w_full().overflow_hidden()
                .map(|this| match shown.filter(|_| full > 0.0) { Some(shown) => this.h(px(shown)), None => this.size_full() })
                .child(div().w_full().map(|this| if full > 0.0 { this.h(px(full)) } else { this.size_full() }).child(list)))
            .on_prepaint(move |bounds, window, _| region.region(f32::from(bounds.origin.y), f32::from(bounds.size.height), window))
            .into_any_element()
    }

    fn overview_header(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let lost = self.lost_in.as_ref() == Some(&run.session);
        let whole = |section: AnyElement| div().w_full().child(section).on_prepaint(self.overview_snap.marker());
        v_flex()
            .gap(theme::space(theme::density(cx), Step::Xl))
            .child(whole(div().text_size(theme::font(theme::density(cx), TypeSize::Title)).font_weight(FontWeight::SEMIBOLD).child(tr(cx, TABLE, "Overview")).into_any_element()))
            .when(lost, |this| {
                this.child(quiet_line(tr(cx, TABLE, "The item you selected is no longer in this run."), &t))
            })
            .children(usage::warning_texts(run, *cx.global::<i18n::Lang>()).into_iter().enumerate().map(|(i, warning)| {
                h_flex()
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .items_start()
                    .text_color(t.muted)
                    .child(Icon::new(("detail-warning-icon", i), IconName::TriangleAlert, &t).size(Step::Md).color(IconColor::Warning))
                    .child(div().flex_1().min_w_0().child(SelectableText::new(("warning", i), warning)))
            }))
            .child(whole(self.running_section(run, cx).into_any_element()))
            .when(!run.needs.is_empty(), |this| this.child(whole(self.needs_section(run, cx).into_any_element())))
            .when(self.state.read(cx).ux.seams.approvals.is_some(), |this| this.children(
                self.approval_cards.iter().filter(|card| card.session == run.session.as_ref())
                    .filter_map(|card| self.approval_reasons.get(&(card.action_id.clone(), card.version)).map(|reason| whole(approvals::approval_card(&self.state, card, reason, cx))))
            ))
            .child(whole(self.decisions_section(run, cx).into_any_element()))
            .child(whole(
                v_flex()
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .child(section_title("Recent events", &t, cx))
                    .when(run.log.is_empty(), |this| {
                        this.child(quiet_line(tr(cx, TABLE, "Nothing has been logged yet."), &t))
                    })
                    .into_any_element(),
            ))
    }

    pub(super) fn running_section(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let units = running_units(run);
        let stage = run.stages.iter().find(|s| s.phase == Phase::Running);
        let line: Option<SharedString> = if !units.is_empty() {
            None
        } else {
            Some(match run.status {
                RunStatus::Blocked => tr(cx, TABLE, "Stopped until you respond.").into(),
                RunStatus::Waiting => tr(cx, TABLE, "Waiting for the background batch to finish.").into(),
                RunStatus::LimitWait => tr(cx, TABLE, "Waiting for the usage limit to reset.").into(),
                RunStatus::Interrupted => tr(cx, TABLE, "It stopped before finishing. Resume to continue.").into(),
                RunStatus::Done => {
                    let done = run.count(UnitState::Verified).to_string();
                    let total = run.units.len().to_string();
                    fill(
                        cx,
                        "This wish has ended. {done} of {total} units verified.",
                        &[("{done}", &done), ("{total}", &total)],
                    )
                    .into()
                }
                RunStatus::Active => match stage {
                    Some(stage) => {
                        let key = STAGE_NAMES.iter().find(|name| **name == stage.name.as_ref());
                        let name: SharedString = key.map_or(stage.name.clone(), |key| tr(cx, TABLE, key).into());
                        fill(cx, "{stage}: in progress", &[("{stage}", name.as_ref())]).into()
                    }
                    None => tr(cx, TABLE, "Nothing is running right now.").into(),
                },
            })
        };
        v_flex()
            .gap(theme::space(theme::density(cx), Step::Xs))
            .child(section_title("Running now", &t, cx))
            .when_some(line, |this, line| this.child(quiet_line(line, &t)))
            .children(units.into_iter().map(|i| self.unit_row(run, i, cx)))
    }

    pub(super) fn unit_row(&self, run: &Run, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let unit = &run.units[index];
        let detail = format!("{} · {}", unit.id, attempts_text(unit.attempts, cx));
        let title = plain_text::plain(cx, &unit.title);
        let tip = format!("{}\n{detail}", title.original.unwrap_or_else(|| title.shown.clone()));
        div().id(("unit-row-tooltip", index)).w_full().tooltip(tooltip_of(tip)).child(
            ListItem::new(("unit-row", index), title.shown, &t)
                .leading(Icon::new(("detail-unit-icon", index), unit_icon(unit.state), &t).size(Step::Md).color(state_icon_color(unit.state)))
                .trailing(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(detail))
                .on_click(self.go(Selection::Unit(index)))
        )
    }
    pub(super) fn needs_section(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement {
        let last = run.needs.len() - 1;
        v_flex()
            .gap(theme::space(theme::density(cx), Step::Sm))
            .children(run.needs.iter().enumerate().map(|(i, need)| self.need_card(run, i, need, i == last, cx)))
    }

    pub(super) fn need_card(&self, run: &Run, index: usize, need: &Need, with_action: bool, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let (icon, role, kind) = match need.kind {
            NeedKind::Blocked => (IconName::CircleAlert, IconColor::Danger, "Needs you"),
            NeedKind::Waiting => (IconName::Pause, IconColor::Warning, "Waiting on batch"),
            NeedKind::Interjection => (IconName::User, IconColor::Info, "Interjection"),
        };
        let color = role.resolve(&t);
        let label = if need.kind == NeedKind::Waiting { "Resume now" } else { "Resume" };
        let resuming = self.resuming.as_ref() == Some(&run.session);
        let title = plain_text::plain(cx, &need.title);
        let note = plain_text::plain(cx, &need.note);
        ornament::frame(&t, color.opacity(components::FRAME_BORDER_OPACITY), t.surface.blend(color.opacity(components::FRAME_TINT_OPACITY)))
            .flex()
            .flex_col()
            .gap(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Lg))
            .py(theme::space(theme::density(cx), Step::Md))
            .child(
                h_flex()
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                    .text_color(color)
                    .child(Icon::new(("detail-need-icon", index), icon, &t).size(Step::Md).color(role))
                    .child(tr(cx, TABLE, kind)),
            )
            .child(div().id(("need-title", index)).text_size(theme::font(theme::density(cx), TypeSize::Title)).font_weight(FontWeight::MEDIUM)
                .when_some(title.original, |this, original| this.tooltip(tooltip_of(original))).child(title.shown))
            .child(div().id(("need-note-tip", index)).text_color(t.muted)
                .when_some(note.original, |this, original| this.tooltip(tooltip_of(original)))
                .child(SelectableText::new(("need-note", index), note.shown)))
            .when(with_action, |this| {
                this.child(
                    h_flex().justify_end().child(
                        Button::new(("need-resume", index), tr(cx, TABLE, label), &t).gold_leaf().tooltip(tr(cx, TABLE, label))


                            .loading(resuming)
                            .disabled(resuming)
                            .on_click(cx.listener(|this, _, _, cx| this.resume(cx))),
                    ),
                )
            })
    }

    pub(super) fn decisions_section(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        v_flex()
            .gap(theme::space(theme::density(cx), Step::Sm))
            .child(section_title("Decisions made for you", &t, cx))
            .when(run.decisions.is_empty(), |this| {
                this.child(quiet_line(tr(cx, TABLE, "Chronos has not decided anything on your behalf."), &t))
            })
            .children(run.decisions.iter().enumerate().map(|(i, decision)| {
                h_flex()
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .items_start()
                    .child(div().mt(theme::space(theme::density(cx), Step::Sm)).size(DOT_SIZE).flex_none().rounded(theme::RADIUS_SMALL).bg(t.gold))
                    .child(div().flex_1().min_w_0().child(SelectableText::new(("decision", i), decision.clone())))
            }))
    }

    fn event_item(&self, run: &Run, index: usize, cx: &Context<Self>) -> AnyElement {
        let Some(line) = event_viewport::event_at(&run.log, index) else {
            return div().into_any_element();
        };
        #[cfg(debug_assertions)]
        if let Some(BuiltEventRows(count)) = cx.try_global::<BuiltEventRows>() {
            count.set(count.get() + 1);
        }
        let tokens = cx.tokens();
        let density = theme::density(cx);
        let spacing = theme::space(density, Step::Sm);
        let event_key = format!("{}\0{}\0{}", line.time, line.source, line.text);
        let color = match line.level {
            LogLevel::Info => IconColor::Info,
            LogLevel::Ok => IconColor::Success,
            LogLevel::Warn => IconColor::Warning,
            LogLevel::Error => IconColor::Danger,
        };
        let row = index - 1;
        h_flex()
            .id(("event", row))
            .pt(spacing)
            .gap(spacing)
            .items_start()
            .child(Icon::new(("detail-event-icon", row), level_icon(line.level), &tokens).size(Step::Md).color(color))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap(spacing)
                            .text_size(theme::font(density, TypeSize::Caption))
                            .text_color(tokens.muted)
                            .child(div().flex_none().font_family(cx.theme().mono_font_family.clone()).child(line.time.clone()))
                            .child(div().min_w_0().truncate().child(crate::desktop::control::source_label(&line.source, cx))),
                    )
                    .child(events::event_row(
                        &crate::desktop::model::facade::work::summarize_text(&line.text),
                        self.expanded_events.contains(&event_key),
                        *cx.global::<i18n::Lang>(), &tokens, density,
                        cx.listener(move |this, _, _, cx| {
                            if this.expanded_events.insert(event_key.clone()) {
                                this.event_viewport.reveal_when_measured(index);
                            } else {
                                this.expanded_events.remove(&event_key);
                            }
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn module_page(&self, run: &Run, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let module = &run.modules[index];
        let (done, total) = module_counts(run, module);
        let progress = fill(
            cx,
            "{done} of {total} verified",
            &[("{done}", &done.to_string()), ("{total}", &total.to_string())],
        );
        let depends: Vec<usize> = module.depends.iter().copied().filter(|&d| d < run.modules.len()).collect();
        let units: Vec<usize> = module.units.iter().copied().filter(|&u| u < run.units.len()).collect();
        v_flex()
            .size_full()
            .p(theme::space(theme::density(cx), Step::Lg))
            .gap(theme::space(theme::density(cx), Step::Xl))
            .overflow_y_scrollbar()
            .id(("module-page", index))
            .child(
                v_flex()
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .items_start()
                    .child(self.back_button(cx))
                    .children(self.comment_button(run, cx))
                    .child(
                        v_flex()
                            .w_full()
                            .gap(theme::space(theme::density(cx), Step::Xs))
                            .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, TABLE, "Module")))
                            .child(
                                div()
                                    .text_size(theme::font(theme::density(cx), TypeSize::Title))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(SelectableText::new(("module-id", index), module.id.clone())),
                            )
                            .child(div().child(SelectableText::new(("module-purpose", index), module.purpose.clone())))
                            .child(
                                h_flex()
                                    .gap(theme::space(theme::density(cx), Step::Sm))
                                    .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                    .text_color(t.unit(module_state(run, module)))
                                    .child(Icon::new(("detail-module-state-icon", index), unit_icon(module_state(run, module)), &t).size(Step::Md).color(state_icon_color(module_state(run, module))))
                                    .child(progress),
                            ),
                    ),
            )
            .child(self.contract_section(module, index, cx))
            .child(
                v_flex()
                    .gap(theme::space(theme::density(cx), Step::Xs))
                    .child(section_title("Depends on", &t, cx))
                    .when(depends.is_empty(), |this| {
                        this.child(quiet_line(tr(cx, TABLE, "This module depends on nothing else."), &t))
                    })
                    .children(depends.into_iter().map(|d| self.module_row(run, d, cx))),
            )
            .child(
                v_flex()
                    .gap(theme::space(theme::density(cx), Step::Xs))
                    .child(section_title("Units", &t, cx))
                    .when(units.is_empty(), |this| {
                        this.child(quiet_line(tr(cx, TABLE, "This module has no units yet."), &t))
                    })
                    .children(units.into_iter().map(|u| self.unit_row(run, u, cx))),
            )
            .into_any_element()
    }

    pub(super) fn contract_section(&self, module: &Module, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let load = module.contract.as_ref().map(|source| self.load_of(source));
        let key = 1_000_000 + index;
        v_flex()
            .gap(theme::space(theme::density(cx), Step::Xs))
            .child(
                h_flex()
                    .justify_between()
                    .child(section_title("Contract", &t, cx))
                    .when_some(module.contract.as_ref().zip(load.as_ref()), |this, (source, load)| {
                        this.child(self.doc_actions(key, source, load, cx))
                    }),
            )
            .map(|this| match (&module.contract, load) {
                (None, _) | (_, None) => this.child(quiet_line(tr(cx, TABLE, "No contract was written for this module."), &t)),
                (Some(source), Some(load)) => this.child(self.doc_content(key, DocTab::Report, source, load, false, cx)),
            })
    }

    pub(super) fn module_row(&self, run: &Run, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let module = &run.modules[index];
        let state = module_state(run, module);
        let (done, total) = module_counts(run, module);
        div().id(("module-row-tooltip", index)).w_full().tooltip(tooltip_of(module.purpose.clone())).child(
            ListItem::new(("module-row", index), module.id.clone(), &t)
                .leading(Icon::new(("detail-module-icon", index), unit_icon(state), &t).size(Step::Md).color(state_icon_color(state)))
                .trailing(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(format!("{} · {done}/{total}", module.purpose)))
                .on_click(self.go(Selection::Module(index)))
        )
    }
    pub(super) fn unit_page(&self, run: &Run, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let unit = &run.units[index];
        let title = plain_text::plain(cx, &unit.title);
        let selected = DocTab::ALL.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        let module = run.modules.get(unit.module);
        let label = tr(cx, &[], unit.state.label());
        let raw_differs = !unit.raw_state.eq_ignore_ascii_case(label);
        let color = t.unit(unit.state);
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .w_full()
                    .px(theme::space(theme::density(cx), Step::Lg))
                    .pt(theme::space(theme::density(cx), Step::Lg))
                    .pb(theme::space(theme::density(cx), Step::Sm))
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .items_start()
                    .child(self.back_button(cx))
                    .children(self.comment_button(run, cx))
                    .child(
                        div()
                            .id("unit-title")
                            .w_full()
                            .text_size(theme::font(theme::density(cx), TypeSize::Title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_clamp(3)
                            .tooltip(tooltip_of(title.original.unwrap_or_else(|| title.shown.clone())))
                            .child(title.shown),
                    )
                    .when(unit.id != unit.title, |this| {
                        this.child(
                            div()
                                .w_full()
                                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                .text_color(t.muted)
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(SelectableText::new(("unit-id", index), unit.id.clone())),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .gap_x(theme::space(theme::density(cx), Step::Sm))
                            .gap_y(theme::space(theme::density(cx), Step::Xs))
                            .child(
                                Tag::new("detail-unit-state", label, &t).custom(color.opacity(components::TAG_BACKGROUND_OPACITY), color, color.opacity(components::TAG_BORDER_OPACITY))
                                    .child(
                                        h_flex()
                                            .gap(theme::space(theme::density(cx), Step::Xs))
                                            .child(Icon::new(("detail-unit-state-icon", index), unit_icon(unit.state), &t).size(Step::Sm).color(state_icon_color(unit.state)))
                                                                                        .when(raw_differs, |this| {
                                                this.child(div().opacity(components::RAW_STATE_OPACITY).child(unit.raw_state.clone()))
                                            }),
                                    ),
                            )
                            .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(attempts_text(unit.attempts, cx)))
                            .when_some(module, |this, module| {
                                this.child(
                                    Button::new("unit-module", format!("{} {}", tr(cx, TABLE, "Module"), module.id), &t)
                                        .variant(ButtonVariant::Ghost)

                                        .tooltip(tr(cx, TABLE, "Open module"))

                                        .on_click(self.go(Selection::Module(unit.module))),
                                )
                            }),
                    ),
            )
            .when_some((unit.state == UnitState::Running).then(|| self.worker_sessions.iter().find(|s| s.run == run.session.as_ref() && s.unit.as_deref() == Some(unit.id.as_ref()))).flatten(), |this, session| {
                let state = self.state.clone();
                let id: SharedString = session.id.clone().into();
                this.child(Button::new("watch-session", tr(cx, TABLE, "Watch session"), &t).tooltip(tr(cx, TABLE, "Watch session"))
                    .on_click(move |_, _, cx| state.update(cx, |state, cx| state.open_page(crate::desktop::ux::Page::Session(id.clone()), cx))))
            })
            .when_some(self.action_panel.clone(), |this, panel| this.child(panel))
            .child(
                Tabs::new("unit-tabs", &t)

                    .selected_index(selected)
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        if let Some(tab) = DocTab::ALL.get(*ix) {
                            this.tab = *tab;
                            cx.notify();
                        }
                    }))
                    .map(|tabs| DocTab::ALL.iter().enumerate().fold(tabs, |tabs, (index, tab)| tabs.item(("unit-tab", index), tr(cx, TABLE, tab.label())))),
            )
            .child(div().flex_1().min_h_0().child(self.tab_body(unit, index * DocTab::ALL.len() + selected, cx)))
            .into_any_element()
    }

    pub(super) fn tab_body(&self, unit: &Unit, key: usize, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let Some(source) = self.tab.source(&unit.files) else {
            return quiet_panel(IconName::FileText, tr(cx, TABLE, empty_reason(self.tab, unit.state)), None, &t, cx)
                .into_any_element();
        };
        let load = self.load_of(source);
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .h(theme::row_height(theme::density(cx)))
                    .flex_none()
                    .px(theme::space(theme::density(cx), Step::Lg))
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .justify_between()
                    .child(self.source_label(key, source, cx))
                    .child(self.doc_actions(key, source, &load, cx)),
            )
            .child(div().flex_1().min_h_0().child(self.doc_content(key, self.tab, source, load, true, cx)))
            .into_any_element()
    }

    pub(super) fn source_label(&self, key: usize, source: &TextSource, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        match source {
            TextSource::Inline(_) => div().into_any_element(),
            TextSource::Path(path) => div()
                .id(("doc-name", key))
                .flex_1()
                .min_w_0()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.muted)
                .truncate()
                .tooltip(tooltip_of(path.display().to_string()))
                .child(file_label(path))
                .into_any_element(),
        }
    }

    pub(super) fn doc_actions(&self, key: usize, source: &TextSource, load: &Load, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let file = match load {
            Load::Text(file) if !file.text.trim().is_empty() => Some(file.clone()),
            _ => None,
        };
        let path = match (source, load) {
            (TextSource::Path(_), Load::Missing) => None,
            (TextSource::Path(path), _) => Some(path.clone()),
            (TextSource::Inline(_), _) => None,
        };
        let open_tip = match (source, load) {
            (TextSource::Inline(_), _) => tr(cx, TABLE, "This text is not saved as a file."),
            (_, Load::Missing) => tr(cx, TABLE, "This file is no longer there."),
            _ => tr(cx, TABLE, "Open in editor"),
        };
        let copy_tip = if file.as_ref().is_some_and(|f| f.cut_from.is_some()) {
            tr(cx, TABLE, "Copy the part shown")
        } else {
            tr(cx, TABLE, "Copy")
        };
        h_flex()
            .flex_none()
            .gap(theme::space(theme::density(cx), Step::Xs))
            .map(|this| match file {
                Some(file) => this.child(CopyButton::new(("doc-copy", key), file.text.clone(), copy_tip, &t)),
                None => this.child(Button::new(("doc-copy", key), copy_tip, &t).variant(ButtonVariant::Ghost).leading_icon(IconName::Copy).tooltip(copy_tip).disabled(true)),
            })
            .child(
                Button::new(("doc-open", key), open_tip, &t)
                    .variant(ButtonVariant::Ghost)

                    .leading_icon(IconName::ExternalLink)

                    .tooltip(open_tip)
                    .disabled(path.is_none())
                    .when_some(path, |this, path| {
                        this.on_click(move |_, _, cx| crate::desktop::targets::place::open_with_system(&path, cx))
                    }),
            )
    }

    pub(super) fn doc_content(&self, key: usize, tab: DocTab, source: &TextSource, load: Load, scrolls: bool, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        match load {
            Load::Reading => quiet_panel(IconName::Loader, tr(cx, TABLE, "Loading…"), None, &t, cx).into_any_element(),
            Load::Missing => quiet_panel(
                IconName::File,
                tr(cx, TABLE, "This file is no longer there."),
                source_path(source),
                &t,
                cx,
            )
            .into_any_element(),
            Load::Unreadable(reason) => quiet_panel(
                IconName::File,
                tr(cx, TABLE, "This file could not be read."),
                Some(reason),
                &t,
                cx,
            )
            .into_any_element(),
            Load::Text(file) if file.text.trim().is_empty() => {
                quiet_panel(IconName::File, tr(cx, TABLE, "This file is empty."), None, &t, cx).into_any_element()
            }
            Load::Text(file) => v_flex()
                .size_full()
                .when_some(file.cut_from, |this, total| {
                    this.child(self.cut_note(key, source, total, cx))
                })
                .child(div().flex_1().min_h_0().child(self.text_view(key, tab, &file, scrolls, cx)))
                .into_any_element(),
        }
    }

    pub(super) fn cut_note(&self, key: usize, source: &TextSource, total: u64, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let message = fill(
            cx,
            "Showing the first {shown} of {total}.",
            &[("{shown}", &human_bytes(SHOWN_BYTES as u64)), ("{total}", &human_bytes(total))],
        );
        let path = match source {
            TextSource::Path(path) => Some(path.clone()),
            TextSource::Inline(_) => None,
        };
        h_flex()
            .mx(theme::space(theme::density(cx), Step::Lg))
            .mb(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Md))
            .py(theme::space(theme::density(cx), Step::Sm))
            .flex_wrap()
            .gap_x(theme::space(theme::density(cx), Step::Sm))
            .gap_y(theme::space(theme::density(cx), Step::Xs))
            .items_center()
            .rounded(theme::RADIUS)
            .bg(t.review.opacity(components::REVIEW_BACKGROUND_OPACITY))
            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
            .child(Icon::new(("detail-cut-icon", key), IconName::TriangleAlert, &t).size(Step::Md).color(IconColor::Warning))
            .child(div().flex_1().min_w(NOTE_MIN_WIDTH).child(message))
            .when_some(path, |this, path| {
                this.child(
                    Button::new(("doc-open-full", key), tr(cx, TABLE, "Open the full file"), &t)
                        .variant(ButtonVariant::Ghost)


                        .tooltip(tr(cx, TABLE, "Open the full file"))
                        .on_click(move |_, _, cx| crate::desktop::targets::place::open_with_system(&path, cx)),
                )
            })
    }

}
