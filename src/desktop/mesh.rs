//! The graph on the Run screen: Chronos on the left, then modules, then their units.
//! Layout computes graph positions, and the view draws them.

use super::i18n::tr;
use super::model::{AppState, FeedKind, MenuAction, MenuTarget, PanelState, Run, RunStatus, Screen, Selection, UnitState, panel_state};
use super::motion::{self, Pace};
use super::ornament;
use super::theme::{self, Step as SpaceStep, TypeSize, Tokened as _};
use crate::desktop::components::Button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::{collections::HashMap, rc::Rc, time::{Duration, Instant}};

use self::animation::{Ceremonies, Moment};
use self::geometry::{CONTROLS_BAND, Pt, View, clamp_view, fit_view, reveal_view, wheel_zoom};
use self::layout::{Graph, Node, Step, selected_node, selection_of};
use self::scenes::SceneView;
use self::summary::{legend, summary};
use self::text::TABLE;

mod animation;
mod geometry;
mod graph_view;
mod labels;
mod layout;
mod menu;
mod nodes;
mod paint;
mod scenes;
mod summary;
mod text;
mod traverse;

/// Optional translation supplied by the desktop root.
pub struct TitleSource(pub Rc<dyn Fn(&App, &SharedString) -> (SharedString, Option<SharedString>)>);
impl Global for TitleSource {}

fn should_auto_refit(last: Option<(f32, f32)>, viewport: (f32, f32)) -> bool {
    last.is_some_and(|last| last != viewport)
}

fn panel_visible(width: f32, height: f32, window_visible: bool) -> bool {
    width > 0.0 && height > 0.0 && window_visible
}

const FLASH_MILLIS: u64 = 600;
const FLASH_WINDOW: Duration = Duration::from_millis(FLASH_MILLIS);

fn extreme_flash_visible(reduce_motion: bool, flash_at: Option<Instant>, now: Instant) -> bool {
    !reduce_motion && flash_at.is_some_and(|at| now.saturating_duration_since(at) < FLASH_WINDOW)
}

fn context_menu_shortcut(modifiers: &Modifiers, key: &str) -> bool {
    !modifiers.control && !modifiers.platform && !modifiers.alt
        && ((modifiers.shift && key == "f10") || (!modifiers.shift && key == "menu"))
}

fn menu_target(run: &Run, node: Node) -> Option<MenuTarget> {
    match node {
        Node::Unit(i) => Some(MenuTarget::Unit { session: run.session.clone(), unit: run.units.get(i)?.id.clone() }),
        Node::Module(i) => Some(MenuTarget::Module { session: run.session.clone(), module: run.modules.get(i)?.id.clone() }),
        Node::Core | Node::Folded(..) => None,
    }
}

fn menu_anchor_node(cursor: Option<Node>, selected: Option<Node>) -> Option<Node> {
    let has_menu = |node: &Node| matches!(node, Node::Unit(_) | Node::Module(_));
    cursor.filter(has_menu).or_else(|| selected.filter(has_menu))
}

fn node_center(origin: (f32, f32), rect: (f32, f32, f32, f32)) -> (f32, f32) {
    (origin.0 + rect.0 + rect.2 / 2.0, origin.1 + rect.1 + rect.3 / 2.0)
}

#[derive(Debug, PartialEq)]
enum MeshView {
    Loading,
    Empty,
    Planning,
    Failed(SharedString),
    Graph { stale: Option<SharedString> },
}

fn mesh_view(panel: &PanelState, has_run: bool, has_modules: bool) -> MeshView {
    if !has_run {
        return match panel {
            PanelState::Loading => MeshView::Loading,
            PanelState::Failed(message) => MeshView::Failed(message.clone()),
            _ => MeshView::Empty,
        };
    }
    if !has_modules { return MeshView::Planning; }
    MeshView::Graph { stale: match panel { PanelState::Stale(message) => Some(message.clone()), _ => None } }
}

/// One press of a zoom button or key.
const ZOOM_STEP: f32 = 1.25;

/// Lines one wheel notch scrolls when the wheel reports lines instead of pixels.
const WHEEL_LINE: f32 = 20.0;

/// A press that moves less than this is a click, not a drag.
const DRAG_SLOP: f32 = 3.0;

/// A press on empty space that may become a pan.
#[derive(Clone, Copy, Debug)]
struct Drag {
    start: Point<Pixels>,
    pan: Pt,
    moved: bool,
}

