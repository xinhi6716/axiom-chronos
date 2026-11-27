//! Mini interaction walks against the real Shell and demo model.
use axiom::desktop::{demo, i18n, theme, Shell, Store};
use axiom::desktop::model::{self, AppState, Undoable};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| { window.refresh(); window.render_frame(cx); }).unwrap();
}
fn send_key(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| window.press(key, cx)).unwrap();
}
fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    send_key(cx, window, key);
    frame(cx, window);
}
fn open(cx: &mut TestAppContext, chinese: bool) -> (AnyWindowHandle, Entity<AppState>) {
    cx.update(|cx| { gpui_kit::init(cx); theme::apply(ThemeMode::Dark, None, cx); i18n::set(i18n::Lang::En, cx); cx.set_global(Store::open(true).unwrap()); });
    let state = cx.new(|_| {
        let mut state = demo::state();
        if chinese { demo::localize(&mut state, i18n::Lang::ZhTw); }
        state
    });
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(1440.), px(900.)) })), ..Default::default() };
    let shell_state = state.clone();
    let (main, _) = cx.update(|cx| gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))).unwrap();
    frame(cx, main);
    if chinese {
        for id in ["nav-doctor", "lang-zh", "nav-run"] {
            cx.update_window(main, |_, window, cx| window.click(id, cx)).unwrap();
            frame(cx, main);
        }
    }
    press(cx, main, if cfg!(target_os = "macos") { "cmd-shift-m" } else { "ctrl-shift-m" });
    assert!(cx.update_window(main, |_, _, _| ()).is_ok(), "the Mini shortcut must leave the Shell window usable");
    let mini = cx.windows().into_iter().find(|w| *w != main).expect("mini window");
    frame(cx, mini);
    (mini, state)
}
fn texts(cx: &mut TestAppContext, window: AnyWindowHandle, id: ElementId) -> Vec<String> {
    cx.update_window(window, |_, window, _| gpui_kit::base::test_support::texts(window).into_iter().filter(|t| t.path().contains(&id)).map(|t| t.text().to_string()).collect()).unwrap()
}
fn focus_border(cx: &mut TestAppContext, window: AnyWindowHandle, id: ElementId) -> bool {
    cx.update_window(window, |_, window, cx| {
        let Some(element) = window.try_find(id) else { return false };
        let bounds = element.bounds();
        let scale = window.scale_factor();
        element.focused() == Some(true) && window.painted_quads().iter().any(|q| {
            (q.bounds.origin.x.0 - f32::from(bounds.origin.x) * scale).abs() < 1.
                && (q.bounds.origin.y.0 - f32::from(bounds.origin.y) * scale).abs() < 1.
                && (q.bounds.size.width.0 - f32::from(bounds.size.width) * scale).abs() < 1.
                && q.border_color == cx.global::<theme::Tokens>().gold
                && (q.border_widths.left.0 - 2. * scale).abs() < 1.
        })
    }).unwrap()
}

#[gpui_kit::test]
fn mini_placement_failure_rolls_back_only_its_own_window(cx: &mut TestAppContext) {
    use axiom::base::Failure;
    use axiom::desktop::{observe_next_mini_placement_for_test, settings::WindowMode, MiniPlacementCompletion};
    use std::{cell::RefCell, rc::Rc};

    let _guard = TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let pending = Rc::new(RefCell::new(None::<MiniPlacementCompletion>));
    let observe = |cx: &mut TestAppContext| {
        let pending = pending.clone();
        cx.update(|cx| observe_next_mini_placement_for_test(cx, move |complete| {
            assert!(pending.borrow_mut().replace(complete).is_none());
        }));
    };
    let take = || pending.borrow_mut().take().expect("the actual Mini opener must forward native verification completion");
    let shortcut = if cfg!(target_os = "macos") { "cmd-shift-m" } else { "ctrl-shift-m" };

    observe(cx);
    let (first, state) = open(cx, false);
    let main = cx.windows().into_iter().find(|window| *window != first).unwrap();
    let fail = take();
    cx.update(|cx| fail(Err(Failure::new("window_open", "synthetic placement refusal")), cx));
    frame(cx, main);
    assert_eq!(cx.windows(), vec![main], "failed hidden Mini must be closed");
    assert_eq!(cx.update(|cx| Store::current(cx).mode), WindowMode::Full);
    assert!(state.read_with(cx, |state, _| state.errors.iter().any(|error| {
        error.message.contains("synthetic placement refusal")
    })), "the Shell reports the original placement failure");

    observe(cx);
    press(cx, main, shortcut);
    let old = take();
    assert_eq!(cx.windows().len(), 2, "the failed placement leaves the shortcut retryable");
    press(cx, main, shortcut);
    assert_eq!(cx.windows(), vec![main]);
    observe(cx);
    press(cx, main, shortcut);
    let latest = take();
    let current = cx.windows().into_iter().find(|window| *window != main).unwrap();
    cx.update(|cx| old(Err(Failure::new("window_open", "stale placement refusal")), cx));
    frame(cx, main);
    assert!(cx.windows().contains(&current), "an older failure cannot close the newer Mini");
    assert_eq!(cx.update(|cx| Store::current(cx).mode), WindowMode::Mini);
    cx.update(|cx| latest(Ok(()), cx));
}

