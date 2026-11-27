//! The Run screen layout: brief, header, stage rail, the three columns and the control bar.
use super::*;
use crate::desktop::model::PanelState;
use crate::desktop::data::FaultPanel;
use gpui_kit::base::TestSupportExt as _;

#[derive(Debug, PartialEq)]
pub(super) enum PanelView { Skeleton, Empty, Content, Error { message: SharedString, keep_content: bool } }

pub(super) fn panel_view(p: &PanelState) -> PanelView {
    match p {
        PanelState::Loading => PanelView::Skeleton,
        PanelState::Empty => PanelView::Empty,
        PanelState::Ready => PanelView::Content,
        PanelState::Failed(message) => PanelView::Error { message: message.clone(), keep_content: false },
        PanelState::Stale(message) => PanelView::Error { message: message.clone(), keep_content: true },
    }
}

use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::component::ElementExt as _;

pub(super) const CHECKLIST_WIDTH: f32 = 300.0;
pub(super) const CHECKLIST_RANGE: std::ops::Range<f32> = 240.0..480.0;
pub(super) const GRAPH_MIN: f32 = 320.0;
pub(super) const CONTENT_MIN_HEIGHT: f32 = 280.0;
pub(super) const DETAILS_WIDTH: f32 = 380.0;
pub(super) const DETAILS_RANGE: std::ops::Range<f32> = 300.0..560.0;

pub(super) fn restored_widths(saved: Option<settings::ColumnWidths>, available: f32) -> settings::ColumnWidths {
    saved.unwrap_or(settings::ColumnWidths { checklist: f32::from(CHECKLIST_WIDTH), details: f32::from(DETAILS_WIDTH) })
        .clamped(available, f32::from(CHECKLIST_RANGE.start)..f32::from(CHECKLIST_RANGE.end),
            f32::from(DETAILS_RANGE.start)..f32::from(DETAILS_RANGE.end), f32::from(GRAPH_MIN))
}

pub(super) fn step_widths(mut w: settings::ColumnWidths, key: &str, available: f32) -> Option<settings::ColumnWidths> {
    match key {
        "alt-left" => w.checklist -= 16.,
        "alt-right" => w.checklist += 16.,
        "alt-shift-left" => w.details += 16.,
        "alt-shift-right" => w.details -= 16.,
        "alt-0" => return Some(restored_widths(None, available)),
        _ => return None,
    }
    Some(restored_widths(Some(w), available))
}

