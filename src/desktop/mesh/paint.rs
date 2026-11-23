use super::geometry::{Pt, Rect, View};
use super::layout::{CHIP_H, SCROLLBAR_ROOM, ChipBox, Graph, Node, Wire};
use crate::desktop::{model::UnitState, ornament, theme::Tokens};
use gpui_kit::*;
use std::rc::Rc;

const WIRE_GLOW_ALPHA_2: f32 = 0.6;
const PENDING_ORBIT_ALPHA_2: f32 = 0.75;
const PENDING_ORBIT_ALPHA_3: f32 = 0.9;
const ORBIT_ALPHA_2: f32 = 0.95;
const ORBIT_ALPHA_3: f32 = 1.0;
const WIRE_DASH_1: f32 = 3.0;
const WIRE_DASH_2: f32 = 4.0;
const DISC_DIAMETER_1: f32 = 2.0;
const DISC_DIAMETER_2: f32 = 2.0;
const GLOW_DIAMETER_1: f32 = 2.0;
const GLOW_DIAMETER_2: f32 = 2.0;
const GLOW_SPREAD: f32 = 0.0;
const ORBIT_ENTRY_ALPHA_2: f32 = 0.8;
const ARC_ALPHA_A_4: f32 = 0.7;
const ARC_ALPHA_B_4: f32 = 0.7;
const ARC_STROKE_1: f32 = 0.07;
const ARC_STROKE_2: f32 = 1.1;
const ARC_TEXT_ALPHA: f32 = 0.9;
const ORBIT_DRAW_ALPHA_1: f32 = 0.55;
const ORBIT_DRAW_ALPHA_2: f32 = 0.7;
const HALO_ALPHA_1: f32 = 0.22;
const HALO_ALPHA_2: f32 = 0.16;
const HALO_ALPHA_3: f32 = 0.24;
const PARTICLE_GLOW_ALPHA_3: f32 = 0.6;
const PARTICLE_CORE_ALPHA_2: f32 = 0.9;

const PARTICLE_SPEED: f32 = 90.0;
/// A core wire disappears when its module is this far beyond the panel, so scrolling never leaves a bundle of lines.
const WIRE_FADE_DISTANCE: f32 = 120.0;

/// Where along a wire particle `i` of `count` is at a given time, from 0 at the start to 1 at the end.
pub(super) fn particle_t(time: f32, length: f32, i: usize, count: usize) -> f32 {
    (time * PARTICLE_SPEED / length.max(1.0) + i as f32 / count as f32).fract()
}

pub(super) fn particle_count(length: f32) -> usize {
    ((length / 70.0).ceil() as usize).clamp(2, 8)
}

/// How visible a core wire is, by how far its module has scrolled out of the panel.
fn offscreen_fade(y: f32, view_h: f32) -> f32 {
    let beyond = (-y).max(y - view_h).max(0.0);
    (1.0 - beyond / WIRE_FADE_DISTANCE).clamp(0.0, 1.0)
}

/// Whether a wire lies on the path to `focus`: the core wire of a module, or the wire to a chip.
pub(super) fn on_core_wire(graph: &Graph, focus: Node, module: usize) -> bool {
    graph.module_of(focus) == Some(module) || focus == Node::Core
}

pub(super) fn on_chip_wire(focus: Node, chip: &ChipBox) -> bool {
    focus == chip.node || focus == Node::Module(chip.module)
}

/// How strongly a wire is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Lit {
    No,
    Selected,
    Hovered,
}

fn state_rank(state: UnitState) -> u8 {
    match state {
        UnitState::Pending => 0,
        UnitState::Verified => 1,
        UnitState::Built => 2,
        UnitState::Failed => 3,
        UnitState::Running => 4,
    }
}

/// The strokes of a wire, widest first. Wires are `orbit` hairlines; only running work, the
/// selection and the hovered path light up, and only running work and the selection in gold.
pub(super) fn wire_layers(t: &Tokens, state: UnitState, lit: Lit, dark: bool) -> Vec<(f32, Hsla)> {
    let glow = |color: Hsla, a: f32, b: f32, c: f32, width: f32| {
        if dark {
            vec![(6.0, color.opacity(a)), (3.0, color.opacity(b)), (width, color.opacity(c))]
        } else {
            vec![(3.0, color.opacity(b * WIRE_GLOW_ALPHA_2)), (width, color.opacity(c))]
        }
    };
    match lit {
        Lit::Hovered => glow(t.text, 0.05, 0.14, 0.85, 1.3),
        Lit::Selected => glow(t.gold, 0.08, 0.2, 1.0, 1.4),
        Lit::No => match state {
            UnitState::Running => glow(t.gold, 0.06, 0.16, 0.9, 1.2),
            UnitState::Pending => vec![(1.0, t.orbit.opacity(if dark { PENDING_ORBIT_ALPHA_2 } else { PENDING_ORBIT_ALPHA_3 }))],
            _ => vec![(1.0, t.orbit.opacity(if dark { ORBIT_ALPHA_2 } else { ORBIT_ALPHA_3 }))],
        },
    }
}