pub struct Mesh {
    state: Entity<AppState>,
    focus: FocusHandle,
    menu: menu::MenuModel,
    menu_focus: FocusHandle,
    /// The current run's view; each opening starts fitted again.
    view: View,
    drag: Option<Drag>,
    /// The last press turned into a pan, so its release is not a click.
    dragged: bool,
    /// The keyboard cursor: what Enter would open.
    cursor: Option<Node>,
    /// The last layout, kept for pointer events.
    graph: Rc<Graph>,
    origin: Point<Pixels>,
    view_w: f32,
    view_h: f32,
    inside: bool,
    hover: Option<Node>,
    select_glows: motion::Glows<Node>,
    hover_glows: motion::Glows<Node>,
    clock: Instant,
    seen_selection: Selection,
    seen_session: Option<SharedString>,
    /// Viewport of the last automatic fit, until the user changes the view or selection.
    auto_fit: Option<(f32, f32)>,
    /// Demo only: a captured scene keeps its hover whatever the real pointer does.
    pinned: bool,
    ceremonies: Ceremonies,
    /// Demo only: holds a ceremony at this point (0..1) so a still can be captured.
    frozen: Option<(Moment, f32)>,
    scene_view: Option<SceneView>,
    /// Each node's state at the last layout, and the nodes changing state now: from what, since when.
    node_states: HashMap<Node, UnitState>,
    blends: HashMap<Node, (UnitState, Instant)>,
    /// Nodes that appeared while the graph was on screen, and when; they fade in.
    arrivals: HashMap<Node, Instant>,
    blend_session: Option<SharedString>,
    /// The node being read (opened), and the traversal lighting the path to it.
    read: Option<(Node, motion::Trail)>,
    /// Units that started work while the graph was on screen, and when: their paths light once.
    writes: HashMap<Node, Instant>,
}

