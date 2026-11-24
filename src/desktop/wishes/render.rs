use super::*;
use crate::desktop::ux::ReadFilter;

/// The filter bar spans five of the eight columns and the search the other three.
const FILTER_SPAN: u8 = 5;

impl WishesView {
    fn filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        h_flex().gap(theme::space(theme::density(cx), Step::Xs))
            .children(Filter::ALL.into_iter().zip(self.counts).enumerate().map(|(i, (filter, count))| {
                Button::new(("wish-filter", i), format!("{} {count}", tr(cx, T, filter.label())), &t)
                    .variant(ButtonVariant::Ghost).selected(filter == self.filter)
                    .on_click(cx.listener(move |view, _, window, cx| view.set_filter(filter, window, cx)))
            }))
    }
    fn read_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = settings::Store::current(cx).ux.read_filter;
        let state = self.state.clone();
        let t = cx.tokens();
        h_flex().id("wishes-read-filter").gap(theme::space(theme::density(cx), Step::Xs))
            .children([(ReadFilter::All, "All"), (ReadFilter::Unread, "Unread"), (ReadFilter::Archived, "Archived")].into_iter().enumerate().map(|(i, (filter, label))| {
                let state = state.clone();
                Button::new(("wishes-read-tab", i), tr(cx, T, label), &t).variant(ButtonVariant::Ghost).selected(current == filter)
                    .on_click(move |_, _, cx| work::set_read_filter(&state, filter, cx))
            }))
    }
    fn read_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || event.keystroke.modifiers != Modifiers::default() { return; }
        let Some(index) = self.selected(cx) else { return };
        let run = &self.state.read(cx).runs[index];
        let session = run.session.clone();
        let actions = work::read_actions(run, &settings::Store::current(cx).ux);
        let action = match event.keystroke.key.as_str() { "r" => actions[0], "e" => actions[1], _ => return };
        work::apply_read_action(&self.state, &session, action, cx);
        cx.stop_propagation();
    }
    fn nothing_yet(&self, cx: &mut Context<Self>) -> EmptyState {
        let blocker = wish_blocker(&self.state.read(cx).checks).map(|check| SharedString::from(format!("{}: {}", check.name, check.detail)));
        let state = self.state.clone();
        let button = Button::new("wishes-empty-make-wish", tr(cx, T, "Make a wish"), &cx.tokens()).gold_leaf()
            .leading_icon(IconName::Plus).disabled(blocker.is_some())
            .on_click(move |_, _, cx| state.update(cx, |state, cx| state.set_composing(true, cx)));
        let action = v_flex().items_center().gap(theme::space(theme::density(cx), Step::Sm)).child(button)
            .when_some(blocker, |this, reason| this.child(div().text_color(cx.tokens().review).child(reason))).into_any_element();
        empty_state(IconName::Inbox, "No wishes yet", tr(cx, T, "Every wish you make appears here with its status, progress and cost."), Some(action), T, cx)
    }
    fn nothing_matches(&self, cx: &mut Context<Self>) -> EmptyState {
        if self.terms.is_empty() {
            let action = Button::new("wishes-show-all", tr(cx, T, "Show all"), &cx.tokens())
                .on_click(cx.listener(|view, _, window, cx| {
                    work::set_read_filter(&view.state, ReadFilter::All, cx);
                    view.set_filter(Filter::All, window, cx); view.apply(true, window, cx); view.focus_list(window, cx);
                })).into_any_element();
            let title = if settings::Store::current(cx).ux.read_filter == ReadFilter::All { self.filter.empty_title() } else { "No matching wishes" };
            empty_state(IconName::Inbox, title, tr(cx, T, "Wishes that match this filter will appear here."), Some(action), T, cx)
        } else {
            let action = Button::new("wishes-clear-search", tr(cx, T, "Clear search"), &cx.tokens())
                .on_click(cx.listener(|view, _, window, cx| view.clear_search(window, cx))).into_any_element();
            empty_state(IconName::Search, "No matching wishes", tr(cx, T, "Search looks in the wish text and the project name."), Some(action), T, cx)
        }
    }

    fn retry_note(&self, message: SharedString, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.clone();
        h_flex().w_full().items_center().gap(theme::space(theme::density(cx), Step::Sm))
            .child(ornament::stale_note(&cx.tokens(), message))
            .child(Button::new("wishes-retry", tr(cx, T, "Try again"), &cx.tokens()).variant(ButtonVariant::Ghost)
                .on_click(move |_, _, cx| state.update(cx, |state, cx| state.retry(FeedKind::Runs, cx))))
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> VirtualList {
        let range = self.list.visible_range(self.list.offset(), f32::from(window.viewport_size().height), 1);
        let owner = cx.entity();
        let mut visible = HashSet::new();
        let views: HashMap<_, _> = range.map(|index| {
            let row = self.rows[index].clone();
            let key = self.row_keys[index].clone();
            visible.insert(key.clone());
            let view = self.row_views.entry(key).or_insert_with(|| cx.new(|cx| WishRow {
                owner: owner.downgrade(), row: row.clone(),
                _subscription: cx.observe(&owner, |_, _, cx| cx.notify()),
            }));
            if view.read(cx).row != row { view.update(cx, |view, cx| { view.row = row; cx.notify(); }); }
            (index, view.clone())
        }).collect();
        self.row_views.retain(|key, _| visible.contains(key));
        VirtualList::new("wishes-rows", self.list.clone(), &cx.tokens(), move |index| {
            views.get(&index).map(|view| view.clone().into_any_element()).unwrap_or_else(|| div().into_any_element())
        })
    }

    fn list_panel_state(&mut self, panel: &PanelState, window: &mut Window, cx: &mut Context<Self>) -> crate::desktop::components::panel::PanelState {
        let fault = faults::active("wishes.list", cx);
        if let Some(Fault::Slow { ms }) = &fault {
            if !self.slow.is_some_and(|(delay, _, _)| delay == *ms) {
                self.slow_generation = self.slow_generation.wrapping_add(1);
                let generation = self.slow_generation;
                self.slow = Some((*ms, generation, *ms == 0));
                if *ms > 0 {
                    let delay = std::time::Duration::from_millis(*ms);
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        let _ = this.update_in(cx, |this, _, cx| {
                            if let Some((_, current, elapsed)) = this.slow.as_mut() {
                                if *current == generation { *elapsed = true; cx.notify(); }
                            }
                        });
                    }).detach();
                }
            }
        } else { self.slow = None; }
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis().min(i64::MAX as u128) as i64;
        self.panel_guard.state(panel, fault.as_ref(), self.slow.is_some_and(|(_, _, elapsed)| elapsed), now_ms)
    }
}

