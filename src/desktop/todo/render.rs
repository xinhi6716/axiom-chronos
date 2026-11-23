use super::*;

const JUMP_BOTTOM: f32 = 10.0;
const PROGRESS_TRACK_HEIGHT: f32 = 5.0;
const PROGRESS_CORNER_RADIUS: f32 = 1.5;
const COMPLETED_ROW_OPACITY: f32 = 0.75;
const ACCENT_STROKE: f32 = 2.5;
const ACCENT_INSET: f32 = 3.0;
impl Todo {
    fn render_row(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let row = self.rows[index].clone();
        let key = row.key;
        let height = row.height();
        if key == RowKey::Section {
            return div()
                .w_full()
                .h(px(height))
                .px(theme::space(d, Step::Lg))
                .pt(theme::space(d, Step::Md))
                .text_size(theme::font(d, TypeSize::Caption))
                .line_height(crate::desktop::components::ICON_ROW)
                .text_color(t.muted)
                .child(tr(cx, T, "Not linked to a goal"))
                .into_any_element();
        }

        let tier = key.tier();
        let live = self.live;
        let done = row.progress == Progress::Done && !row.selected;
        let running_unit = row.progress == Progress::Running && matches!(key, RowKey::Unit { .. });
        let ring = self.focus.is_focused(window)
            && window.last_input_was_keyboard()
            && self.cursor_index() == Some(index);
        let title_width = key.title_width(self.measured.0.max(1.0));
        let title_color = if done { t.muted } else { t.text };
        let title: AnyElement = if row.badge_len == 0 {
            row.title.clone().into_any_element()
        } else {
            StyledText::new(row.title.clone())
                .with_highlights([(0..row.badge_len, HighlightStyle::color(t.gold))])
                .into_any_element()
        };
        let weight = match key {
            RowKey::Goal(_) => FontWeight::SEMIBOLD,
            RowKey::Module { .. } => FontWeight::MEDIUM,
            _ => FontWeight::NORMAL,
        };
        let meta: Option<AnyElement> = match key {
            RowKey::Goal(_) => {
                let word = tr(cx, T, row.progress.label());
                let figure = match row.progress {
                    Progress::Unknown => None,
                    _ if row.tally.total() == 0 => Some(tr(cx, T, "No units yet").to_owned()),
                    _ => Some(format!("{} {}", fraction(row.tally), tr(cx, T, "units"))),
                };
                Some(
                    h_flex()
                        .gap(theme::space(d, Step::Sm))
                        .text_size(theme::font(d, TypeSize::Caption))
                        .line_height(px(META_LINE))
                        .text_color(t.muted)
                        .child(div().text_color(meta_color(&t, row.progress)).child(word))
                        .when_some(figure, |this, figure| this.child(div().child("·")).child(figure))
                        .into_any_element(),
                )
            }
            RowKey::Unit { .. } => {
                let word = tr(cx, T, row.progress.label());
                let attempts = (row.attempts > 0).then(|| attempts_text(cx, row.attempts));
                Some(
                    h_flex()
                        .gap(theme::space(d, Step::Sm))
                        .text_size(theme::font(d, TypeSize::Caption))
                        .line_height(px(META_LINE))
                        .text_color(t.muted)
                        .child(div().text_color(meta_color(&t, row.progress)).child(word))
                        .when_some(attempts, |this, attempts| this.child(div().child("·")).child(attempts))
                        .into_any_element(),
                )
            }
            _ => None,
        };
        let tooltip_text = row.original.clone().or_else(|| row.clipped.then(|| row.title.clone()));
        let mark_top = tier.pad + (tier.line - tier.size) / 2.0;
        let accent = if row.selected {
            Some(t.gold)
        } else if running_unit {
            Some(t.run)
        } else {
            None
        };

        let target = self.state.read(cx).run().and_then(|run| menu_target(run, key));
        let glow = target.as_ref().and_then(GlowKey::of).and_then(|k| self.glow_levels.get(&k).copied()).unwrap_or(0.0);
        let weak = cx.weak_entity();
        let state = self.state.clone();
        let runner: Rc<dyn Fn(MenuAction, MenuTarget, &mut Window, &mut App)> = Rc::new(move |action, target, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                let resolved = this.state.read(cx).run().and_then(|run| match &target {
                    MenuTarget::Unit { session, unit } if &run.session == session => run.units.iter().position(|u| &u.id == unit).map(|i| (Selection::Unit(i), format!("{} — {}", run.units[i].id, run.units[i].title))),
                    MenuTarget::Module { session, module } if &run.session == session => run.modules.iter().position(|m| &m.id == module).map(|i| (Selection::Module(i), format!("{} — {}", run.modules[i].id, run.modules[i].purpose))),
                    _ => None,
                });
                if let Some((selection, text)) = resolved {
                    match action {
                        MenuAction::CopyText => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                        MenuAction::OpenDetail | MenuAction::CommentOn => {
                            this.cursor = this.rows.iter().find(|r| match (&selection, r.key) {
                                (Selection::Unit(i), RowKey::Unit { unit, .. }) => *i == unit,
                                (Selection::Module(i), RowKey::Module { module, .. }) => *i == module,
                                _ => false,
                            }).map(|r| r.key);
                            this.state.update(cx, |state, cx| state.select(selection, cx));
                            cx.notify();
                        }
                        _ => {}
                    }
                }
            });
        });
        let arrival = self.arrival(key, cx);
        let chevron_top = tier.pad + (tier.line - f32::from(theme::space(d, Step::Lg))) / 2.0;
        let meta_right = RIGHT_PAD - f32::from(theme::space(d, Step::Xs));
        let arrival_offset = -ROW_DRIFT * (1.0 - arrival);
        let item =
                ListItem::bare(key.id())
                    .selected(row.selected)
                    .h(px(height))
                    .rounded(theme::RADIUS)
                    .shadow({ let mut shadows = theme::selection_glow(&t, glow); if ring { shadows.extend(theme::focus_ring(&t)); } shadows })
                    .accessibility_label(match target.as_ref() {
                        Some(MenuTarget::Unit { unit, .. }) if self.in_use.contains(unit) => format!("{}: {} · {}", row.title, tr(cx, T, row.progress.label()), tr(cx, T, "in use")),
                        _ => format!("{}: {}", row.title, tr(cx, T, row.progress.label())),
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(key, cx)))
                    .when_some(tooltip_text, |this, text| {
                        this.tooltip(move |window, cx| crate::desktop::components::tooltip("todo-tooltip", text.clone(), Some(theme::READ_WIDTH / 2.0), window, cx))
                    })
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(height))
                            .when(running_unit && !row.selected, |this| this.bg(t.run.opacity(crate::desktop::components::REVIEW_BACKGROUND_OPACITY)).rounded(theme::RADIUS))
                            .when_some(accent, |this, color| {
                                this.child(
                                    div()
                                        .absolute()
                                        .left(Pixels::ZERO)
                                        .top(px(ACCENT_INSET))
                                        .bottom(px(ACCENT_INSET))
                                        .w(px(ACCENT_STROKE))
                                        .rounded(theme::RADIUS_SMALL)
                                        .bg(color),
                                )
                            })
                            .when_some(row.open, |this, open| {
                                this.child(
                                    div()
                                        .id(ElementId::NamedChild(Arc::new(key.id()), "chevron".into()))
                                        .absolute()
                                        .left(px(tier.chevron))
                                        .top(px(chevron_top))
                                        .size(theme::space(d, Step::Lg))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(ACCENT_INSET))
                                        .cursor_pointer()
                                        .hover(|this| this.bg(t.border))
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.set_open(key, !open, cx);
                                        }))
                                        .child(
                                            run_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, Step::Md, t.muted, &t),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .left(px(tier.icon))
                                    .top(px(mark_top))
                                    .when(done, |this| this.opacity(COMPLETED_ROW_OPACITY))
                                    .child(crate::desktop::components::CheckMark::new(
                                        gpui_kit::ElementId::Name(format!("todo-tick-{key:?}").into()),
                                        row.progress == Progress::Done,
                                        tier.size,
                                        progress_color(&t, Progress::Done),
                                        state_mark(row.progress, tier.size, live, &t),
                                    )),
                            )
                            .child(
                                v_flex()
                                    .absolute()
                                    .left(px(tier.text))
                                    .top(px(tier.pad))
                                    .w(px(title_width))
                                    .child(
                                        div()
                                            .w(px(title_width))
                                            .text_size(theme::font(d, match key { RowKey::Goal(_) => TypeSize::Body, RowKey::Module { .. } => TypeSize::Label, _ => TypeSize::Caption }))
                                            .line_height(px(tier.line))
                                            .font_weight(weight)
                                            .text_color(title_color)
                                            .line_clamp(MAX_TITLE_LINES)
                                            .text_ellipsis()
                                            .child(title),
                                    )
                                    .children(meta),
                            )
                            .when(matches!(key, RowKey::Module { .. }), |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .right(px(meta_right))
                                        .top(px(tier.pad))
                                        .text_size(theme::font(d, TypeSize::Caption))
                                        .line_height(px(tier.line))
                                        .text_color(if done { t.muted } else { t.text })
                                        .child(fraction(row.tally)),
                                )
                            }),
                    );
        let item = match target {
            Some(target) => item.context_menu(move |menu, _, cx| keys::context_menu(menu, target.clone(), state.clone(), runner.clone(), cx)).into_any_element(),
            None => item.into_any_element(),
        };
        let row_bounds = self.row_bounds.clone();
        div()
            .w_full()
            .h(px(height))
            .px(theme::space(d, Step::Xs))
            .when(arrival < 1.0, |this| this.relative().left(px(arrival_offset)).opacity(arrival))
            .child(item)
            .on_prepaint(move |bounds, _, _| { row_bounds.borrow_mut().insert(key, bounds); })
            .on_prepaint(self.snap.marker())
            .into_any_element()
    }

    /// How far a row has eased in, 0..1; 1 for every row that was already there.
    fn arrival(&self, key: RowKey, cx: &App) -> f32 {
        let Some((_, at)) = self.arrivals.iter().find(|(k, _)| *k == key) else { return 1.0 };
        let reduce = self.state.read(cx).reduce_motion;
        let mut row = Tween::rest(0.0, Pace::Row, Curve::EaseOut);
        row.set(1.0, *at, reduce);
        ease_out(row.progress(motion::now(cx), reduce))
    }

    fn render_header(&self, glide: [f32; 5], cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let tally = self.tally;
        let filter = self.filter;
        let [verified, review, running, failed, total] = glide;
        let figure = if tally.total() == 0 {
            "— / —".to_owned()
        } else {
            format!("{} / {}", verified.round() as usize, total.round() as usize)
        };
        let goals = (self.goals_total > 0).then(|| format!("{} {} / {}", tr(cx, T, "Goals"), self.goals_done, self.goals_total));
        let total = total.max(1.0);
        let segment = |count: f32, color: Hsla| {
            (count > 0.01).then(|| {
                div()
                    .h_full()
                    .w(relative(count / total))
                    .rounded(px(PROGRESS_CORNER_RADIUS))
                    .bg(color)
            })
        };
        v_flex()
            .flex_none()
            .w_full()
            .gap(theme::space(d, Step::Sm))
            .px(theme::space(d, Step::Md))
            .pt(theme::space(d, Step::Md))
            .pb(theme::space(d, Step::Sm))
            .border_b_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_baseline()
                    .child(
                        h_flex()
                            .gap(theme::space(d, Step::Sm))
                            .items_baseline()
                            .child(
                                div()
                                    .text_size(theme::font(d, TypeSize::Title))
                                    .line_height(theme::font(d, TypeSize::Heading))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child(figure),
                            )
                            .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "verified"))),
                    )
                    .when_some(goals, |this, goals| {
                        this.child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(goals))
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(px(PROGRESS_TRACK_HEIGHT))
                    .gap(theme::space(d, Step::Xs))
                    .bg(t.border)
                    .children(segment(verified, t.ok))
                    .children(segment(review, t.review))
                    .children(segment(running, t.run))
                    .children(segment(failed, t.fail)),
            )
            .child(
                h_flex().w_full().flex_wrap().gap(theme::space(d, Step::Xs)).children(Filter::ALL.into_iter().map(|option| {
                    let count = option.count(tally);
                    let selected = filter == option;
                    Button::new(("todo-filter", option as usize), format!("{} {}", tr(cx, T, option.label()), count), &t).variant(ButtonVariant::Ghost).selected(selected).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_filter(option, cx)))
                })),
            )
    }

    fn frame(&self, t: &Tokens) -> Div {
        v_flex()
            .h_full()
            .bg(t.surface)
            .text_color(t.text)
            .when_some(self.forced_width, |this, width| this.w(px(width)).border_r_1().border_color(t.border))
            .when(self.forced_width.is_none(), |this| this.w_full())
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let viewport = self.viewport.clone();
        let list_bounds = self.list_bounds.clone();
        let painted = self.painted_scroll.clone();
        let handle = self.scroll.clone();
        let show_jump = !self.follow && self.target_visible(self.scroll_pos()) == Some(false);
        self.row_bounds.borrow_mut().clear();
        let pad = f32::from(theme::space(d, Step::Xs));
        let shown = self.snap.begin();
        let full = self.viewport.get().1;
        let snap = self.snap.clone();
        div()
            .id("todo-list")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .key_context(CHECKLIST_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(Self::open_cursor_menu))
            .child(
                div().w_full().overflow_hidden()
                    .map(|this| match shown.filter(|_| full > pad * 2.0) {
                        Some(shown) => this.h(px(shown + pad)),
                        None => this.size_full(),
                    })
                    .child(div().w_full().map(|this| if full > pad * 2.0 { this.h(px(full)) } else { this.h_full() }).py(px(pad)).child(
                        VirtualList::for_entity("todo-rows", self.scroll.clone(), &t, cx.entity(), |this, index, window, cx| {
                            this.render_row(index, window, cx)
                        }).bare(),
                    )),
            )
            .when(show_jump, |this| {
                this.child(
                    h_flex().absolute().left_0().right_0().bottom(px(JUMP_BOTTOM)).justify_center().child(
                        Button::new("todo-jump", tr(cx, T, "Back to active work"), &t).variant(ButtonVariant::Secondary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.jump_to_active(cx))),
                    ),
                )
            })
            .on_prepaint(move |bounds, window, _| {
                snap.region(f32::from(bounds.origin.y) + pad, f32::from(bounds.size.height) - pad * 2.0, window);
                list_bounds.set(bounds);
                painted.set(handle.offset());
                let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if viewport.get() != size {
                    viewport.set(size);
                    window.request_animation_frame();
                }
            })
    }

}

