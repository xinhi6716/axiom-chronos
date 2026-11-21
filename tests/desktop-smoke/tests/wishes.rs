//! In-process Wishes matrix: laid-out titles, snapshot rows and progress.
use axiom::desktop::model::{Run, RunStatus, Screen, UnitState};
use axiom::desktop::{demo, i18n, theme, Shell, Store};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size, AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions};

mod ux_support;

fn wish_run(session: &str, title: &str) -> Run {
    let mut run = demo::sample_run();
    run.session = session.to_owned().into();
    run.project = "demo-project".into();
    run.cwd = Some("demo-project".into());
    run.wish = title.to_owned().into();
    run.status = RunStatus::Active;
    run
}

#[gpui_kit::test]
fn narrow_wishes_panel_contains_observed_children(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let mut initial = demo::state();
    initial.view = Screen::Wishes;
    let state = cx.new(|_| initial);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(), size: size(px(800.), px(600.)),
        })), ..Default::default()
    };
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(state, false, window, cx)))
    }).unwrap();
    ux_support::capture(cx, window);
    cx.update_window(window, |_, window, _| {
        let panel = window.find("wishes.list");
        let bounds = panel.bounds();
        let overflow: Vec<_> = window.elements().into_iter().filter(|element| {
            element.path().contains(&"wishes.list".into()) && element.path().len() > panel.path().len()
        }).filter(|element| {
            let child = element.bounds();
            child.origin.x < bounds.origin.x || child.origin.y < bounds.origin.y
                || child.origin.x + child.size.width > bounds.origin.x + bounds.size.width
                || child.origin.y + child.size.height > bounds.origin.y + bounds.size.height
        }).map(|element| format!("{:?}: {:?}", element.path(), element.bounds())).collect();
        assert!(overflow.is_empty(), "narrow wishes panel must contain observed children: panel={bounds:?}\n{}", overflow.join("\n"));
    }).unwrap();
}

#[gpui_kit::test]
fn control_opener_renders_its_real_panel_and_actions(cx: &mut TestAppContext) {
    let mut initial = demo::state();
    let run = &mut initial.runs[initial.current.unwrap()];
    run.status = RunStatus::Active;
    run.hosted = true;
    initial.ux.seams.interjections = None;
    initial.scene = Some("control-dialog".into());
    let (window, _) = ux_support::open(cx, i18n::Lang::En, initial, Screen::Run);
    ux_support::capture(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("control-dialog-body").is_some(), "control opener must open an actual dialog");
        for id in ["dialog.control.panel", "action:dialog.control.send", "action:dialog.control.stop"] {
            assert!(window.elements().iter().any(|element|
                element.path().contains(&"control-dialog-body".into()) && element.path().contains(&id.into())
            ), "control opener must render {id} inside the dialog");
        }
    }).unwrap();
}