/// A traversed edge's strokes as (width, opacity at full glow), widest first.
const TRAIL_STROKES_DARK: [(f32, f32); 3] = [(7.0, 0.10), (3.5, 0.28), (1.8, 1.0)];
const TRAIL_STROKES_LIGHT: [(f32, f32); 2] = [(3.5, 0.2), (1.8, 1.0)];

/// The strokes of a traversed edge at `level` (0..1): the selection's gold, brighter while lit.
pub(super) fn trail_layers(t: &Tokens, level: f32, dark: bool) -> Vec<(f32, Hsla)> {
    let level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 0.0 };
    let strokes: &[(f32, f32)] = if dark { &TRAIL_STROKES_DARK } else { &TRAIL_STROKES_LIGHT };
    strokes.iter().map(|(width, alpha)| (*width, t.gold.opacity(alpha * level))).collect()
}

fn dashed(state: UnitState, lit: Lit) -> bool {
    state == UnitState::Pending && lit == Lit::No
}

fn pt(origin: Pt, p: Pt) -> Point<Pixels> {
    point(px(origin.x + p.x), px(origin.y + p.y))
}

fn paint_wire(window: &mut Window, origin: Pt, wire: &Wire, state: UnitState, lit: Lit, layers: &[(f32, Hsla)], fade: f32) {
    for (width, color) in layers {
        let mut b = PathBuilder::stroke(px(*width));
        if dashed(state, lit) {
            b = b.dash_array(&[px(WIRE_DASH_1), px(WIRE_DASH_2)]);
        }
        let [c1, c2, end] = wire.curve();
        b.move_to(pt(origin, wire.from));
        b.cubic_bezier_to(pt(origin, end), pt(origin, c1), pt(origin, c2));
        if wire.to.x > wire.knee {
            b.line_to(pt(origin, wire.to));
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, color.opacity(fade));
        }
    }
}

fn disc(window: &mut Window, center: Point<Pixels>, r: f32, color: Hsla) {
    let bounds = Bounds {
        origin: point(center.x - px(r), center.y - px(r)),
        size: size(px(r * DISC_DIAMETER_1), px(r * DISC_DIAMETER_2)),
    };
    window.paint_quad(fill(bounds, color).corner_radii(px(r)));
}

/// A blurred halo around a point.
fn soft_glow(window: &mut Window, center: Point<Pixels>, r: f32, blur: f32, color: Hsla) {
    let bounds = Bounds {
        origin: point(center.x - px(r), center.y - px(r)),
        size: size(px(r * GLOW_DIAMETER_1), px(r * GLOW_DIAMETER_2)),
    };
    window.paint_drop_shadows(
        bounds,
        Corners::all(px(r)),
        &[BoxShadow { color, offset: Point::default(), blur_radius: px(blur), spread_radius: px(GLOW_SPREAD), inset: false }],
    );
}