impl Mesh {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Runs already on screen when the app opens are the baseline: they never get a ceremony.
        let mut ceremonies = Ceremonies::default();
        {
            let s = state.read(cx);
            ceremonies.watch.observe(&s.runs, &s.renames);
        }
        cx.observe(&state, |this, state, cx| {
            let s = state.read(cx);
            if s.view != Screen::Run {
                this.seen_session = None;
            }
            this.ceremonies.observe(&s.runs, &s.renames, s.reduce_motion, Instant::now());
            cx.notify();
        })
        .detach();
        let mut this = Self {
            state,
            focus: cx.focus_handle(),
            menu: menu::MenuModel::default(),
            menu_focus: cx.focus_handle(),
            view: View::default(),
            drag: None,
            dragged: false,
            cursor: None,
            graph: Rc::new(Graph {
                width: 0.0,
                height: 0.0,
                core_x: 0.0,
                core_r: 0.0,
                knee: 0.0,
                live: false,
                modules: vec![],
                chips: vec![],
            }),
            origin: Point::default(),
            view_w: 0.0,
            view_h: 0.0,
            inside: false,
            hover: None,
            select_glows: motion::Glows::new(Pace::Glow),
            hover_glows: motion::Glows::new(Pace::Glow),
            clock: Instant::now(),
            seen_selection: Selection::None,
            seen_session: None,
            auto_fit: None,
            pinned: false,
            ceremonies,
            frozen: None,
            scene_view: None,
            node_states: HashMap::new(),
            blends: HashMap::new(),
            arrivals: HashMap::new(),
            blend_session: None,
            read: None,
            writes: HashMap::new(),
        };
        let scene = this.state.read(cx).scene.clone();
        if let Some(scene) = scene {
            this.set_scene(&scene, window, cx);
        }
        this
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.auto_fit = None;
        let view = clamp_view(view, self.graph.content(), self.view_w, self.view_h);
        if view != self.view {
            self.view = view;
            cx.notify();
        }
    }

    fn fit(&mut self) {
        self.auto_fit = None;
        if let Some(content) = self.graph.content() {
            self.view = fit_view(content, self.view_w, self.view_h);
        }
    }

    /// Zooms about the middle of the panel, for the buttons and keys.
    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let middle = Pt { x: self.view_w / 2.0, y: self.view_h / 2.0 };
        self.set_view(self.view.zoomed_about(middle, factor), cx);
    }

    fn scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(WHEEL_LINE));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let view = if event.modifiers.control || event.modifiers.platform {
            self.view.zoomed_about(self.panel_point(event.position), wheel_zoom(dy))
        } else {
            self.view.panned(dx, dy)
        };
        self.set_view(view, cx);
        cx.stop_propagation();
    }

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.dragged = false;
        let empty = self.hit(self.panel_point(event.position)).is_none();
        self.drag = empty.then_some(Drag { start: event.position, pan: self.view.pan, moved: false });
    }

    fn focus_owner(&self, owner: menu::FocusOwner, window: &mut Window, cx: &mut Context<Self>) {
        match owner {
            menu::FocusOwner::Menu => window.focus(&self.menu_focus, cx),
            menu::FocusOwner::Graph => window.focus(&self.focus, cx),
        }
    }

    fn open_menu(&mut self, node: Node, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.menu.open(self.state.read(cx).run(), node, position);
        self.focus_owner(owner, window, cx);
        cx.notify();
    }

    fn run_menu_action(&mut self, action: MenuAction, target: MenuTarget, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.menu.activate();
        self.focus_owner(owner, window, cx);
        if !self.state.read(cx).menu_allowed(&target, action) { cx.notify(); return; }
        let resolved = self.state.read(cx).run().and_then(|run| menu::resolve_menu_target(run, &target));
        if let Some((node, selection, text)) = resolved {
            match action {
                MenuAction::CopyText => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                MenuAction::OpenDetail | MenuAction::CommentOn => {
                    self.cursor = Some(node);
                    self.state.update(cx, |state, cx| state.select(selection, cx));
                }
                _ => {}
            }
        }
        cx.notify();
    }

    fn right_pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let node = self.hit(self.panel_point(event.position));
        if let Some(node @ (Node::Unit(_) | Node::Module(_))) = node {
            self.cursor = Some(node);
            self.open_menu(node, event.position, window, cx);
        } else if let Some(owner) = self.menu.dismiss() {
            self.focus_owner(owner, window, cx);
            cx.notify();
        }
    }

    fn open_cursor_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) { return; }
        let Some(node) = menu_anchor_node(self.cursor, selected_node(&self.state.read(cx).selection)) else { return };
        let Some(target) = self.state.read(cx).run().and_then(|run| menu_target(run, node)) else { return };
        let Some(rect) = self.graph.rect_of(node) else { return };
        cx.stop_propagation();
        let screen = self.view.rect(rect);
        if screen.x < 0.0 || screen.y < 0.0 || screen.right() > self.view_w || screen.bottom() > self.view_h {
            self.set_view(reveal_view(self.view, rect, self.view_w, self.view_h), cx);
            cx.on_next_frame(window, move |this, window, cx| {
                if this.state.read(cx).run().and_then(|run| menu_target(run, node)).as_ref() == Some(&target) {
                    this.open_menu_at_node(node, window, cx);
                }
            });
        } else {
            self.open_menu_at_node(node, window, cx);
        }
    }

    fn open_menu_at_node(&mut self, node: Node, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rect) = self.graph.rect_of(node).map(|rect| self.view.rect(rect)) else { return };
        let (x, y) = node_center((f32::from(self.origin.x), f32::from(self.origin.y)), (rect.x, rect.y, rect.w, rect.h));
        self.open_menu(node, point(px(x), px(y)), window, cx);
    }

    fn moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let (Some(drag), Some(MouseButton::Left)) = (self.drag.as_mut(), event.pressed_button) {
            let (dx, dy) = (f32::from(event.position.x - drag.start.x), f32::from(event.position.y - drag.start.y));
            if !drag.moved && dx.hypot(dy) < DRAG_SLOP {
                return;
            }
            drag.moved = true;
            self.dragged = true;
            let view = View { zoom: self.view.zoom, pan: Pt { x: drag.pan.x + dx, y: drag.pan.y + dy } };
            self.set_view(view, cx);
            return;
        }
        if self.pinned {
            return;
        }
        let node = self.hit(self.panel_point(event.position));
        self.set_hover(node, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = &event.keystroke.modifiers;
        let command = m.control || m.platform;
        if m.alt || (m.shift && !command) {
            return;
        }
        let step = match event.keystroke.key.as_str() {
            "up" if !command => Some(Step::Up),
            "down" if !command => Some(Step::Down),
            "left" if !command => Some(Step::Left),
            "right" if !command => Some(Step::Right),
            _ => None,
        };
        if let Some(step) = step {
            self.cursor = self.graph.step(self.cursor.or_else(|| selected_node(&self.state.read(cx).selection)), step);
            if let Some(rect) = self.cursor.and_then(|n| self.graph.rect_of(n)) {
                let view = reveal_view(self.view, rect, self.view_w, self.view_h);
                self.set_view(view, cx);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        match (event.keystroke.key.as_str(), command) {
            ("enter", false) => {
                let Some(node) = self.cursor else { return };
                self.auto_fit = None;
                self.state.update(cx, |s, cx| s.select(selection_of(Some(node)), cx));
            }
            ("escape", false) => {
                self.cursor = None;
                self.auto_fit = None;
                self.state.update(cx, |s, cx| s.select(Selection::None, cx));
            }
            ("f", false) => {
                self.fit();
                cx.notify();
            }
            ("=" | "+", true) => self.zoom_by(ZOOM_STEP, cx),
            ("-", true) => self.zoom_by(1.0 / ZOOM_STEP, cx),
            ("0", true) => self.zoom_by(1.0 / self.view.zoom, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn panel_point(&self, position: Point<Pixels>) -> Pt {
        Pt {
            x: f32::from(position.x - self.origin.x),
            y: f32::from(position.y - self.origin.y),
        }
    }

    fn hit(&self, point: Pt) -> Option<Node> {
        (point.y < self.view_h - CONTROLS_BAND).then(|| self.graph.hit(point, self.view_h, &self.view)).flatten()
    }

    fn set_hover(&mut self, node: Option<Node>, cx: &mut Context<Self>) {
        if node != self.hover {
            self.hover = node;
            cx.notify();
        }
    }

    fn clicked(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragged) {
            return;
        }
        if self.menu.dismiss().is_some() { cx.notify(); return; }
        let node = self.hit(self.panel_point(position));
        self.auto_fit = None;
        self.cursor = node.filter(|&n| n != Node::Core);
        self.state.update(cx, |s, cx| s.select(selection_of(node), cx));
    }
}

impl Render for Mesh {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let state = self.state.read(cx);
        let run = state.run();
        let panel = panel_state(&state.feeds.runs, run.is_none());
        let view = mesh_view(&panel, run.is_some(), run.is_some_and(|r| !r.modules.is_empty()));
        let state_entity = self.state.clone();
        let retry = || {
            let state = state_entity.clone();
            Button::new("mesh-retry", tr(cx, TABLE, "Try again"), &t)
                .on_click(move |_, _, cx| state.update(cx, |s, cx| s.retry(FeedKind::Runs, cx)))
        };
        match view {
            MeshView::Loading => return v_flex().size_full().items_center().justify_center()
                .text_size(theme::font(d, TypeSize::Body)).text_color(t.muted)
                .child(tr(cx, TABLE, "Loading the plan…")).into_any_element(),
            MeshView::Empty => return v_flex().size_full().items_center().justify_center().gap(theme::space(d, SpaceStep::Md))
                .child(ornament::empty_state(&t, tr(cx, TABLE, "No wish to show").into(), tr(cx, TABLE, "Make a wish and its work appears here as a live graph.").into()))
                .child(Button::new("mesh-make-wish", tr(cx, TABLE, "Make a wish"), &t)
                    .on_click(move |_, _, cx| state_entity.update(cx, |s, cx| s.set_composing(true, cx))))
                .into_any_element(),
            // ux-celestial begin
            MeshView::Planning => {
                let this = cx.entity();
                return div().size_full().child(container_query(move |panel, window, cx| {
                    this.update(cx, |this, cx| this.planning_view(panel, window, cx))
                })).into_any_element();
            },
            // ux-celestial end
            MeshView::Failed(message) => return v_flex().size_full().items_center().justify_center().gap(theme::space(d, SpaceStep::Md))
                .child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.text).child(message))
                .child(retry()).into_any_element(),
            MeshView::Graph { stale } => {
                let run = run.unwrap();
                let finished = (run.status == RunStatus::Done).then(|| summary(run, &t, cx));
                let legend = legend(run, &t, cx);
                let this = cx.entity();
                v_flex().size_full()
                    .when_some(stale, |this, text| this.child(h_flex().gap(theme::space(d, SpaceStep::Sm))
                        .px(theme::space(d, SpaceStep::Md)).child(ornament::stale_note(&t, text).flex_1().min_w_0()).child(retry())))
                    .child(legend)
                    .when_some(finished, |this, card| this.child(card))
                    .child(div().flex_1().min_h_0().relative().child(container_query(move |panel, window, cx| {
                        this.update(cx, |this, cx| this.graph_view(panel, window, cx))
                    })))
                    .into_any_element()
            }
        }
    }
}

// walk list: gpui-only, verify in a window: selection and hover glow fade, Empty/Loading/Failed/Stale panels, legend and Core tooltips, graph fills the window in focus mode; right-click and shift-f10 open the menu on a unit and a module in a window; a menu open while the run list reorders acts on the right id; Escape/click-away closes it and focus returns to the graph.
#[cfg(test)]
mod accept;

#[cfg(test)]
mod split_accept;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod visual_test_support;