#[gpui_kit::test]
fn wishes_show_fraction_and_hide_empty_progress(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        cx.set_global(i18n::Lang::ZhTw);
        cx.set_global(Store::open(true).unwrap());
    });
    let mut initial = demo::state();
    let sample = wish_run("demo-progress-partial", "Partially verified wish");
    assert_eq!((sample.count(UnitState::Verified), sample.units.len()), (13, 21));
    let mut zero = sample.clone();
    zero.session = "demo-progress-zero".into();
    zero.wish = "Unverified wish".into();
    zero.units.truncate(3);
    for unit in &mut zero.units { unit.state = UnitState::Pending; }
    let mut full = zero.clone();
    full.session = "demo-progress-full".into();
    full.wish = "Fully verified wish".into();
    for unit in &mut full.units { unit.state = UnitState::Verified; }
    let mut empty = sample.clone();
    empty.session = "demo-progress-empty".into();
    empty.wish = "Wish without units".into();
    empty.units.clear();
    initial.runs = vec![sample, zero, full, empty];
    let state = cx.new(|_| initial);
    let bounds = Bounds { origin: Point::default(), size: size(px(1440.), px(900.)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))
    }).expect("open the shell");
    state.update(cx, |s, cx| s.set_view(Screen::Wishes, cx));
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("render");
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| {
        let texts = gpui_kit::base::test_support::texts(window);
        for (index, label) in ["13 / 21", "0 / 3", "3 / 3"].into_iter().enumerate() {
            let count_id = ("wish-progress-count", index).into();
            assert!(window.elements().iter().any(|element| element.path().contains(&count_id) && element.label() == Some(label)), "row {index}: missing {label}");
            assert!(texts.iter().any(|text| text.path().contains(&count_id) && text.visible() && text.text() == label), "row {index}: not painted: {label}");
            assert!(window.try_find(("wish-progress-ring", index)).is_some());
            assert!(window.try_find(("wish-progress-count", index)).is_some());
        }
        assert!(window.try_find(("wish-menu", 3_usize)).is_some(), "empty run row is rendered");
        assert!(window.try_find(("wish-progress-ring", 3_usize)).is_none());
        assert!(window.try_find(("wish-progress-count", 3_usize)).is_none());
        assert!(window.try_find_by_label("0 / 0").is_none());
        assert!(!texts.iter().any(|text| text.text() == "0 / 0"));
        let title = texts.iter().find(|text| text.path().iter().any(|id| *id == "wishes-page-title".into()))
            .expect("painted page title");
        assert!(title.visible());
        assert_eq!(title.text(), "願望");
        assert!(!title.text().contains('\u{200a}'));
    }).expect("query frame");
}

#[gpui_kit::test]
fn running_wish_wraps_above_its_folder(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        cx.set_global(i18n::Lang::ZhTw);
        cx.set_global(Store::open(true).unwrap());
    });
    let title = concat!(
        "全面盤點電阻式記憶體的研究資料並建立可追溯的資料集，提出可實驗驗證的製程方案。",
        "整理研究結果、比較模型並記錄每個方案的來源與驗證方法。",
    );
    let folder = "demo-project/wishes-folder";
    let long_title = title.repeat(5);
    let long_folder = "demo-project/wishes-long-folder";
    let mut run = wish_run("demo-running-wish", title);
    run.cwd = Some(folder.into());
    let mut long_run = run.clone();
    long_run.session = "long-running-wish".into();
    long_run.wish = long_title.into();
    long_run.cwd = Some(long_folder.into());
    let mut initial = demo::state();
    initial.runs = vec![run, long_run];
    let state = cx.new(|_| initial);
    let bounds = Bounds { origin: Point::default(), size: size(px(1100.), px(700.)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))
    }).expect("open the shell");
    state.update(cx, |s, cx| s.set_view(Screen::Wishes, cx));
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("render");
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| {
        let texts = gpui_kit::base::test_support::texts(window);
        let wish = texts.iter().find(|text| text.path().contains(&("wish-text", 0_usize).into()));
        let subtitle = texts.iter().find(|text| text.path().contains(&("wish-row", 0_usize).into()) && text.text() == folder);
        let long_wish = texts.iter().find(|text| text.path().contains(&("wish-text", 1_usize).into()));
        let long_subtitle = texts.iter().find(|text| text.path().contains(&("wish-row", 1_usize).into()) && text.text() == long_folder);
        let fits = wish.zip(subtitle).is_some_and(|(wish, subtitle)| {
            let w = wish.bounds();
            let s = subtitle.bounds();
            wish.visible() && subtitle.visible() && wish.text() == title
                && !wish.text().ends_with('…')
                && w.size.height == px(42.)
                && w.origin.y + w.size.height <= s.origin.y
                && subtitle.text() == folder
        }) && long_wish.zip(long_subtitle).is_some_and(|(wish, subtitle)| {
            let w = wish.bounds();
            let s = subtitle.bounds();
            wish.visible() && subtitle.visible() && w.size.height == px(42.)
                && w.origin.y + w.size.height <= s.origin.y && subtitle.text() == long_folder
        });
        assert!(fits, "titles and folders must fit without overlap: wish={wish:?}, subtitle={subtitle:?}, long_wish={long_wish:?}, long_subtitle={long_subtitle:?}");
    }).expect("query frame");
}

