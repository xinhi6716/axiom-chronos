use super::*;
const ACCENT_INSET: f32 = 3.0;
const ACCENT_STROKE: f32 = 2.5;
const COMPLETED_ROW_OPACITY: f32 = 0.75;
const PROGRESS_CORNER_RADIUS: f32 = 1.5;
const PROGRESS_TRACK_HEIGHT: f32 = 5.0;
const JUMP_BOTTOM: f32 = 10.0;
const SCENE_STEP_MS: u64 = 1500;
impl Todo {
    pub fn new(state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.bind_keys([
            KeyBinding::new("shift-f10", OpenChecklistMenu, Some(CHECKLIST_CONTEXT)),
            KeyBinding::new("menu", OpenChecklistMenu, Some(CHECKLIST_CONTEXT)),
        ]);
        cx.observe(&state, |this, _, cx| {
            this.request(Rebuild::Data);
            cx.notify();
        })
        .detach();
        let mut this = Self {
            state,
            focus: cx.focus_handle().tab_stop(true),
            scroll: VirtualListScrollHandle::new(),
            filter: Filter::from_key(settings::view_memory(cx, "checklist").filter.as_deref()),
            expansion: Expansion::default(),
            rows: Rc::default(),
            sizes: Rc::default(),
            tally: Tally::default(),
            goals_done: 0,
            goals_total: 0,
            live: false,
            cursor: None,
            follow: true,
            rebuild: Some(Rebuild::Data),
            session: None,
            selection: Selection::None,
            viewport: Rc::new(Cell::new((0.0, 0.0))),
            list_bounds: Rc::new(Cell::new(Bounds::default())),
            row_bounds: Rc::default(),
            measured: (0.0, 0.0),
            measured_density: None,
            painted_scroll: Rc::new(Cell::new(0.0)),
            forced_width: None,
            figures: [Tween::rest(0.0, Pace::Change, Curve::EaseOut); 5],
            arrivals: vec![],
            glows: motion::Glows::new(Pace::Glow),
            glow_levels: HashMap::new(),
        };
        this.apply_scene(cx);
        this
    }

    fn request(&mut self, rebuild: Rebuild) {
        self.rebuild = self.rebuild.max(Some(rebuild));
    }

    fn scroll_pos(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    fn set_scroll(&self, position: f32) {
        let position = position.max(0.0);
        self.scroll.set_offset(point(Pixels::ZERO, px(-position))); 
        self.painted_scroll.set(position.max(0.0));
    }

    fn target_visible(&self, scroll: f32) -> Option<bool> {
        let index = follow_target(&self.rows)?;
        let viewport = self.viewport.get().1;
        Some(is_visible(row_top(&self.rows, index), self.rows[index].height(), scroll, viewport))
    }

    /// Brings the data, the rows and the scroll position up to date before drawing.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scroll = self.scroll_pos();
        if (scroll - self.painted_scroll.get()).abs() > 0.5 {
            self.painted_scroll.set(scroll);
            if let Some(visible) = self.target_visible(scroll) {
                self.follow = visible;
            }
        }

        let state = self.state.read(cx);
        let session = state.run().map(|r| r.session.clone());
        let selection = state.selection.clone();
        let live = state.run().is_some_and(Run::is_live) && !state.reduce_motion;
        if session != self.session {
            self.session = session;
            self.expansion = Expansion::default();
            self.cursor = None;
            self.follow = true;
            self.set_scroll(0.0);
            self.request(Rebuild::Fresh);
        }
        if selection != self.selection {
            if let Some(run) = self.state.read(cx).run() {
                expand_for(run, &mut self.expansion, &selection);
            }
            self.selection = selection;
            self.request(Rebuild::Reveal);
        }
        self.live = live;

        if self.viewport.get() != self.measured || self.measured_density != Some(theme::density(cx)) {
            self.request(Rebuild::Viewport);
        }
        if self.rebuild.is_none() {
            let state = self.state.read(cx);
            let changed = state.run().is_some_and(|run| self.rows.iter().any(|row| {
                let RowKey::Unit { unit, .. } = row.key else { return false };
                let Some(unit) = run.units.get(unit) else { return false };
                let plain = work::plain(cx, &unit.title);
                plain.shown != row.title || plain.original != row.original
            }));
            if changed {
                self.request(Rebuild::Viewport);
            }
        }
        if let Some(rebuild) = self.rebuild.take() {
            self.rebuild_rows(rebuild, window, cx);
        }
    }

