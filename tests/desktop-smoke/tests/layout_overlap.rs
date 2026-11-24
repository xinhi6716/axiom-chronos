//! The Run view keeps every text inside its column and no two sibling cards on top of each other,
//! at 1100x700 and at every layout_matrix size and DPI scale.
use axiom::desktop::{demo, i18n, targets::{self, CaptureState}, theme, Shell, Store};
use gpui_kit::base::test_support::{texts, TextSnapshot};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Pixels, Point, TestAppContext, WindowBounds, WindowOptions};

const SIZES: [(f32, f32); 4] = [(800., 600.), (1100., 700.), (1920., 1200.), (3440., 1440.)];
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];
/// The three side-by-side columns, or the one pane a narrow window shows behind tabs.
const COLUMNS: [&str; 4] = ["run.checklist", "run-graph-column", "run.details", "run-pane"];
/// Labels drawn over the graph, and the graph's own controls, that must never cover each other.
const GRAPH_LAYERS: [&str; 4] = ["mesh-caption", "research-emblem", "dual-core", "mesh-view-controls"];
/// Regions whose bottom edge must end on whole rows, cards and lines.
const REGIONS: [&str; 4] = ["run.checklist", "run-graph-column", "run.details", "run-pane"];
/// Cards that sit whole in the overview region or not at all.
const CARDS: [&str; 3] = ["overview-board", "run-live-card", "who-running"];
/// The graph area under the overview. The overview scrolls in a viewport the test cannot observe
/// (a scroll wrapper replaces its id), so its visible bottom is the top of this area.
const GRAPH_AREA: &str = "run-graph-area";
/// Fewer observed texts than this means the check saw an empty or unrendered view.
const MIN_TEXTS: usize = 3;
/// Rounding slack for fractional layout at non-integer DPI scales.
const SLACK: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect { x: f32, y: f32, w: f32, h: f32 }

impl Rect {
    fn of(b: Bounds<Pixels>) -> Self {
        Rect { x: f32::from(b.origin.x), y: f32::from(b.origin.y), w: f32::from(b.size.width), h: f32::from(b.size.height) }
    }
    fn right(&self) -> f32 { self.x + self.w }
    fn bottom(&self) -> f32 { self.y + self.h }
    fn overlaps(&self, o: &Rect) -> bool {
        self.x + SLACK < o.right() && o.x + SLACK < self.right() && self.y + SLACK < o.bottom() && o.y + SLACK < self.bottom()
    }
    fn spans_x_of(&self, inner: &Rect) -> bool {
        inner.x + SLACK >= self.x && inner.right() <= self.right() + SLACK
    }
}

/// A text is clipped sideways when its laid-out line runs past either side of the column that holds it.
/// Columns never scroll sideways, so any such text is cut, not scrolled.
fn sideways_clips(columns: &[(&str, Rect)], texts: &[(Vec<ElementId>, String, Rect)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text, rect) in texts {
        if rect.w <= 0. { continue; }
        for (id, column) in columns {
            let column_id = ElementId::Name((*id).into());
            if path.contains(&column_id) && !column.spans_x_of(rect) {
                found.push(format!("{id}: {text:?} at x {:.0}..{:.0} outside {:.0}..{:.0}", rect.x, rect.right(), column.x, column.right()));
            }
        }
    }
    found
}

/// A text or card is cut at the bottom when it starts inside a region and runs past its bottom
/// edge: a row half under the bar below, a button whose lower half is gone.
fn bottom_cuts(regions: &[(&str, Rect)], shown: &[(Vec<ElementId>, String, Rect)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text, rect) in shown {
        if rect.h <= 0. { continue; }
        for (id, region) in regions {
            let region_id = ElementId::Name((*id).into());
            if path.contains(&region_id) && rect.y + SLACK < region.bottom() && rect.bottom() > region.bottom() + SLACK {
                found.push(format!("{id}: {text:?} at y {:.0}..{:.0} cut by the bottom edge at {:.0}", rect.y, rect.bottom(), region.bottom()));
            }
        }
    }
    found
}

/// An overview card is hidden behind the area below the overview when it starts above that
/// area's top and runs into it.
fn hidden_behind(id: &str, area: Rect, cards: &[(Vec<ElementId>, String, Rect)]) -> Vec<String> {
    cards.iter().filter(|(_, _, c)| c.x + SLACK < area.right() && area.x + SLACK < c.right() && c.y + SLACK < area.y && c.bottom() > area.y + SLACK)
        .map(|(_, what, c)| format!("{what} at y {:.0}..{:.0} hidden behind {id} from {:.0}", c.y, c.bottom(), area.y)).collect()
}