impl Render for WishesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let placeholder = tr(cx, T, "Search wishes and projects");
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.search.update(cx, |search, cx| search.set_placeholder(placeholder, window, cx));
        }
        let state = self.state.read(cx);
        let no_runs = state.runs.is_empty();
        let panel = panel_state(&state.feeds.runs, no_runs);
        let list_panel_state = self.list_panel_state(&panel, window, cx);
        let view = logic::screen_state(&panel);
        let no_rows = self.groups.is_empty();
        let viewport = self.viewport.clone();
        let focus_pending = self.focus_pending.clone();
        let focus = self.focus.clone();
        let painted_scroll = self.painted_scroll.clone();
        let bounds = self.bounds.clone();
        let offset = self.list.offset();
        let measured = viewport.get().size.height;
        let view_id = cx.entity_id();
        if self.restore.done() && (offset - self.last_scroll).abs() > 1.0 {
            self.last_scroll = offset;
            settings::remember_view("wishes", |v| v.scroll = logic::scroll(offset), cx);
        }
        let on_grid = crate::desktop::layout::Breakpoint::of(f32::from(window.viewport_size().width)) >= crate::desktop::layout::Breakpoint::Compact;
        let body = v_flex().w_full().max_w(theme::READ_WIDTH * 2.0).flex_1().min_h_0().gap(theme::space(d, Step::Md))
            .when(view == logic::ScreenState::Loading, |this| this.child(empty_state(IconName::Inbox, "Loading wishes", "", None, T, cx)))
            .when(matches!(view, logic::ScreenState::Failed | logic::ScreenState::Stale), |this| {
                let message = match &panel { PanelState::Failed(message) | PanelState::Stale(message) => message.clone(), _ => unreachable!() };
                this.child(self.retry_note(message, cx))
            })
            .when(matches!(view, logic::ScreenState::Empty | logic::ScreenState::Ready | logic::ScreenState::Stale), |this| {
                this.when(no_runs, |this| this.child(self.nothing_yet(cx)))
                    .when(!no_runs, |this| this
                        .child({
                            let search = div().capture_action(cx.listener(|view, _: &MoveDown, window, cx| { view.focus_list(window, cx); cx.stop_propagation(); }))
                                .child(TextField::new("wishes-search", &self.search, &t));
                            if on_grid {
                                crate::desktop::layout::grid::eight_row("wishes-grid", d).flex_none()
                                    .child(crate::desktop::layout::grid::span(0, FILTER_SPAN, self.filter_bar(cx)))
                                    .child(crate::desktop::layout::grid::span(1, crate::desktop::layout::grid::SECESSION_COLUMNS - FILTER_SPAN, search.w_full()))
                                    .into_any_element()
                            } else {
                                h_flex().flex_none().justify_between().gap(theme::space(d, Step::Md))
                                    .child(self.filter_bar(cx))
                                    .child(search.w(column_width(d, 9.0)).flex_shrink(1.))
                                    .into_any_element()
                            }
                        })
                        .child(self.read_filter_bar(cx))
                        .when(no_rows, |this| this.child(self.nothing_matches(cx)))
                        .when(!no_rows, |this| this.child(div().key_context("WishList").track_focus(&self.focus)
                            .on_action(cx.listener(|view, _: &component_keys::MoveUp, window, cx| view.move_selection(-1, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::MoveDown, window, cx| view.move_selection(1, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::First, window, cx| view.move_selection(isize::MIN, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::Last, window, cx| view.move_selection(isize::MAX, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::PageUp, window, cx| view.move_selection(-(PAGE_ROWS as isize), window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::PageDown, window, cx| view.move_selection(PAGE_ROWS as isize, window, cx)))
                            .on_action(cx.listener(|view, _: &component_keys::Confirm, window, cx| view.confirm(window, cx)))
                            .on_action(cx.listener(|view, _: &keys::ContextMenu, window, cx| view.open_cursor_menu(window, cx)))
                            .on_key_down(cx.listener(Self::read_key))
                            .on_action(|_: &component_keys::Cancel, _, cx| cx.stop_propagation())
                            .grid().grid_cols(1).grid_rows(1)
                            .flex_1().min_h_0().min_w_0().w_full().overflow_hidden()
                            .on_prepaint(move |rect, window, cx| {
                                if rect.size.height != measured { window.on_next_frame(move |_, cx| cx.notify(view_id)); }
                                viewport.set(rect); bounds.borrow_mut().clear(); painted_scroll.set(offset);
                                if focus_pending.replace(false) { focus.focus(window, cx); }
                            })
                            .child(self.render_list(window, cx).whole_rows(measured)))))
            });
        let make_state = self.state.clone();
        let read_state = self.state.clone();
        let blocked = wish_blocker(&self.state.read(cx).checks).is_some();
        v_flex().key_context("WishesScreen").on_action(cx.listener(Self::focus_search))
            .size_full().min_h_0().pt(theme::space(d, Step::Lg)).px(theme::space(d, Step::Xl)).gap(theme::space(d, Step::Lg))
            .child(h_flex().flex_wrap().gap(theme::space(d, Step::Sm)).justify_between().flex_none()
                .child(ornament::page_title(&t, tr(cx, T, "Wishes")).id("wishes-page-title"))
                .child(h_flex().gap(theme::space(d, Step::Xs))
                    .child(div().id("action:wishes.make-wish").test_support().child(
                        Button::new("wishes-make-wish", tr(cx, T, "Make a wish"), &t).variant(ButtonVariant::Secondary).disabled(blocked)
                            .on_click(move |_, _, cx| make_state.update(cx, |state, cx| state.set_composing(true, cx)))))
                    .child(div().id("action:wishes.mark-all-read").test_support().child(
                        Button::new("wishes-mark-all-read", tr(cx, T, "Mark all read"), &t).variant(ButtonVariant::Ghost)
                            .on_click(move |_, _, cx| work::mark_all_read(&read_state, cx))))))
            .child(div().id("wishes.list").test_support().flex().flex_col().flex_1().min_h_0().w_full().overflow_hidden().child(
                Panel::new("wishes.list", &list_panel_state)
                    .retry(cx.listener(|view, _, _, cx| {
                        view.panel_guard.retry();
                        view.slow = None;
                        view.state.update(cx, |state, cx| state.retry(FeedKind::Runs, cx));
                        cx.notify();
                    }))
                    .content(move |_, _| body.into_any_element())))
    }
}