    fn rebuild_rows(&mut self, rebuild: Rebuild, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let Some(run) = state.run() else {
            self.rows = Rc::default();
            self.sizes = Rc::default();
            self.tally = Tally::default();
            self.goals_total = 0;
            self.goals_done = 0;
            return;
        };
        let mut rows = build_rows(run, &self.expansion, self.filter, &state.selection);
        for row in &mut rows {
            if matches!(row.key, RowKey::Unit { .. }) {
                let plain = work::plain(cx, &row.title);
                row.title = plain.shown;
                row.original = plain.original;
            }
        }
        self.measured = self.viewport.get();
        let width = if self.measured.0 > 0.0 { self.measured.0 } else { FALLBACK_WIDTH };
        let density = theme::density(cx);
        self.measured_density = Some(density);
        measure(&mut rows, width, density, window);
        self.tally = Tally::of_run(run);
        let tallies = module_tallies(run);
        self.goals_total = run.goals.len();
        self.goals_done = run
            .goals
            .iter()
            .filter(|g| goal_summary(g, &tallies).1 == Progress::Done)
            .count();
        let (now, reduce) = (motion::now(cx), state.reduce_motion);
        let fresh = rebuild == Rebuild::Fresh || self.rows.is_empty();
        for (tween, value) in self.figures.iter_mut().zip(figures_of(self.tally)) {
            if fresh {
                tween.jump(value);
            } else {
                tween.set(value, now, reduce);
            }
        }
        if !fresh && !reduce {
            let before: HashSet<RowKey> = self.rows.iter().map(|r| r.key).collect();
            self.arrivals.retain(|(_, at)| now.saturating_duration_since(*at) < Pace::Row.duration());
            self.arrivals.extend(rows.iter().map(|r| r.key).filter(|key| *key != RowKey::Section && !before.contains(key)).map(|key| (key, now)));
        } else {
            self.arrivals.clear();
        }

        let viewport = self.measured.1;
        let mut scroll = self.scroll_pos();
        if matches!(rebuild, Rebuild::Data | Rebuild::Manual | Rebuild::Viewport) {
            scroll = anchored_scroll(&self.rows, &rows, scroll);
        }
        if let Some(key) = self.cursor {
            if !rows.iter().any(|r| r.key == key) {
                let was = self.rows.iter().position(|r| r.key == key).unwrap_or(0);
                self.cursor = rows.get(was.min(rows.len().saturating_sub(1))).map(|r| r.key);
            }
        }
        self.sizes = Rc::new(rows.iter().map(|r| size(Pixels::ZERO, px(r.height()))).collect());
        self.rows = Rc::new(rows);

        if viewport > 0.0 {
            let content = content_height(&self.rows);
            match rebuild {
                Rebuild::Reveal => {
                    if let Some(index) = self.rows.iter().position(|r| r.selected) {
                        let (top, height) = (row_top(&self.rows, index), self.rows[index].height());
                        if !is_visible(top, height, scroll, viewport) {
                            scroll = centered_scroll(top, height, viewport, content);
                        }
                        if let Some(visible) = self.target_visible(scroll) {
                            self.follow = visible;
                        }
                    }
                }
                Rebuild::Manual => {
                    if let Some(visible) = self.target_visible(scroll) {
                        self.follow = visible;
                    }
                }
                Rebuild::Data | Rebuild::Viewport | Rebuild::Fresh => {
                    if self.follow {
                        if let Some(index) = follow_target(&self.rows) {
                            let (top, height) = (row_top(&self.rows, index), self.rows[index].height());
                            if rebuild == Rebuild::Viewport && is_visible(top, height, 0.0, viewport) {
                                scroll = 0.0;
                            } else if !is_visible(top, height, scroll, viewport) {
                                scroll = centered_scroll(top, height, viewport, content);
                            }
                        }
                    }
                }
            }
        }
        self.set_scroll(scroll);
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if self.filter != filter {
            self.filter = filter;
            settings::remember_view("checklist", |v| v.filter = Some(filter.to_key().to_owned()), cx);
            self.follow = true;
            self.set_scroll(0.0);
            self.request(Rebuild::Fresh);
            cx.notify();
        }
    }

    fn set_open(&mut self, key: RowKey, open: bool, cx: &mut Context<Self>) {
        self.expansion.set(key, open);
        self.request(Rebuild::Manual);
        cx.notify();
    }