/// Two shown layers overlap when their boxes intersect by more than the rounding slack.
fn overlapping(layers: &[(&str, Rect)]) -> Vec<String> {
    let mut found = Vec::new();
    for (i, (a, ra)) in layers.iter().enumerate() {
        for (b, rb) in &layers[i + 1..] {
            if ra.overlaps(rb) { found.push(format!("{a} {ra:?} overlaps {b} {rb:?}")); }
        }
    }
    found
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| { window.refresh(); window.render_frame(cx); }).expect("render frame");
    cx.run_until_parked();
}

fn open_run(cx: &mut TestAppContext, width: f32, height: f32, scale: f32) -> AnyWindowHandle {
    let mut state = demo::state();
    let target = targets::find("run").expect("run target");
    targets::prepare(&target, CaptureState::Live, &mut state).expect("prepare run");
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let state = cx.new(|_| state);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(width), px(height)) })),
        ..Default::default()
    };
    let (window, _) = cx.update(|cx| gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(state, false, window, cx)))).expect("open Shell");
    cx.simulate_window_scale_factor_change(window, scale);
    for _ in 0..6 { frame(cx, window); }
    window
}

fn inspect(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, _| {
        let mut failures = Vec::new();
        let mut columns = Vec::new();
        for id in COLUMNS {
            if let Some(e) = window.elements().into_iter().find(|e| e.path().last() == Some(&ElementId::Name(id.into()))) {
                columns.push((id, Rect::of(e.bounds())));
            }
        }
        if columns.is_empty() { failures.push("no Run column is shown".into()); }
        let shown: Vec<(Vec<ElementId>, String, Rect)> = texts(window).into_iter()
            .filter(TextSnapshot::visible)
            .map(|t| (t.path().to_vec(), t.text().to_string(), Rect::of(t.bounds())))
            .collect();
        let observed = shown.iter().filter(|(path, _, _)| columns.iter().any(|(id, _)| path.contains(&ElementId::Name((*id).into())))).count();
        if observed < MIN_TEXTS { failures.push(format!("only {observed} texts observed in the Run columns")); }
        failures.extend(sideways_clips(&columns, &shown));
        let regions: Vec<(&str, Rect)> = REGIONS.iter().filter_map(|id| {
            window.elements().into_iter().find(|e| e.path().last() == Some(&ElementId::Name((*id).into())) && e.visible())
                .map(|e| (*id, Rect::of(e.bounds())))
        }).collect();
        failures.extend(bottom_cuts(&regions, &shown));
        let cards: Vec<(Vec<ElementId>, String, Rect)> = window.elements().into_iter()
            .filter(|e| e.visible() && e.path().last().is_some_and(|last| CARDS.iter().any(|card| match last {
                ElementId::Name(name) => name.as_ref() == *card,
                ElementId::NamedInteger(name, _) => name.as_ref() == *card,
                _ => false,
            })))
            .map(|e| (e.path().to_vec(), format!("{:?}", e.path().last()), Rect::of(e.bounds())))
            .collect();
        failures.extend(bottom_cuts(&regions, &cards));
        let layers: Vec<(&str, Rect)> = GRAPH_LAYERS.iter().filter_map(|id| {
            window.elements().into_iter().find(|e| e.path().last() == Some(&ElementId::Name((*id).into())) && e.visible())
                .map(|e| (*id, Rect::of(e.bounds())))
        }).collect();
        let graph_shown = columns.iter().any(|(id, _)| *id == "run-graph-column");
        for required in ["mesh-caption", "mesh-view-controls"] {
            if graph_shown && !layers.iter().any(|(id, _)| *id == required) { failures.push(format!("graph layer {required} not observed")); }
        }
        failures.extend(overlapping(&layers));
        let area = window.elements().into_iter().find(|e| e.visible() && e.path().last() == Some(&ElementId::Name(GRAPH_AREA.into()))).map(|e| Rect::of(e.bounds()));
        match area {
            Some(area) => failures.extend(hidden_behind(GRAPH_AREA, area, &cards)),
            None if graph_shown => failures.push(format!("{GRAPH_AREA} not observed")),
            None => {}
        }
        failures
    }).expect("inspect frame")
}

fn check(cx: &mut TestAppContext, sizes: &[(f32, f32)], scales: &[f32]) {
    let mut failures = Vec::new();
    for &(w, h) in sizes {
        for &scale in scales {
            let existing = cx.windows();
            let window = open_run(cx, w, h, scale);
            failures.extend(inspect(cx, window).into_iter().map(|f| format!("{w}x{h} @{scale}: {f}")));
            for window in cx.windows().into_iter().filter(|w| !existing.contains(w)) {
                cx.update_window(window, |_, window, _| window.remove_window()).expect("close window");
            }
        }
    }
    assert!(failures.is_empty(), "Run view layout:\n{}", failures.join("\n"));
}