#[gpui_kit::test]
fn cards_follow_board_and_language(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut other = cx.new_app();
    let mut results = Vec::new();
    for (app, zh) in [(cx, false), (&mut other, true)] {
        let (mini, _) = open(app, zh);
        let expected = if zh {
            [
                ("billing", "已卡住", "需要正式環境的憑證"),
                ("sample-lab", "進行中", "核准或拒絕發布研究報告"),
                ("rram-batch", "等待批次", "等待批次完成，目前無須操作"),
            ]
        } else {
            [
                ("billing", "Blocked", "A production credential is needed"),
                ("sample-lab", "Running", "Approve or reject Publish Research report"),
                ("rram-batch", "Waiting on batch", "Waiting for the batch to finish; nothing needed from you now"),
            ]
        };
        let main = app.windows().into_iter().find(|window| *window != mini).unwrap();
        frame(app, main);
        frame(app, mini);
        let banner = texts(app, main, "run-brief-text".into());
        let summary = texts(app, mini, "mini-summary".into());
        assert_eq!(summary, banner, "Mini uses the same summary as the Run banner");
        assert!(summary[0].contains(if zh { "發布研究報告" } else { "Publish Research report" }));
        let mut all = String::new();
        for (position, &(project, status, decision)) in expected.iter().enumerate() {
            let card = texts(app, mini, ("mini-card", position).into()).join(" ");
            results.push(card.contains(project) && card.contains(status)
                && card.contains(decision)
                && texts(app, mini, ("mini-row", position).into()).is_empty());
            all.push_str(&card);
        }
        results.push(texts(app, mini, ("mini-card", expected.len()).into()).is_empty());
        results.push(texts(app, mini, "mini-row".into()).is_empty());
        results.push(!all.contains(if zh { "繼續下一步" } else { "Continue with the next step" }));
        let waiting = texts(app, mini, ("mini-card", 2_usize).into()).join(" ");
        results.push(waiting.contains(if zh { "工作進度已更新" } else { "Work progress has been updated" }));
    }
    assert_eq!(results, vec![true; 14], "every board run has exactly one localized Mini card");
}

#[gpui_kit::test]
fn tab_focus_and_enter_controls(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut back_app = cx.new_app();
    let mut card_app = cx.new_app();
    let mut click_app = cx.new_app();
    let mut result = Vec::new();
    let (mini, state) = open(cx, false);
    let count = state.read_with(cx, |s, _| model::board_runs(s).len());
    press(cx, mini, "tab");
    result.push(focus_border(cx, mini, "mini-pin".into()));
    send_key(cx, mini, "enter");
    cx.run_until_parked();
    let pin_prior = Undoable::Setting(Store::open(true).unwrap().settings.set_mini_on_top(true));
    result.push(cx.update(|cx| Store::current(cx).mini_on_top) && state.read_with(cx, |s, _| s.undo.clone().pop() == Some(pin_prior)));
    let (mini, state) = open(&mut back_app, false);
    press(&mut back_app, mini, "tab");
    for i in 0..count { press(&mut back_app, mini, "tab"); result.push(focus_border(&mut back_app, mini, ("mini-card", i).into())); }
    press(&mut back_app, mini, "tab");
    result.push(focus_border(&mut back_app, mini, "mini-back".into()));
    let undo = state.read_with(&back_app, |s, _| s.undo.len());
    send_key(&mut back_app, mini, "enter");
    back_app.run_until_parked();
    let mini_mode = axiom::desktop::parse_options(&["--mode".into(), "mini".into()]).unwrap().mode.unwrap();
    let mut preferences = Store::open(true).unwrap().settings;
    preferences.mode = mini_mode;
    let back_prior = Undoable::Setting(preferences.set_mode(mini_mode));
    result.push(back_app.update(|cx| format!("{:?}", Store::current(cx).mode)) == "Full" && state.read_with(&back_app, |s, _| s.undo.len() == undo + 1 && s.undo.clone().pop() == Some(back_prior)));
    let (mini, state) = open(&mut card_app, false);
    let expected = state.read_with(&card_app, |s, _| s.runs.iter().position(|run| run.project == "billing"));
    press(&mut card_app, mini, "tab");
    press(&mut card_app, mini, "tab");
    send_key(&mut card_app, mini, "enter");
    card_app.run_until_parked();
    result.push(card_app.update(|cx| format!("{:?}", Store::current(cx).mode)) == "Full" && state.read_with(&card_app, |s, _| s.current) == expected);
    let (mini, state) = open(&mut click_app, false);
    let expected = state.read_with(&click_app, |s, _| s.runs.iter().position(|run| run.project == "sample-lab"));
    let present = click_app.update_window(mini, |_, window, _| window.try_find(("mini-card", 1_usize)).is_some()).unwrap();
    if present {
        click_app.update_window(mini, |_, window, cx| window.click(("mini-card", 1_usize), cx)).unwrap();
        click_app.run_until_parked();
    }
    result.push(present && click_app.update(|cx| format!("{:?}", Store::current(cx).mode)) == "Full" && state.read_with(&click_app, |s, _| s.current) == expected);
    assert_eq!(result, vec![true; count + 6], "Tab order, visible gold focus and activation effects");
}

