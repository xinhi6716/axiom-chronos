use super::geometry::{CONTROLS_BAND, KEEP_VISIBLE, MAX_ZOOM, MIN_ZOOM, Pt, REVEAL_MARGIN, Rect, View, clamp_view, controls_rect, fit_view, reveal_view, wheel_zoom};
use super::labels::{TIP_MAX_H, TIP_W, TipPlace, place_tip, tip_rect};
use super::layout::{ChipBox, Graph, Node, Step, initial_view, layout, module_state, panel_layout, selection_of};
use super::nodes::{unit_chip_label, unit_tooltip_lines};
use super::paint::{on_chip_wire, on_core_wire};
use super::scenes::large_run;
use super::text::PlainTitle;
use crate::desktop::demo::sample_run;
use crate::desktop::model::{Module, Run, Selection, Unit, UnitFiles, UnitState, UnitState::*};
use gpui_kit::SharedString;

mod effects;

const WIDTHS: [f32; 4] = [300.0, 640.0, 1120.0, 1900.0];

#[test]
fn unit_title_uses_plain_words_and_keeps_original_in_tooltip() {
    let mut unit = sample_run().units[0].clone();
    unit.id = "unit-1".into();
    unit.title = "Technical title".into();
    let title = PlainTitle { shown: "Plain title".into(), original: Some("Technical title".into()) };

    assert_eq!(unit_chip_label(&unit, &title).as_ref(), "Plain title");
    assert_eq!(unit_tooltip_lines(&unit, title), vec![SharedString::from("Plain title"), "Technical title".into()]);

    // Even a title matching the ID needs both lines when it was translated.
    unit.title = unit.id.clone();
    let title = PlainTitle { shown: "Plain ID".into(), original: Some(unit.id.clone()) };
    assert_eq!(unit_tooltip_lines(&unit, title), vec![SharedString::from("Plain ID"), unit.id.clone()]);
}

#[test]
fn unit_title_without_translation_keeps_existing_tooltip_fallback() {
    let mut unit = sample_run().units[0].clone();
    unit.id = "unit-1".into();
    unit.title = "Technical title".into();
    let title = PlainTitle { shown: unit.title.clone(), original: None };

    assert_eq!(unit_chip_label(&unit, &title).as_ref(), "Technical title");
    assert_eq!(unit_tooltip_lines(&unit, title), vec![SharedString::from("Technical title")]);

    let title = PlainTitle { shown: "Supplied text".into(), original: None };
    assert_eq!(unit_chip_label(&unit, &title).as_ref(), "Supplied text");
    assert_eq!(unit_tooltip_lines(&unit, title), vec![SharedString::from("Supplied text")]);

    unit.title = unit.id.clone();
    let title = PlainTitle { shown: unit.title.clone(), original: None };
    assert!(unit_tooltip_lines(&unit, title).is_empty());
}

#[test]
fn empty_unit_title_uses_id_for_chip() {
    let mut unit = sample_run().units[0].clone();
    unit.id = "unit-1".into();
    unit.title = "".into();
    let title = PlainTitle { shown: "".into(), original: None };
    assert_eq!(unit_chip_label(&unit, &title).as_ref(), "unit-1");

    unit.title = "Technical title".into();
    let title = PlainTitle { shown: "Plain title".into(), original: Some(unit.title.clone()) };
    assert_eq!(unit_chip_label(&unit, &title).as_ref(), "Plain title");
}

fn run_of(lanes: &[&[UnitState]]) -> Run {
    let mut run = sample_run();
    run.modules.clear();
    run.units.clear();
    for (m, states) in lanes.iter().enumerate() {
        let mut units = vec![];
        for (u, state) in states.iter().enumerate() {
            units.push(run.units.len());
            run.units.push(Unit {
                id: format!("m{m}u{u}").into(),
                title: format!("Title {m} {u}").into(),
                module: m,
                state: *state,
                raw_state: "x".into(),
                attempts: 1,
                files: UnitFiles::default(),
            });
        }
        run.modules.push(Module {
            id: format!("m{m}").into(),
            purpose: "p".into(),
            depends: vec![],
            units,
            contract: None,
        });
    }
    run
}

