use super::*;
use crate::desktop::ornament::Box2;
    pub struct Scene {
        pub labels: Vec<(&'static str, Box2)>,
        pub nodes: Vec<(String, Box2)>,
        pub module_list: Box2,
        pub tooltip: Box2,
        pub schema: Box2,
    }

    fn box2(r: Rect) -> Box2 { Box2 { x: r.x, y: r.y, w: r.w, h: r.h } }

    pub fn demo_scene(panel: (f32, f32), sizes: [(f32, f32); 4], tip_size: (f32, f32)) -> Result<Scene, &'static str> {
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
        let schema_index = run.modules.iter().position(|m| m.id.as_ref() == "schema").expect("schema regression fixture");
        let schema = view.rect(graph.rect_of(Node::Module(schema_index)).unwrap());
        let neighbour = view.rect(graph.rect_of(Node::Module(schema_index - 1)).unwrap());
        let obstacles: Vec<_> = nodes.iter().map(|(_, r)| *r).chain(labels).chain([module_list]).collect();
        assert_eq!(tip_size, (TIP_W, TIP_MAX_H), "probe must use the rendered tooltip envelope");
        let tooltip = tip_rect(super::place_tip(Pt { x: neighbour.x, y: neighbour.bottom() + 6.0 },
            neighbour, panel.0, panel.1, &obstacles), panel.0, panel.1);
        Ok(Scene {
            labels: ["CHRONOS caption and status", "research emblem", "Astra/Argon dual", "Write paper"].into_iter().zip(labels.map(box2)).collect(),
            nodes: nodes.into_iter().map(|(name, r)| (name, box2(r))).collect(),
            module_list: box2(module_list), tooltip: box2(tooltip), schema: box2(schema),
        })
    }


pub fn place_tip(at: (f32, f32), node: Box2, panel: (f32, f32), size: (f32, f32), obstacles: &[Box2]) -> Result<Box2, &'static str> {
    let rect = |b: Box2| Rect { x: b.x, y: b.y, w: b.w, h: b.h };
    let obstacles: Vec<_> = obstacles.iter().copied().map(rect).collect();
    Ok(box2(super::labels::place_tip_avoiding(Pt { x: at.0, y: at.1 }, rect(node), panel, size, &obstacles)))
}