fn stroke_points(window: &mut Window, points: &[Point<Pixels>], closed: bool, width: f32, color: Hsla) {
    let mut b = PathBuilder::stroke(px(width));
    b.add_polygon(points, closed);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// The Chronos mark: an hourglass in a gold ring with a tilted orbit. `phase`, in radians, moves the small planet.
fn paint_emblem(window: &mut Window, center: Pt, r: f32, t: &Tokens, phase: f32, orbit_in: f32, turn: f32) {
    let at = |x: f32, y: f32| point(px(center.x + x * r), px(center.y + y * r));
    // The hourglass alone turns, about the core.
    let (turn_sin, turn_cos) = turn.sin_cos();
    let at_glass = |x: f32, y: f32| at(x * turn_cos - y * turn_sin, x * turn_sin + y * turn_cos);
    let c = at(0.0, 0.0);
    let orbit_at = |a: f32| {
        let (ex, ey) = (1.39 * a.cos(), 0.49 * a.sin());
        let (sin, cos) = (-28.0f32).to_radians().sin_cos();
        (ex * cos - ey * sin, ex * sin + ey * cos)
    };
    let orbit: Vec<_> = (0..64)
        .map(|i| {
            let (x, y) = orbit_at(i as f32 / 64.0 * std::f32::consts::TAU);
            at(x, y)
        })
        .collect();
    stroke_points(window, &orbit, true, 1.0, t.idle.opacity(ORBIT_ENTRY_ALPHA_2 * orbit_in));
    disc(window, c, r + 0.5, t.surface);
    let arc = |from: f32, to: f32| -> Vec<Point<Pixels>> {
        (0..=24)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 24.0).to_radians();
                at(a.cos(), a.sin())
            })
            .collect()
    };
    let ring = (r * 0.09).max(1.5);
    stroke_points(window, &arc(-150.0, -30.0), false, ring, t.gold);
    stroke_points(window, &arc(30.0, 150.0), false, ring, t.gold);
    stroke_points(window, &arc(-30.0, 30.0), false, 1.0, t.idle.opacity(ARC_ALPHA_A_4));
    stroke_points(window, &arc(150.0, 210.0), false, 1.0, t.idle.opacity(ARC_ALPHA_B_4));

    let glass = |side: f32| -> PathBuilder {
        let mut b = PathBuilder::stroke(px((r * ARC_STROKE_1).max(ARC_STROKE_2)));
        b.move_to(at_glass(side * 0.36, -0.60));
        b.cubic_bezier_to(at_glass(side * 0.07, -0.05), at_glass(side * 0.36, -0.30), at_glass(side * 0.22, -0.16));
        b.line_to(at_glass(side * 0.07, 0.05));
        b.cubic_bezier_to(at_glass(side * 0.36, 0.60), at_glass(side * 0.22, 0.16), at_glass(side * 0.36, 0.30));
        b
    };
    for side in [-1.0, 1.0] {
        if let Ok(path) = glass(side).build() {
            window.paint_path(path, t.text.opacity(ARC_TEXT_ALPHA));
        }
    }
    let mut sand = PathBuilder::fill();
    sand.move_to(at_glass(-0.23, -0.40));
    sand.curve_to(at_glass(0.23, -0.40), at_glass(0.0, -0.33));
    sand.curve_to(at_glass(0.0, -0.09), at_glass(0.14, -0.20));
    sand.curve_to(at_glass(-0.23, -0.40), at_glass(-0.14, -0.20));
    sand.close();
    sand.move_to(at_glass(-0.24, 0.50));
    sand.curve_to(at_glass(0.0, 0.20), at_glass(-0.09, 0.37));
    sand.curve_to(at_glass(0.24, 0.50), at_glass(0.09, 0.37));
    sand.close();
    if let Ok(path) = sand.build() {
        window.paint_path(path, t.gold);
    }
    for y in [-0.66, 0.66] {
        stroke_points(window, &[at_glass(-0.42, y), at_glass(0.42, y)], false, (r * 0.09).max(1.4), t.gold);
    }
    let (px_, py_) = orbit_at(phase + 0.6);
    disc(window, at(px_, py_), (r * 0.09).max(1.8), t.gold.opacity(orbit_in));
}

/// Everything drawn behind the node cards.
pub(super) struct Backdrop {
    pub(super) graph: Rc<Graph>,
    pub(super) view: View,
    pub(super) t: Tokens,
    pub(super) dark: bool,
    /// Seconds since the graph opened, or `None` when nothing should move.
    pub(super) time: Option<f32>,
    pub(super) selected: Option<Node>,
    pub(super) hovered: Option<Node>,
    /// 0..1: how much of the orbit has faded in. 1 at rest.
    pub(super) orbit_in: f32,
    /// Radians the hourglass has turned. 0 at rest.
    pub(super) turn: f32,
    /// Paths a traversal is lighting, with how strongly each shows.
    pub(super) paths: Vec<(super::traverse::LitPath, f32)>,
}

impl Backdrop {
    fn lit(&self, core_module: Option<usize>, chip: Option<&ChipBox>) -> Lit {
        let on = |focus: Node| match (core_module, chip) {
            (Some(m), _) => on_core_wire(&self.graph, focus, m),
            (_, Some(c)) => on_chip_wire(focus, c),
            _ => false,
        };
        if self.hovered.is_some_and(on) {
            Lit::Hovered
        } else if self.selected.is_some_and(on) {
            Lit::Selected
        } else {
            Lit::No
        }
    }