impl Render for Todo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let (written, moment) = crate::desktop::mesh::note_writes(&self.state, cx);
        let t = cx.tokens();
        let d = theme::density(cx);
        let mut frames = Driver::new(self.state.read(cx).reduce_motion, cx);
        frames.keep(!written.is_empty());
        let still = self.state.read(cx).reduce_motion || motion::lands_at_once(cx);
        let lit: HashMap<SharedString, f32> = written.iter()
            .map(|(unit, at)| (unit.clone(), motion::writes::level(*at, motion::writes::WRITE_STEPS, moment, still)))
            .filter(|(_, level)| *level > 0.0).collect();
        self.in_use = lit.keys().cloned().collect();
        let glide = self.figures.map(|tween| frames.value(&tween));
        let arriving = self.arrivals.iter().any(|(_, at)| frames.now().saturating_duration_since(*at) < Pace::Row.duration());
        frames.keep(arriving);
        {
            let state = self.state.read(cx);
            let mut valid = HashSet::new();
            if let Some(run) = state.run() {
                for row in self.rows.iter() {
                    if let Some(key) = menu_target(run, row.key).as_ref().and_then(GlowKey::of) {
                        valid.insert(key.clone());
                        let write = match &key { GlowKey::Unit(_, unit) => lit.get(unit).copied().unwrap_or(0.0), GlowKey::Module(..) => 0.0 };
                        self.glows.set(&key, glow_target(row.selected).max(write), frames.now(), state.reduce_motion);
                        self.glow_levels.insert(key.clone(), self.glows.value(&key, &mut frames));
                    }
                }
            }
            self.glows.retain(|key| valid.contains(key));
            self.glow_levels.retain(|key, _| valid.contains(key));
        }
        frames.finish(window);
        let state = self.state.read(cx);
        let planless = state.run().is_none_or(|run| run.goals.is_empty() && run.modules.is_empty());
        let view = view_of(&panel_state(&state.feeds.runs, planless), planless);
        match &view {
            TodoView::Loading => return self.frame(&t).child(placeholder(None, tr(cx, T, "Loading checklist…"), None, &t, d)).into_any_element(),
            TodoView::Failed { message } => return self.frame(&t).child(placeholder(None, tr(cx, T, "Checklist unavailable"), Some(message.clone()), &t, d)).into_any_element(),
            _ => {}
        }
        let Some(run) = state.run() else {
            return self
                .frame(&t)
                .when_some(match &view { TodoView::Stale { message } => Some(message.clone()), _ => None }, |this, message| this.child(div().px(theme::space(d, Step::Md)).py(theme::space(d, Step::Sm)).text_size(theme::font(d, TypeSize::Caption)).text_color(t.fail).child(format!("{}: {}", tr(cx, T, "Checklist may be out of date"), message))))
                .child(placeholder(None, tr(cx, T, "Make a wish and its goals will be listed here."), None, &t, d))
                .into_any_element();
        };
        let building_note = run.modules.is_empty().then(|| plan_note(run));
        let reduce_motion = state.reduce_motion;
        let live = !reduce_motion;
        let empty_filter = self.rows.is_empty() && !planless;
        let filter = self.filter;
        if planless {
            let note = building_note.expect("a run without modules has a note");
            let color = if note.failed { t.fail } else { t.run };
            let mark = if note.busy && live {
                Spin::new(IconName::LoaderCircle).size(theme::font(d, TypeSize::Heading)).color(color).into_any_element()
            } else if note.failed {
                run_icon(IconName::CircleX, Step::Lg, color, &t).into_any_element()
            } else {
                run_icon(IconName::LoaderCircle, Step::Lg, t.idle, &t).into_any_element()
            };
            return self
                .frame(&t)
                .when_some(match &view { TodoView::Stale { message } => Some(message.clone()), _ => None }, |this, message| this.child(div().text_color(t.fail).child(format!("{}: {}", tr(cx, T, "Checklist may be out of date"), message))))
                .child(placeholder(Some(mark), tr(cx, T, note.text), note.detail, &t, d))
                .into_any_element();
        }
        self.frame(&t)
            .when_some(match &view { TodoView::Stale { message } => Some(message.clone()), _ => None }, |this, message| this.child(div().px(theme::space(d, Step::Md)).py(theme::space(d, Step::Sm)).text_size(theme::font(d, TypeSize::Caption)).text_color(t.fail).child(format!("{}: {}", tr(cx, T, "Checklist may be out of date"), message))))
            .child(self.render_header(glide, cx))
            .when_some(building_note, |this, note| {
                this.child(
                    h_flex()
                        .flex_none()
                        .gap(theme::space(d, Step::Sm))
                        .px(theme::space(d, Step::Md))
                        .py(theme::space(d, Step::Sm))
                        .border_b_1()
                        .border_color(t.border)
                        .text_size(theme::font(d, TypeSize::Caption))
                        .text_color(t.muted)
                        .child(if note.busy && live {
                            Spin::new(IconName::LoaderCircle).size(crate::desktop::components::ICON_ROW).color(t.run).into_any_element()
                        } else {
                            run_icon(IconName::LoaderCircle, Step::Md, t.idle, &t).into_any_element()
                        })
                        .child(tr(cx, T, note.text)),
                )
            })
            .when(empty_filter, |this| {
                this.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(theme::space(d, Step::Md))
                        .px(theme::space(d, Step::Xl))
                        .child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted).text_center().child(tr(cx, T, filter.empty_text())))
                        .when(filter != Filter::All, |this| {
                            this.child(
                                Button::new("todo-show-all", tr(cx, T, "Show all"), &t).variant(ButtonVariant::Ghost).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_filter(Filter::All, cx))),
                            )
                        }),
                )
            })
            .when(!empty_filter, |this| this.child(self.render_list(cx)))
            .into_any_element()
    }
}

fn placeholder(mark: Option<AnyElement>, text: &str, detail: Option<SharedString>, t: &Tokens, d: theme::Density) -> impl IntoElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(theme::space(d, Step::Md))
        .px(theme::space(d, Step::Xl))
        .children(mark)
        .child(
            div()
                .text_size(theme::font(d, TypeSize::Body))
                .line_height(theme::font(d, TypeSize::Heading))
                .text_color(t.text)
                .text_center()
                .child(text.to_owned()),
        )
        .when_some(detail, |this, detail| {
            this.child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).text_center().child(detail))
        })
}