mod title_layout_probe {
    use gpui_kit as ui;
    use std::{borrow::Cow, sync::Mutex};

    #[derive(Default)]
    pub struct TextSystem(pub Mutex<Vec<String>>);

    impl ui::PlatformTextSystem for TextSystem {
        fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> ui::Result<()> {
            ui::NoopTextSystem.add_fonts(fonts)
        }
        fn all_font_names(&self) -> Vec<String> {
            ui::NoopTextSystem.all_font_names()
        }
        fn font_id(&self, font: &ui::Font) -> ui::Result<ui::FontId> {
            ui::NoopTextSystem.font_id(font)
        }
        fn font_metrics(&self, font: ui::FontId) -> ui::FontMetrics {
            ui::NoopTextSystem.font_metrics(font)
        }
        fn typographic_bounds(&self, font: ui::FontId, glyph: ui::GlyphId) -> ui::Result<ui::Bounds<f32>> {
            ui::NoopTextSystem.typographic_bounds(font, glyph)
        }
        fn advance(&self, font: ui::FontId, glyph: ui::GlyphId) -> ui::Result<ui::Size<f32>> {
            ui::NoopTextSystem.advance(font, glyph)
        }
        fn glyph_for_char(&self, font: ui::FontId, ch: char) -> Option<ui::GlyphId> {
            ui::NoopTextSystem.glyph_for_char(font, ch)
        }
        fn glyph_raster_bounds(&self, params: &ui::RenderGlyphParams) -> ui::Result<ui::Bounds<ui::DevicePixels>> {
            ui::NoopTextSystem.glyph_raster_bounds(params)
        }
        fn rasterize_glyph(&self, params: &ui::RenderGlyphParams, bounds: ui::Bounds<ui::DevicePixels>) -> ui::Result<(ui::Size<ui::DevicePixels>, Vec<u8>)> {
            ui::NoopTextSystem.rasterize_glyph(params, bounds)
        }
        fn layout_line(&self, text: &str, font_size: ui::Pixels, runs: &[ui::FontRun]) -> ui::LineLayout {
            self.0.lock().unwrap().push(text.to_owned());
            ui::NoopTextSystem.layout_line(text, font_size, runs)
        }
        fn recommended_rendering_mode(&self, font: ui::FontId, size: ui::Pixels) -> ui::TextRenderingMode {
            ui::NoopTextSystem.recommended_rendering_mode(font, size)
        }
    }
}

