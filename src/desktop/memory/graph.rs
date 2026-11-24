//! The memory's place in the knowledge graph. Opening a memory reads its node, and a new graph
//! revision writes it: either way the edges to its neighbours light one after another, each
//! neighbour lights as the light reaches it, and a strip of stages (read, follow links, ready)
//! advances with it. The open row in the list stays highlighted as the node being read. At rest
//! the path stays softly lit; under reduced motion or a frozen clock it is drawn at rest at once.
use super::*;
use crate::desktop::motion::{self, Driver, Trail};
use crate::desktop::theme::field_tokens::{self, HALVE, TRANSPARENT};
use crate::desktop::theme::Tokens;
use std::f32::consts::{PI, TAU};
use std::time::Instant;

pub(super) const G: Table = &[
    ("Read", "讀取"),
    ("Follow links", "追蹤連結"),
    ("Ready", "完成"),
    ("Linked notes", "相連節點"),
];

const STAGES: [&str; 3] = ["Read", "Follow links", "Ready"];
/// The ring of neighbours, as shares of the field's width and height.
const RING: (f32, f32) = (0.36, 0.32);
const FIELD_HEIGHT: f32 = 150.0;
const NODE: f32 = 7.0;
const CENTER: f32 = 11.0;
const HEAD: f32 = 4.0;
/// A caption's line box as a multiple of its font size.
const NAME_LINE: f32 = 1.4;
/// Up to this many neighbours carry a name on the field; more would crowd the ring.
const NAMED_MAX: usize = 8;
const NAME_WIDTH: f32 = 112.0;
/// The stamp on the list row of the memory being read.
pub(super) const OPEN_MARK: Pixels = field_tokens::OPEN_MARK;

/// The traversal of the open memory's graph, keyed by the memory and its graph revision.
#[derive(Default)]
pub(super) struct Reading {
    key: Option<(i64, i64)>,
    trail: Trail,
    /// The window's height at the last frame, which decides whether the graph has room.
    room: f32,
}

/// The shortest window that shows the graph beside a memory's text and its actions; below it the
/// graph steps aside so Correct and Delete stay on screen.
pub(super) const GRAPH_ROOM: f32 = 680.0;

pub(super) fn has_room(window_height: f32) -> bool {
    window_height.is_finite() && window_height >= GRAPH_ROOM
}

/// Whether the memory has links in the graph, so there is a path to light.
fn linked(entry: &MemoryEntry) -> bool {
    entry.graph.as_ref().is_some_and(|g| !g.neighbours.is_empty())
}

impl Reading {
    /// Starts a traversal when another memory is opened or the open one's graph is rewritten.
    pub(super) fn follow(&mut self, entry: Option<&MemoryEntry>, now: Instant) -> bool {
        let key = entry.filter(|e| linked(e)).and_then(|e| e.graph.as_ref().map(|g| (e.id, g.revision)));
        if key == self.key {
            return false;
        }
        self.key = key;
        self.trail = entry.filter(|e| linked(e)).and_then(|e| e.graph.as_ref()).map_or_else(Trail::default, |g| Trail::start(g.neighbours.len(), now));
        true
    }

    pub(super) fn tick(&mut self, entry: Option<&MemoryEntry>, reduce: bool, window: &mut Window, cx: &App) {
        self.room = f32::from(window.viewport_size().height);
        self.follow(entry, motion::now(cx));
        let mut frames = Driver::new(reduce, cx);
        frames.track(&self.trail);
        frames.finish(window);
    }
}

/// Which stage the strip shows: reading until the first link lights, following links, then ready.
pub(super) fn stage(reached: usize, steps: usize) -> usize {
    if reached > steps {
        2
    } else if reached > 1 {
        1
    } else {
        0
    }
}

/// How far a name sits from its node's centre: below a node in the lower half, above one in the
/// upper half, so a name never lies across the edge that leads to its node.
pub(super) fn name_offset(y: f32, line: f32) -> f32 {
    if y < 0.5 { -(NODE + line) } else { NODE }
}

/// Where neighbour `index` of `n` sits, as shares of the field.
pub(super) fn spot(index: usize, n: usize) -> (f32, f32) {
    let angle = index as f32 / n.max(1) as f32 * TAU - PI / 2.0;
    (0.5 + RING.0 * angle.cos(), 0.5 + RING.1 * angle.sin())
}

struct Lit {
    edges: Vec<f32>,
    heads: Vec<Option<f32>>,
    reached: usize,
}