#[gpui_kit::test]
fn run_view_at_1100x700_clips_and_overlaps_nothing(cx: &mut TestAppContext) {
    check(cx, &[(1100., 700.)], &[1.0]);
}

#[gpui_kit::test]
fn run_view_at_every_matrix_size_and_scale_clips_and_overlaps_nothing(cx: &mut TestAppContext) {
    check(cx, &SIZES, &SCALES);
}

/// The two items the round 2 captures showed cut: the checklist row of the last module and the
/// "Working now" card of the overview.
const NAMED_ROW: &str = "Check citations against pages";
const NAMED_CARD: &str = "Working now";
/// Window heights swept at 1100 px wide, so the bottom edge of each region crosses both items.
const FOLDS: std::ops::RangeInclusive<u32> = 560..=900;
const FOLD_STEP: usize = 8;

#[derive(Default)]
struct Seen { whole: usize, hidden: usize }

/// The "Working now" card's own element.
const NAMED_CARD_ID: &str = "who-running";

/// The item is cut when it starts inside one of the elements that hold it and runs past that
/// element's bottom edge. Every ancestor counts, so a scroll viewport that renames its region
/// (a `Scrollable` replaces the id it wraps) still clips what it holds.
fn cut_by_holder(elements: &[gpui_kit::test::ElementSnapshot], path: &[ElementId], item: Rect) -> Option<(String, Rect)> {
    elements.iter()
        .filter(|e| e.path().len() < path.len() && path.starts_with(e.path()))
        .map(|e| (e, Rect::of(e.bounds())))
        .filter(|(_, r)| item.y + SLACK < r.bottom() && item.bottom() > r.bottom() + SLACK)
        .max_by_key(|(e, _)| e.path().len())
        .map(|(e, r)| (e.path().iter().rev().find_map(|id| match id { ElementId::Name(n) => Some(n.to_string()), _ => None }).unwrap_or_default(), r))
}

/// Whether a named item, wherever it is shown, is whole inside every element that holds it.
fn named_cuts(window: &gpui_kit::Window, height: u32, row: &mut Seen, card: &mut Seen) -> Vec<String> {
    let elements = window.elements();
    let mut found = Vec::new();
    let area = elements.iter().find(|e| e.visible() && e.path().last() == Some(&ElementId::Name(GRAPH_AREA.into()))).map(|e| Rect::of(e.bounds()));
    let mut judge = |what: &str, seen: &mut Seen, shown: Vec<(Vec<ElementId>, Rect)>, below: Option<Rect>| {
        if shown.is_empty() { seen.hidden += 1; }
        for (path, item) in shown {
            let behind = below.and_then(|a| hidden_behind(GRAPH_AREA, a, &[(path.clone(), what.to_string(), item)]).pop());
            match (cut_by_holder(&elements, &path, item), behind) {
                (Some((holder, r)), _) => found.push(format!("1100x{height}: {what} at y {:.0}..{:.0} cut by the bottom of {holder} at {:.0}", item.y, item.bottom(), r.bottom())),
                (None, Some(f)) => found.push(format!("1100x{height}: {f}")),
                (None, None) => seen.whole += 1,
            }
        }
    };
    let rows = elements.iter().filter(|e| e.visible() && e.label().is_some_and(|l| l.starts_with(&format!("{NAMED_ROW}:"))))
        .map(|e| (e.path().to_vec(), Rect::of(e.bounds()))).collect();
    judge(NAMED_ROW, row, rows, None);
    let cards: Vec<(Vec<ElementId>, Rect)> = elements.iter().filter(|e| e.visible() && e.path().last() == Some(&ElementId::Name(NAMED_CARD_ID.into())))
        .map(|e| (e.path().to_vec(), Rect::of(e.bounds()))).collect();
    let unobserved = (area.is_none() && !cards.is_empty()).then(|| format!("1100x{height}: {GRAPH_AREA} not observed beside a shown {NAMED_CARD:?} card"));
    judge(NAMED_CARD, card, cards, area);
    found.extend(unobserved);
    found
}

/// Where the named card and the graph area sit, to tell a settled overview from one that moves.
fn overview_layout(window: &gpui_kit::Window) -> Vec<Rect> {
    window.elements().iter().filter(|e| e.visible() && [NAMED_CARD_ID, GRAPH_AREA].iter().any(|id| e.path().last() == Some(&ElementId::Name((*id).into()))))
        .map(|e| Rect::of(e.bounds())).collect()
}