#[gpui_kit::test]
fn long_wish_titles_end_in_ellipsis(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (lang, prefix, sentence, short_title) in [
        (i18n::Lang::En, "Long wish probe: ", "Review the demo dataset and record every reproducible result. ", "Short wish probe"),
        (i18n::Lang::ZhTw, "長願望探針：", "整理示範資料並記錄每個可重現的驗證結果。", "短願望探針"),
    ] {
        let shaper = std::sync::Arc::new(title_layout_probe::TextSystem::default());
        let mut probe_cx = TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, shaper.clone());
        let cx = &mut probe_cx;
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::apply(ThemeMode::Dark, None, cx);
            i18n::set(lang, cx);
            cx.set_global(Store::open(true).unwrap());
        });
        let title = format!("{prefix}{}", sentence.repeat(30));
        assert!(!title.contains('…') && !short_title.contains('…'));
        let run = wish_run("long-wish-probe", &title);
        let mut short_run = run.clone();
        short_run.session = "short-wish-probe".into();
        short_run.wish = short_title.into();
        let mut initial = demo::state();
        initial.runs = vec![run, short_run];
        initial.current = Some(1);
        initial.view = Screen::Wishes;
        let state = cx.new(|_| initial);
        let bounds = Bounds { origin: Point::default(), size: size(px(1100.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let shell_state = state.clone();
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))
        }).expect("open the real Wishes list in-process");
        state.update(cx, |s, cx| s.set_view(Screen::Wishes, cx));
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("render wishes");
        cx.run_until_parked();
        cx.update_window(window, |_, window, _| {
            assert_eq!(window.bounds().size, bounds.size);
            let texts = gpui_kit::base::test_support::texts(window);
            for (index, expected) in [(0_usize, title.as_str()), (1, short_title)] {
                let text = texts.iter().find(|text| text.path().contains(&("wish-text", index).into()));
                assert!(text.is_some(), "{lang:?}: actual list title {index} must be laid out");
                let text = text.unwrap();
                assert!(text.visible() && text.bounds().size.width > px(0.) && text.bounds().size.height > px(0.), "{lang:?}: title is not visible: {text:?}");
                assert!(text.bounds().size.height <= px(42.), "{lang:?}: title exceeds two lines: {text:?}");
                if index == 0 {
                    assert!(text.text().starts_with(prefix), "the observed element must be the long wish");
                    assert_eq!(text.bounds().size.height, px(42.), "{lang:?}: the overflowing title must wrap to two lines");
                } else {
                    assert_eq!(text.text(), expected, "short titles must remain unchanged");
                }
            }
        }).expect("query the laid-out list titles");
        let shaped = shaper.0.lock().unwrap();
        assert_eq!(shaped.iter().rev().find(|text| text.starts_with(short_title)).map(String::as_str), Some(short_title), "{lang:?}: short title control must remain unchanged after layout");
        let last_title = shaped.iter().rev().find(|text| text.starts_with(prefix))
            .expect("the real title reached the text shaper");
        let without_ellipsis = last_title.strip_suffix('…');
        if !without_ellipsis.is_some_and(|text| !text.is_empty() && title.starts_with(text) && text.len() < title.len()) {
            failures.push(format!("{lang:?}: overflowing title was bare-clamped, not ellipsised (shaped {} of {} input bytes)", last_title.len(), title.len()));
        }
        drop(shaped);
        cx.quit();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[gpui_kit::test]
