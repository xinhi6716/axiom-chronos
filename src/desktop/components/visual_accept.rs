const PANELS: [(f32, f32); 2] = [(1100.0, 700.0), (1920.0, 1080.0)];
use crate::desktop::{demo, mesh::visual_test_support, ornament::Box2};
const LABEL_SIZES: [(f32, f32); 4] = [(110.0, 40.0), (92.0, 92.0), (180.0, 120.0), (130.0, 34.0)];
const AGREED_TIP_SIZE: (f32, f32) = (260.0, 220.0);

fn overlaps(a: Box2, b: Box2) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn inside(r: Box2, panel: (f32, f32)) -> bool {
    [r.x, r.y, r.w, r.h].into_iter().all(f32::is_finite)
        && r.w > 0.0 && r.h > 0.0 && r.x >= 0.0 && r.y >= 0.0
        && r.x + r.w <= panel.0 && r.y + r.h <= panel.1
}

#[test]
fn graph_labels_do_not_collide() {
    let mut failures = Vec::new();
    for panel in PANELS {
        let scene = visual_test_support::demo_scene(panel, LABEL_SIZES, AGREED_TIP_SIZE);
        let repeated = visual_test_support::demo_scene(panel, LABEL_SIZES, AGREED_TIP_SIZE);
        assert_eq!(scene.labels, repeated.labels, "pure placement must be deterministic at {panel:?}");
        assert_eq!(scene.tooltips, repeated.tooltips, "tooltip placement must be deterministic at {panel:?}");
        assert_eq!(scene.labels.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            ["CHRONOS caption and status", "research emblem", "Astra/Argon dual", "Write paper"]);
        for ((name, rect), expected_size) in scene.labels.iter().zip(LABEL_SIZES) {
            assert_eq!((rect.w, rect.h), expected_size, "{name} must retain its supplied size");
        }
        assert!(!scene.nodes.is_empty(), "collision assertions need the demo nodes");
        assert_eq!(scene.nodes.iter().filter(|(name, _)| name.starts_with("module:")).count(),
            demo::sample_run().modules.len(), "all module cards must be collision obstacles");
        assert!(scene.nodes.iter().any(|(name, _)| name.starts_with("Unit(")), "unit chips must be collision obstacles");
        assert!(scene.nodes.iter().any(|(name, _)| name == "core disc"), "core disc must be a collision obstacle");
        assert_eq!((scene.module_list.y, scene.module_list.h), (0.0, panel.1),
            "exclude the whole module-list column, including gaps between cards");
        assert!(inside(scene.module_list, panel), "module-list exclusion must have real, in-panel geometry");
        for (name, rect) in &scene.nodes {
            assert!([rect.x, rect.y, rect.w, rect.h].into_iter().all(f32::is_finite)
                && rect.w > 0.0 && rect.h > 0.0, "invalid obstacle {name}: {rect:?}");
            if name.starts_with("module:") {
                assert!(rect.x >= scene.module_list.x
                    && rect.x + rect.w <= scene.module_list.x + scene.module_list.w,
                    "{panel:?}: module-list exclusion must cover {name}");
            }
        }
        let labels = scene.labels;
        assert_eq!(labels.len(), 4, "all H3 labels must be present");
        if !inside(labels[0].1, panel) {
            failures.push(format!("{panel:?}: CHRONOS caption/status outside panel: {:?}", labels[0].1));
        }
        for (i, (name, rect)) in labels.iter().enumerate() {
            if !inside(*rect, panel) { failures.push(format!("{panel:?}: {name} outside panel: {rect:?}")); }
            assert!([rect.x, rect.y, rect.w, rect.h].into_iter().all(f32::is_finite),
                "{panel:?}: {name} must have finite geometry: {rect:?}");
            assert!(rect.w > 0.0 && rect.h > 0.0, "{name} must not disappear to avoid collisions");
            for (other, other_rect) in &labels[i + 1..] {
                if overlaps(*rect, *other_rect) { failures.push(format!("{panel:?}: {name} intersects {other}")); }
            }
            for (node, node_rect) in &scene.nodes {
                if overlaps(*rect, *node_rect) { failures.push(format!("{panel:?}: {name} intersects node {node}")); }
            }
            if overlaps(*rect, scene.module_list) { failures.push(format!("{panel:?}: {name} intersects module list column")); }
        }
    }
    assert!(failures.is_empty(), "H3 label placement:\n{}", failures.join("\n"));
    let formatted = include_str!("../mesh.rs").replace(".graph_view(", ".graph_view (");
    let production = formatted.split("#[cfg(test)]").next().unwrap();
    for fixed_offset in ["RESEARCH_POSITION_", "DUAL_POSITION_", "CORE_LABEL_POSITION_"] {
        assert!(!production.contains(fixed_offset), "renderer still uses fixed offset {fixed_offset}");
    }
    let render = production.split_once("impl Render for Mesh {")
        .expect("Mesh must retain its renderer").1;
    assert!(render.contains(".graph_view("), "the Run renderer must draw the graph view");
    let graph_view = production.split_once("    fn graph_view(")
        .expect("graph renderer must exist").1.split("\n    fn ").next().unwrap();
    assert!(graph_view.contains("label_boxes("),
        "the renderer must use the same pure label_boxes function as the geometry probe");
}

