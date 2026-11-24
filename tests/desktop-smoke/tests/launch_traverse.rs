//! The wish launch and the write traversal in the real shell, in a headless window: the launch
//! plays when the orchestrator's first module claim arrives (even while another screen is shown),
//! lands on the mesh's own cards, and Esc ends it wherever focus sits; a unit that starts work
//! lights the mesh, its checklist row and the stage strip from one shared moment.
use axiom::desktop::model::{AppState, Screen, Selection, UnitState};
use axiom::desktop::ux::launch::{LaunchFacts, Seen};
use axiom::desktop::{demo, i18n, settings, theme, Drawn, Shell, Store, ASSEMBLY_MAX};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point, TestAppContext, WindowBounds, WindowOptions};
use std::time::Duration;

fn open(cx: &mut TestAppContext, reduce: bool, change: impl FnOnce(&mut AppState)) -> (AnyWindowHandle, Entity<AppState>) {
    open_at(cx, (1440., 900., 1.0), reduce, change)
}

fn open_at(cx: &mut TestAppContext, (width, height, scale): (f32, f32, f32), reduce: bool, change: impl FnOnce(&mut AppState)) -> (AnyWindowHandle, Entity<AppState>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
        cx.set_reduce_motion(reduce);
    });
    let mut initial = demo::state();
    initial.view = Screen::Run;
    initial.selection = Selection::None;
    initial.reduce_motion = reduce;
    change(&mut initial);
    let state = cx.new(|_| initial);
    let bounds = Bounds { origin: Point::default(), size: size(px(width), px(height)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx
        .update(|cx| gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx))))
        .expect("open the shell");
    cx.simulate_window_scale_factor_change(window, scale);
    for _ in 0..4 { frame(cx, window); }
    (window, state)
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| { window.refresh(); window.render_frame(cx); }).expect("render");
    cx.run_until_parked();
}

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> bool {
    cx.update_window(window, |_, window, _| window.elements().into_iter().any(|e| e.visible() && e.path().last() == Some(&ElementId::Name(id.into())))).unwrap()
}

fn numbered(cx: &mut TestAppContext, window: AnyWindowHandle, name: &'static str) -> Vec<(u64, Bounds<Pixels>)> {
    cx.update_window(window, |_, window, _| window.elements().into_iter().filter_map(|e| match e.path().last() {
        Some(ElementId::NamedInteger(n, i)) if n.as_ref() == name => Some((*i, e.bounds())),
        _ => None,
    }).collect()).unwrap()
}

/// The orchestrator claims the wish's first module after the app has watched it plan.
fn begin_work(cx: &mut TestAppContext, state: &Entity<AppState>) {
    cx.update(|cx| state.update(cx, |s, cx| {
        let session = s.run().expect("a current wish").session.clone();
        s.ux.launches.observe(session.clone(), Seen { facts: LaunchFacts::default(), claimed: false, first: true });
        s.ux.launches.observe(session, Seen { facts: LaunchFacts::default(), claimed: true, first: false });
        cx.notify();
    }));
}

#[gpui_kit::test]
fn the_launch_plays_when_work_begins_even_if_another_screen_was_shown(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |s| s.view = Screen::Wishes);
    begin_work(cx, &state);
    for _ in 0..3 { frame(cx, window); }
    assert!(!shown(cx, window, "run-assembly"), "nothing plays over the Wishes screen");
    cx.update(|cx| state.update(cx, |s, cx| s.set_view(Screen::Run, cx)));
    frame(cx, window);
    assert!(shown(cx, window, "run-assembly"), "the owed launch plays when the Run view is reached");
    cx.update_window(window, |_, window, cx| window.click("run-assembly-skip", cx)).unwrap();
    frame(cx, window);
    assert!(!shown(cx, window, "run-assembly"));
    cx.update(|cx| state.update(cx, |s, cx| s.set_view(Screen::Wishes, cx)));
    frame(cx, window);
    cx.update(|cx| state.update(cx, |s, cx| s.set_view(Screen::Run, cx)));
    frame(cx, window);
    assert!(!shown(cx, window, "run-assembly"), "once per wish");
}