fn wishes_virtualizes_snapshot_rows(cx: &mut TestAppContext) {
    use axiom::desktop::settings::ReadMark;
    use std::collections::BTreeMap;

    const SESSION_COUNT: usize = 1000;
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let mut initial = demo::state();
    initial.runs = (0..SESSION_COUNT).map(|index|
        wish_run(&format!("demo-session-{index}"), &format!("Demo wish {index}"))
    ).collect();
    let current_marks: BTreeMap<_, _> = initial.runs.iter().enumerate().map(|(index, run)| {
        (run.session.to_string(), ReadMark { key: index as u64, archived: false })
    }).collect();
    cx.update(|cx| Store::edit(cx, |settings| {
        settings.ux.read = current_marks.clone();
        settings.ux.read.insert("stale-session".into(), ReadMark { key: 23, archived: true });
    }));
    initial.view = Screen::Wishes;
    let state = cx.new(|_| initial);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(), size: size(px(1100.), px(700.)),
        })),
        ..Default::default()
    };
    let shell_state = state.clone();
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))
    }).expect("open the real Wishes list in-process");
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let loaded_marks = &Store::current(cx).ux.read;
        assert!(loaded_marks == &current_marks,
            "loading a snapshot must retain exactly the read marks for its sessions (retained {}, expected {})",
            loaded_marks.len(), current_marks.len());
    });
    cx.update_window(window, |_, window, _| {
        for id in ["wishes.list", "action:wishes.make-wish", "action:wishes.mark-all-read"] {
            assert!(window.try_find(id).is_some(), "missing required ElementId {id}");
        }
    }).unwrap();

    let assert_rows = |cx: &mut TestAppContext, expected: &[(usize, &str)], absent: &[usize]| {
        cx.update_window(window, |_, window, _| {
            let texts = gpui_kit::base::test_support::texts(window);
            let titles: Vec<_> = texts.iter().filter(|text|
                text.path().iter().any(|id| matches!(id,
                    gpui_kit::ElementId::NamedInteger(name, _) if name.as_ref() == "wish-text"))
            ).collect();
            assert!(!titles.is_empty() && titles.len() < 20,
                "a 700px viewport must only materialize a bounded slice of the 1000-row snapshot: {}", titles.len());
            if expected.iter().any(|(_, title)| title.starts_with("Updated wish ")) {
                assert!(titles.iter().all(|text| text.text().starts_with("Updated wish ")),
                    "no row may retain text from the replaced snapshot");
            }
            for &(index, title) in expected {
                assert!(titles.iter().any(|text| text.visible() && text.text() == title
                    && text.path().contains(&("wish-text", index).into())),
                    "snapshot row {index} must be visible with title {title:?}");
            }
            for &index in absent {
                assert!(!titles.iter().any(|text| text.path().contains(&("wish-text", index).into())),
                    "off-screen/removed row {index} must not be materialized");
            }
        }).expect("query snapshot rows");
    };
    let press = |cx: &mut TestAppContext, key: &str| {
        cx.update_window(window, |_, window, cx| window.press(key, cx)).expect("navigate list");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| { window.refresh(); window.render_frame(cx); }).expect("render list");
    };

    assert_rows(cx, &[(0, "Demo wish 0")], &[999]);
    press(cx, "end");
    assert_rows(cx, &[(999, "Demo wish 999")], &[0]);

    let next_marks = BTreeMap::from([
        ("updated-demo-session-2".to_string(), ReadMark { key: 42, archived: false }),
    ]);
    cx.update(|cx| Store::edit(cx, |settings| settings.ux.read.extend(next_marks.clone())));
    state.update(cx, |state, cx| {
        state.runs = (0..SESSION_COUNT).map(|index|
            wish_run(&format!("updated-demo-session-{index}"), &format!("Updated wish {index}"))
        ).collect();
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let loaded_marks = &Store::current(cx).ux.read;
        assert!(loaded_marks == &next_marks,
            "replacing the snapshot must evict read marks for removed sessions (retained {}, expected {})",
            loaded_marks.len(), next_marks.len());
    });
    press(cx, "home");
    assert_rows(cx, &[(0, "Updated wish 0")], &[999]);
    press(cx, "end");
    assert_rows(cx, &[(999, "Updated wish 999")], &[0]);

    state.update(cx, |state, cx| { state.runs.truncate(3); cx.notify(); });
    press(cx, "home");
    assert_rows(cx, &[(0, "Updated wish 0"), (1, "Updated wish 1"), (2, "Updated wish 2")], &[3, 999]);
}

#[gpui_kit::test]
fn wishes_target_opens_prepared_states_and_refuses_foreign_openings(cx: &mut TestAppContext) {
    use axiom::desktop::targets::{self, CaptureState, Opening, Target, Unregistered};

    let target = targets::find("wishes").unwrap();
    let state = cx.new(|_| demo::state());
    let shell_state = state.clone();
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
        gpui_kit::open_window(Default::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(shell_state, false, window, cx))
        })
    }).unwrap();
    let open = |cx: &mut TestAppContext, target: &Target, capture: CaptureState| {
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_target(target, capture, window, cx))
        }).unwrap()
    };

    for capture in [CaptureState::Live, CaptureState::Empty, CaptureState::Error] {
        state.update(cx, |state, cx| {
            targets::prepare(&target, capture, state).unwrap();
            cx.notify();
        });
        assert_eq!(open(cx, &target, capture), Ok(()), "the shell must open prepared wishes {capture:?}");
        ux_support::capture(cx, window);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("wishes.list").is_some(), "prepared wishes {capture:?} must render its panel");
        }).unwrap();
    }

    state.update(cx, |state, cx| state.set_view(Screen::Run, cx));
    let mut foreign = target.clone();
    foreign.opening = Opening::Dialog("unregistered");
    for (candidate, capture) in [(&target, CaptureState::Action), (&foreign, CaptureState::Live)] {
        assert_eq!(open(cx, candidate, capture), Err(Unregistered { target: candidate.id.into(), state: capture }),
            "open must reject an unregistered wishes opening or state: {:?} {capture:?}", candidate.opening);
        assert_eq!(state.read_with(cx, |state, _| state.view), Screen::Run,
            "a refused wishes opening must preserve the current screen");
    }
}

