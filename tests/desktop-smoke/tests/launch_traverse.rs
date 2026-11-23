//! The wish launch and the write traversal in the real shell, in a headless window: the launch
//! plays when the orchestrator's first module claim arrives (even while another screen is shown),
//! lands on the mesh's own cards, and Esc ends it wherever focus sits; a unit that starts work
//! lights the mesh, its checklist row and the stage strip from one shared moment.
use axiom::desktop::model::{AppState, Screen, Selection, UnitState};
use axiom::desktop::ux::launch::{LaunchFacts, Seen};
use axiom::desktop::{demo, i18n, theme, Shell, Store};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point, TestAppContext, WindowBounds, WindowOptions};
use std::time::Duration;

fn open(cx: &mut TestAppContext, reduce: bool, change: impl FnOnce(&mut AppState)) -> (AnyWindowHandle, Entity<AppState>) {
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
    let bounds = Bounds { origin: Point::default(), size: size(px(1440.), px(900.)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx
        .update(|cx| gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx))))
        .expect("open the shell");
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
    cx.update_window(window, |_, window, cx| window.press("escape", cx)).unwrap();
    frame(cx, window);
    assert!(!shown(cx, window, "run-assembly"), "Esc ends it with focus on the replay button");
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
fn the_constellation_lands_on_the_mesh_cards_at_their_zoom(cx: &mut TestAppContext) {
    let (window, _) = open(cx, false, |_| {});
    cx.update_window(window, |_, window, cx| window.click("mesh-zoom-in", cx)).unwrap();
    for _ in 0..3 { frame(cx, window); }
    cx.update_window(window, |_, window, cx| window.click("action:run.play-launch", cx)).unwrap();
    frame(cx, window);
    let cards = numbered(cx, window, "mesh-module-node");
    let landings = numbered(cx, window, "run-assembly-landing");
    assert!(!landings.is_empty(), "the launch knows where the mesh draws its modules");
    for (i, landing) in &landings {
        let card = cards.iter().find(|(c, _)| c == i).unwrap_or_else(|| panic!("module {i} is drawn by the mesh")).1;
        let (lc, cc) = (landing.center(), card.center());
        assert!((f32::from(lc.x) - f32::from(cc.x)).abs() <= 1.0 && (f32::from(lc.y) - f32::from(cc.y)).abs() <= 1.0,
            "module {i} lands at {lc:?}, its card is at {cc:?}");
    }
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