/// In a focus mode the Run view draws one panel and no launch, so the launch stays owed until
/// the whole window is back, however long that takes.
fn the_launch_waits_for_the_whole_window(cx: &mut TestAppContext, panel: settings::FocusPanel) {
    let (window, state) = open(cx, false, |_| {});
    cx.update(|cx| settings::set_mode(settings::WindowMode::Focus(panel), cx));
    for _ in 0..2 { frame(cx, window); }
    begin_work(cx, &state);
    for _ in 0..3 { frame(cx, window); }
    assert!(!shown(cx, window, "run-assembly"), "{panel:?}: a focus mode draws no launch");
    std::thread::sleep(ASSEMBLY_MAX + Duration::from_millis(200));
    frame(cx, window);
    cx.update(|cx| settings::set_mode(settings::WindowMode::Full, cx));
    for _ in 0..2 { frame(cx, window); }
    assert!(shown(cx, window, "run-assembly"), "{panel:?}: the owed launch plays once the whole window is back");
}

#[gpui_kit::test]
fn the_launch_waits_out_graph_focus(cx: &mut TestAppContext) {
    the_launch_waits_for_the_whole_window(cx, settings::FocusPanel::Graph);
}

#[gpui_kit::test]
fn the_launch_waits_out_checklist_focus(cx: &mut TestAppContext) {
    the_launch_waits_for_the_whole_window(cx, settings::FocusPanel::Checklist);
}

#[gpui_kit::test]
fn a_wish_already_at_work_does_not_play_by_itself(cx: &mut TestAppContext) {
    let (window, _) = open(cx, false, |_| {});
    for _ in 0..3 { frame(cx, window); }
    assert!(!shown(cx, window, "run-assembly"), "the Run view shows a running wish without replaying its start");
}

#[gpui_kit::test]
fn reduced_motion_skips_the_launch(cx: &mut TestAppContext) {
    let (window, state) = open(cx, true, |_| {});
    begin_work(cx, &state);
    for _ in 0..3 { frame(cx, window); }
    assert!(!shown(cx, window, "run-assembly"));
}

#[gpui_kit::test]
fn esc_ends_the_launch_from_the_replay_button(cx: &mut TestAppContext) {
    let (window, _) = open(cx, false, |_| {});
    cx.update_window(window, |_, window, cx| window.click("action:run.play-launch", cx)).unwrap();
    frame(cx, window);
    assert!(shown(cx, window, "run-assembly"), "the replay plays");
    assert!(!shown(cx, window, "run-panes"), "the Run panes are not drawn under the opaque launch");
    cx.update_window(window, |_, window, cx| window.press("escape", cx)).unwrap();
    frame(cx, window);
    assert!(!shown(cx, window, "run-assembly"), "Esc ends it with focus on the replay button");
    assert!(shown(cx, window, "run-panes"), "the Run view is drawn again");
}

#[gpui_kit::test]
fn esc_ends_the_launch_from_the_checklist(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |_| {});
    let row = cx.update_window(window, |_, window, _| window.elements().into_iter()
        .find(|e| e.visible() && e.label().is_some_and(|l| l.ends_with(": Running")))
        .map(|e| e.path().last().cloned().expect("an observed row id"))).unwrap().expect("a running checklist row");
    cx.update_window(window, |_, window, cx| window.click(row, cx)).unwrap();
    frame(cx, window);
    cx.update(|cx| state.update(cx, |s, cx| s.select(Selection::None, cx)));
    begin_work(cx, &state);
    frame(cx, window);
    assert!(shown(cx, window, "run-assembly"), "the launch plays over the focused checklist");
    cx.update_window(window, |_, window, cx| window.press("escape", cx)).unwrap();
    frame(cx, window);
    assert!(!shown(cx, window, "run-assembly"), "Esc ends it before the list clears its selection");
}

