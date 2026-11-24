use super::*;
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
            scroll: VirtualListHandle::uniform(0, 0.),
            filter: Filter::from_key(settings::view_memory(cx, "checklist").filter.as_deref()),
            expansion: Expansion::default(),
            rows: Rc::default(),
            tally: Tally::default(),
            goals_done: 0,
            goals_total: 0,
            live: false,
            cursor: None,
            follow: true,
            rebuild: Some(Rebuild::Data),
            session: None,
            selection: Selection::None,
            rows_area: Rc::new(Cell::new((0.0, 0.0))),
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
            in_use: HashSet::new(),
        };
        this.apply_scene(cx);
        this
    }

    fn request(&mut self, rebuild: Rebuild) {
        self.rebuild = self.rebuild.max(Some(rebuild));
    }

    pub(super) fn scroll_pos(&self) -> f32 {
        self.scroll.offset()
    }

    fn set_scroll(&self, position: f32) {
        let position = position.max(0.0);
        self.scroll.set_offset(position);
        self.painted_scroll.set(self.scroll.offset());
    }

    pub(super) fn target_visible(&self, scroll: f32) -> Option<bool> {
        let index = follow_target(&self.rows)?;
        let rows_height = self.rows_area.get().1;
        Some(is_visible(row_top(&self.rows, index), self.rows[index].height(), scroll, rows_height))
    }

    /// Brings the data, the rows and the scroll position up to date before drawing.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

        if self.rows_area.get() != self.measured || self.measured_density != Some(theme::density(cx)) {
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
            self.scroll = VirtualListHandle::uniform(0, 0.);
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
        self.measured = self.rows_area.get();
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

        let rows_height = self.measured.1;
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
        self.scroll = VirtualListHandle::variable(rows.iter().map(Row::height).collect());
        self.rows = Rc::new(rows);

        if rows_height > 0.0 {
            let content = content_height(&self.rows);
            match rebuild {
                Rebuild::Reveal => {
                    if let Some(index) = self.rows.iter().position(|r| r.selected) {
                        let (top, height) = (row_top(&self.rows, index), self.rows[index].height());
                        if !is_visible(top, height, scroll, rows_height) {
                            scroll = centered_scroll(top, height, rows_height, content);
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
                            if rebuild == Rebuild::Viewport && is_visible(top, height, 0.0, rows_height) {
                                scroll = 0.0;
                            } else if !is_visible(top, height, scroll, rows_height) {
                                scroll = centered_scroll(top, height, rows_height, content);
                            }
                        }
                    }
                }
            }
        }
        self.set_scroll(scroll);
    }

    pub(super) fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if self.filter != filter {
            self.filter = filter;
            settings::remember_view("checklist", |v| v.filter = Some(filter.to_key().to_owned()), cx);
            self.follow = true;
            self.set_scroll(0.0);
            self.request(Rebuild::Fresh);
            cx.notify();
        }
    }

    pub(super) fn set_open(&mut self, key: RowKey, open: bool, cx: &mut Context<Self>) {
        self.expansion.set(key, open);
        self.request(Rebuild::Manual);
        cx.notify();
    }

    pub(super) fn activate(&mut self, key: RowKey, cx: &mut Context<Self>) {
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

    pub(super) fn jump_to_active(&mut self, cx: &mut Context<Self>) {
        self.follow = true;
        self.request(Rebuild::Data);
        cx.notify();
    }

    pub(super) fn cursor_index(&self) -> Option<usize> {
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
        let rows_height = self.rows_area.get().1;
        let (top, height) = (row_top(&self.rows, index), self.rows[index].height());
        let scroll = nearest_scroll(top, height, self.scroll_pos(), rows_height).max(0.0);
        self.set_scroll(scroll);
        if let Some(visible) = self.target_visible(scroll) {
            self.follow = visible;
        }
        cx.notify();
    }

    pub(super) fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift {
            return;
        }
        let Some(current) = self.cursor_index() else { return };
        let row_count = self.rows.len();
        let page = |this: &Self, down: bool| {
            let rows_height = this.rows_area.get().1;
            let mut index = current;
            let mut travelled = 0.0;
            while travelled + this.rows[index].height() < rows_height {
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

    pub(super) fn open_cursor_menu(&mut self, _: &OpenChecklistMenu, window: &mut Window, cx: &mut Context<Self>) {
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

}

fn measure(rows: &mut [Row], list_width: f32, density: theme::Density, window: &Window) {
    let system = window.text_system().clone();
    let base = window.text_style().font();
    let wrapper = |size: TypeSize, weight: FontWeight| {
        system.line_wrapper(Font { weight, ..base.clone() }, theme::font(density, size))
    };
    let mut goal = wrapper(TypeSize::Body, FontWeight::SEMIBOLD);
    let mut module = wrapper(TypeSize::Label, FontWeight::MEDIUM);
    let mut unit = wrapper(TypeSize::Caption, FontWeight::NORMAL);
    for row in rows.iter_mut() {
        let width = px(row.key.title_width(list_width));
        let fragments = [LineFragment::text(&row.title)];
        let adjust = IndentAdjustment::default();
        let lines = 1 + match row.key {
            RowKey::Goal(_) => goal.wrap_line(&fragments, width, adjust).count(),
            RowKey::Module { .. } => module.wrap_line(&fragments, width, adjust).count(),
            RowKey::Unit { .. } => unit.wrap_line(&fragments, width, adjust).count(),
            RowKey::Section => 0,
        };
        row.lines = lines.min(MAX_TITLE_LINES);
        row.clipped = lines > MAX_TITLE_LINES;
    }
}