    fn activate(&mut self, key: RowKey, cx: &mut Context<Self>) {
        self.cursor = Some(key);
        if let RowKey::Goal(_) = key {
            self.expansion.set(key, true);
            self.request(Rebuild::Manual);
        }
        let selection = match self.state.read(cx).run() {
            Some(run) => selection_of(run, key),
            None => return,
        };
        self.state.update(cx, |state, cx| state.select(selection, cx));
        cx.notify();
    }

    fn jump_to_active(&mut self, cx: &mut Context<Self>) {
        self.follow = true;
        self.request(Rebuild::Data);
        cx.notify();
    }

    fn cursor_index(&self) -> Option<usize> {
        let by_key = self.cursor.and_then(|key| self.rows.iter().position(|r| r.key == key));
        by_key
            .or_else(|| self.rows.iter().position(|r| r.selected))
            .or_else(|| self.rows.iter().position(|r| r.key != RowKey::Section))
    }

    fn step_cursor(&self, from: usize, down: bool) -> Option<usize> {
        let mut index = from;
        loop {
            index = if down { index.checked_add(1).filter(|&i| i < self.rows.len())? } else { index.checked_sub(1)? };
            if self.rows[index].key != RowKey::Section {
                return Some(index);
            }
        }
    }

    fn move_cursor(&mut self, index: usize, cx: &mut Context<Self>) {
        self.cursor = Some(self.rows[index].key);
        let viewport = self.viewport.get().1;
        let (top, height) = (row_top(&self.rows, index), self.rows[index].height());
        let scroll = nearest_scroll(top, height, self.scroll_pos(), viewport).max(0.0);
        self.set_scroll(scroll);
        if let Some(visible) = self.target_visible(scroll) {
            self.follow = visible;
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift {
            return;
        }
        let Some(current) = self.cursor_index() else { return };
        let row_count = self.rows.len();
        let page = |this: &Self, down: bool| {
            let viewport = this.viewport.get().1;
            let mut index = current;
            let mut travelled = 0.0;
            while travelled + this.rows[index].height() < viewport {
                travelled += this.rows[index].height();
                match this.step_cursor(index, down) {
                    Some(next) => index = next,
                    None => break,
                }
            }
            index
        };
        match event.keystroke.key.as_str() {
            "up" | "down" => {
                let down = event.keystroke.key == "down";
                let start = self.cursor.is_some() || self.rows[current].selected;
                let target = if start { self.step_cursor(current, down) } else { Some(current) };
                if let Some(index) = target {
                    self.move_cursor(index, cx);
                }
            }
            "pageup" => self.move_cursor(page(self, false), cx),
            "pagedown" => self.move_cursor(page(self, true), cx),
            "home" => {
                if let Some(index) = self.rows.iter().position(|r| r.key != RowKey::Section) {
                    self.move_cursor(index, cx);
                }
            }
            "end" => {
                if let Some(index) = (0..row_count).rev().find(|&i| self.rows[i].key != RowKey::Section) {
                    self.move_cursor(index, cx);
                }
            }
            "left" => {
                let row = &self.rows[current];
                let key = row.key;
                if row.open == Some(true) {
                    self.cursor = Some(key);
                    self.set_open(key, false, cx);
                } else if let Some(parent) = key.parent() {
                    if let Some(index) = self.rows.iter().position(|r| r.key == parent) {
                        self.move_cursor(index, cx);
                    }
                }
            }
            "right" => {
                let row = &self.rows[current];
                let key = row.key;
                match row.open {
                    Some(false) => {
                        self.cursor = Some(key);
                        self.set_open(key, true, cx);
                    }
                    Some(true) => {
                        if let Some(index) = self.step_cursor(current, true) {
                            self.move_cursor(index, cx);
                        }
                    }
                    None => {}
                }
            }
            "enter" | "space" => {
                let key = self.rows[current].key;
                self.activate(key, cx);
            }
            "escape" => {
                self.state.update(cx, |state, cx| state.select(Selection::None, cx));
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_cursor_menu(&mut self, _: &OpenChecklistMenu, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) { return; }
        let Some(index) = self.cursor_index() else { return };
        let key = self.rows[index].key;
        if self.state.read(cx).run().and_then(|run| menu_target(run, key)).is_none() { return; }
        cx.stop_propagation();
        if self.cursor_menu_position(key).is_some() {
            cx.defer_in(window, move |this, window, cx| this.dispatch_cursor_menu(key, window, cx));
        } else {
            self.move_cursor(index, cx);
            cx.on_next_frame(window, move |_, window, cx| {
                cx.on_next_frame(window, move |this, window, cx| this.dispatch_cursor_menu(key, window, cx));
            });
        }
    }

    fn cursor_menu_position(&self, key: RowKey) -> Option<Point<Pixels>> {
        if self.scroll_pos() != self.painted_scroll.get() { return None; }
        let bounds = self.row_bounds.borrow().get(&key).copied()?.intersect(&self.list_bounds.get());
        (bounds.size.width > Pixels::ZERO && bounds.size.height > Pixels::ZERO).then(|| menu_anchor(bounds))
    }

    fn dispatch_cursor_menu(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.cursor_index().is_none_or(|i| self.rows[i].key != key)
            || self.state.read(cx).run().and_then(|run| menu_target(run, key)).is_none() { return; }
        let Some(position) = self.cursor_menu_position(key) else { return };
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Right, position, click_count: 1, ..Default::default()
        }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Right, position, click_count: 1, ..Default::default()
        }), cx);
    }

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
                ListItem::new(key.id())
                    .selected(row.selected)
                    .w_full()
                    .h(px(height))
                    .px_0()
                    .py_0()
                    .rounded(theme::RADIUS)
                    .shadow({ let mut shadows = theme::selection_glow(&t, glow); if ring { shadows.extend(theme::focus_ring(&t)); } shadows })
                    .accessibility_label(format!("{}: {}", row.title, tr(cx, T, row.progress.label())))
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
                                    .child(state_mark(row.progress, tier.size, live, &t)),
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
                    .rounded_full()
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
                v_virtual_list(cx.entity(), "todo-rows", self.sizes.clone(), |this, range, window, cx| {
                    this.row_bounds.borrow_mut().clear();
                    range.map(|index| this.render_row(index, window, cx)).collect::<Vec<_>>()
                })
                .track_scroll(&self.scroll)
                .py(theme::space(d, Step::Xs)),
            )
            .vertical_scrollbar(&self.scroll)
            .when(show_jump, |this| {
                this.child(
                    h_flex().absolute().left_0().right_0().bottom(px(JUMP_BOTTOM)).justify_center().child(
                        Button::new("todo-jump", tr(cx, T, "Back to active work"), &t).variant(ButtonVariant::Secondary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.jump_to_active(cx))),
                    ),
                )
            })
            .on_prepaint(move |bounds, window, _| {
                list_bounds.set(bounds);
                painted.set(-f32::from(handle.offset().y));
                let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if viewport.get() != size {
                    viewport.set(size);
                    window.request_animation_frame();
                }
            })
    }

    fn apply_scene(&mut self, cx: &mut Context<Self>) {
        let Some(scene) = self.state.read(cx).scene.clone() else { return };
        for part in scene.split('+') {
            match part {
                "todo-sim" => {
                    let state = self.state.clone();
                    cx.spawn(async move |_, cx| {
                        loop {
                            cx.background_executor().timer(std::time::Duration::from_millis(SCENE_STEP_MS)).await;
                            let _ = state.update(cx, |s, cx| {
                                edit_run(s, |run| {
                                    if let Some(i) = run.units.iter().position(|u| u.state == UnitState::Running) {
                                        run.units[i].state = UnitState::Verified;
                                        if let Some(j) = (i + 1..run.units.len()).find(|&j| run.units[j].state == UnitState::Pending) {
                                            run.units[j].state = UnitState::Running;
                                        }
                                    }
                                });
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
                "todo-narrow" => self.forced_width = Some(260.0),
                "todo-filter-active" => self.filter = Filter::Active,
                "todo-filter-review" => self.filter = Filter::Review,
                "todo-filter-failed" => self.filter = Filter::Failed,
                "todo-planning" => self.state.update(cx, |state, _| edit_run(state, plan_scene)),
                "todo-goals-only" => self.state.update(cx, |state, _| edit_run(state, goals_only_scene)),
                "todo-unlinked" => self.state.update(cx, |state, _| edit_run(state, unlinked_scene)),
                "todo-big" => self.state.update(cx, |state, _| edit_run(state, big_scene)),
                "todo-finished" => self.state.update(cx, |state, _| state.current = Some(3)),
                "todo-select-unit" => self.state.update(cx, |state, _| {
                    state.selection = Selection::Unit(2);
                }),
                _ => {}
            }
        }
    }
}

impl Render for Todo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let t = cx.tokens();
        let d = theme::density(cx);
        let mut frames = Driver::new(self.state.read(cx).reduce_motion, cx);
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
                        self.glows.set(&key, glow_target(row.selected), frames.now(), state.reduce_motion);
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