#[gpui_kit::test]
fn esc_ends_the_launch_from_the_left_nav(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |_| {});
    for _ in 0..60 {
        if cx.update_window(window, |_, window, _| window.find("nav-run").focused() == Some(true)).unwrap() { break; }
        cx.update_window(window, |_, window, cx| window.press("tab", cx)).unwrap();
        frame(cx, window);
    }
    assert_eq!(cx.update_window(window, |_, window, _| window.find("nav-run").focused()).unwrap(), Some(true), "Tab reaches the Run nav button");
    begin_work(cx, &state);
    frame(cx, window);
    assert!(shown(cx, window, "run-assembly"), "the launch plays while focus is on the left nav");
    cx.update_window(window, |_, window, cx| window.press("escape", cx)).unwrap();
    frame(cx, window);
    assert!(!shown(cx, window, "run-assembly"), "Esc ends it with focus on the left nav");
}

#[gpui_kit::test]
fn the_frames_that_draw_the_launch_or_a_write_are_named_for_the_perf_log(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |_| {});
    let drawn = |cx: &mut TestAppContext| cx.update(|cx| cx.default_global::<Drawn>().take());
    frame(cx, window);
    let _ = drawn(cx);
    frame(cx, window);
    assert!(drawn(cx).is_empty(), "a still Run view draws no measured motion");
    begin_work(cx, &state);
    frame(cx, window);
    assert!(drawn(cx).contains(&"launch"), "the first frame of the launch is named");
    cx.update_window(window, |_, window, cx| window.click("run-assembly-skip", cx)).unwrap();
    frame(cx, window);
    let _ = drawn(cx);
    frame(cx, window);
    assert!(!drawn(cx).contains(&"launch"), "a skipped launch draws no more");
    start_a_unit(cx, window, &state);
    frame(cx, window);
    assert!(drawn(cx).contains(&"write"), "the first frame of a write is named");
}

#[gpui_kit::test]
fn the_constellation_lands_on_the_mesh_cards_at_their_zoom(cx: &mut TestAppContext) {
    let (window, _) = open(cx, false, |_| {});
    cx.update_window(window, |_, window, cx| window.click("mesh-zoom-in", cx)).unwrap();
    for _ in 0..3 { frame(cx, window); }
    let cards = numbered(cx, window, "mesh-module-node");
    assert!(!cards.is_empty(), "the mesh draws its module cards before the launch");
    cx.update_window(window, |_, window, cx| window.click("action:run.play-launch", cx)).unwrap();
    frame(cx, window);
    let landings = numbered(cx, window, "run-assembly-landing");
    assert!(!landings.is_empty(), "the launch knows where the mesh draws its modules");
    for (i, landing) in &landings {
        let card = cards.iter().find(|(c, _)| c == i).unwrap_or_else(|| panic!("module {i} is drawn by the mesh")).1;
        let (lc, cc) = (landing.center(), card.center());
        assert!((f32::from(lc.x) - f32::from(cc.x)).abs() <= 1.0 && (f32::from(lc.y) - f32::from(cc.y)).abs() <= 1.0,
            "module {i} lands at {lc:?}, its card is at {cc:?}");
    }
    cx.update_window(window, |_, window, cx| window.click("run-assembly-skip", cx)).unwrap();
    frame(cx, window);
    let back: Vec<_> = numbered(cx, window, "mesh-module-node").into_iter().map(|(i, b)| (i, b.center())).collect();
    assert_eq!(back, cards.iter().map(|(i, b)| (*i, b.center())).collect::<Vec<_>>(), "the cards come back where the stars landed");
}