#[test]
fn tooltip_stays_off_nodes_and_labels() {
    let mut failures = Vec::new();
    for panel in PANELS {
        let scene = visual_test_support::demo_scene(panel, LABEL_SIZES, AGREED_TIP_SIZE);
        let modules = demo::sample_run().modules.len();
        assert_eq!(scene.labels.len(), LABEL_SIZES.len(), "tooltip must avoid every visible label");
        assert_eq!(scene.nodes.iter().filter(|(name, _)| name.starts_with("module:")).count(),
            modules, "tooltip must avoid every module, not only its anchor");
        assert_eq!(scene.tooltips.len(), modules, "every module is a tooltip anchor");
        for (anchor, tooltip) in &scene.tooltips {
            assert_eq!((tooltip.w, tooltip.h), AGREED_TIP_SIZE);
            if !inside(*tooltip, panel) { failures.push(format!("{panel:?}: tooltip for {anchor} leaves the panel")); }
            for (name, rect) in scene.nodes.iter().map(|(name, r)| (name.as_str(), *r))
                .chain(scene.labels.iter().map(|(name, r)| (*name, *r)))
                .chain([("module list column", scene.module_list)])
            {
                if overlaps(*tooltip, rect) { failures.push(format!("{panel:?}: tooltip for {anchor} intersects {name}")); }
            }
        }
    }
    assert!(failures.is_empty(), "H3 place_tip:\n{}", failures.join("\n"));
}

#[test]
fn blocked_tooltip_uses_minimum_overlap_without_panicking() {
    for panel in PANELS {
        let node = Box2 { x: panel.0 - 200.0, y: 100.0, w: 150.0, h: 40.0 };
        let (w, h) = AGREED_TIP_SIZE;
        let obstacles = [
            Box2 { x: 0.0, y: 0.0, w: panel.0, h: panel.1 },
            Box2 { x: panel.0 - 300.0, y: 0.0, w: 300.0, h: panel.1 }, node,
        ];
        let score = |r: Box2| obstacles.iter().map(|o|
            ((r.x + r.w).min(o.x + o.w) - r.x.max(o.x)).max(0.0)
                * ((r.y + r.h).min(o.y + o.h) - r.y.max(o.y)).max(0.0)).sum::<f32>();
        assert_eq!(score(Box2 { x: 0.0, y: 0.0, w, h }), w * h);
        for obstacles in [obstacles.to_vec(), obstacles.into_iter().rev().collect()] {
            let shown = visual_test_support::place_tip((panel.0 - w, panel.1 - h), node, panel, (w, h), &obstacles);
            assert!(inside(shown, panel), "H3 blocked fallback stays finite and in panel");
            assert_eq!((shown.w, shown.h), (w,h));
            assert!((score(shown) - w*h).abs() < 0.01, "H3 fallback attains known minimum overlap");
        }
    }
}

