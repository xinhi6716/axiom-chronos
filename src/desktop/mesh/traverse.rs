//! The traversal over the mesh: when a node is read (opened) or written (its unit starts work),
//! the wires from the core to it glow edge by edge, the node lights as the path reaches it, and a
//! strip names the path and advances with it. At rest the path stays softly lit.
use super::layout::{Graph, Node};
use crate::desktop::model::{AppState, UnitState};
use crate::desktop::motion::{self, Trail, TRAIL_REST};
use crate::desktop::theme::{self, Density, Step, Tokens, TypeSize};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::*;
use std::time::Instant;

/// The widest share of the graph the strip may take, and how opaque its backing is.
const STRIP_SHARE: f32 = 0.6;
const STRIP_BACKING: f32 = 0.92;

/// How many edges lead from the core to a node: one to a module, two to a unit through its module.
pub(super) fn depth(node: Node) -> usize {
    match node {
        Node::Core => 0,
        Node::Module(_) => 1,
        Node::Unit(_) | Node::Folded(..) => 2,
    }
}

/// A path being lit: the node it reaches, each edge's glow and the light's head on an edge still lighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LitPath {
    pub to: Node,
    pub edges: [f32; 2],
    pub heads: [Option<f32>; 2],
}

pub(super) fn lit_path(trail: &Trail, to: Node, now: Instant, reduce: bool) -> LitPath {
    LitPath {
        to,
        edges: [trail.level(0, now, reduce), trail.level(1, now, reduce)],
        heads: [trail.head(0, now, reduce), trail.head(1, now, reduce)],
    }
}

/// Whether the light has reached `node`, so it may light up.
pub(super) fn reached(trail: &Trail, node: Node, now: Instant, reduce: bool) -> bool {
    trail.reached(now, reduce) > depth(node)
}

/// Notes in the shared book which units of the shown run are at work, and returns the writes of
/// that run that still show with the frame's moment. The checklist reads the same book and
/// moment, so both play one traversal.
pub(crate) fn note_writes(state: &Entity<AppState>, cx: &mut App) -> (Vec<(SharedString, Instant)>, Instant) {
    let now = motion::now(cx);
    let working = state.read(cx).run().map(|run| {
        (run.session.clone(), run.units.iter().map(|u| (u.id.clone(), u.state == UnitState::Running)).collect::<Vec<_>>())
    });
    let book = cx.default_global::<motion::Writes>();
    let (moment, _) = book.moment(now);
    let Some((session, working)) = working else { return (vec![], moment) };
    book.observe(&session, working, moment);
    (book.showing(&session, moment), moment)
}

/// How brightly a write lights `node`: the written unit once the light reaches it, its module
/// at rest once the first edge has lit.
pub(super) fn write_glow(graph: &Graph, writes: &[(Node, Instant)], node: Node, now: Instant, reduce: bool) -> f32 {
    writes.iter().map(|(to, at)| {
        if node == *to {
            motion::writes::level(*at, depth(*to), now, reduce)
        } else if Some(node) == graph.module_of(*to).map(Node::Module) {
            TRAIL_REST * motion::writes::level(*at, depth(node), now, reduce)
        } else {
            0.0
        }
    }).fold(0.0, f32::max)
}

/// The names along the path, from the core to the node.
pub(super) fn path_names(graph: &Graph, run: &crate::desktop::model::Run, to: Node) -> Vec<SharedString> {
    let mut names: Vec<SharedString> = vec!["Chronos".into()];
    if let Some(module) = graph.module_of(to).and_then(|m| run.modules.get(m)) {
        names.push(module.id.clone());
    }
    if let Node::Unit(u) = to {
        if let Some(unit) = run.units.get(u) { names.push(unit.id.clone()); }
    }
    names
}

/// The stage strip: the path's names in order, lit as the traversal reaches each. A write that
/// still shows holds it over a read path, so the strip always names what the graph is lighting.
pub(super) fn strip(names: &[SharedString], reached: usize, t: &Tokens, d: Density) -> impl IntoElement {
    let mut row = div().id("mesh-trail").test_support().absolute().top(theme::space(d, Step::Sm)).left(theme::space(d, Step::Sm))
        .flex().flex_row().items_center().gap(theme::space(d, Step::Xs)).max_w(relative(STRIP_SHARE)).overflow_hidden()
        .px(theme::space(d, Step::Sm)).py(theme::space(d, Step::Xs)).bg(t.surface.opacity(STRIP_BACKING)).border_1().border_color(t.border)
        .text_size(theme::font(d, TypeSize::Caption));
    for (i, name) in names.iter().enumerate() {
        if i > 0 { row = row.child(div().flex_none().text_color(t.muted).child("›")); }
        let on = i < reached;
        row = row.child(div().id((if on { "mesh-trail-reached" } else { "mesh-trail-step" }, i)).test_support().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap()
            .text_color(if on { t.text } else { t.muted })
            .border_b_2().border_color(if on { t.gold } else { gpui_kit::transparent_black() })
            .child(name.clone().test_text(name.clone())));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_unit_lies_two_edges_from_the_core_and_lights_when_the_path_reaches_it() {
        assert_eq!(depth(Node::Core), 0);
        assert_eq!(depth(Node::Module(3)), 1);
        assert_eq!(depth(Node::Unit(7)), 2);
        let start = Instant::now();
        let trail = Trail::start(depth(Node::Unit(7)), start);
        assert!(!reached(&trail, Node::Unit(7), start, false), "dark until the path arrives");
        assert!(reached(&trail, Node::Module(1), start + trail.step(), false), "the module lights after the first edge");
        assert!(!reached(&trail, Node::Unit(7), start + trail.step(), false));
        assert!(reached(&trail, Node::Unit(7), start + trail.duration(), false), "lit at rest");
        assert!(reached(&trail, Node::Unit(7), start, true), "reduced motion lights it at once");
        let p = lit_path(&trail, Node::Unit(7), start + trail.step() / 2, false);
        assert!(p.edges[0] > 0.0 && p.edges[1] == 0.0, "edges glow in order: {p:?}");
        assert!(p.heads[0].is_some() && p.heads[1].is_none());
    }
}