    pub(super) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let origin = Pt { x: f32::from(bounds.origin.x), y: f32::from(bounds.origin.y) };
        let (view_w, view_h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let graph = &self.graph;
        let view = &self.view;
        let core = graph.core(view_h, view);
        // The faint orbits stay centred on the core over the shared backdrop.
        let arc_color = self.t.orbit.opacity((if self.dark { ORBIT_DRAW_ALPHA_1 } else { ORBIT_DRAW_ALPHA_2 }) * self.orbit_in);
        for r in orbit_radii(graph) {
            ornament::paint_orbit_arc(window, origin.x + core.x, origin.y + core.y, r * view.zoom, -88.0, 88.0, arc_color);
        }
        let mut wires: Vec<(Wire, UnitState, Lit, bool, f32)> = Vec::with_capacity(graph.modules.len() * 3);
        for m in &graph.modules {
            let wire = graph.core_wire(m, view_h, view);
            let fade = offscreen_fade(wire.to.y, view_h);
            if fade > 0.0 {
                wires.push((wire, m.state, self.lit(Some(m.index), None), graph.live && m.running, fade));
            }
        }
        let panel = Rect { x: 0.0, y: 0.0, w: view_w, h: view_h };
        for chip in &graph.chips {
            let wire = graph.chip_wire(chip, view);
            let reach = Rect {
                x: wire.from.x.min(wire.to.x),
                y: wire.from.y.min(wire.to.y),
                w: (wire.to.x - wire.from.x).abs() + chip.rect.w * view.zoom,
                h: (wire.to.y - wire.from.y).abs() + CHIP_H * view.zoom,
            };
            if !reach.overlaps(&panel) {
                continue;
            }
            let flows = graph.live && chip.state == UnitState::Running;
            wires.push((wire, chip.state, self.lit(None, Some(chip)), flows, 1.0));
        }
        wires.sort_by_key(|(_, state, lit, _, _)| (*lit, state_rank(*state)));
        for (wire, state, lit, _, fade) in &wires {
            let layers = wire_layers(&self.t, *state, *lit, self.dark);
            paint_wire(window, origin, wire, *state, *lit, &layers, *fade);
        }
        for (wire, _, _, flows, fade) in &wires {
            if *flows {
                self.paint_particles(window, origin, wire, *fade);
            }
        }
        for (path, strength) in &self.paths {
            self.paint_path(window, origin, view_h, path, *strength);
        }
        let center = Pt { x: origin.x + core.x, y: origin.y + core.y };
        let core_r = graph.core_radius(view);
        let breath = self.time.map_or(0.5, ornament::breath);
        let halo = self.t.gold.opacity(if graph.live { HALO_ALPHA_1 + HALO_ALPHA_2 * breath } else { HALO_ALPHA_3 });
        soft_glow(window, point(px(center.x), px(center.y)), core_r * 0.96, core_r * 1.1, halo);
        let phase = 0.0;
        paint_emblem(window, center, core_r, &self.t, phase, self.orbit_in, self.turn);
    }

    fn paint_path(&self, window: &mut Window, origin: Pt, view_h: f32, path: &super::traverse::LitPath, strength: f32) {
        let graph = &self.graph;
        let Some(module) = graph.module_of(path.to).and_then(|m| graph.modules.iter().find(|b| b.index == m)) else { return };
        let mut wires = vec![graph.core_wire(module, view_h, &self.view)];
        if let Some(chip) = graph.chips.iter().find(|c| c.node == path.to) {
            wires.push(graph.chip_wire(chip, &self.view));
        }
        for (i, wire) in wires.iter().enumerate() {
            let level = path.edges[i] * strength;
            if level <= 0.0 { continue; }
            let layers = trail_layers(&self.t, level, self.dark);
            paint_wire(window, origin, wire, UnitState::Running, Lit::Selected, &layers, 1.0);
            if let Some(head) = path.heads[i] {
                let at = pt(origin, wire.at(head));
                soft_glow(window, at, 2.4, 8.0, self.t.gold.opacity(PARTICLE_GLOW_ALPHA_3 * strength));
                disc(window, at, 2.0, self.t.gold.opacity(strength));
            }
        }
    }

    fn paint_particles(&self, window: &mut Window, origin: Pt, wire: &Wire, fade_out: f32) {
        let count = particle_count(wire.length());
        let time = self.time.unwrap_or(0.0);
        let core = if self.dark { self.t.text } else { self.t.gold };
        for i in 0..count {
            let t = particle_t(time, wire.length(), i, count);
            let fade = (t / 0.08).min((1.0 - t) / 0.08).clamp(0.0, 1.0) * fade_out;
            let center = pt(origin, wire.at(t));
            soft_glow(window, center, 1.8, 6.0, self.t.gold.opacity(PARTICLE_GLOW_ALPHA_3 * fade));
            disc(window, center, 1.5, core.opacity(PARTICLE_CORE_ALPHA_2 * fade));
        }
    }
}

/// Radii of the faint orbits around the core: through the module bodies, through the first
/// column of units, and one further out when the panel has room.
pub(super) fn orbit_radii(graph: &Graph) -> Vec<f32> {
    let Some(card) = graph.modules.first().map(|m| m.rect) else {
        return vec![];
    };
    let inner = card.x + card.w / 2.0 - graph.core_x;
    let units = graph.chips.first().map_or(graph.knee + 8.0, |c| c.rect.x + c.rect.w / 2.0) - graph.core_x;
    let edge = graph.width - SCROLLBAR_ROOM - graph.core_x;
    let mut radii = vec![inner];
    if units > inner + 40.0 && units < edge {
        radii.push(units);
    }
    let outer = edge - 18.0;
    if outer > radii[radii.len() - 1] + 80.0 {
        radii.push(outer);
    }
    radii
}