fn split(available: f32, widths: settings::ColumnWidths) -> layout::split::Split {
    use layout::split::{Pane, Split};
    Split { id: "run.columns", panes: vec![
        Pane { min: f32::from(CHECKLIST_RANGE.start), max: f32::from(CHECKLIST_RANGE.end), default: widths.checklist, collapsible: false },
        Pane { min: f32::from(GRAPH_MIN), max: f32::MAX, default: (available - widths.checklist - widths.details).max(f32::from(GRAPH_MIN)), collapsible: false },
        Pane { min: f32::from(DETAILS_RANGE.start), max: f32::from(DETAILS_RANGE.end), default: widths.details, collapsible: false },
    ] }
}
impl RunView {
    fn remember_widths(&mut self, widths: settings::ColumnWidths, cx: &mut Context<Self>) {
        self.column_widths = Some(widths);
        let result = layout::persist::remember_guarded(
            "run.columns", vec![widths.checklist, widths.details], |_| Ok(()), cx,
        );
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                self.state.update(cx, |state, cx| {
                    state.report(super::super::model::Action::ReadData, None, error.to_string());
                    cx.notify();
                });
                return;
            }
        };
        cx.spawn(async move |view, cx| {
            if let Err(error) = layout::persist::write_result(reply, cx).await {
                let _ = view.update(cx, |this, cx| {
                    if this.column_widths == Some(widths) {
                        this.state.update(cx, |state, cx| {
                            state.report(super::super::model::Action::ReadData, None, error.to_string());
                            cx.notify();
                        });
                    }
                });
            }
        }).detach();
    }
    fn current_widths(&self, available: f32, cx: &App) -> settings::ColumnWidths {
        let saved = layout::persist::durable_sizes("run.columns", cx).filter(|s| s.len() == 2)
            .map(|s| settings::ColumnWidths { checklist: s[0], details: s[1] });
        restored_widths(self.column_widths.or(saved).or_else(|| settings::columns(cx)), available)
    }
    fn resize_columns(&mut self, index: usize, delta: f32, available: f32, cx: &mut Context<Self>) {
        let widths = self.current_widths(available, cx);
        let split = split(available, widths);
        let sizes = split.sizes(available, None);
        let next = split.resize(&sizes, index, delta, available);
        self.remember_widths(settings::ColumnWidths { checklist: next[0], details: next[2] }, cx);
    }
    fn sync_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = status::selected_store(self.state.read(cx));
        if store != self.status_store {
            self.status_store = store.clone();
            self.status_feed = store.map(|store| {
                let feed = data::Feed::spawn("run.status", status::StatusSource::new(store), status::PERIOD, cx);
                feed.observe(cx);
                feed
            });
        }
        if let Some(feed) = &self.status_feed {
            for message in status::new_alert_notices(&feed.snapshot(), &mut self.seen_alerts) {
                let t = cx.tokens();
                crate::desktop::components::notify(window, cx, crate::desktop::components::Notification::new(
                    "run-status-alert", message, crate::desktop::components::NotificationKind::Warning, &t));
            }
        }
    }

    /// Ends a playing launch; the shell calls it first for Esc, wherever focus sits in the window.
    pub(crate) fn skip_launch(&mut self, cx: &mut Context<Self>) {
        if self.assembly.take().is_some() {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn columns_available(&self, window: &Window) -> f32 {
        let measured = self.columns_width.get();
        if measured.is_finite() && measured > 0. { measured } else { f32::from(window.viewport_size().width) }
    }

    fn overview_status(&self, run: &Run, attention: &BannerAttention, text: status::PanelText, height: Pixels, cx: &Context<Self>) -> impl IntoElement {
        h_flex().flex_none().w_full().h(height).overflow_hidden()
            .child(div().flex_1().min_w_0().h_full().child(self.brief(run, attention, cx)))
            .map(|this| if text.unavailable.is_some() {
                this.child(div().flex_none().max_w(relative(AUXILIARY_MAX_SHARE)).h_full().child(status::panel(text, cx)))
            } else {
                this.child(div().flex_1().min_w_0().h_full().overflow_y_scrollbar().child(status::panel(text, cx)))
            })
    }
}

impl Render for RunView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if cx.default_global::<motion::Writes>().take_began() > 0 {
            crate::desktop::data::motion_started("write");
        }
        self.sync_status(window, cx);
        let t = cx.tokens();
        let entity = self.state.clone();
        let state = entity.read(cx);
        let failures = required_failures(&state.checks);
        let panel_state = panel_view(&panel_state(&state.feeds.runs, state.runs.is_empty()));
        let mut driver = motion::Driver::new(state.reduce_motion, cx);
        let Some(run) = state.run() else {
            let result = match panel_state {
                PanelView::Error { message, keep_content: true } => v_flex().size_full().child(self.retry_note(message, cx)).child(self.no_run(state.runs.is_empty(), &failures, cx)).into_any_element(),
                PanelView::Skeleton => ornament::empty_state(&t, tr(cx, TEXT, "Reading your wishes…").into(), "".into()).size_full().into_any_element(),
                PanelView::Error { message, .. } => self.retry_note(message, cx).into_any_element(),
                _ => self.no_run(state.runs.is_empty(), &failures, cx).into_any_element(),
            };
            driver.finish(window);
            return result;
        };
        if let PanelView::Error { message, keep_content: false } = &panel_state {
            let result = self.retry_note(message.clone(), cx).into_any_element();
            driver.finish(window);
            return result;
        }
        if self.viewing.as_ref() != Some(&run.session) {
            self.viewing = Some(run.session.clone());
            self.wish_open = false;
            self.report_open = false;
        }
        let animate = run.status == RunStatus::Active && !state.reduce_motion;
        let d = theme::density(cx);
        let now = state.ux.now_ms();
        let lang = *cx.global::<Lang>();
        let projection = state.ux.activity.get(&run.session);
        let live_stage = projection.and_then(|p| work::live_stage(run, p, now, lang));
        let heartbeat = projection.map(|p| p.pulse(now));
        let mut heights = chrome_heights(d);
        if heartbeat.is_some() || live_stage.is_some() { heights.rail += caption_line(d) + theme::space(d, Step::Sm); }
        for (index, unit) in run.units.iter().enumerate() {
            let key: SharedString = format!("sel:{}", unit.id).into();
            self.glows.set(&key, if state.selection == Selection::Unit(index) { 1.0 } else { 0.0 }, motion::now(cx), state.reduce_motion);
        }
        let status_text = self.status_feed.as_ref().map(|feed| status::panel_text(&feed.snapshot(), lang)).unwrap_or_else(|| status::unavailable(lang));
        let (cards, loaded) = super::super::targets::run::approvals(&self.detail, cx);
        let attention = banner_attention(state, run, cards).checking(!loaded);
        if let Some(target) = focus_target(settings::Store::current(cx).mode) {
            let focused = match target {
                settings::FocusPanel::Graph => div().id("focus.graph.panel").test_support().size_full().child(FaultPanel::new("focus.graph.panel", self.graph_column(run, &mut driver, cx))).into_any_element(),
                settings::FocusPanel::Checklist => div().id("focus.checklist.panel").test_support().size_full().child(FaultPanel::new("focus.checklist.panel", column(self.todo.clone()).bg(t.surface))).into_any_element(),
            };
            let result = v_flex().size_full()
                .when(attention.requires_action(), |this| this.child(self.overview_status(run, &attention, status_text, heights.brief, cx)))
                .child(h_flex().w_full().flex_none().justify_end()
                    .px(theme::space(d, Step::Lg)).py(theme::space(d, Step::Sm))
                    .child(Button::new(match target { settings::FocusPanel::Graph => "action:focus.graph.exit", settings::FocusPanel::Checklist => "action:focus.checklist.exit" }, tr(cx, TEXT, "Exit focus"), &t).gold_leaf().leading_icon(IconName::ArrowLeft).tooltip(tr(cx, TEXT, "Back to the whole window (Ctrl+Shift+F)")).on_click(|_, _, cx| { settings::set_mode(settings::WindowMode::Full, cx); })))
                .child(div().flex_1().min_h_0().w_full().child(focused))
                .into_any_element();
            driver.finish(window);
            return result;
        }
        let window_width = f32::from(window.viewport_size().width);
        let available = self.columns_available(window);
        if !self.restored && (!available.is_finite() || available <= 0.) {
            driver.finish(window);
            return div().size_full().into_any_element();
        }
        let widths = self.current_widths(available, cx);
        self.restored = true;
        if state.ux.launches.is_due(&run.session) && self.played.insert(run.session.clone()) && assembly::may_play(cx) {
            self.assembly = assembly::Plan::of(run, state.ux.launches.facts(&run.session), lang)
                .map(|plan| assembly::Playing { session: run.session.clone(), plan, since: motion::now(cx) });
            if self.assembly.is_some() { crate::desktop::data::motion_started("launch"); }
        }
        let launch = self.assembly.as_ref().filter(|p| p.session == run.session)
            .and_then(|p| p.frame(motion::now(cx), motion::lands_at_once(cx)).map(|f| (p.plan.clone(), f)));
        if launch.is_none() { self.assembly = None; }
        driver.keep(launch.is_some());
        let launching = launch.is_some();
        let cards = crate::desktop::targets::run::mesh_stars(&self.mesh, &run.session, cx);
        let stars = self.landing.settled((self.columns_width.get(), self.overview_height.get(), self.overview_snap.peek()), cards).filter(|_| launching);
        let covered = launch.as_ref().is_some_and(|(_, f)| assembly::covers(f));
        let laid_out = self.landing.corner();
        let panes = (!(covered && stars.is_some())).then(|| {
            let graph = self.graph_column(run, &mut driver, cx).into_any_element();
            let details = self.details_column(run, &state.selection, cx).into_any_element();
            let checklist = column(self.todo.clone()).bg(t.surface).into_any_element();
            let split = split(available, widths);
            let arrangement = layout::split::arrange(layout::Breakpoint::of(window_width), &split);
            let (checklist, graph, details) = match arrangement {
                layout::split::Arrangement::Side if run.modules.is_empty() => {
                    (self.with_overview(checklist, run, &state.selection, &mut driver, cx), graph, details)
                }
                layout::split::Arrangement::Side => {
                    (checklist, self.with_overview(graph, run, &state.selection, &mut driver, cx), details)
                }
                _ => {
                    (checklist, graph, self.with_overview(details, run, &state.selection, &mut driver, cx))
                }
            };
            let checklist = panel("run.checklist", checklist);
            let graph = panel("run.graph", graph);
            let details = panel("run.details", details);
            let panes = if arrangement == layout::split::Arrangement::Side {
                let sizes = split.sizes(available, None);
                let checklist_width = sizes[0];
                let details_width = sizes[2];
                let left = cx.weak_entity();
                let right = cx.weak_entity();
                h_flex().size_full().min_h_0().overflow_hidden()
                    .child(div().id("run.checklist").test_support().flex_none().w(px(checklist_width)).h_full().min_h_0().child(checklist))
                    .child(crate::desktop::components::SplitHandle::new("run-split-left", &t).on_resize(move |delta, _, cx| {
                        let _ = left.update(cx, |this, cx| { this.resize_columns(0, delta.as_f32(), available, cx); cx.notify(); });
                    }))
                    .child(div().id("run-graph-column").test_support().flex_1().min_w_0().h_full().min_h_0().child(graph))
                    .child(crate::desktop::components::SplitHandle::new("run-split-right", &t).on_resize(move |delta, _, cx| {
                        let _ = right.update(cx, |this, cx| { this.resize_columns(1, delta.as_f32(), available, cx); cx.notify(); });
                    }))
                    .child(div().id("run.details").test_support().flex_none().w(px(details_width)).h_full().min_h_0().child(details)).into_any_element()
            } else {
                let labels = [("Checklist", "清單"), ("Graph", "執行圖"), ("Details", "詳細資訊")];
                let tabs = h_flex().flex_none().w_full().children(labels.into_iter().enumerate().map(|(index, (en, zh))| {
                    Button::new(("run-pane", index), if lang == Lang::En { en } else { zh }, &t)
                        .variant(ButtonVariant::Ghost).selected(self.active_column == index)
                        .on_click(cx.listener(move |this, _, _, cx| { this.active_column = index; cx.notify(); }))
                }));
                let pane = match self.active_column { 1 => graph, 2 => details, _ => checklist };
                v_flex().size_full().child(tabs).child(div().id("run-pane").test_support().flex_1().min_h_0().w_full().child(pane)).into_any_element()
            };
            panes
        });
        let result = v_flex()
            .size_full()
            .child(self.overview_status(run, &attention, status_text, heights.brief, cx))
            .when_some(match panel_state { PanelView::Error { message, keep_content: true } => Some(message), _ => None }, |this, message| this.child(self.retry_note(message, cx)))
            .when_some(self.first_day_card(cx), |this, card| {
                this.child(div().flex_none().w_full().px(theme::space(theme::density(cx), Step::Xl)).pt(theme::space(theme::density(cx), Step::Md)).child(card))
            })
            .when(!failures.is_empty(), |this| {
                this.child(div().flex_none().w_full().px(theme::space(theme::density(cx), Step::Xl)).py(theme::space(theme::density(cx), Step::Md)).child(self.setup_card(&failures, cx)))
            })
            .child(div().flex_none().h(heights.header).overflow_hidden().child(self.header(run, cx)))
            .child(div().flex_none().h(heights.rail).overflow_hidden().child(v_flex().w_full()
                .child(stage_rail(run, animate, cx))
                .when(heartbeat.is_some() || live_stage.is_some(), |this| this.child(h_flex().w_full().px(theme::space(d, Step::Xl)).gap(theme::space(d, Step::Lg))
                    .when_some(live_stage.as_ref(), |this, stage| this.child(activity::live_stage_label(stage, now, lang, &t, d)))
                    .when_some(heartbeat, |this, pulse| this.child(activity::heartbeat(pulse, now, lang, &t, d)))))))
            .child(
                div().flex_1().min_h_0().w_full()
                    .on_prepaint({ let measured = self.columns_width.clone(); move |bounds, window, _| {
                        let width = f32::from(bounds.size.width);
                        if measured.replace(width) != width { window.request_animation_frame(); }
                    } })
                    .key_context("RunColumns")
                    .track_focus(&self.columns_focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let m = event.keystroke.modifiers;
                        if !m.alt || m.control || m.platform { return; }
                        let key = format!("alt-{}{}", if m.shift { "shift-" } else { "" }, event.keystroke.key);
                        match key.as_str() {
                            "alt-left" | "alt-right" | "alt-shift-left" | "alt-shift-right" | "alt-0" => {
                                let available = this.columns_available(window);
                                let current = this.current_widths(available, cx);
                                if let Some(next) = step_widths(current, &key, available) { this.remember_widths(next, cx); cx.notify(); }
                                cx.stop_propagation();
                            }
                            _ => {}
                        }
                    }))
                    .child(div().relative().size_full()
                        .map(|this| match (covered, panes) {
                            (false, Some(panes)) => this.child(div().id("run-panes").test_support().size_full().on_prepaint(laid_out).child(panes)),
                            (true, Some(panes)) => this.child(div().size_full().invisible().on_prepaint(laid_out).child(panes)),
                            (_, None) => this,
                        })
                        .when_some(launch, |this, (plan, frame)| {
                            let weak = cx.weak_entity();
                            this.child(assembly::overlay(&plan, &frame, stars, &t, d, cx, move |_, cx| {
                                let _ = weak.update(cx, |this, cx| { this.assembly = None; cx.notify(); });
                            }))
                        })),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_h(relative(AUXILIARY_MAX_SHARE))
                    .border_t_1()
                    .border_color(t.border)
                    .bg(t.surface)
                    .child(self.control.clone()),
            )
            .into_any_element();
        if state.view == Screen::Run && !self.columns_shown {
            self.columns_shown = true;
            cx.defer_in(window, |this, window, cx| {
                if this.state.read(cx).view != Screen::Run
                    || this.state.read(cx).composing
                    || focus_target(settings::Store::current(cx).mode).is_some()
                    || window.has_active_dialog(cx) || window.has_active_sheet(cx) { return; }
                let idle_focus = window.context_stack().iter().all(|context| {
                    context.primary().is_none_or(|entry| matches!(entry.key.as_ref(), "Root" | "ChronosShell" | "RunColumns"))
                });
                if idle_focus { this.columns_focus.focus(window, cx); }
            });
        }
        if launching { motion::drew("launch", cx); }
        driver.finish(window);
        result
    }
}
