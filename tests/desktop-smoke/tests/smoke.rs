//! Opens the real shell on the demo state in a headless window, switches through every screen and
//! checks each one renders. A panic in any view's render fails the test.
use axiom::desktop::model::Screen;
use axiom::desktop::ux::Page;
use axiom::desktop::{demo, i18n, theme, Shell, Store};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size, AppContext as _, Bounds, ElementId, Point, TestAppContext, WindowBounds, WindowOptions};
use std::{fs, sync::Mutex, thread, time::{Duration, Instant}};

const SCREENS: [Screen; 5] = [Screen::Run, Screen::Wishes, Screen::Memory, Screen::Usage, Screen::Doctor];
static INPUT_TESTS: Mutex<()> = Mutex::new(());

#[gpui_kit::test]
fn first_frame_input_reaches_the_shell_and_is_reported(cx: &mut TestAppContext) {
    let _input = INPUT_TESTS.lock().unwrap_or_else(|error| error.into_inner());
    let log = tempfile::tempdir().unwrap();
    let path = log.path().join("interactive.jsonl");
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).expect("open temporary settings"));
    });
    for (target, shortcut, expected) in [
        ("ctrl-k", true, Some("palette-scrim")),
        ("x", true, None),
        ("nav-research", false, Some("research.page")),
    ] {
        let state = cx.new(|_| {
            let mut state = demo::state();
            state.reduce_motion = false;
            state
        });
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(state, false, window, cx).with_launch(Instant::now().into()))
            })
        }).expect("open the headless shell");
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("launch").is_some(), "the intro is present on the first frame");
            if target == "ctrl-k" {
                axiom::desktop::perf::install(path.clone(), Instant::now(), cx);
            }
            if shortcut {
                w.press(target, cx);
            } else {
                w.click(target, cx);
            }
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.render_frame(cx);
            if let Some(expected) = expected {
                assert!(w.try_find(expected).is_some(), "first-frame input {target} reaches its control");
            }
            assert!(w.try_find("launch").is_none(), "first-frame input {target} ends the intro");
            w.remove_window();
        }).unwrap();
        if target == "ctrl-k" {
            let deadline = Instant::now() + Duration::from_secs(2);
            let reported = loop {
                let record = fs::read_to_string(&path).unwrap_or_default();
                if record.lines().any(|line| line.contains("\"t\":\"interactive\"")) {
                    break true;
                }
                if Instant::now() >= deadline {
                    break false;
                }
                thread::sleep(Duration::from_millis(10));
            };
            assert!(reported, "the first-frame bound shortcut writes the interactive marker");
        }
    }
}

#[gpui_kit::test]
fn research_rail_opens_and_tracks_the_page(cx: &mut TestAppContext) {
    let _input = INPUT_TESTS.lock().unwrap_or_else(|error| error.into_inner());
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).expect("open temporary settings"));
    });
    let state = cx.new(|_| {
        let mut state = demo::state();
        state.reduce_motion = true;
        state
    });
    let shell_state = state.clone();
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(shell_state, false, window, cx))
        })
    }).expect("open the headless shell");
    let frame = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| w.render_frame(cx)).unwrap();
    };
    let shown = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, w, _| w.try_find(id).is_some()).unwrap()
    };
    frame(cx);
    assert!(shown(cx, "nav-research"), "the rail offers Research before a page is open");
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find((ElementId::from("nav-memory"), "star-book")).is_some(), "Memory keeps its StarBook glyph");
        assert!(window.try_find((ElementId::from("nav-research"), "star-book")).is_none(), "Research must have a separate glyph from Memory");
        assert!(window.try_find((ElementId::from("nav-research"), "research-lens")).is_some(), "Research renders its own lens glyph");
    }).unwrap();
    let highlighted = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, w, _| {
            w.try_find((ElementId::from(id), "underline"))
                .is_some_and(|underline| underline.visible())
        }).unwrap()
    };
    assert!(!highlighted(cx, "nav-research"), "Research is not highlighted initially");
    cx.update_window(window, |_, w, cx| w.click("nav-research", cx)).unwrap();
    frame(cx);
    assert_eq!(state.read_with(cx, |s, _| s.ux.page.clone()), Some(Page::Research));
    assert!(shown(cx, "research.page"), "the Research page renders after opening from the rail");
    assert!(highlighted(cx, "nav-research"), "Research is highlighted while its page is open");
    cx.update_window(window, |_, window, _| {
        assert!(
            window.elements().iter().any(|element| {
                element.label() == Some("Research") && element.selected() == Some(true)
            }),
            "Research navigation must be present and selected on the Research page",
        );
        assert!(
            window.elements().iter().any(|element| {
                element.label() == Some("Research")
                    && element.description() == Some("Open the research workspace")
            }),
            "the English Research tooltip describes the destination",
        );
    }).unwrap();
    assert!(!highlighted(cx, "nav-run"), "the underlying Run view is no longer highlighted");
    cx.update_window(window, |_, w, cx| w.press("escape", cx)).unwrap();
    frame(cx);
    assert_eq!(state.read_with(cx, |s, _| s.ux.page.clone()), None);
    assert!(!highlighted(cx, "nav-research"), "closing the page clears the Research highlight");
    assert!(highlighted(cx, "nav-run"), "closing Research restores the Run highlight");
    cx.update(|cx| i18n::set(i18n::Lang::ZhTw, cx));
    frame(cx);
    cx.update_window(window, |_, window, _| {
        assert!(
            window.elements().iter().any(|element| {
                element.label() == Some("研究")
                    && element.description() == Some("開啟研究工作區")
            }),
            "the Traditional Chinese Research tooltip describes the destination",
        );
    }).unwrap();
}

