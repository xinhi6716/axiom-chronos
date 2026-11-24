use super::geometry::{CONTROLS_GAP, Pt, Rect, View, controls_rect};
use super::layout::Graph;
use gpui_kit::*;

pub(super) const TIP_W: f32 = 260.0;
/// A tooltip is cut off here, so its placement can be worked out before it is measured.
pub(super) const TIP_MAX_H: f32 = 220.0;
const TIP_EDGE: f32 = 8.0;

/// Where a tooltip goes: its corner, and whether that corner is its bottom-left (it grows upward).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TipPlace {
    pub(super) at: Pt,
    pub(super) from_bottom: bool,
}

pub(super) fn draw_labels(
    mut elements: [Option<AnyElement>; 4],
    place: impl FnOnce([(f32, f32); 4], &App) -> ([Rect; 4], Option<AnyElement>) + 'static,
) -> impl IntoElement {
    container_query(move |_, window, cx| {
        let sizes = elements.each_mut().map(|slot| {
            let Some(element) = slot else { return (0.0, 0.0) };
            let size = element.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
            (f32::from(size.width), f32::from(size.height))
        });
        let (boxes, tooltip) = place(sizes, cx);
        div().size_full()
            .children(elements.into_iter().zip(boxes).filter_map(|(slot, rect)| {
                let mut element = slot.filter(|_| rect.w > 0.0 && rect.h > 0.0)?;
                Some(canvas(
                    move |bounds, window, cx| {
                        element.prepaint_at(bounds.origin, window, cx);
                        element
                    },
                    |_, mut element, window, cx| element.paint(window, cx),
                ).absolute().left(px(rect.x)).top(px(rect.y)).w(px(rect.w)).h(px(rect.h)))
            }))
            .children(tooltip)
    }).absolute()
}

/// The tooltip envelope after clamping to the panel, measured at its tallest.
/// Panel edges are valid placements: a mandatory inset can force a tooltip
/// into the module column even when there is enough room along the edge.
pub(super) fn tip_rect(place: TipPlace, width: f32, height: f32) -> Rect {
    let top = if place.from_bottom { place.at.y - TIP_MAX_H } else { place.at.y };
    Rect {
        x: place.at.x.min(width - TIP_W).max(0.0),
        y: top.min(height - TIP_MAX_H).max(0.0),
        w: TIP_W,
        h: TIP_MAX_H,
    }
}

/// Try the requested position and obstacle boundaries. In a crowded panel,
/// minimize total overlap area, then distance; always return a finite placement.
fn free_box(at: Pt, panel: (f32, f32), size: (f32, f32), obstacles: &[Rect]) -> Rect {
    let (w, h) = size;
    let clamp_x = |x: f32| x.clamp(0.0, (panel.0 - w).max(0.0));
    let clamp_y = |y: f32| y.clamp(0.0, (panel.1 - h).max(0.0));
    let mut xs = vec![clamp_x(at.x), clamp_x(0.0), clamp_x(panel.0)];
    let mut ys = vec![clamp_y(at.y), clamp_y(0.0), clamp_y(panel.1)];
    for r in obstacles {
        xs.extend([clamp_x(r.x - w - TIP_EDGE), clamp_x(r.right() + TIP_EDGE),
            clamp_x(r.x - w), clamp_x(r.x), clamp_x(r.right() - w), clamp_x(r.right())]);
        ys.extend([clamp_y(r.y - h - TIP_EDGE), clamp_y(r.bottom() + TIP_EDGE),
            clamp_y(r.y - h), clamp_y(r.y), clamp_y(r.bottom() - h), clamp_y(r.bottom())]);
    }
    xs.sort_by(f32::total_cmp);
    xs.dedup();
    ys.sort_by(f32::total_cmp);
    ys.dedup();
    let score = |r: Rect| {
        let overlap = obstacles.iter().map(|o|
            (r.right().min(o.right()) - r.x.max(o.x)).max(0.0)
                * (r.bottom().min(o.bottom()) - r.y.max(o.y)).max(0.0)).sum::<f32>();
        (overlap, (r.x - at.x).powi(2) + (r.y - at.y).powi(2))
    };
    let mut best = Rect { x: clamp_x(at.x), y: clamp_y(at.y), w, h };
    let mut best_score = score(best);
    if best_score.0 == 0.0 { return best; }
    for x in xs {
        for &y in &ys {
            let candidate = Rect { x, y, w, h };
            let candidate_score = score(candidate);
            if candidate_score < best_score { best = candidate; best_score = candidate_score; }
        }
    }
    best
}