/// The first time the Run view is reached, its mesh has never been drawn, the launch veil covers
/// it and the screen is still sliding in; the stars still know this layout's cards, measured from
/// the launch's own corner, before they gather, so they never jump.
#[gpui_kit::test]
fn a_first_launch_after_another_screen_knows_the_cards_before_the_stars_gather(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |s| s.view = Screen::Wishes);
    begin_work(cx, &state);
    for _ in 0..2 { frame(cx, window); }
    cx.update(|cx| state.update(cx, |s, cx| s.set_view(Screen::Run, cx)));
    let in_launch = |cx: &mut TestAppContext| {
        frame(cx, window);
        assert!(shown(cx, window, "run-assembly"), "the owed launch plays");
        let corner = cx.update_window(window, |_, window, _| window.elements().into_iter()
            .find(|e| e.path().last() == Some(&ElementId::Name("run-assembly".into()))).map(|e| e.bounds().origin)).unwrap().expect("the launch is drawn");
        numbered(cx, window, "run-assembly-landing").into_iter()
            .map(|(i, b)| (i, (f32::from(b.center().x - corner.x), f32::from(b.center().y - corner.y)), b.center())).collect::<Vec<_>>()
    };
    in_launch(cx);
    let early = in_launch(cx);
    assert!(!early.is_empty(), "by its second frame the first launch knows where this Run layout draws the module cards");
    std::thread::sleep(Duration::from_millis(500));
    let settled = in_launch(cx);
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() <= 1.0 && (a.1 - b.1).abs() <= 1.0;
    for ((i, at, _), (j, later, _)) in early.iter().zip(&settled) {
        assert!(i == j && near(*at, *later), "module {i} lands at {at:?} in the launch's frame early on and at {later:?} once the screen has settled");
    }
    cx.update_window(window, |_, window, cx| window.click("run-assembly-skip", cx)).unwrap();
    frame(cx, window);
    let cards = numbered(cx, window, "mesh-module-node");
    assert!(!cards.is_empty(), "the Run view draws its module cards after the launch");
    for (i, _, landing) in &settled {
        let card = cards.iter().find(|(c, _)| c == i).unwrap_or_else(|| panic!("module {i} is drawn by the mesh")).1.center();
        assert!(near((f32::from(landing.x), f32::from(landing.y)), (f32::from(card.x), f32::from(card.y))),
            "module {i} lands at {landing:?}; the Run view draws its card at {card:?}");
    }
}

/// The layout_matrix sizes and DPI scales, after the 1100 x 700 window the review measured.
fn first_launch_viewports() -> Vec<(f32, f32, f32)> {
    let mut all = vec![(1100., 700., 1.0)];
    for (w, h) in [(800., 600.), (1100., 700.), (1920., 1200.), (3440., 1440.)] {
        for scale in [1.0, 1.5, 2.0] { all.push((w, h, scale)); }
    }
    all
}