fn assert_no_overlaps(graph: &Graph) {
    let mut rects: Vec<Rect> = graph.modules.iter().map(|m| m.rect).collect();
    rects.extend(graph.chips.iter().map(|c| c.rect));
    for (i, a) in rects.iter().enumerate() {
        assert!(a.x >= 0.0 && a.right() <= graph.width + 0.01, "{a:?} leaves the panel at width {}", graph.width);
        assert!(a.y >= 0.0 && a.bottom() <= graph.height + 0.01, "{a:?} leaves the content");
        for b in &rects[i + 1..] {
            assert!(!a.overlaps(b), "{a:?} overlaps {b:?} at width {}", graph.width);
        }
    }
}

#[test]
fn nothing_overlaps_or_leaves_the_panel_at_any_scale() {
    for width in WIDTHS {
        assert_no_overlaps(&layout(&sample_run(), width, 600.0, &Selection::None));
        assert_no_overlaps(&layout(&large_run(sample_run(), 14, 320), width, 600.0, &Selection::None));
        assert_no_overlaps(&layout(&large_run(sample_run(), 60, 900), width, 480.0, &Selection::None));
        assert_no_overlaps(&layout(&large_run(sample_run(), 14, 320), width, 600.0, &Selection::Module(3)));
    }
}

#[test]
fn every_unit_is_shown_or_counted_in_a_fold() {
    for run in [sample_run(), large_run(sample_run(), 14, 320), large_run(sample_run(), 3, 500)] {
        let graph = layout(&run, 640.0, 600.0, &Selection::None);
        for (index, module) in run.modules.iter().enumerate() {
            let total: usize = graph.chips.iter().filter(|c| c.module == index).map(|c| c.count).sum();
            assert_eq!(total, module.units.len(), "module {}", module.id);
        }
    }
}