mod approval_submit {
    use super::*;
    use axiom::base::{Failure, Res};
    use axiom::desktop::model::{AppState, Selection};
    use axiom::desktop::ux::seams::{
        ApprovalCard, ApprovalOutcome, ApprovalReceipt, ApprovalService, Decision, FakeApprovals,
    };
    use gpui_kit::AnyWindowHandle;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy)]
    enum Reply {
        Success,
        OfflineOnce,
        Stale,
        LoseReceipt,
    }

    struct Flaky {
        inner: FakeApprovals,
        calls: Mutex<Vec<Decision>>,
        reply: Mutex<Reply>,
    }
    impl ApprovalService for Flaky {
        fn pending(&self) -> Vec<ApprovalCard> { self.inner.pending() }
        fn decide(&self, decision: &Decision) -> Res<ApprovalReceipt> {
            let attempt = {
                let mut calls = self.calls.lock().unwrap();
                calls.push(decision.clone());
                calls.len()
            };
            match *self.reply.lock().unwrap() {
                Reply::Stale => Err(Failure::new("stale", "approval changed")),
                Reply::OfflineOnce if attempt == 1 => {
                    Err(Failure::new("offline", "temporarily unavailable"))
                }
                Reply::LoseReceipt => {
                    self.inner.decide(decision)?;
                    Err(Failure::new("offline", "reply lost"))
                }
                _ => self.inner.decide(decision),
            }
        }
    }

    fn setup(cx: &mut TestAppContext, reply: Reply) -> (Arc<Flaky>, AnyWindowHandle, gpui_kit::Entity<AppState>) {
        let mut initial = demo::state();
        let run = initial.runs[initial.current.unwrap()].clone();
        initial.runs = vec![run];
        initial.current = Some(0);
        initial.selection = Selection::None;
        initial.ux.seams.interjections = None;
        let card = ApprovalCard {
            action_id: "a".into(), version: 1, session: initial.run().unwrap().session.to_string(),
            action: "Publish".into(), target: "Report".into(), scope: "Report only".into(), cost_usd: Some(1.0),
        };
        let service = Arc::new(Flaky {
            inner: FakeApprovals::new(vec![card]),
            calls: Mutex::default(),
            reply: Mutex::new(reply),
        });
        initial.ux.seams.approvals = Some(service.clone());
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::apply(ThemeMode::Dark, None, cx);
            i18n::set(i18n::Lang::En, cx);
            cx.set_global(Store::open(true).unwrap());
        });
        initial.view = Screen::Run;
        let state = cx.new(|_| initial);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(), size: size(px(1440.), px(4000.)),
            })), ..Default::default()
        };
        let shell_state = state.clone();
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))
        }).unwrap();
        ux_support::capture(cx, window);
        (service, window, state)
    }

    fn click_approve(cx: &mut TestAppContext, window: AnyWindowHandle) {
        cx.update_window(window, |_, window, cx| window.click("approval-approve", cx)).unwrap();
        ux_support::capture(cx, window);
    }

    fn settle(cx: &mut TestAppContext, window: AnyWindowHandle, state: &gpui_kit::Entity<AppState>) {
        cx.executor().allow_parking();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cx.run_until_parked();
            ux_support::capture(cx, window);
            if state.read_with(cx, |state, _| state.ux.approvals.in_flight.is_empty()) { return; }
            assert!(Instant::now() < deadline, "approval submission must leave the in-flight state");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn visible_receipt(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<String> {
        ux_support::capture(cx, window).into_iter().find(|line| {
            line.path.iter().any(|id| id == "approval-card")
                && line.path.iter().any(|id| id == "approval-receipt")
        }).map(|line| line.text)
    }

    #[gpui_kit::test]
    fn submit_records_receipt_after_transient_failure(cx: &mut TestAppContext) {
        let (service, window, state) = setup(cx, Reply::OfflineOnce);
        click_approve(cx, window);
        settle(cx, window, &state);
        assert_eq!(visible_receipt(cx, window).as_deref(), Some("Done: Publish: Report"),
            "the approval card must display the original service receipt after a transient failure");
        state.read_with(cx, |state, _| {
            let receipt = state.ux.approvals.receipts.values().next().unwrap();
            assert_eq!(receipt.outcome, ApprovalOutcome::Executed { summary: "Publish: Report".into() },
                "submit must show the original receipt after the Outbox retried");
            assert!(state.ux.approvals.errors.is_empty(), "a retried success must leave no error on the card");
            assert!(state.ux.approvals.in_flight.is_empty(), "a settled submit must not stay in flight");
        });
        let calls = service.calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "submit must retry the transient failure once");
        assert_eq!(calls[0], calls[1], "the retry must carry the identical decision and key");
    }

    #[gpui_kit::test]
    fn submit_surfaces_permanent_refusal_kind(cx: &mut TestAppContext) {
        let (service, window, state) = setup(cx, Reply::Stale);
        click_approve(cx, window);
        settle(cx, window, &state);
        assert_eq!(visible_receipt(cx, window).as_deref(), Some("Changed since you looked. Review it again."),
            "the approval card must display the stale refusal after a permanent failure");
        state.read_with(cx, |state, _| {
            assert_eq!(state.ux.approvals.errors.values().next().map(String::as_str), Some("stale"),
                "submit must surface the permanent refusal kind to the card");
            assert!(state.ux.approvals.receipts.is_empty(), "a refusal must not record a receipt");
        });
        assert_eq!(service.calls.lock().unwrap().len(), 1, "a permanent refusal must not be retried");
    }

    #[gpui_kit::test]
    fn repeated_submits_produce_a_single_service_effect(cx: &mut TestAppContext) {
        let (service, window, state) = setup(cx, Reply::Success);
        click_approve(cx, window);
        click_approve(cx, window);
        settle(cx, window, &state);
        click_approve(cx, window);
        cx.run_until_parked();
        assert_eq!(service.calls.lock().unwrap().len(), 1, "duplicate submits must not reach the service again");
        assert_eq!(service.inner.executions("a"), 1, "exactly one approval effect");
    }

    #[gpui_kit::test]
    fn ui_retry_after_a_failed_submit_reuses_the_key_for_one_effect(cx: &mut TestAppContext) {
        let (service, window, state) = setup(cx, Reply::LoseReceipt);
        click_approve(cx, window);
        settle(cx, window, &state);
        assert_eq!(visible_receipt(cx, window).as_deref(), Some("Failed: reply lost"),
            "a lost acknowledgement must leave a visible failure on the approval card");
        assert_eq!(service.inner.executions("a"), 1, "the first submit already executed the action");
        let first_submit = service.calls.lock().unwrap().clone();
        assert!(first_submit.len() > 1, "the first submit must retry the lost acknowledgement");

        *service.reply.lock().unwrap() = Reply::Success;
        click_approve(cx, window);
        settle(cx, window, &state);
        assert_eq!(visible_receipt(cx, window).as_deref(), Some("Done: Publish: Report"),
            "the second submit must display the original receipt");
        let calls = service.calls.lock().unwrap();
        assert_eq!(calls.len(), first_submit.len() + 1, "the UI retry must reach the service once more");
        assert!(calls.iter().all(|call| call == &first_submit[0]),
            "both submits must send the identical decision and idempotency key");
        assert_eq!(service.inner.executions("a"), 1, "a UI retry must produce exactly one service effect");
    }
}