/// Every launch frame after another screen, from the first gathering particles to the hand-over:
/// the landings appear within the first frames, once this Run layout has settled, and from then on
/// none moves more than 1 px; the cards the Run view draws after the hand-over sit under them.
/// Where the Run view shows no module cards (a narrow window opens on the checklist tab), the
/// stars keep to their ring and show no landings.
#[gpui_kit::test]
fn a_first_launch_after_another_screen_lands_where_the_cards_stay_through_the_hand_over(cx: &mut TestAppContext) {
    const KNOWN_BY: usize = 6;
    let mut failures = Vec::new();
    for viewport in first_launch_viewports() {
        let existing = cx.windows();
        let (window, state) = open_at(cx, viewport, false, |s| s.view = Screen::Wishes);
        let at = format!("{}x{} @{}", viewport.0, viewport.1, viewport.2);
        begin_work(cx, &state);
        for _ in 0..2 { frame(cx, window); }
        cx.update(|cx| state.update(cx, |s, cx| s.set_view(Screen::Run, cx)));
        let mut seen: Vec<(usize, Vec<(u64, Point<Pixels>)>)> = Vec::new();
        let deadline = std::time::Instant::now() + ASSEMBLY_MAX + Duration::from_secs(5);
        let mut frames = 0;
        loop {
            frame(cx, window);
            let corner = cx.update_window(window, |_, window, _| window.elements().into_iter()
                .find(|e| e.path().last() == Some(&ElementId::Name("run-assembly".into()))).map(|e| e.bounds().origin)).unwrap();
            let Some(corner) = corner else { break };
            frames += 1;
            let landings: Vec<(u64, Point<Pixels>)> = numbered(cx, window, "run-assembly-landing").into_iter()
                .map(|(i, b)| (i, b.center() - corner)).collect();
            if !landings.is_empty() || !seen.is_empty() { seen.push((frames, landings)); }
            assert!(std::time::Instant::now() < deadline, "{at}: the launch ends");
        }
        let cards: Vec<(u64, Point<Pixels>)> = numbered(cx, window, "mesh-module-node").into_iter().map(|(i, b)| (i, b.center())).collect();
        let corner = cx.update_window(window, |_, window, _| window.elements().into_iter()
            .find(|e| e.path().last() == Some(&ElementId::Name("run-panes".into()))).map(|e| e.bounds().origin)).unwrap();
        let near = |a: Point<Pixels>, b: Point<Pixels>| f32::from((a.x - b.x).abs()) <= 1.0 && f32::from((a.y - b.y).abs()) <= 1.0;
        match (seen.first(), corner) {
            (None, _) if cards.is_empty() => {}
            (Some((n, _)), _) if cards.is_empty() => failures.push(format!("{at}: launch frame {n} shows landings, but the Run view draws no module cards here")),
            (None, _) => failures.push(format!("{at}: the first launch never knew where the module cards are")),
            (Some((first, _)), _) if *first > KNOWN_BY => failures.push(format!("{at}: the landings were first known in launch frame {first}, after frame {KNOWN_BY}")),
            (_, None) => failures.push(format!("{at}: the Run panes are drawn after the hand-over")),
            (Some(_), Some(corner)) => {
                let last = &seen.last().expect("a frame").1;
                'frames: for (n, landings) in &seen {
                    for (i, landing) in last {
                        match landings.iter().find(|(j, _)| j == i) {
                            Some((_, p)) if near(*p, *landing) => {}
                            other => { failures.push(format!("{at}: module {i} lands at {:?} in launch frame {n} and at {landing:?} at the hand-over", other.map(|(_, p)| *p))); break 'frames; }
                        }
                    }
                }
                for (i, landing) in last {
                    match cards.iter().find(|(c, _)| c == i) {
                        Some((_, card)) if near(*landing, *card - corner) => {}
                        other => failures.push(format!("{at}: module {i} lands at {landing:?}; the Run view then draws its card at {:?}", other.map(|(_, c)| *c - corner))),
                    }
                }
            }
        }
        for window in cx.windows().into_iter().filter(|w| !existing.contains(w)) {
            cx.update_window(window, |_, window, _| window.remove_window()).expect("close window");
        }
    }
    assert!(failures.is_empty(), "a first launch after another screen moves its landings:
{}", failures.join("
"));
}

/// Starts work on a unit, not at work now, whose checklist row is on screen; returns its title.
fn start_a_unit(cx: &mut TestAppContext, window: AnyWindowHandle, state: &Entity<AppState>) -> String {
    let shown: Vec<String> = cx.update_window(window, |_, window, _| window.elements().into_iter()
        .filter(|e| e.visible())
        .filter_map(|e| e.label().map(str::to_owned)).collect()).unwrap();
    cx.update(|cx| state.update(cx, |s, cx| {
        let index = s.current.expect("a current wish");
        let unit = s.runs[index].units.iter_mut()
            .find(|u| u.state != UnitState::Running && shown.iter().any(|l| l.starts_with(&format!("{}: ", u.title))))
            .unwrap_or_else(|| panic!("a unit at rest with its row on screen: {shown:?}"));
        unit.state = UnitState::Running;
        cx.notify();
        unit.title.to_string()
    }))
}

fn write_state(cx: &mut TestAppContext, window: AnyWindowHandle, title: &str) -> (usize, usize, bool) {
    let steps = numbered(cx, window, "mesh-trail-step").len();
    let reached = numbered(cx, window, "mesh-trail-reached").len();
    let in_use = cx.update_window(window, |_, window, _| window.elements().into_iter()
        .any(|e| e.label().is_some_and(|l| l.starts_with(&format!("{title}:")) && l.ends_with("· in use")))).unwrap();
    (reached, steps, in_use)
}

#[gpui_kit::test]
fn a_write_lights_the_mesh_its_row_and_the_strip_from_one_moment(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |_| {});
    let title = start_a_unit(cx, window, &state);
    frame(cx, window);
    let (reached, steps, in_use) = write_state(cx, window, &title);
    assert!(reached + steps == 3 && reached < 3, "the strip names core › module › unit and starts at the core: {reached}/{}", reached + steps);
    assert!(!in_use, "the row waits for the light to reach the unit");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        std::thread::sleep(Duration::from_millis(20));
        frame(cx, window);
        let (reached, steps, in_use) = write_state(cx, window, &title);
        if reached == 3 {
            assert_eq!(steps, 0);
            assert!(in_use, "the row is marked in the frame the strip reaches the unit");
            break;
        }
        assert!(!in_use, "the row is not marked before the strip reaches the unit");
        assert!(std::time::Instant::now() < deadline, "the write reached the unit: {reached}/{}", reached + steps);
    }
}