#[test]
fn a_small_module_shows_every_unit() {
    let run = run_of(&[&[Verified, Verified, Verified, Pending, Pending, Running]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    assert_eq!(graph.chips.len(), 6);
    assert!(graph.chips.iter().all(|c| matches!(c.node, Node::Unit(_))));
}

#[test]
fn a_large_module_folds_quiet_units_and_keeps_active_work_and_failures() {
    let mut lane = vec![Verified; 12];
    lane.extend([Running, Failed, Built]);
    lane.extend([Pending; 5]);
    let run = run_of(&[lane.as_slice()]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    let shown: Vec<Node> = graph.chips.iter().map(|c| c.node).collect();
    assert_eq!(
        shown,
        vec![
            Node::Unit(12),
            Node::Unit(13),
            Node::Unit(14),
            Node::Folded(0, Verified),
            Node::Folded(0, Pending),
        ]
    );
    let fold = graph.chips.iter().find(|c| c.node == Node::Folded(0, Verified)).unwrap();
    assert_eq!(fold.count, 12);
}

#[test]
fn one_quiet_unit_is_not_folded_alone() {
    let mut lane = vec![Running; 8];
    lane.push(Verified);
    let run = run_of(&[lane.as_slice()]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    assert!(graph.chips.iter().any(|c| c.node == Node::Unit(8)));
    assert!(!graph.chips.iter().any(|c| matches!(c.node, Node::Folded(..))));
}

#[test]
fn a_unit_selected_elsewhere_comes_out_of_its_fold() {
    let run = run_of(&[&[Verified; 12]]);
    let folded = layout(&run, 640.0, 600.0, &Selection::None);
    assert_eq!(folded.chips.len(), 1);
    assert_eq!(folded.rect_of(Node::Unit(5)), None);
    let graph = layout(&run, 640.0, 600.0, &Selection::Unit(5));
    assert!(graph.rect_of(Node::Unit(5)).is_some());
    let fold = graph.chips.iter().find(|c| matches!(c.node, Node::Folded(..))).unwrap();
    assert_eq!(fold.count, 11);
}

#[test]
fn selecting_a_module_lists_all_its_units() {
    let run = run_of(&[&[Verified; 12], &[Verified; 12]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::Module(1));
    assert_eq!(graph.chips.iter().filter(|c| c.module == 1).count(), 12);
    assert_eq!(graph.chips.iter().filter(|c| c.module == 0).count(), 1);
}

#[test]
fn module_state_prefers_work_in_progress() {
    let run = run_of(&[
        &[Running, Failed],
        &[Failed, Built],
        &[Built, Pending],
        &[Verified, Pending],
        &[Verified, Verified],
        &[],
    ]);
    let states: Vec<UnitState> = run.modules.iter().map(|m| module_state(&run, m)).collect();
    assert_eq!(states, vec![Running, Failed, Built, Pending, Verified, Pending]);
}

#[test]
fn a_run_without_modules_lays_out_nothing() {
    let run = run_of(&[]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    assert!(graph.modules.is_empty() && graph.chips.is_empty());
    assert_eq!(graph.height, 600.0);
}

#[test]
fn layout_handles_degenerate_panels() {
    for (w, h) in [(0.0, 0.0), (10.0, 10.0), (300.0, 1.0)] {
        layout(&large_run(sample_run(), 14, 320), w, h, &Selection::None);
    }
}

#[test]
fn layout_is_deterministic() {
    let run = large_run(sample_run(), 14, 320);
    assert_eq!(layout(&run, 640.0, 600.0, &Selection::None), layout(&run, 640.0, 600.0, &Selection::None));
}

#[test]
fn a_short_graph_is_centred_and_a_tall_one_scrolls() {
    let run = run_of(&[&[Pending], &[Pending]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    assert_eq!(graph.height, 600.0);
    let top = graph.modules[0].rect.y;
    let bottom = 600.0 - graph.modules[1].rect.bottom();
    assert!((top - bottom).abs() < 0.5, "top {top}, bottom {bottom}");

    let tall = layout(&large_run(sample_run(), 60, 900), 640.0, 600.0, &Selection::None);
    assert!(tall.height > 600.0);
}

#[test]
fn thirteen_modules_fit_the_default_window_without_scrolling() {
    let graph = layout(&sample_run(), 640.0, 660.0, &Selection::None);
    assert_eq!(graph.height, 660.0);
}

#[test]
fn wires_start_at_the_card_and_end_at_the_chip() {
    for width in WIDTHS {
        let run = sample_run();
        let graph = layout(&run, width, 600.0, &Selection::None);
        for chip in &graph.chips {
            let wire = graph.chip_wire(chip, &View::default());
            let card = graph.modules[chip.module].rect;
            assert_eq!(wire.at(0.0), Pt { x: card.right(), y: card.cy() });
            let end = wire.at(1.0);
            assert!((end.x - chip.rect.x).abs() < 0.01 && (end.y - chip.rect.cy()).abs() < 0.01);
        }
    }
}

fn panned(dy: f32) -> View {
    View { zoom: 1.0, pan: Pt { x: 0.0, y: dy } }
}

#[test]
fn panning_moves_wires_with_the_content() {
    let run = sample_run();
    let graph = layout(&run, 640.0, 300.0, &Selection::None);
    let chip = &graph.chips[3];
    assert_eq!(graph.chip_wire(chip, &panned(-40.0)).to.y, chip.rect.cy() - 40.0);
    let m = &graph.modules[2];
    assert_eq!(graph.core_wire(m, 300.0, &panned(-40.0)).from.y, 150.0);
    assert_eq!(graph.core_wire(m, 300.0, &panned(-40.0)).to.y, m.rect.cy() - 40.0);
}

#[test]
fn zoomed_wires_still_join_card_and_chip() {
    let graph = layout(&sample_run(), 640.0, 600.0, &Selection::None);
    let view = View { zoom: 1.7, pan: Pt { x: -130.0, y: -260.0 } };
    for chip in &graph.chips {
        let wire = graph.chip_wire(chip, &view);
        let card = view.rect(graph.modules[chip.module].rect);
        let target = view.rect(chip.rect);
        assert!((wire.at(0.0).x - card.right()).abs() < 0.01 && (wire.at(0.0).y - card.cy()).abs() < 0.01);
        let end = wire.at(1.0);
        assert!((end.x - target.x).abs() < 0.01 && (end.y - target.cy()).abs() < 0.01);
    }
    for m in &graph.modules {
        let wire = graph.core_wire(m, 600.0, &view);
        let card = view.rect(m.rect);
        assert_eq!(wire.to, Pt { x: card.x, y: card.cy() });
    }
}

#[test]
fn zooming_about_a_point_keeps_that_point_still_and_stays_in_range() {
    let start = View { zoom: 0.8, pan: Pt { x: 30.0, y: -120.0 } };
    let anchor = Pt { x: 412.0, y: 233.0 };
    let under = start.to_graph(anchor);
    for factor in [1.25, 0.5, wheel_zoom(120.0), wheel_zoom(-120.0)] {
        let zoomed = start.zoomed_about(anchor, factor);
        let back = zoomed.to_screen(under);
        assert!((back.x - anchor.x).abs() < 1e-3 && (back.y - anchor.y).abs() < 1e-3, "{factor}");
    }
    assert!(wheel_zoom(20.0) > 1.0 && wheel_zoom(-20.0) < 1.0);
    assert!((wheel_zoom(20.0) * wheel_zoom(-20.0) - 1.0).abs() < 1e-6, "in and out by the same amount");
    assert_eq!(start.zoomed_about(anchor, 1000.0).zoom, MAX_ZOOM);
    assert_eq!(start.zoomed_about(anchor, 0.0001).zoom, MIN_ZOOM);
    let p = Pt { x: 17.0, y: -3.5 };
    let round = start.to_graph(start.to_screen(p));
    assert!((round.x - p.x).abs() < 1e-4 && (round.y - p.y).abs() < 1e-4);
}

#[test]
fn hit_testing_stays_exact_at_any_zoom_and_pan() {
    let run = large_run(sample_run(), 14, 320);
    let graph = layout(&run, 900.0, 600.0, &Selection::None);
    for view in [
        View::default(),
        View { zoom: 0.35, pan: Pt { x: 40.0, y: 10.0 } },
        View { zoom: 2.6, pan: Pt { x: -700.0, y: -900.0 } },
        View::default().zoomed_about(Pt { x: 300.0, y: 200.0 }, 1.9).panned(-55.0, 80.0),
    ] {
        for chip in &graph.chips {
            let r = view.rect(chip.rect);
            // Just inside each corner hits the chip; just outside its left edge does not.
            for p in [Pt { x: r.x + 0.5, y: r.y + 0.5 }, Pt { x: r.right() - 0.5, y: r.bottom() - 0.5 }] {
                assert_eq!(graph.hit(p, 600.0, &view), Some(chip.node), "{view:?}");
            }
            let left = Pt { x: r.x - 0.5, y: r.cy() };
            assert_ne!(graph.hit(left, 600.0, &view), Some(chip.node), "{view:?}");
        }
        for m in &graph.modules {
            let r = view.rect(m.rect);
            assert_eq!(graph.hit(Pt { x: r.x + 1.0, y: r.cy() }, 600.0, &view), Some(Node::Module(m.index)));
        }
        assert_eq!(graph.hit(graph.core(600.0, &view), 600.0, &view), Some(Node::Core));
    }
}

#[test]
fn panning_keeps_the_graph_in_reach() {
    let graph = layout(&sample_run(), 640.0, 600.0, &Selection::None);
    let content = graph.content().unwrap();
    for view in [View::default().panned(-90_000.0, 90_000.0), View::default().panned(90_000.0, -90_000.0)] {
        let kept = clamp_view(view, Some(content), 640.0, 600.0);
        let shown = kept.rect(content);
        let panel = Rect { x: 0.0, y: 0.0, w: 640.0, h: 600.0 };
        assert!(shown.overlaps(&panel), "{shown:?}");
        assert!(shown.right().min(640.0) - shown.x.max(0.0) >= KEEP_VISIBLE - 0.01);
    }
    let inside = View { zoom: 1.0, pan: Pt { x: 5.0, y: -5.0 } };
    assert_eq!(clamp_view(inside, Some(content), 640.0, 600.0), inside, "a reasonable view is left alone");
    assert_eq!(clamp_view(View { zoom: 99.0, ..inside }, None, 640.0, 600.0).zoom, MAX_ZOOM);
}

#[test]
fn fit_frames_everything_and_never_enlarges() {
    for run in [sample_run(), large_run(sample_run(), 14, 320), large_run(sample_run(), 60, 900)] {
        let graph = layout(&run, 640.0, 480.0, &Selection::None);
        let content = graph.content().unwrap();
        let view = fit_view(content, 640.0, 480.0);
        assert!(view.zoom <= 1.0 && view.zoom >= MIN_ZOOM);
        let shown = view.rect(content);
        if view.zoom > MIN_ZOOM {
            assert!(shown.x >= -0.01 && shown.right() <= 640.01, "{shown:?}");
            assert!(shown.y >= -0.01 && shown.bottom() <= 480.01 - CONTROLS_BAND, "Fit leaves the controls' strip free: {shown:?}");
        }
        assert!((shown.x + shown.w / 2.0 - 320.0).abs() < 0.01, "centred across");
        assert!((shown.cy() - (480.0 - CONTROLS_BAND) / 2.0).abs() < 0.01, "centred above the controls' strip");
        assert_eq!(clamp_view(view, Some(content), 640.0, 480.0), view, "a fitted view needs no clamping");
    }
    let tall = layout(&large_run(sample_run(), 60, 900), 640.0, 480.0, &Selection::None);
    assert!(fit_view(tall.content().unwrap(), 640.0, 480.0).zoom < 0.5, "a tall run is shrunk to fit");
}

#[test]
fn a_fitted_graph_never_reaches_the_zoom_controls() {
    let controls = controls_rect(640.0, 480.0);
    for run in [sample_run(), large_run(sample_run(), 14, 320), large_run(sample_run(), 60, 900)] {
        let graph = layout(&run, 640.0, 480.0, &Selection::None);
        let view = fit_view(graph.content().unwrap(), 640.0, 480.0);
        if view.zoom <= MIN_ZOOM {
            continue; // too big to frame at the smallest zoom
        }
        let shown = view.rect(graph.content().unwrap());
        assert!(!shown.overlaps(&controls), "{shown:?} over {controls:?}");
    }
}

#[test]
fn a_tooltip_stays_clear_of_the_zoom_controls() {
    let (w, h) = (900.0, 600.0);
    let c = controls_rect(w, h);
    let rect = |p: TipPlace| Rect { x: p.at.x, y: if p.from_bottom { p.at.y - TIP_MAX_H } else { p.at.y }, w: TIP_W, h: TIP_MAX_H };
    // Beside a node near the bottom right, it would cover the controls.
    let node = Rect { x: 560.0, y: 520.0, w: 90.0, h: 24.0 };
    let wanted = Pt { x: node.right() + 8.0, y: node.y - 2.0 };
    assert!(Rect { x: wanted.x, y: wanted.y, w: TIP_W, h: TIP_MAX_H }.overlaps(&c), "the case needs a clash");
    let placed = place_tip(wanted, node, w, h, &[]);
    assert!(!rect(placed).overlaps(&c), "{placed:?}");
    assert!(!rect(placed).overlaps(&node), "{placed:?}");
    // A tooltip that is nowhere near the controls is left exactly where it was.
    let far = Pt { x: 40.0, y: 60.0 };
    assert_eq!(place_tip(far, Rect { x: 20.0, y: 58.0, w: 10.0, h: 20.0 }, w, h, &[]), TipPlace { at: far, from_bottom: false });
    // Under a module whose card sits above the controls, it goes beside them instead of over the card.
    let card = Rect { x: 700.0, y: 400.0, w: 150.0, h: 40.0 };
    let below = Pt { x: card.x, y: card.bottom() + 6.0 };
    let placed = place_tip(below, card, w, h, &[]);
    assert!(!rect(placed).overlaps(&c) && !rect(placed).overlaps(&card), "{placed:?}");
}

#[test]
fn a_tooltip_pushed_into_the_window_still_clears_the_controls() {
    let (w, h) = (900.0, 600.0);
    let c = controls_rect(w, h);
    // A node in the bottom-right corner: beside it, the tooltip starts right of the controls,
    // but the window pushes it back left, over them.
    let node = Rect { x: w - 100.0, y: h - 60.0, w: 90.0, h: 24.0 };
    let wanted = Pt { x: node.right() + 8.0, y: node.y - 2.0 };
    let placed = place_tip(wanted, node, w, h, &[]);
    let shown = tip_rect(placed, w, h);
    assert!(!shown.overlaps(&c), "{placed:?} lands on {shown:?}, over {c:?}");
    assert!(!shown.overlaps(&node), "{placed:?} lands on {shown:?}, over {node:?}");
    assert!(shown.right() <= w && shown.bottom() <= h);
    // Away from every edge the snapped place is the asked one.
    let mid = TipPlace { at: Pt { x: 40.0, y: 60.0 }, from_bottom: false };
    assert_eq!(tip_rect(mid, w, h), Rect { x: 40.0, y: 60.0, w: TIP_W, h: TIP_MAX_H });
}

#[test]
fn revealing_moves_only_when_the_node_is_out_of_sight() {
    let rect = Rect { x: 100.0, y: 500.0, w: 10.0, h: 24.0 };
    let shown = panned(-400.0);
    assert_eq!(reveal_view(shown, rect, 640.0, 300.0), shown);
    let moved = reveal_view(View::default(), rect, 640.0, 300.0);
    assert_eq!(moved.pan.y, -(512.0 - 150.0));
    let zoomed = View { zoom: 2.0, pan: Pt { x: -900.0, y: 0.0 } };
    let back = reveal_view(zoomed, rect, 640.0, 300.0);
    let r = back.rect(rect);
    assert!(r.x >= 0.0 && r.right() <= 640.0 && r.y >= REVEAL_MARGIN && r.bottom() <= 300.0 - REVEAL_MARGIN, "{r:?}");
}

#[test]
fn an_overflowing_run_opens_fitted() {
    let run = large_run(sample_run(), 60, 900);
    let graph = panel_layout(&run, 640.0, 600.0, &Selection::None);
    assert!(graph.modules[0].rect.w >= 240.0, "narrow overflow retains wide cards");
    assert!(graph.chips.iter().any(|c| c.rect.x != graph.chips[0].rect.x), "overflow uses two chip columns");
    let view = initial_view(&graph, 640.0, 600.0);
    let content = graph.content().unwrap();
    let expected = (640.0 / content.w).min((600.0 - CONTROLS_BAND) / content.h).min(1.0);
    assert!((view.zoom - expected).abs() < 0.0001, "largest fitting zoom: {view:?}, expected {expected}");
    for rect in graph.modules.iter().map(|m| m.rect).chain(graph.chips.iter().map(|c| c.rect)) {
        let shown = view.rect(rect);
        assert!(shown.x >= -0.01 && shown.right() <= 640.01 && shown.y >= -0.01 && shown.bottom() <= 600.01 - CONTROLS_BAND, "{shown:?}");
    }
}

#[test]
fn fitted_zoom_below_interactive_floor_is_preserved() {
    let run = large_run(sample_run(), 60, 900);
    let graph = panel_layout(&run, 640.0, 600.0, &Selection::None);
    let fitted = initial_view(&graph, 640.0, 600.0);
    assert!(fitted.zoom < MIN_ZOOM);
    assert_eq!(clamp_view(fitted, graph.content(), 640.0, 600.0), fitted);
    let zoomed_out = fitted.zoomed_about(Pt { x: 320.0, y: 300.0 }, 0.8);
    assert!((zoomed_out.zoom - fitted.zoom).abs() < 0.000001);
    assert!((zoomed_out.pan.x - fitted.pan.x).abs() < 0.001 && (zoomed_out.pan.y - fitted.pan.y).abs() < 0.001);
    let zoomed_in = fitted.zoomed_about(Pt { x: 320.0, y: 300.0 }, 1.25);
    assert!((zoomed_in.zoom - fitted.zoom * 1.25).abs() < 0.000001);
}

#[test]
fn panel_layout_keeps_regular_layout_when_wide_or_not_overflowing() {
    let small = run_of(&[&[Running]]);
    let large = large_run(sample_run(), 60, 900);
    for (run, width) in [(&small, 640.0), (&large, 720.0)] {
        let normal = layout(run, width, 600.0, &Selection::None);
        let panel = panel_layout(run, width, 600.0, &Selection::None);
        assert_eq!(panel.modules.iter().map(|m| m.rect).collect::<Vec<_>>(), normal.modules.iter().map(|m| m.rect).collect::<Vec<_>>());
        assert_eq!(panel.chips.iter().map(|c| c.rect).collect::<Vec<_>>(), normal.chips.iter().map(|c| c.rect).collect::<Vec<_>>());
    }
}

#[test]
fn a_small_run_opens_at_true_size() {
    let run = run_of(&[&[Running]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    assert_eq!(initial_view(&graph, 640.0, 600.0).zoom, 1.0);
}

#[test]
fn arrow_keys_walk_modules_units_and_siblings_in_order() {
    let run = run_of(&[&[Running, Failed, Pending], &[Verified], &[]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    let walk = |start: Option<Node>, steps: &[Step]| {
        let mut at = start;
        steps.iter().map(|&s| {
            at = graph.step(at, s);
            at.unwrap()
        }).collect::<Vec<_>>()
    };
    use Step::*;
    assert_eq!(
        walk(None, &[Down, Right, Down, Down, Down, Up, Left, Down, Right, Left, Down, Right, Down, Left, Left, Left]),
        vec![
            Node::Module(0),
            Node::Unit(0),
            Node::Unit(1),
            Node::Unit(2),
            Node::Unit(2),
            Node::Unit(1),
            Node::Module(0),
            Node::Module(1),
            Node::Unit(3),
            Node::Module(1),
            Node::Module(2),
            Node::Module(2),
            Node::Module(2),
            Node::Core,
            Node::Core,
            Node::Core,
        ]
    );
    assert_eq!(graph.step(Some(Node::Core), Right), Some(Node::Module(0)));
    assert_eq!(graph.step(Some(Node::Module(0)), Up), Some(Node::Module(0)));
    // A cursor on a unit that has been folded away starts again from the top.
    assert_eq!(graph.step(Some(Node::Unit(999)), Down), Some(Node::Module(0)));
    assert_eq!(layout(&run_of(&[]), 640.0, 600.0, &Selection::None).step(None, Down), Some(Node::Core));
}

#[test]
fn arrow_keys_reach_a_fold_and_enter_opens_its_module() {
    let mut lane = vec![Verified; 10];
    lane.push(Running);
    let run = run_of(&[lane.as_slice()]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    let fold = graph.step(graph.step(Some(Node::Module(0)), Step::Right), Step::Down);
    assert_eq!(fold, Some(Node::Folded(0, Verified)));
    assert_eq!(selection_of(fold), Selection::Module(0));
    assert_eq!(selection_of(Some(Node::Unit(3))), Selection::Unit(3));
    assert_eq!(selection_of(Some(Node::Core)), Selection::None);
}

#[test]
fn wires_to_the_second_column_pass_between_first_column_chips() {
    let graph = layout(&large_run(sample_run(), 4, 80), 640.0, 600.0, &Selection::Module(1));
    let first_x = graph.chips.iter().map(|c| c.rect.x).fold(f32::MAX, f32::min);
    let seconds: Vec<&ChipBox> = graph.chips.iter().filter(|c| c.rect.x > first_x).collect();
    assert!(!seconds.is_empty());
    for chip in seconds {
        let y = chip.rect.cy();
        for other in graph.chips.iter().filter(|c| c.rect.x == first_x) {
            assert!(y < other.rect.y || y > other.rect.bottom(), "wire at {y} crosses {:?}", other.rect);
        }
    }
}

#[test]
fn hit_testing_finds_nodes_and_empty_space() {
    let run = sample_run();
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    let view = View::default();
    for chip in &graph.chips {
        let p = Pt { x: chip.rect.x + 5.0, y: chip.rect.cy() };
        assert_eq!(graph.hit(p, 600.0, &view), Some(chip.node));
    }
    for m in &graph.modules {
        let p = Pt { x: m.rect.x + 5.0, y: m.rect.cy() };
        assert_eq!(graph.hit(p, 600.0, &view), Some(Node::Module(m.index)));
    }
    let core = graph.core(600.0, &view);
    assert_eq!(graph.hit(core, 600.0, &view), Some(Node::Core));
    let gap = Pt { x: graph.modules[0].rect.x - 6.0, y: graph.modules[0].rect.cy() };
    assert_eq!(graph.hit(gap, 600.0, &view), None);
}

#[test]
fn hit_testing_follows_the_pan_but_the_core_stays_mid_panel() {
    let run = large_run(sample_run(), 60, 900);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    let m = &graph.modules[30];
    let view = panned(-(m.rect.y - 100.0));
    let p = Pt { x: m.rect.x + 5.0, y: 100.0 + m.rect.h / 2.0 };
    assert_eq!(graph.hit(p, 600.0, &view), Some(Node::Module(30)));
    assert_eq!(graph.core(600.0, &view).y, 300.0);
    assert_eq!(graph.hit(graph.core(600.0, &view), 600.0, &view), Some(Node::Core));
}

#[test]
fn paths_cover_the_right_wires() {
    let run = run_of(&[&[Running, Verified], &[Pending]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    let (a, b, c) = (&graph.chips[0], &graph.chips[1], &graph.chips[2]);
    let unit = a.node;
    assert!(on_core_wire(&graph, unit, 0) && !on_core_wire(&graph, unit, 1));
    assert!(on_chip_wire(unit, a) && !on_chip_wire(unit, b) && !on_chip_wire(unit, c));
    let module = Node::Module(0);
    assert!(on_core_wire(&graph, module, 0) && !on_core_wire(&graph, module, 1));
    assert!(on_chip_wire(module, a) && on_chip_wire(module, b) && !on_chip_wire(module, c));
}

#[test]
fn only_running_work_flows() {
    let run = run_of(&[&[Running, Verified], &[Pending]]);
    let graph = layout(&run, 640.0, 600.0, &Selection::None);
    assert!(graph.live);
    assert!(graph.modules[0].running && !graph.modules[1].running);
    let idle = run_of(&[&[Failed, Built], &[Pending]]);
    assert!(!layout(&idle, 640.0, 600.0, &Selection::None).live);
}
