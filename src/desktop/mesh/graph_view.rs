use super::{Mesh, ZOOM_STEP, context_menu_shortcut, extreme_flash_visible, panel_visible, should_auto_refit};
use super::animation::{Moment, animates, glow_targets, hourglass_turn, orbit_visibility};
use super::geometry::{CONTROLS_BAND, Rect, clamp_view, reveal_view};
use super::labels::{self, label_boxes};
use super::layout::{Node, initial_view, panel_layout, selected_node};
use super::paint::Backdrop;
use super::traverse;
use super::text::{TABLE, current_stage, menu_label, stage_label};
use crate::desktop::components::{Button, IconButton, PopupMenu};
use crate::desktop::components::tokens::ButtonVariant;
use crate::desktop::i18n::{Lang, tr};
use crate::desktop::model::RunStatus;
use crate::desktop::motion::{self, Driver};
use crate::desktop::ornament;
use crate::desktop::theme::{self, Step as SpaceStep, Tokened as _, Tokens, TypeSize};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::{ActiveTheme as _, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::{collections::HashMap, rc::Rc, time::Instant};

const CONTROL_SURFACE_ALPHA: f32 = 0.92;
const FADE_TRANSPARENT_ALPHA_2: f32 = 0.0;

const OVERSCAN: f32 = 240.0;
const FADE_H: f32 = 22.0;

fn ambient_elapsed(start: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32()
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn review_frozen_clock_holds_live_graph_animation() {
    use std::time::Duration;

    let start = Instant::now() - Duration::from_secs(5);
    assert_eq!(ambient_elapsed(start, start + Duration::from_millis(250)), 0.25,
        "graph particles and glow must use the held capture phase");
}

impl Mesh {
    /// Builds the panel once its size is known, so the layout and the drawing use the same frame.
    pub(super) fn graph_view(&mut self, panel: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let dark = cx.theme().is_dark();
        let d = theme::density(cx);
        let (width, view_h) = (f32::from(panel.width), f32::from(panel.height));
        self.view_w = width;
        self.view_h = view_h;
        if width <= 0.0 || view_h <= 0.0 {
            return div().into_any_element();
        }
        let (written, moment) = crate::desktop::model::facade::work::note_writes(&self.state, cx);
        if !written.is_empty() { motion::drew("write", cx); }
        let state = self.state.read(cx);
        let Some(run) = state.run() else {
            return div().into_any_element();
        };
        let selection = state.selection.clone();
        let moving = animates(run, state.reduce_motion);
        // A narrow overflowing panel gets wider cards and two chip columns before fitting.
        let graph = Rc::new(panel_layout(run, width, view_h, &selection));
        self.view_w = width;
        self.view_h = view_h;
        self.graph = graph.clone();

        if self.seen_session.as_ref() != Some(&run.session) {
            self.seen_session = Some(run.session.clone());
            self.seen_selection = selection.clone();
            self.cursor = None;
            self.view = initial_view(&graph, width, view_h);
            self.auto_fit = Some((width, view_h));
            self.apply_scene_view();
        } else if selection != self.seen_selection {
            self.seen_selection = selection.clone();
            self.auto_fit = None;
            if let Some(rect) = selected_node(&selection).and_then(|n| graph.rect_of(n)) {
                self.view = reveal_view(self.view, rect, width, view_h);
            }
        } else if should_auto_refit(self.auto_fit, (width, view_h)) {
            self.view = initial_view(&graph, width, view_h);
            self.auto_fit = Some((width, view_h));
        }
        self.view = clamp_view(self.view, graph.content(), width, view_h);
        self.track_blends(&graph, &run.session, state.reduce_motion, motion::now(cx));
        let still = state.reduce_motion || motion::lands_at_once(cx);
        let reading = selected_node(&selection).filter(|n| *n != Node::Core && graph.rect_of(*n).is_some());
        if reading != self.read.map(|(n, _)| n) {
            self.read = reading.map(|n| (n, motion::Trail::start(traverse::depth(n), motion::now(cx))));
        }
        let mut frames = Driver::new(state.reduce_motion, cx);
        frames.view_visible(panel_visible(width, view_h, window.is_visible()));
        frames.keep(moving || self.ceremonies.playing(&run.session, state.reduce_motion, Instant::now()));
        frames.keep(!self.blends.is_empty() || !self.arrivals.is_empty() || !written.is_empty());
        if let Some((_, trail)) = &self.read { frames.track(trail); }
        let read_now = frames.now();
        let mut paths: Vec<(traverse::LitPath, f32)> = self.read.iter().map(|(n, trail)| (traverse::lit_path(trail, *n, read_now, still), 1.0)).collect();
        let writes: Vec<(Node, Instant)> = written.iter().filter_map(|(unit, at)| run.units.iter().position(|u| &u.id == unit).map(|i| (Node::Unit(i), *at))).collect();
        paths.extend(writes.iter().map(|(n, at)| (traverse::lit_path(&motion::writes::trail(*at), *n, moment, still), motion::writes::fade(*at, moment, still))));
        let view = self.view;
        if self.cursor.is_some_and(|n| n != Node::Core && graph.rect_of(n).is_none()) {
            self.cursor = None;
        }

        if self.inside && self.drag.is_none() {
            let p = self.panel_point(window.mouse_position());
            self.hover = self.hit(p);
        }
        let hover = self.hover.filter(|&node| node == Node::Core || graph.rect_of(node).is_some());
        // The cursor shows while the graph is being driven by keys, or in a captured scene.
        let ring = self
            .cursor
            .filter(|_| self.pinned || (self.focus.is_focused(window) && window.last_input_was_keyboard()));

        let now = Instant::now();
        let reduced = state.reduce_motion;
        let (mut orbit_p, mut turn_p) = (self.ceremonies.orbit(&run.session, reduced, now), self.ceremonies.turn(&run.session, reduced, now));
        if let Some((moment, p)) = &self.frozen {
            match moment {
                Moment::Started(owner) if *owner == run.session => orbit_p = Some(*p),
                Moment::Ended(owner) if *owner == run.session => turn_p = Some(*p),
                _ => {}
            }
        }
        let time = moving.then(|| ambient_elapsed(self.clock, frames.now()));
        let breath = time.map_or(0.0, ornament::breath);
        let reach = Rect { x: -OVERSCAN, y: -OVERSCAN, w: width + OVERSCAN * 2.0, h: view_h + OVERSCAN * 2.0 };
        let nodes: std::collections::HashSet<Node> = graph.modules.iter().map(|m| Node::Module(m.index))
            .chain(graph.chips.iter().map(|c| c.node)).collect();
        self.select_glows.retain(|node| nodes.contains(node));
        self.hover_glows.retain(|node| nodes.contains(node));
        let mut levels = HashMap::new();
        let visible = graph.modules.iter().map(|m| (Node::Module(m.index), m.rect))
            .chain(graph.chips.iter().map(|c| (c.node, c.rect)))
            .filter(|(_, rect)| view.rect(*rect).overlaps(&reach));
        let on_path = self.read.and_then(|(n, _)| match n { Node::Module(_) => None, _ => graph.module_of(n) });
        for (node, _) in visible {
            let (mut select, mut over) = glow_targets(selected_node(&selection), hover, node);
            if let Some((target, trail)) = &self.read {
                if node == *target && !traverse::reached(trail, node, read_now, still) { select = 0.0; }
                if Some(node) == on_path.map(Node::Module) && traverse::reached(trail, node, read_now, still) { over = over.max(motion::TRAIL_REST); }
            }
            over = over.max(traverse::write_glow(&graph, &writes, node, moment, still));
            self.select_glows.set(&node, select, frames.now(), reduced);
            self.hover_glows.set(&node, over, frames.now(), reduced);
            levels.insert(node, (self.select_glows.value(&node, &mut frames), self.hover_glows.value(&node, &mut frames)));
        }
        let cards: Vec<AnyElement> = graph
            .modules
            .iter()
            .map(|m| (m, view.rect(m.rect)))
            .filter(|(_, r)| r.overlaps(&reach))
            .map(|(m, r)| self.card_view(m, r, run, &t, dark, breath, &levels, cx))
            .collect();
        let chips: Vec<AnyElement> = graph
            .chips
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c, view.rect(c.rect)))
            .filter(|(_, _, r)| r.overlaps(&reach))
            .map(|(i, c, r)| self.chip_view(i, c, r, run, &t, dark, breath, &levels, cx))
            .collect();
        let ring = ring.and_then(|n| graph.rect_of(n)).map(|r| self.cursor_ring(view.rect(r), &t));

        let backdrop = Backdrop {
            graph: graph.clone(),
            view,
            t,
            dark,
            time,
            selected: selected_node(&selection),
            hovered: hover,
            orbit_in: orbit_visibility(orbit_p),
            turn: hourglass_turn(turn_p),
            paths,
        };
        let trail_strip = writes.last().map(|(n, at)| (*n, motion::writes::trail(*at).reached(moment, still)))
            .or_else(|| self.read.map(|(n, trail)| (n, trail.reached(read_now, still))))
            .map(|(n, reached)| traverse::strip(&traverse::path_names(&graph, run, n), reached, &t, d));
        let this = cx.entity();
        // Keyboard users see what the cursor is on, as a pointer would by hovering.
        let tip_node = hover.or(self.cursor.filter(|_| ring.is_some()));
        let status = run.status;
        let core = graph.core(view_h, &view);
        let shown = graph.content().map(|c| view.rect(c));
        let above = shown.is_some_and(|c| c.y < -1.0);
        let below = shown.is_some_and(|c| c.bottom() > view_h + 1.0);
        let zoom_label: SharedString = format!("{:.0}%", view.zoom * 100.0).into();
        let stage = current_stage(run).map(|s| stage_label(cx, &s.name));
        let sub: SharedString = match (status, stage) {
            (RunStatus::Active, Some(stage)) => stage,
            _ => tr(cx, TABLE, status.label()).into(),
        };

        let lang = *cx.global::<Lang>();
        let label_elements = {
            let research = state.ux.council.get(&run.session).map(|v| v.research_emblem(lang, &t, d));
            let paper = if state.ux.seams.paper.is_some() && research.is_some() {
                let state = self.state.clone();
                let session = run.session.clone();
                Some(Button::new("write-paper", tr(cx, TABLE, "Write paper"), &t)
                    .on_click(move |_, _, cx| state.update(cx, |s, cx| s.open_page(crate::desktop::ux::Page::Paper(session.clone()), cx)))
                    .into_any_element())
            } else { None };
            let caption = "C H R O N O S";
            [Some(v_flex().id("mesh-caption").test_support().items_center()
                .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.gold).child(caption.test_text(caption)))
                .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.status(status)).child(sub.clone().test_text(sub)))
                .into_any_element()), research,
                state.ux.seams.dual_core.as_ref().and_then(|source| source.state(&run.session).element(&mut frames, lang, &t, d)), paper]
        };
        let menu_scope = self.menu.id();
        let menu_entries = self.menu.current().map(|(target, _)| state.menu_entries(target)).unwrap_or_default();
        let mesh = this.clone();
        let tip_node = tip_node.filter(|_| self.menu.current().is_none());
        let layer = labels::draw_labels(label_elements, move |sizes, cx| {
            let labels = label_boxes(&graph, view, core, (width, view_h), sizes);
            let mesh = mesh.read(cx);
            let tooltip = tip_node.and_then(|node| mesh.tooltip_view(node, mesh.state.read(cx).run()?, &t, &labels, cx));
            (labels, tooltip)
        });
        frames.finish(window);
        let dragging = self.drag.is_some_and(|d| d.moved);
        div()
            .id("mesh-graph")
            .test_support()
            .track_focus(&self.focus.clone().tab_stop(true))
            .size_full()
            .relative()
            .overflow_hidden()
            .when(hover.is_some() && !dragging, |this| this.cursor_pointer())
            .when(dragging, |this| this.cursor_grabbing())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let m = &event.keystroke.modifiers;
                if this.menu.current().is_some() { return; }
                if context_menu_shortcut(m, &event.keystroke.key) {
                    this.open_cursor_menu(window, cx);
                } else { this.key(event, cx); }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.scrolled(event, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| this.pressed(event, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_pressed))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if this.drag.take().is_some_and(|d| d.moved) {
                    cx.notify();
                }
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if this.drag.take().is_some_and(|d| d.moved) {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.moved(event, cx)))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                let view = this.view.zoomed_about(this.panel_point(event.position), 1.0 + event.delta);
                this.set_view(view, cx);
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                this.inside = *inside && !this.pinned;
                if !*inside && !this.pinned {
                    this.set_hover(None, cx);
                }
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| this.clicked(event.position(), cx)))
            .child(
                div().absolute().top_0().left_0().right_0().bottom(px(CONTROLS_BAND)).overflow_hidden()
                    .child(canvas(
                        move |bounds, _, cx| this.update(cx, |this, _| this.origin = bounds.origin),
                        move |bounds, _, window, _| backdrop.paint(bounds, window),
                    ).absolute().w_full().h(px(view_h)))
                    .child(div().absolute().w_full().h(px(view_h)).children(cards).children(chips).children(ring))
                    .when(above, |this| this.child(edge_fade(t, true)))
                    .when(below, |this| this.child(edge_fade(t, false))),
            )
            .child(layer)
            .child(self.view_controls(zoom_label, &t, cx))
            .children(trail_strip)
            .when_some(self.menu.current(), |this, (target, position)| {
                let close = cx.entity().downgrade();
                let mut menu = PopupMenu::new("popup-menu", &t)
                    .track_focus(&self.menu_focus)
                    .on_dismiss(move |window, cx| {
                        let _ = close.update(cx, |this, cx| {
                            this.menu.dismiss();
                            window.focus(&this.focus, cx);
                            cx.notify();
                        });
                    });
                for (index, (action, enabled)) in menu_entries.into_iter().enumerate() {
                    let target = target.clone();
                    let mesh = cx.entity().downgrade();
                    menu = menu.item(("mesh-menu-item", index), menu_label(action, lang), enabled, move |window, cx| {
                        cx.stop_propagation();
                        let _ = mesh.update(cx, |this, cx| this.run_menu_action(action, target.clone(), window, cx));
                    });
                }
                let menu = div().id(menu_scope).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        if this.menu.dismiss().is_some() { window.focus(&this.focus, cx); cx.notify(); }
                    })).child(menu);
                this.child(deferred(anchored().position(*position).snap_to_window_with_margin(theme::space(d, SpaceStep::Sm)).child(menu)).with_priority(2))
            })
            .into_any_element()
    }

    pub(super) fn planning_view(&mut self, panel: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.view_w = f32::from(panel.width);
        self.view_h = f32::from(panel.height);
        let state = self.state.read(cx);
        let Some(run) = state.run() else { return div().into_any_element() };
        let t = cx.tokens();
        let d = theme::density(cx);
        let lang = *cx.global::<Lang>();
        let has_council = state.ux.council.contains_key(&run.session);
        let council = state.ux.council.get(&run.session).cloned().unwrap_or_default();
        let mut frames = Driver::new(state.reduce_motion, cx);
        frames.view_visible(panel_visible(self.view_w, self.view_h, window.is_visible()));
        let flash = extreme_flash_visible(state.reduce_motion, state.ux.extreme_flash, frames.now());
        let orbit = council.element(&mut frames, lang, &t, d, flash);
        let dual = state.ux.seams.dual_core.as_ref().and_then(|source| source.state(&run.session).element(&mut frames, lang, &t, d));
        frames.finish(window);
        let paper = if state.ux.seams.paper.is_some() && has_council {
            let state = self.state.clone();
            let session = run.session.clone();
            Some(Button::new("write-paper", tr(cx, TABLE, "Write paper"), &t)
                .on_click(move |_, _, cx| state.update(cx, |s, cx| s.open_page(crate::desktop::ux::Page::Paper(session.clone()), cx))))
        } else { None };
        h_flex().size_full().items_center().justify_center().gap(theme::space(d, SpaceStep::Md))
            .child(orbit).children(paper).children(dual).into_any_element()
    }

    /// Zoom out, the zoom (which returns to true size), zoom in, and fit, at the panel's corner.
    fn view_controls(&self, zoom_label: SharedString, t: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let d = theme::density(cx);

        h_flex()
            .id("mesh-view-controls")
            .test_support()
            .absolute()
            .right(theme::space(d, SpaceStep::Md))
            .bottom(theme::space(d, SpaceStep::Md))
            .gap(theme::space(d, SpaceStep::Xs))
            .p(theme::space(d, SpaceStep::Xs))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(t.border)
            .bg(t.surface.opacity(CONTROL_SURFACE_ALPHA))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("mesh-zoom-out", IconName::Minus, tr(cx, TABLE, "Zoom out (Ctrl and the wheel)"), t).variant(ButtonVariant::Ghost)
                    .tooltip(tr(cx, TABLE, "Zoom out (Ctrl and the wheel)"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.zoom_by(1.0 / ZOOM_STEP, cx);
                    })),
            )
            .child(
                Button::new("mesh-zoom-reset", zoom_label, t).variant(ButtonVariant::Ghost)
                    .tooltip(tr(cx, TABLE, "Back to true size"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.zoom_by(1.0 / this.view.zoom, cx);
                    })),
            )
            .child(
                IconButton::new("mesh-zoom-in", IconName::Plus, tr(cx, TABLE, "Zoom in (Ctrl and the wheel)"), t).variant(ButtonVariant::Ghost)
                    .tooltip(tr(cx, TABLE, "Zoom in (Ctrl and the wheel)"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.zoom_by(ZOOM_STEP, cx);
                    })),
            )
            .child(
                Button::new("mesh-fit", tr(cx, TABLE, "Fit"), t).variant(ButtonVariant::Ghost)
                    .tooltip(tr(cx, TABLE, "Frame everything (F)")).on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.fit(); cx.notify(); })),
            )
            .test_support()
    }
}

/// A soft edge that says the graph continues past the top or bottom of the panel.
fn edge_fade(t: Tokens, top: bool) -> impl IntoElement {
    let angle = if top { 180.0 } else { 0.0 };
    div()
        .absolute()
        .left_0()
        .right_0()
        .when(top, |this| this.top_0())
        .when(!top, |this| this.bottom_0())
        .h(px(FADE_H))
        .bg(linear_gradient(angle, linear_color_stop(t.canvas, 0.0), linear_color_stop(t.canvas.opacity(FADE_TRANSPARENT_ALPHA_2), 1.0)))
}