/// All drawn nodes, the entire module-list column and the zoom controls.
pub(super) fn label_obstacles(graph: &Graph, view: View, core: Pt, panel: (f32, f32)) -> Vec<Rect> {
    let radius = graph.core_radius(&view);
    let mut obstacles: Vec<_> = graph.modules.iter().map(|m| view.rect(m.rect))
        .chain(graph.chips.iter().map(|c| view.rect(c.rect))).collect();
    if let Some(column) = graph.modules.iter().map(|m| view.rect(m.rect)).reduce(|a, b| a.union(&b)) {
        obstacles.push(Rect { y: 0.0, h: panel.1, ..column });
    }
    obstacles.push(Rect { x: core.x - radius, y: core.y - radius, w: radius * 2.0, h: radius * 2.0 });
    let c = controls_rect(panel.0, panel.1);
    obstacles.push(Rect { x: c.x - CONTROLS_GAP, y: c.y - CONTROLS_GAP,
        w: c.w + CONTROLS_GAP * 2.0, h: c.h + CONTROLS_GAP * 2.0 });
    obstacles
}

/// Pure placement for caption/status, research, dual core and paper, in panel pixels.
pub(super) fn label_boxes(graph: &Graph, view: View, core: Pt, panel: (f32, f32), sizes: [(f32, f32); 4]) -> [Rect; 4] {
    let radius = graph.core_radius(&view);
    let mut obstacles = label_obstacles(graph, view, core, panel);
    std::array::from_fn(|i| {
        let (w, h) = sizes[i];
        if w <= 0.0 || h <= 0.0 { return Rect::default(); }
        let at = match i {
            0 => Pt { x: core.x - w / 2.0, y: core.y + radius + TIP_EDGE },
            1 => Pt { x: core.x - radius - w - TIP_EDGE, y: core.y - h / 2.0 },
            2 => Pt { x: core.x - w / 2.0, y: core.y - radius - h - TIP_EDGE },
            _ => Pt { x: core.x - w / 2.0, y: core.y + radius + sizes[0].1 + TIP_EDGE * 2.0 },
        };
        let rect = free_box(at, panel, (w, h), &obstacles);
        if i > 0 && obstacles.iter().any(|o| o.overlaps(&rect)) { return Rect::default(); }
        obstacles.push(rect);
        rect
    })
}

pub(super) fn place_tip_avoiding(at: Pt, node: Rect, panel: (f32, f32), tip_size: (f32, f32), obstacles: &[Rect]) -> Rect {
    let c = controls_rect(panel.0, panel.1);
    let mut obstacles = obstacles.to_vec();
    if !obstacles.contains(&node) { obstacles.push(node); }
    let controls = Rect { x: c.x - CONTROLS_GAP, y: c.y - CONTROLS_GAP,
        w: c.w + CONTROLS_GAP * 2.0, h: c.h + CONTROLS_GAP * 2.0 };
    if !obstacles.contains(&controls) { obstacles.push(controls); }
    free_box(at, panel, tip_size, &obstacles)
}

pub(super) fn place_tip(at: Pt, node: Rect, width: f32, height: f32, obstacles: &[Rect]) -> TipPlace {
    let r = place_tip_avoiding(at, node, (width, height), (TIP_W, TIP_MAX_H), obstacles);
    TipPlace { at: Pt { x: r.x, y: r.y }, from_bottom: false }
}
