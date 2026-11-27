use super::*;
use crate::desktop::layout::Breakpoint;

fn group_label(label: &str, count: usize) -> String {
    format!("{label} · {count}")
}

#[::core::prelude::v1::test]
fn review_wish_group_count_has_a_distinct_separator() {
    assert_eq!(group_label("Needs you", 2), "Needs you · 2",
        "the group count must stay visually separate from the heading");
}

pub(super) struct WishRow {
    pub(super) owner: WeakEntity<WishesView>,
    pub(super) row: LedgerRow,
    pub(super) _subscription: Subscription,
}
impl Render for WishRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner.update(cx, |view, cx| match self.row {
            LedgerRow::Divider { status, count } => {
                let label = group_label(tr(cx, T, status.label()), count);
                h_flex().h(theme::row_height(theme::density(cx))).items_center()
                    .child(ornament::section_label(&cx.tokens(), &label)).into_any_element()
            }
            LedgerRow::Card(index) => view.render_item(index, window, cx)
                .unwrap_or_else(|| div().into_any_element()),
        }).unwrap_or_else(|_| div().into_any_element())
    }
}

impl WishesView {
    fn render_item(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = cx.tokens();
        let lang = *cx.global::<Lang>();
        let run = self.state.read(cx).runs.get(index)?;
        let selected = self.selected(cx) == Some(index);
        let focused = selected && self.focus.is_focused(window);
        let (verified, total) = (run.count(UnitState::Verified), run.units.len());
        let status = run.status;
        let verified_end = run.verified_end();
        let full_wish = run.wish.clone();
        let wish = one_line(&run.wish);
        let project = run.project.clone();
        let place = run
            .cwd
            .as_ref()
            .map_or_else(|| project.clone(), |cwd| cwd.display().to_string().into());
        let started = started_label(&run.started, lang);
        let cost = run.usage.total_usd;
        let warnings = usage::warning_texts(run, lang);
        let warning = (!warnings.is_empty()).then(|| warnings.iter().map(|text| text.as_ref()).collect::<Vec<_>>().join("\n"));
        let session = run.session.clone();
        let usage_wish = self.state.read(cx).ux.wish_ids.get(&session)
            .filter(|id| !id.is_empty()).cloned().unwrap_or_else(|| session.clone());
        let usage_state = self.state.clone();
        let unread = work::is_unread(run, &settings::Store::current(cx).ux);
        let mark_state = self.state.clone();
        let mark_session = session.clone();
        let context_session = session.clone();
        let target = MenuTarget::Run(session.clone());
        let state = self.state.clone();
        let runner = menu_runner(state.clone());
        let context_target = target.clone();
        let context_state = state.clone();
        let context_runner = runner.clone();
        let d = theme::density(cx);
        let reduce = cx.reduce_motion();
        let hovered = self.hovered.contains(&session);
        let mut frames = Driver::new(reduce, cx);
        self.hover_glows.set(&session, if hovered { 1.0 } else { 0.0 }, frames.now(), reduce);
        self.select_glows.set(&session, if selected { 1.0 } else { 0.0 }, frames.now(), reduce);
        let (lift, glow, ring) = logic::levels(selected, hovered, focused, self.hover_glows.value(&session, &mut frames), self.select_glows.value(&session, &mut frames), reduce);
        frames.finish(window);
        let name = format!("{} {project} {wish}", tr(cx, T, status.label()));
        let hover_session = session.clone();
        let bounds_session = session.clone();
        let bounds = self.bounds.clone();
        let meta = logic::row_meta(run);
        let h = row_height(d);
        let narrow = Breakpoint::of(f32::from(window.viewport_size().width)) == Breakpoint::Narrow;
        let mark_label = work::action_label(work::ReadAction::MarkRead, lang);
        let mark = move |_: &ClickEvent, _: &mut Window, cx: &mut App| { cx.stop_propagation(); work::mark_read(&mark_state, &mark_session, cx); };
        let mark_button = if narrow {
            IconButton::new("run-mark-read", IconName::Check, mark_label, &t).variant(ButtonVariant::Ghost).on_click(mark).into_any_element()
        } else {
            Button::new("run-mark-read", mark_label, &t).variant(ButtonVariant::Ghost).on_click(mark).into_any_element()
        };
        let usage_label = tr(cx, T, "Usage");
        let usage = move |_: &ClickEvent, _: &mut Window, cx: &mut App| { cx.stop_propagation(); usage_state.update(cx, |state, cx| state.show_usage_for(Some(usage_wish.clone()), cx)); };
        let usage_button = if narrow {
            IconButton::new("wish-usage", IconName::ChartPie, usage_label, &t).variant(ButtonVariant::Ghost).on_click(usage).into_any_element()
        } else {
            Button::new("wish-usage", usage_label, &t).variant(ButtonVariant::Ghost).on_click(usage).into_any_element()
        };

        Some(
            div().id(session).role(Role::ListItem).aria_label(name).test_support()
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, window, cx| view.select(index, window, cx)))
                .capture_any_mouse_down(cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if event.button == MouseButton::Right {
                        view.select(index, window, cx);
                        window.prevent_default();
                    }
                }))
                .on_click(cx.listener(move |view, _, _, cx| view.state.update(cx, |state, cx| state.open_run(index, cx))))
                .h(h)
                .py(theme::space(d, Step::Xs))
                .px(theme::space(d, Step::Xs))
                .cursor_pointer()
                .child(
                    div().id("wish-context").size_full()
                        .context_menu(move |menu, _, cx| {
                            let menu = keys::context_menu(menu, context_target.clone(), context_state.clone(), context_runner.clone(), cx);
                            keys::append_read_actions(menu, context_session.clone(), context_state.clone(), cx)
                        })
                        .child(
                            ornament::raised_card(&t, lift, glow)
                                .id(("wish-row", index))
                                .test_support()
                                .flex().items_center()
                                .relative().top(-theme::space(d, Step::Xs) * (lift * 0.5)).w_full().h(h - theme::space(d, Step::Xs) * 2.0)
                                .text_color(t.text)
                                .shadow({ let mut shadows = ornament::raised_card_shadows(&t, lift, glow); if ring { shadows.extend(theme::focus_ring(&t)); } shadows })
                                .px(theme::space(d, Step::Md)).gap(theme::space(d, Step::Sm))
                                .on_prepaint(move |rect, _, _| { bounds.borrow_mut().insert(bounds_session.clone(), rect); })
                                .on_hover(cx.listener(move |list, inside: &bool, _, cx| { if *inside { list.hovered.insert(hover_session.clone()); } else { list.hovered.remove(&hover_session); } cx.notify(); }))
                                .when(unread, |this| this.child(div().id("unread-dot").size(theme::space(d, Step::Sm)).rounded_full().bg(t.gold)))
                                .child(ornament::glyph(glyph_state(status, verified_end), f32::from(theme::font(d, TypeSize::Heading)), t.outcome(status, verified_end), 0.0))
                                .child(cell(column_width(d, 3.0)).when_some(ornament::progress_ring(&t, verified, total, f32::from(theme::space(d, Step::Xl))), |this, ring| {
                                    let count: SharedString = progress_label(verified, total).into();
                                    this.child(
                                        h_flex().flex_none().gap(theme::space(d, Step::Xs))
                                            .child(div().id(("wish-progress-ring", index)).child(ring).test_support())
                                            .child(
                                                div().id(("wish-progress-count", index))
                                                    .text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted)
                                                    .font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
                                                    .role(Role::Label).aria_label(count.clone())
                                                    .child(count.clone().test_text(count))
                                                    .test_support(),
                                            ),
                                    )
                                }))
                                .child(
                                    cell(column_width(d, 4.0))
                                        .id(("wish-project", index)).overflow_hidden()
                                        .child(ListItem::new(("wish-project-open", index), project, &t)
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                cx.stop_propagation();
                                                view.state.update(cx, |state, cx| state.open_run(index, cx));
                                            })))
                                        .tooltip(move |window, cx| {
                                            tooltip("wish-place-tip", place.clone(), None, window, cx)
                                        }),
                                )
                                .child(
                                    v_flex().flex_1().min_w_0().gap(theme::space(d, Step::Xs))
                                        .child(h_flex().min_w_0().items_start().gap(theme::space(d, Step::Xs))
                                            .child(div().id(("wish-text", index)).flex_1().min_w_0().whitespace_normal().line_clamp(2).text_ellipsis().text_size(theme::font(d, TypeSize::Body)).line_height(text_line_height(d, TypeSize::Body)).text_color(t.text).child(wish_title(wish, text_line_height(d, TypeSize::Body)))
                                                .tooltip(move |window, cx| tooltip("wish-title-tip", full_wish.clone(), None, window, cx)))
                                            .when_some(warning, |this, warning| this.child(div().id(("wish-warning", index)).flex_none().text_color(t.review)
                                                .child(Icon::new(("wish-warning-icon", index), IconName::TriangleAlert, &t).size(Step::Md).color(IconColor::Warning))
                                                .tooltip(move |window, cx| tooltip("wish-warning-tip", warning.clone(), None, window, cx)))))
                                        .child(div().w_full().truncate().text_size(theme::font(d, TypeSize::Caption)).line_height(text_line_height(d, TypeSize::Caption)).text_color(t.muted).child(meta.clone().test_text(meta))),
                                )
                                .child(
                                    cell(column_width(d, 2.25))
                                        .text_right()
                                        .text_size(theme::font(d, TypeSize::Body))
                                        .text_color(t.muted)
                                        .child(cost_label(cost)),
                                )
                                .child(
                                    cell(column_width(d, 3.25))
                                        .text_right()
                                        .text_size(theme::font(d, TypeSize::Caption))
                                        .text_color(t.muted)
                                        .truncate()
                                        .child(started.clone()),
                                )
                                .when(unread, |this| this.child(mark_button))
                                .child(usage_button)
                                .child(
                                    cell(theme::TARGET_MIN).child(
                                        div().id(("wish-menu", index)).test_support()
                                            .child(IconButton::new("wish-menu-trigger", IconName::Ellipsis, tr(cx, T, "More actions"), &t)
                                                .variant(ButtonVariant::Ghost)
                                                .on_click(cx.listener(move |view, _, window, cx| {
                                                    cx.stop_propagation();
                                                    view.select(index, window, cx);
                                                    view.open_cursor_menu(window, cx);
                                                }))),
                                    ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}