fn lit(trail: &Trail, n: usize, now: Instant, still: bool) -> Lit {
    Lit {
        edges: (0..n).map(|i| trail.level(i, now, still)).collect(),
        heads: (0..n).map(|i| trail.head(i, now, still)).collect(),
        reached: trail.reached(now, still),
    }
}

fn paint_field(window: &mut Window, bounds: Bounds<Pixels>, lit: &Lit, t: &Tokens) {
    let (ox, oy, w, h) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y), f32::from(bounds.size.width), f32::from(bounds.size.height));
    let at = |(x, y): (f32, f32)| (ox + x * w, oy + y * h);
    let center = at((0.5, 0.5));
    let n = lit.edges.len();
    let line = |window: &mut Window, from: (f32, f32), to: (f32, f32), width: f32, color: Hsla| {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(point(px(from.0), px(from.1)));
        path.line_to(point(px(to.0), px(to.1)));
        if let Ok(path) = path.build() { window.paint_path(path, color); }
    };
    let square = |window: &mut Window, (x, y): (f32, f32), side: f32, color: Hsla| {
        window.paint_quad(gpui_kit::fill(Bounds { origin: point(px(x - side / HALVE), px(y - side / HALVE)), size: size(px(side), px(side)) }, color));
    };
    for i in 0..n {
        let end = at(spot(i, n));
        line(window, center, end, 1.0, t.orbit);
        if lit.edges[i] > 0.0 {
            line(window, center, end, 1.8, t.gold.opacity(lit.edges[i]));
        }
        if let Some(head) = lit.heads[i] {
            square(window, (motion::lerp(center.0, end.0, head), motion::lerp(center.1, end.1, head)), HEAD, t.gold);
        }
        square(window, end, NODE, if lit.reached > i + 1 { t.gold } else { t.idle });
    }
    square(window, center, CENTER, t.gold);
}

/// The graph of the open memory, or nothing when it has no links.
pub(super) fn panel(entry: &MemoryEntry, reading: &Reading, reduce: bool, cx: &App) -> Option<AnyElement> {
    let graph = entry.graph.as_ref().filter(|_| linked(entry) && has_room(reading.room))?;
    let (t, d) = (cx.tokens(), theme::density(cx));
    let n = graph.neighbours.len();
    let still = reduce || motion::lands_at_once(cx);
    let lit = lit(&reading.trail, n, motion::now(cx), still);
    let current = stage(lit.reached, n);
    let linked = lit.reached.saturating_sub(1).min(n);
    let mut strip = h_flex().id("memory-graph-stages").test_support().flex_none().gap(theme::space(d, Step::Xs)).items_center()
        .text_size(theme::font(d, TypeSize::Caption));
    for (i, name) in STAGES.iter().enumerate() {
        if i > 0 { strip = strip.child(div().text_color(t.muted).child("›")); }
        strip = strip.child(div().id(("memory-graph-stage", i)).test_support()
            .text_color(if i <= current { t.text } else { t.muted })
            .border_b_2().border_color(if i == current { t.gold } else { t.surface.opacity(TRANSPARENT) })
            .child(tr(cx, G, name)));
    }
    strip = strip.child(div().flex_1()).child(div().text_color(t.muted).child(format!("{} {linked}/{n}", tr(cx, G, "Linked notes"))));
    let line = f32::from(theme::font(d, TypeSize::Caption)) * NAME_LINE;
    let names = (n <= NAMED_MAX).then(|| graph.neighbours.iter().enumerate().map(|(i, neighbour)| {
        let (x, y) = spot(i, n);
        let name: SharedString = if neighbour.label.trim().is_empty() { neighbour.key.clone().into() } else { neighbour.label.clone().into() };
        div().id(("memory-graph-node", i)).test_support().absolute().left(relative(x)).top(relative(y))
            .ml(px(-NAME_WIDTH / HALVE)).mt(px(name_offset(y, line))).w(px(NAME_WIDTH)).flex().justify_center()
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap()
                .text_size(theme::font(d, TypeSize::Caption))
                .text_color(if lit.reached > i + 1 { t.text } else { t.muted })
                .child(name.clone()).test_text(name))
    }).collect::<Vec<_>>()).unwrap_or_default();
    let field_tokens = t.clone();
    Some(v_flex().id(("memory-graph", entry.id as u64)).test_support().flex_none().gap(theme::space(d, Step::Sm))
        .child(strip)
        .child(div().relative().w_full().h(px(FIELD_HEIGHT)).flex_none().overflow_hidden()
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint_field(window, bounds, &lit, &field_tokens)).absolute().inset_0().size_full())
            .children(names))
        .into_any_element())
}

