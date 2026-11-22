use super::geometry::{Pt, Rect, clamp_view};
use super::labels::{TIP_MAX_H, TIP_W, label_boxes, tip_rect};
use super::layout::{initial_view, panel_layout};
use crate::desktop::model::Selection;

use crate::desktop::ornament::Box2;

pub struct Scene {
    pub labels: Vec<(&'static str, Box2)>,
    pub nodes: Vec<(String, Box2)>,
    pub module_list: Box2,
    pub tooltips: Vec<(String, Box2)>,
    pub zoom: f32,
}

fn box2(r: Rect) -> Box2 { Box2 { x: r.x, y: r.y, w: r.w, h: r.h } }

pub fn demo_scene(panel: (f32, f32), sizes: [(f32, f32); 4], tip_size: (f32, f32)) -> Scene {
    let run = super::super::demo::sample_run();
    let graph = panel_layout(&run, panel.0, panel.1, &Selection::None);
    let view = clamp_view(initial_view(&graph, panel.0, panel.1), graph.content(), panel.0, panel.1);
    let core = graph.core(panel.1, &view);
    let radius = graph.core_radius(&view);
    let labels = label_boxes(&graph, view, core, panel, sizes);
    let mut nodes: Vec<_> = graph.modules.iter().map(|m| (format!("module:{}", run.modules[m.index].id), view.rect(m.rect)))
        .chain(graph.chips.iter().map(|c| (format!("{:?}", c.node), view.rect(c.rect)))).collect();
    nodes.push(("core disc".into(), Rect { x: core.x - radius, y: core.y - radius, w: radius * 2.0, h: radius * 2.0 }));
    let column = graph.modules.iter().map(|m| view.rect(m.rect)).reduce(|a, b| a.union(&b)).expect("demo module column");
    let module_list = Rect { y: 0.0, h: panel.1, ..column };
    let obstacles: Vec<_> = nodes.iter().map(|(_, r)| *r).chain(labels).chain([module_list]).collect();
    assert_eq!(tip_size, (TIP_W, TIP_MAX_H), "probe must use the rendered tooltip envelope");
    let tooltips = graph.modules.iter().map(|m| {
        let anchor = view.rect(m.rect);
        let place = super::labels::place_tip(Pt { x: anchor.x, y: anchor.bottom() + 6.0 }, anchor, panel.0, panel.1, &obstacles);
        (format!("module:{}", run.modules[m.index].id), box2(tip_rect(place, panel.0, panel.1)))
    }).collect();
    Scene {
        labels: ["CHRONOS caption and status", "research emblem", "Astra/Argon dual", "Write paper"].into_iter().zip(labels.map(box2)).collect(),
        nodes: nodes.into_iter().map(|(name, r)| (name, box2(r))).collect(),
        module_list: box2(module_list),
        tooltips,
        zoom: view.zoom,
    }
}

pub fn place_tip(at: (f32, f32), node: Box2, panel: (f32, f32), size: (f32, f32), obstacles: &[Box2]) -> Box2 {
    let rect = |b: Box2| Rect { x: b.x, y: b.y, w: b.w, h: b.h };
    let obstacles: Vec<_> = obstacles.iter().copied().map(rect).collect();
    box2(super::labels::place_tip_avoiding(Pt { x: at.0, y: at.1 }, rect(node), panel, size, &obstacles))
}