#[gpui_kit::test]
fn mini_capture_requires_placement(cx: &mut TestAppContext) {
    use axiom::desktop::{
        settings::WindowMode,
        targets::{self, CaptureState, Opening, Unregistered},
    };
    let state = cx.new(|_| demo::state());
    let shell_state = state.clone();
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).expect("open temporary settings"));
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(shell_state, true, window, cx))
        })
        .expect("open the headless shell")
    });
    let target = targets::find("mini").expect("Mini target is registered");
    let mut dispatch_probe = targets::find("storage").expect("Storage target is registered");
    dispatch_probe.opening = Opening::Window("mini");
    let open = |cx: &mut TestAppContext, target: &targets::Target| {
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_target(target, CaptureState::Live, window, cx)
            })
        }).expect("invoke capture from the live shell")
    };
    assert_eq!(
        open(cx, &target),
        Err(Unregistered { target: "mini".into(), state: CaptureState::Live }),
        "Mini capture refuses missing placement before opening a window",
    );
    let _ = open(cx, &dispatch_probe);
    assert_eq!(
        state.read_with(cx, |state, _| state.ux.page.clone()),
        None,
        "missing Mini placement prevents dispatch to the target opener",
    );
    assert_eq!(cx.windows().len(), 1, "Mini capture leaves only the original window");
    cx.update(|cx| assert_eq!(Store::current(cx).mode, WindowMode::Full));

    cx.update(|cx| targets::place::install(targets::place::Place::Offscreen, cx));
    let _ = open(cx, &dispatch_probe);
    assert_eq!(
        state.read_with(cx, |state, _| state.ux.page.clone()),
        Some(Page::Storage),
        "installed Mini placement allows dispatch to the target opener",
    );
}

#[gpui_kit::test]
fn shell_startup_preserves_existing_focus(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).expect("open temporary settings"));
        let state = cx.new(|_| demo::state());
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let focused = cx.focus_handle();
            focused.focus(window, cx);
            let shell = cx.new(|cx| Shell::new(state, false, window, cx));
            assert_eq!(
                window.focused(cx).as_ref(), Some(&focused),
                "shell startup preserves focus already claimed in the window",
            );
            shell
        }).expect("open the headless shell");
    });
}

#[gpui_kit::test]
fn new_wish_label_fits_the_rail(cx: &mut TestAppContext) {
    let gates: serde_json::Value = serde_json::from_str(include_str!("../release-gates.json")).unwrap();
    let sizes = gates["layout"]["sizes"].as_array().expect("layout matrix sizes");
    cx.update(|cx| gpui_kit::init(cx));
    for (lang, label) in [(i18n::Lang::En, "New wish"), (i18n::Lang::ZhTw, "許願")] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for viewport in sizes {
                let viewport = viewport.as_str().unwrap();
                let (width, height) = viewport.split_once('x').unwrap();
                let bounds = Bounds { origin: Point::default(), size: size(px(width.parse::<f32>().unwrap()), px(height.parse::<f32>().unwrap())) };
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
                let (window, _) = cx.update(|cx| {
                    theme::apply(mode, None, cx);
                    i18n::set(lang, cx);
                    cx.set_global(Store::open(true).expect("open temporary settings"));
                    let state = cx.new(|_| {
                        let mut state = demo::state();
                        state.reduce_motion = true;
                        state
                    });
                    gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(state, false, window, cx)))
                }).expect("open the headless shell");
                cx.update_window(window, |_, w, cx| {
                    w.render_frame(cx);
                    let button = w.find("new-wish").bounds();
                    let text = gpui_kit::base::test_support::texts(w);
                    let label = text.iter().find(|text| {
                        text.path().contains(&ElementId::from("new-wish")) && text.text() == label
                    });
                    assert!(label.is_some_and(|label| {
                        let bounds = label.bounds();
                        label.visible() && !label.is_alternative()
                            && button.origin.x <= bounds.origin.x && bounds.right() <= button.right()
                            && button.origin.y <= bounds.origin.y && bounds.bottom() <= button.bottom()
                    }), "full New wish label fits the button at {viewport}, {lang:?}, {mode:?}");
                    w.remove_window();
                }).unwrap();
            }
        }
    }
}

#[gpui_kit::test]
fn every_screen_renders_on_the_demo_state(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        cx.set_global(i18n::Lang::En);
        // Ephemeral, as in --demo: nothing is read from or written to ~/.axiom.
        cx.set_global(Store::open(true).unwrap());
    });
    // The demo state has no backend, so nothing reads ~/.axiom or starts a process.
    let state = cx.new(|_| demo::state());
    let bounds = Bounds { origin: Point::default(), size: size(px(1440.), px(900.)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))
        })
        .expect("open the shell");

    // Visit every screen twice, so a screen is also rendered coming back from another one.
    for screen in SCREENS.into_iter().chain(SCREENS.into_iter().rev()) {
        state.update(cx, |s, cx| s.set_view(screen, cx));
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("render a frame");
        cx.run_until_parked();
        assert_eq!(state.read_with(cx, |s, _| s.view), screen);
        let drawn = cx.update_window(window, |_, window, _| window.elements().len()).expect("read the frame");
        assert!(drawn > 0, "{screen:?} drew no observed elements");
    }
}
