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

/// The Run view's narrow centre column at 1100x700: no free room around the core for every label.
const CROWDED_PANEL: (f32, f32) = (300.0, 200.0);

#[test]
fn a_crowded_graph_hides_a_label_rather_than_lay_it_over_a_node() {
    let scene = visual_test_support::demo_scene(CROWDED_PANEL, LABEL_SIZES, AGREED_TIP_SIZE);
    let shown: Vec<_> = scene.labels.iter().filter(|(_, r)| r.w > 0.0 && r.h > 0.0).collect();
    assert!(shown.iter().any(|(name, _)| *name == "CHRONOS caption and status"), "the caption always shows");
    assert!(shown.len() < scene.labels.len(), "this panel is too small for every label, so one steps aside");
    for (name, rect) in shown.iter().skip(1) {
        for (node, node_rect) in &scene.nodes {
            assert!(!overlaps(*rect, *node_rect), "{name} lies on node {node}");
        }
        assert!(!overlaps(*rect, scene.module_list), "{name} lies on the module list");
        for (other, other_rect) in shown.iter().filter(|(other, _)| other != name) {
            assert!(!overlaps(*rect, *other_rect), "{name} lies on {other}");
        }
    }
}

const HEADINGS: [(&str, &str); 3] = [
    ("Needs you 1", "N\u{200a}E\u{200a}E\u{200a}D\u{200a}S Y\u{200a}O\u{200a}U 1"),
    ("Cost by model", "C\u{200a}O\u{200a}S\u{200a}T B\u{200a}Y M\u{200a}O\u{200a}D\u{200a}E\u{200a}L"),
    ("需要你 1 個項目", "需\u{200a}要\u{200a}你 1 個\u{200a}項\u{200a}目"),
];

#[test]
fn headings_keep_visible_word_spaces_in_both_languages() {
    use crate::desktop::{components::section_heading, ornament::section_label, theme};
    use gpui_kit::{Refineable, Styled, TextStyle, WindowTextSystem};

    std::thread::spawn(|| {
        let application = gpui_kit::platform::headless();
        let system = WindowTextSystem::new(application.text_system());
        let tokens = theme::night();
        for (input, expected) in HEADINGS {
            let text = super::heading::heading_text(input);
            for mut heading in [section_heading(&tokens, input), section_label(&tokens, input)] {
                let mut style = TextStyle::default();
                style.refine(heading.text_style());
                let size = style.font_size.to_pixels(super::tokens::REM_BASE);
                let shape = |s: &str| system.shape_line(s.to_owned().into(), size, &[style.to_run(s.len())], None);
                let line = shape(&text);
                assert_eq!(line.text.as_ref(), expected, "H2 shaped heading preserves word spaces");
                assert!(line.width > shape(&text.replace(' ', "")).width, "H2 word spaces have positive laid-out advance");
                for (offset, _) in expected.match_indices(' ') {
                    assert!(line.x_for_index(offset + 1) > line.x_for_index(offset),
                        "the space at byte {offset} in {input:?} must advance the next word");
                }
            }
        }
    }).join().unwrap();
}

#[cfg(target_os = "linux")]
fn check_heading_layout(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    use crate::desktop::{components::section_heading, ornament::section_label, theme};
    use gpui_kit::{div, size, AvailableSpace, Div, IntoElement, ParentElement, Styled};

    let content = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
    let mut width = |element: Div| element.into_any_element().layout_as_root(content, window, cx).width;
    let tokens = theme::night();
    let caption = theme::font(theme::Density::default(), theme::TypeSize::Caption);
    for (input, expected) in HEADINGS {
        let reference = width(div().text_size(caption).child(expected));
        for (name, build) in [("section_heading", section_heading as fn(&_, &str) -> Div),
            ("section_label", section_label)] {
            let actual = width(build(&tokens, input));
            assert_eq!(actual, reference, "{name} must lay out the expected heading for {input:?}");
            for (offset, _) in input.match_indices(' ') {
                let mut missing = input.to_owned();
                missing.remove(offset);
                assert!(actual > width(build(&tokens, &missing)),
                    "{name} must give the space at byte {offset} visible width in {input:?}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn ornament_section_label_preserves_heading_spaces() {
    use gpui_kit::{container_query, div, AppContext, Context, IntoElement, Render, Window, WindowOptions};
    use std::{cell::Cell, rc::Rc, sync::mpsc, time::Duration};

    struct Headings(Rc<Cell<bool>>);
    impl Render for Headings {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let measured = self.0.clone();
            container_query(move |_, window, cx| {
                check_heading_layout(window, cx);
                measured.set(true);
                div()
            })
        }
    }

    let (finished, exit) = mpsc::channel();
    let host = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            let measured = Rc::new(Cell::new(false));
            let options = WindowOptions { show: false, focus: false, ..Default::default() };
            cx.open_window(options, |_, cx| cx.new(|_| Headings(measured.clone())))
                .expect("open the displayless layout window");
            assert!(measured.get(), "both heading builders must reach layout");
            cx.spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
        finished.send(()).unwrap();
    });
    assert_ne!(exit.recv_timeout(Duration::from_secs(30)), Err(mpsc::RecvTimeoutError::Timeout),
        "the displayless heading layout must return");
    host.join().unwrap();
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