#[gpui_kit::test]
fn the_last_module_row_and_the_working_now_card_are_whole_or_absent_at_every_fold(cx: &mut TestAppContext) {
    let (mut row, mut card, mut failures) = (Seen::default(), Seen::default(), Vec::new());
    for height in FOLDS.step_by(FOLD_STEP) {
        let existing = cx.windows();
        let window = open_run(cx, 1100., height as f32, 1.0);
        failures.extend(cx.update_window(window, |_, window, _| named_cuts(window, height, &mut row, &mut card)).expect("inspect"));
        let before = cx.update_window(window, |_, window, _| overview_layout(window)).expect("layout");
        frame(cx, window);
        let after = cx.update_window(window, |_, window, _| overview_layout(window)).expect("layout");
        if before != after { failures.push(format!("1100x{height}: the overview has not settled: {before:?} then {after:?}")); }
        for window in cx.windows().into_iter().filter(|w| !existing.contains(w)) {
            cx.update_window(window, |_, window, _| window.remove_window()).expect("close window");
        }
    }
    assert!(failures.is_empty(), "named items cut:\n{}", failures.join("\n"));
    assert!(row.whole > 0 && row.hidden > 0, "the sweep crossed the {NAMED_ROW:?} row: whole {} hidden {}", row.whole, row.hidden);
    assert!(card.whole > 0, "the sweep showed the {NAMED_CARD:?} card whole at least once: whole {} hidden {}", card.whole, card.hidden);
}

mod rules {
    use super::*;
    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
    fn path(id: &'static str) -> Vec<ElementId> { vec![ElementId::Name("root".into()), ElementId::Name(id.into())] }

    #[test]
    fn text_running_past_the_left_of_its_column_is_clipped() {
        let found = sideways_clips(&[("run.details", r(700., 0., 400., 700.))], &[(path("run.details"), "ompare".into(), r(690., 10., 200., 20.))]);
        assert_eq!(found.len(), 1, "{found:?}");
    }
    #[test]
    fn text_inside_its_column_or_in_another_column_passes() {
        let columns = [("run.details", r(700., 0., 400., 700.))];
        assert!(sideways_clips(&columns, &[(path("run.details"), "ok".into(), r(710., 10., 200., 20.))]).is_empty());
        assert!(sideways_clips(&columns, &[(path("run.graph"), "elsewhere".into(), r(10., 10., 200., 20.))]).is_empty());
    }
    #[test]
    fn a_text_below_the_fold_of_a_scrolling_column_is_not_sideways_clipping() {
        let columns = [("run.checklist", r(0., 200., 300., 400.))];
        assert!(sideways_clips(&columns, &[(path("run.checklist"), "Check citations".into(), r(10., 590., 200., 20.))]).is_empty());
    }
    #[test]
    fn a_row_half_under_the_bottom_edge_is_cut_and_a_whole_or_hidden_row_is_not() {
        let regions = [("run.checklist", r(0., 200., 300., 400.))];
        assert_eq!(bottom_cuts(&regions, &[(path("run.checklist"), "Check citations".into(), r(10., 590., 200., 20.))]).len(), 1);
        assert!(bottom_cuts(&regions, &[(path("run.checklist"), "whole".into(), r(10., 570., 200., 20.))]).is_empty());
        assert!(bottom_cuts(&regions, &[(path("run.checklist"), "below".into(), r(10., 610., 200., 20.))]).is_empty());
        assert!(bottom_cuts(&regions, &[(path("run.details"), "elsewhere".into(), r(10., 590., 200., 20.))]).is_empty());
    }
    #[test]
    fn overlapping_layers_are_reported_and_touching_ones_are_not() {
        assert_eq!(overlapping(&[("a", r(0., 0., 50., 50.)), ("b", r(40., 40., 50., 50.))]).len(), 1);
        assert!(overlapping(&[("a", r(0., 0., 50., 50.)), ("b", r(50., 0., 50., 50.))]).is_empty());
    }
}

#[gpui_kit::test]
#[ignore]
fn dump_observed(cx: &mut TestAppContext) {
    let window = open_run(cx, 1100., 700., 1.0);
    cx.update_window(window, |_, window, _| {
        for t in texts(window) { println!("TEXT {:?} {:?} {:?}", t.text(), Rect::of(t.bounds()), t.path().last()); }
        for e in window.elements() { println!("EL {:?} {:?}", e.path().last(), Rect::of(e.bounds())); }
    }).unwrap();
}