#[cfg(test)]
mod tests {
    use super::{has_room, linked, name_offset, spot, stage, Reading, GRAPH_ROOM, NAMED_MAX, NODE};
    use crate::desktop::model::MemoryEntry;
    use crate::desktop::motion::{TRAIL_MAX, TRAIL_REST};
    use crate::desktop::motion::Settling as _;
    use crate::service::protocol::{GraphRef, Neighbour};
    use std::prelude::v1::test;
    use std::time::Instant;

    fn entry(id: i64, revision: i64, neighbours: usize) -> MemoryEntry {
        let neighbour = |i: usize| Neighbour { key: format!("file:{i}"), kind: "file".into(), label: format!("n{i}"), edge: "about".into(), outgoing: true };
        MemoryEntry {
            id, title: "t".into(), body: "b".into(), project: "p".into(), wish: "".into(), confirmed: "".into(), corrected: false, stale: false,
            graph: Some(GraphRef { key: format!("entry:{id}"), kind: "entry".into(), source: None, status: "active".into(), revision, neighbours: (0..neighbours).map(neighbour).collect(), omitted: 0 }),
        }
    }

    #[test]
    fn opening_a_memory_reads_its_node_and_lights_its_links_in_order_to_rest() {
        let start = Instant::now();
        let mut reading = Reading::default();
        let open = entry(7, 1, 3);
        assert!(reading.follow(Some(&open), start), "opening a memory starts a traversal");
        assert!(!reading.follow(Some(&open), start), "a repaint does not restart it");
        let step = reading.trail.step();
        let mid = start + step / 2;
        assert!(reading.trail.level(0, mid, false) > 0.0 && reading.trail.level(1, mid, false) == 0.0, "edges light in order");
        assert_eq!(stage(reading.trail.reached(mid, false), 3), 0, "the strip reads");
        assert_eq!(stage(reading.trail.reached(start + step * 2, false), 3), 1, "then follows links");
        let end = start + reading.trail.duration();
        assert!(reading.trail.settled(end, false), "a settled end state");
        assert!(reading.trail.duration() <= TRAIL_MAX, "within its token");
        assert_eq!(stage(reading.trail.reached(end, false), 3), 2, "and ends ready");
        for i in 0..3 { assert_eq!(reading.trail.level(i, end, false), TRAIL_REST); }
    }

    #[test]
    fn a_new_graph_revision_writes_the_node_and_lights_the_path_again() {
        let start = Instant::now();
        let mut reading = Reading::default();
        assert!(reading.follow(Some(&entry(7, 1, 2)), start));
        assert!(reading.follow(Some(&entry(7, 2, 2)), start), "a write restarts the traversal");
        assert!(reading.follow(Some(&entry(8, 2, 2)), start), "so does opening another memory");
        assert!(reading.follow(None, start));
        assert_eq!(reading.trail.reached(start, false), 0, "nothing open, nothing lit");
        assert!(!reading.follow(Some(&entry(9, 1, 0)), start), "a memory without links has no traversal");
        assert!(!linked(&entry(9, 1, 0)));
    }

    #[test]
    fn reduced_motion_draws_the_links_at_rest_at_once() {
        let start = Instant::now();
        let mut reading = Reading::default();
        reading.follow(Some(&entry(7, 1, 4)), start);
        assert!(reading.trail.settled(start, true));
        assert_eq!(stage(reading.trail.reached(start, true), 4), 2);
        for i in 0..4 { assert_eq!(reading.trail.level(i, start, true), TRAIL_REST); }
    }

    #[test]
    fn a_short_window_keeps_the_memory_s_actions_and_drops_the_graph() {
        assert!(!has_room(600.0), "800x600: Correct and Delete stay on screen");
        assert!(has_room(700.0), "1100x700 shows the graph");
        assert!(has_room(GRAPH_ROOM));
        assert!(!has_room(f32::NAN));
    }

    #[test]
    fn neighbours_sit_on_a_ring_inside_the_field() {
        for n in [1, 2, NAMED_MAX, 24] {
            for i in 0..n {
                let (x, y) = spot(i, n);
                assert!((0.1..=0.9).contains(&x) && (0.1..=0.9).contains(&y), "{i}/{n} at {x},{y}");
            }
        }
        assert!(name_offset(0.2, 17.0) + 17.0 <= -NODE + 0.01, "a name above its node ends before the node");
        assert_eq!(name_offset(0.8, 17.0), NODE, "a name below its node starts after it");
        let (x, y) = spot(0, 4);
        assert!((x - 0.5).abs() < 1e-4 && (y - 0.18).abs() < 1e-4, "the first neighbour sits on top");
    }
}