#[gpui_kit::test]
fn under_reduced_motion_a_write_shows_its_end_state_everywhere_at_once(cx: &mut TestAppContext) {
    let (window, state) = open(cx, true, |_| {});
    let title = start_a_unit(cx, window, &state);
    frame(cx, window);
    let (reached, steps, in_use) = write_state(cx, window, &title);
    assert_eq!((reached, steps), (3, 0));
    let labels: Vec<String> = cx.update_window(window, |_, window, _| window.elements().into_iter().filter_map(|e| e.label().map(str::to_owned)).filter(|l| l.contains(&title)).collect()).unwrap();
    assert!(in_use, "{title}: {labels:?}");
}

/// The names the stage strip shows, in order.
fn strip_names(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    let strip = ElementId::Name("mesh-trail".into());
    cx.update_window(window, |_, window, _| gpui_kit::base::test_support::texts(window).into_iter()
        .filter(|t| t.visible() && t.path().contains(&strip))
        .map(|t| t.text().to_owned()).collect()).unwrap()
}

#[gpui_kit::test]
fn a_write_takes_the_strip_from_a_selected_node_and_hands_it_back(cx: &mut TestAppContext) {
    let (window, state) = open(cx, false, |_| {});
    let read = cx.update(|cx| {
        let s = state.read(cx);
        let run = s.run().expect("a current wish");
        run.units.iter().position(|u| u.state == UnitState::Running).map(|i| (i, run.units[i].id.to_string())).expect("a unit at work")
    });
    cx.update(|cx| state.update(cx, |s, cx| s.select(Selection::Unit(read.0), cx)));
    std::thread::sleep(Duration::from_millis(1000));
    frame(cx, window);
    assert_eq!(strip_names(cx, window).last(), Some(&read.1), "the strip names the selected unit's read path");
    let title = start_a_unit(cx, window, &state);
    let written = cx.update(|cx| state.read(cx).run().unwrap().units.iter().find(|u| u.title.as_ref() == title).unwrap().id.to_string());
    frame(cx, window);
    assert_eq!(strip_names(cx, window).last(), Some(&written), "a write lighting in the background takes the strip");
    let (reached, steps, in_use) = write_state(cx, window, &title);
    assert!(reached < 3 && reached + steps == 3 && !in_use, "the strip and the row start together: {reached}/{}, in use {in_use}", reached + steps);
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        std::thread::sleep(Duration::from_millis(20));
        frame(cx, window);
        let (reached, steps, in_use) = write_state(cx, window, &title);
        assert_eq!(strip_names(cx, window).last(), Some(&written), "the strip stays on the write while it lights");
        if reached == 3 {
            assert!(steps == 0 && in_use, "the row is marked in the frame the strip reaches the unit");
            break;
        }
        assert!(!in_use, "the row is not marked before the strip reaches the unit");
        assert!(std::time::Instant::now() < deadline, "the write reached the unit");
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    loop {
        std::thread::sleep(Duration::from_millis(50));
        frame(cx, window);
        if strip_names(cx, window).last() == Some(&read.1) { break; }
        assert!(std::time::Instant::now() < deadline, "the strip returns to the selected unit once the write has shown: {:?}", strip_names(cx, window));
    }
}