#[gpui_kit::test]
fn shell_mini_honors_installed_offscreen_placement(cx: &mut TestAppContext) {
    use axiom::desktop::targets::place::{self, Place};
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.update(|cx| place::install(Place::Offscreen, cx));
    let (mini, _) = open(cx, false);
    let (bounds, focused) = cx.update_window(mini, |_, window, cx| {
        (window.bounds(), window.focused(cx).is_some())
    }).unwrap();
    assert_eq!(bounds.origin, gpui_kit::point(px(-3000.), px(-3000.)), "C17: Shell Mini must honor installed offscreen placement");
    assert_eq!(bounds.size, size(px(380.), px(520.)), "C17: placement preserves Mini size");
    assert!(!focused, "C17: opening a placed Mini must leave its GPUI focus unclaimed");
}

#[gpui_kit::test]
fn mini_keeps_registered_panel_through_fault_and_retry(cx: &mut TestAppContext) {
    use axiom::desktop::{
        components::panel::retry_id,
        data::faults::{self, Fault, FaultPlan},
        targets,
    };

    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = targets::find("mini").expect("registered Mini target");
    let panel = target.panels[0];
    let (window, state) = open(cx, false);
    let minimum = size(px(320.), px(400.));
    cx.simulate_window_resize(window, minimum);
    for scale in [1., 1.5, 2.] {
        cx.simulate_window_scale_factor_change(window, scale);
        frame(cx, window);
        cx.update_window(window, |_, window, _| {
            assert_eq!(window.viewport_size(), minimum, "Mini exercises its minimum viewport");
            for id in target.panels.iter().chain(target.actions) {
                let element = window.try_find(*id);
                assert!(element.is_some(), "Mini must render registered element {id}");
                let bounds = element.unwrap().bounds();
                assert!(
                    bounds.origin.x >= px(0.) && bounds.origin.y >= px(0.)
                        && bounds.size.width > px(0.) && bounds.size.height > px(0.)
                        && bounds.origin.x + bounds.size.width <= minimum.width
                        && bounds.origin.y + bounds.size.height <= minimum.height,
                    "Mini registered element {id} must fit the minimum viewport at scale {scale}: {bounds:?}"
                );
            }
        }).unwrap();
    }

    cx.update(|cx| faults::install(FaultPlan([(panel.to_owned(), Fault::Corrupt)].into()), cx));
    frame(cx, window);
    let panel_id = ElementId::Name(panel.into());
    assert!(
        texts(cx, window, panel_id.clone()).iter().any(|text| text == "Invalid content"),
        "Mini must retain its registered panel ID when showing a fault"
    );
    state.update(cx, |state, cx| {
        state.feeds.runs.loaded = false;
        state.feeds.runs.error = Some(("Runs feed unavailable".into(), std::time::UNIX_EPOCH));
        cx.notify();
    });
    cx.update(|cx| faults::install(FaultPlan::default(), cx));
    frame(cx, window);
    assert!(
        texts(cx, window, panel_id.clone()).iter().any(|text| text == "Invalid content"),
        "Mini must keep the fault visible until Retry"
    );
    assert!(
        state.read_with(cx, |state, _| !state.feeds.runs.loaded && state.feeds.runs.error.is_some()),
        "Runs feed must still be failed before Retry"
    );
    assert!(
        texts(cx, window, ("mini-card", 0_usize).into()).is_empty(),
        "Mini must hide board cards while the Runs feed is failed"
    );
    let retry = ElementId::Name(retry_id(panel).into());
    cx.update_window(window, |_, window, cx| window.click(retry, cx)).unwrap();
    frame(cx, window);
    assert!(
        state.read_with(cx, |state, _| state.feeds.runs.loaded && state.feeds.runs.error.is_none()),
        "Retry must reload the failed Runs feed"
    );
    assert!(
        !texts(cx, window, ("mini-card", 0_usize).into()).is_empty()
            && !texts(cx, window, panel_id).iter().any(|text| text == "Invalid content"),
        "Retry must restore Mini's board cards"
    );
}