#[test]
fn headings_keep_visible_word_spaces_in_both_languages() {
    for (input, expected) in [("Needs you 1", "NEEDS YOU 1"), ("Cost by model", "COST BY MODEL"),
        ("需要你 1 個項目", "需\u{200a}要\u{200a}你 1 個\u{200a}項\u{200a}目")] {
        let text = super::heading::heading_text(input);
        assert_eq!(text, expected, "H2 keep word spaces without Latin thin-space tracking");
        std::thread::spawn(move || {
            use gpui_kit::{font, px, TextRun};
            let application = gpui_kit::platform::headless();
            let system = gpui_kit::WindowTextSystem::new(application.text_system());
            let shape = |s: &str| system.shape_line(s.to_owned().into(), px(12.0), &[TextRun {
                len: s.len(), font: font("Arial"), color: crate::desktop::theme::night().gold,
                background_color: None, underline: None, strikethrough: None,
            }], None);
            let line = shape(&text);
            assert_eq!(line.text.as_ref(), expected, "H2 shaped heading preserves word spaces");
            assert!(line.width > shape(&text.replace(' ', "")).width, "H2 word spaces have positive laid-out advance");
        }).join().unwrap();
    }
    let heading = include_str!("heading.rs").replace(".child(", ".child (");
    assert!(heading.contains(".child(text(label))"), "H2 renderer uses the shaped heading text");
}

#[test]
fn ornament_section_label_preserves_heading_spaces() {
    let source = include_str!("../ornament.rs").replace("components::section_heading", "components :: section_heading");
    let section = source.split_once("pub fn section_label(").unwrap().1.split("\npub ").next().unwrap();
    assert!(section.contains("components::section_heading"), "H2 ornament must render the tested heading component");
}

#[test]
fn demo_source_strings_are_neutral() {
    fn collect(tokens: proc_macro2::TokenStream, strings: &mut Vec<String>) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Group(group) => collect(group.stream(), strings),
                proc_macro2::TokenTree::Literal(literal) => {
                    if let Ok(text) = syn::parse_str::<syn::LitStr>(&literal.to_string()) {
                        strings.push(text.value());
                    }
                }
                _ => {}
            }
        }
    }
    let mut fixture = Vec::new();
    collect(r#"vec!["outer", format!("inner")]"#.parse().unwrap(), &mut fixture);
    assert_eq!(fixture, ["outer", "inner"], "H5 scanner visits nested macro strings");
    let mut strings = Vec::new();
    collect(include_str!("../demo.rs").parse().unwrap(), &mut strings);
    let drives = regex::Regex::new(r"(?i)[a-z]:[\\/]").unwrap();
    let bad: Vec<_> = strings.iter().filter(|s| drives.is_match(s) ||
        ["ml_hfo2", "hfo₂", "chronos-r5", "experiments", "open_design"].iter().any(|x| s.to_lowercase().contains(x))).collect();
    assert!(bad.is_empty(), "H5 demo literals must be neutral: {bad:?}");
}

#[test]
fn caption_is_not_hidden_at_fitted_zoom() {
    let mut fitted = false;
    for panel in [(520.0, 420.0), (640.0, 480.0), (800.0, 520.0), PANELS[0], PANELS[1]] {
        let scene = visual_test_support::demo_scene(panel, LABEL_SIZES, AGREED_TIP_SIZE);
        fitted |= scene.zoom < 0.6;
        let (name, caption) = &scene.labels[0];
        assert_eq!(*name, "CHRONOS caption and status");
        assert_eq!((caption.w, caption.h), LABEL_SIZES[0],
            "H3 caption stays visible at zoom {:.2} in {panel:?}", scene.zoom);
        assert!(caption.x.is_finite() && caption.y.is_finite(), "H3 caption has a finite position at {panel:?}");
    }
    assert!(fitted, "the probe must include a demo graph fitted below 60 percent");
}
