use axiom::desktop::{
    demo, i18n::{self, Lang}, model::{AppState, Screen}, targets::{self, CaptureState},
    theme, Shell, Store,
};
use gpui_kit::{component::ThemeMode, test::TestWindowExt as _, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};
use std::time::Duration;

fn open_shell(
    cx: &mut TestAppContext,
    state: AppState,
    (width, height): (f32, f32),
    lang: Lang,
) -> (AnyWindowHandle, Entity<Shell>, Entity<AppState>) {
    let result = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(lang, cx);
        cx.set_global(Store::open(true).unwrap());
        targets::freeze_capture_time(std::time::Instant::now(), cx);
        let state = cx.new(|_| state);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(height)),
            })),
            ..Default::default()
        };
        let (window, shell) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(state.clone(), false, window, cx))).unwrap();
        (window, shell, state)
    });
    cx.run_until_parked();
    result
}

fn open_target(
    window: AnyWindowHandle, shell: &Entity<Shell>, state: &Entity<AppState>,
    cx: &mut TestAppContext, id: &str,
) {
    window.update(cx, |_, w, cx| {
        let target = targets::find(id).unwrap();
        state.update(cx, |state, cx| {
            targets::prepare(&target, CaptureState::Live, state).unwrap();
            cx.notify();
        });
        shell.update(cx, |shell, cx| shell.open_target(&target, CaptureState::Live, w, cx)).unwrap();
    }).unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn capture_scene_never_paints_the_checklist_row_hover(cx: &mut TestAppContext) {
    for scene in [None, Some("capture")] {
        let mut state = demo::state();
        state.view = Screen::Run;
        state.scene = scene.map(str::to_owned);
        let (window, _, _) = open_shell(cx, state, (1100., 700.), Lang::ZhTw);
        window.update(cx, |_, w, cx| {
            use gpui_kit::{test::{TestEventExt as _, TestQueryExt as _}, ElementId};
            w.render_frame(cx);
            let row = w.elements().into_iter()
                .find(|element| element.visible() && matches!(element.path().last(),
                    Some(ElementId::NamedInteger(name, _)) if name.as_ref() == "todo-unit"))
                .expect("the Run checklist must paint a unit row").bounds();
            let row_backgrounds = |w: &gpui_kit::Window| {
                let scale = w.scale_factor();
                w.painted_quads().into_iter().filter(|quad| {
                    let close = |actual: f32, expected: gpui_kit::Pixels| {
                        (actual - f32::from(expected) * scale).abs() <= 1.
                    };
                    close(quad.bounds.origin.x.0, row.origin.x)
                        && close(quad.bounds.origin.y.0, row.origin.y)
                        && close(quad.bounds.size.width.0, row.size.width)
                        && close(quad.bounds.size.height.0, row.size.height)
                }).map(|quad| quad.background.as_solid()).collect::<Vec<_>>()
            };
            let before = row_backgrounds(w);
            w.pointer_move(row.center(), None, cx);
            w.render_frame(cx);
            assert_eq!(row_backgrounds(w) != before, scene.is_none(),
                "{scene:?}: pointer motion paints a checklist hover background");
        }).unwrap();
    }
}

#[gpui_kit::test]
fn round5_run_shows_an_approval_filed_after_opening(cx: &mut TestAppContext) {
    use axiom::desktop::{model::{RunStatus, UnitState}, ux::seams::{ApprovalCard, FakeApprovals}};
    use std::sync::Arc;
    let service = Arc::new(FakeApprovals::default());
    let mut state = demo::state();
    state.current = Some(0);
    state.runs.truncate(1);
    let run = &mut state.runs[0];
    run.status = RunStatus::Active;
    run.needs.clear();
    for (index, unit) in run.units.iter_mut().enumerate() {
        unit.state = if index < 2 { UnitState::Running } else { UnitState::Pending };
    }
    let session = run.session.to_string();
    state.ux.seams.approvals = Some(service.clone());
    let (window, _, _) = open_shell(cx, state, (1920., 1200.), Lang::En);
    let banner = |cx: &mut TestAppContext| window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        gpui_kit::base::test_support::texts(w).iter()
            .find(|t| t.text().contains("Building 2 units"))
            .expect("selected wish brief was drawn").text().to_owned()
    }).unwrap();
    assert!(banner(cx).contains("Nothing needs you"));
    service.add(ApprovalCard {
        action_id: "late-publish".into(), version: 1, session,
        action: "Publish".into(), target: "Research report".into(),
        scope: "report".into(), cost_usd: None,
    });
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    let text = banner(cx);
    assert!(text.contains("1 pending approval"), "{text}");
    assert!(!text.contains("Nothing needs you"), "{text}");
}

#[gpui_kit::test]
fn round5_banner_uses_the_plain_need_once(cx: &mut TestAppContext) {
    use axiom::desktop::model::{Need, NeedKind, RunStatus, facade::work};
    use std::sync::Arc;
    const ORIGINAL: &str = "Cargo test failed in module Atlas";
    const PLAIN: &str = "Atlas 模組的測試失敗";
    struct Rewrite;
    impl work::Runner for Rewrite {
        fn run(&self, prompt: &str) -> Result<String, String> {
            let lines: Vec<String> = serde_json::from_str(prompt).unwrap();
            let translated = lines.iter().map(|line| if line == ORIGINAL { PLAIN } else { line });
            Ok(serde_json::to_string(&translated.collect::<Vec<_>>()).unwrap())
        }
    }
    let mut state = demo::state();
    state.current = Some(0);
    state.runs.truncate(1);
    state.runs[0].status = RunStatus::Blocked;
    state.runs[0].needs = vec![Need { kind: NeedKind::Blocked, title: ORIGINAL.into(), note: "".into() }];
    let (window, _, state) = open_shell(cx, state, (1920., 1200.), Lang::ZhTw);
    cx.update(|cx| work::install(cx, true, work::Source::Fake(Arc::new(Rewrite))));
    cx.update(|cx| { work::plain(cx, &ORIGINAL.into()); });
    cx.run_until_parked();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        if cx.update(|cx| work::plain(cx, &ORIGINAL.into()).shown.as_ref() == PLAIN) { break; }
        assert!(std::time::Instant::now() < deadline, "plain rewrite never loaded");
        std::thread::sleep(Duration::from_millis(10));
    }
    for status in [RunStatus::Blocked, RunStatus::Active] {
        state.update(cx, |state, cx| {
            state.runs[0].status = status;
            cx.notify();
        });
        window.update(cx, |_, w, cx| {
            w.render_frame(cx);
            let id = gpui_kit::ElementId::from("run-brief-text");
            let texts = gpui_kit::base::test_support::texts(w);
            let text = texts.iter().find(|t| t.path().contains(&id)).expect("Run brief").text();
            assert!(!text.contains(ORIGINAL), "{text}");
            assert_eq!(text.matches(PLAIN).count(), 1, "{text}");
        }).unwrap();
    }
}

#[gpui_kit::test]
fn round5_frame_palette_scrim_distinguishes_static_and_held_capture(cx: &mut TestAppContext) {
    for (scene, visible) in [("capture", true), ("palette-at-0", false)] {
        let mut state = demo::state();
        state.scene = Some(scene.into());
        let (window, shell, state) = open_shell(cx, state, (1100., 700.), Lang::En);
        open_target(window, &shell, &state, cx, "palette");
        window.update(cx, |_, w, cx| {
            w.render_frame(cx);
            let scrim = cx.global::<theme::Tokens>().canvas.opacity(0.72);
            let full_size = w.viewport_size().scale(w.scale_factor());
            let painted = w.painted_quads().into_iter().filter(|quad| {
                quad.bounds.size.width.0 > full_size.width.0 * 0.9
                    && quad.bounds.size.height.0 > full_size.height.0 * 0.9
            }).map(|quad| quad.background.as_solid()).collect::<Vec<_>>();
            assert_eq!(painted.contains(&Some(scrim)), visible,
                "{scene}: full scrim opacity {scrim:?} in {painted:?}");
        }).unwrap();
    }
}

#[gpui_kit::test]
fn round5_frame_shell_capture_paints_the_destination(cx: &mut TestAppContext) {
    let mut state = demo::state();
    state.scene = Some("capture".into());
    state.view = Screen::Run;
    let (window, _shell, state) = open_shell(cx, state, (1920., 1200.), Lang::En);
    let paints_run = |w: &gpui_kit::Window| {
        let brief = gpui_kit::ElementId::from("run-brief-text");
        gpui_kit::base::test_support::texts(w).iter().any(|text| text.path().contains(&brief))
    };
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        assert!(paints_run(w), "the Run brief is drawn before switching");
        state.update(cx, |state, cx| state.set_view(Screen::Doctor, cx));
    }).unwrap();
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("settings.page").is_some());
        assert!(!paints_run(w), "the outgoing Run screen is still drawn");
    }).unwrap();
}

#[gpui_kit::test]
fn round5_frame_graph_particles_stay_still_on_a_frozen_clock(cx: &mut TestAppContext) {
    let mut state = demo::state();
    state.scene = Some("capture".into());
    state.view = Screen::Run;
    let (window, shell, state) = open_shell(cx, state, (1100., 700.), Lang::En);
    open_target(window, &shell, &state, cx, "focus.graph");
    cx.simulate_window_resize(window.into(), size(px(1100.), px(700.)));
    let particles = |cx: &mut TestAppContext| window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        let diameter = 3.0 * w.scale_factor();
        w.painted_quads().into_iter()
            .filter(|quad| quad.bounds.size.width.0 == diameter && quad.bounds.size.height.0 == diameter)
            .map(|quad| (quad.bounds, quad.background.as_solid()))
            .collect::<Vec<_>>()
    }).unwrap();
    let first = particles(cx);
    assert!(!first.is_empty(), "the live graph painted no particles");
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(particles(cx), first, "held graph particle positions changed");
}

#[gpui_kit::test]
fn round5_frame_memory_leaves_two_readable_body_lines(cx: &mut TestAppContext) {
    let mut state = demo::state();
    state.view = Screen::Memory;
    state.scene = Some("capture".into());
    state.memory.truncate(1);
    let entry = &mut state.memory[0];
    entry.title = "Long memory title with unusually detailed context ".repeat(32).trim().into();
    entry.body = "First line of memory.\nSecond line of memory.\nThird line of memory.".into();
    let id = entry.id as u64;
    let (window, _shell, _state) = open_shell(cx, state, (1100., 700.), Lang::En);
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        w.click(("memory-row", id), cx);
    }).unwrap();
    cx.run_until_parked();
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        let graph = w.find(("memory-graph", id)).bounds();
        let actions = w.find("action:memory.correct").bounds();
        // Scrollable wraps memory-body. Its viewport is the interval between
        // the graph and the controls, minus their two layout gaps.
        let gaps = theme::space(theme::density(cx), theme::Step::Sm) * 2.0;
        let height = actions.origin.y - graph.bottom() - gaps;
        // Two 18px body-text lines at the default density.
        assert!(height >= px(36.), "memory body height: {height:?}");
    }).unwrap();
}

#[gpui_kit::test]
fn round5_frame_composer_keeps_the_research_summary_in_view(cx: &mut TestAppContext) {
    // M12 was recorded on composer.live.en.dark.1100x700: the composer target's capture scene, with
    // Advanced research off, where the dialog body cut the card's description. With research on,
    // the card also shows its summary line, which the longer English copy pushes lowest.
    for (lang, research_on) in [(Lang::En, false), (Lang::En, true), (Lang::ZhTw, true)] {
        let mut state = demo::state();
        state.scene = Some("capture".into());
        state.reduce_motion = true;
        let (window, shell, state) = open_shell(cx, state, (1100., 700.), lang);
        open_target(window, &shell, &state, cx, "composer");
        if research_on {
            window.update(cx, |_, w, cx| {
                w.render_frame(cx);
                for _ in 0..20 {
                    if w.find("composer-research-switch").focused() == Some(true) {
                        break;
                    }
                    w.press("tab", cx);
                }
                assert_eq!(w.find("composer-research-switch").focused(), Some(true));
                w.press("space", cx);
            }).unwrap();
            cx.run_until_parked();
        }
        window.update(cx, |_, w, cx| {
            w.render_frame(cx);
            // The form scrolls in the dialog body (gpui-component dialog.rs). The body starts one
            // gap_y_2 (8 px) below the dialog title and ends one surface gap, max(padding, 8 px),
            // above the footer. The surface's bottom padding, inside its 1 px border, gives that padding.
            let surface = w.try_find("surface").expect("dialog surface").bounds();
            let title = w.try_find("composer-title").expect("composer title").bounds();
            let footer = w.try_find("composer-footer").expect("composer footer").bounds();
            let padding = surface.bottom() - px(1.) - footer.bottom();
            let (top, bottom) = (title.bottom() + px(8.), footer.origin.y - padding.max(px(8.)));
            let form = w.try_find("dialog.composer.form").expect("composer form").bounds();
            assert!(form.bottom() > bottom, "{lang:?}: the form must overflow the dialog body: {form:?}, body ends at {bottom:?}");
            let card_id: gpui_kit::ElementId = "composer-research".into();
            let card_text: Vec<_> = gpui_kit::base::test_support::texts(w).into_iter()
                .filter(|text| text.path().contains(&card_id)).map(|text| (text.text().to_owned(), text.bounds())).collect();
            assert!(!card_text.is_empty(), "{lang:?}: the research card paints its text");
            let summary = w.try_find("composer-research-summary").map(|summary| summary.bounds());
            assert_eq!(summary.is_some(), research_on, "{lang:?}: the summary shows only with research on");
            for (text, bounds) in summary.map(|summary| ("summary".to_owned(), summary)).into_iter().chain(card_text) {
                assert!(bounds.origin.y >= top && bounds.bottom() <= bottom,
                    "{lang:?}: research card {text:?} at {bounds:?} is clipped by the dialog body {top:?}..{bottom:?}");
            }
            let above = w.try_find("composer-creative-row").expect("creative row").bounds();
            let card = w.try_find("composer-research").expect("research card").bounds();
            assert!(card.origin.y - above.bottom() <= px(8.), "research card starts at {card:?} below {above:?}");
        }).unwrap();
    }
}

#[gpui_kit::test]
fn round5_frame_paper_workspace_spaces_its_sections(cx: &mut TestAppContext) {
    use axiom::desktop::ux::{Page, seams::{ChangeRow, FakePaper, PaperView, PassRow}};
    let mut state = demo::state();
    let service = std::sync::Arc::new(FakePaper::new());
    let session = state.run().unwrap().session.clone();
    service.set_status(&session, PaperView {
        running: true,
        passes: vec![PassRow { number: 1, status: "Ok".into() }],
        changelog: vec![ChangeRow {
            pass: 1, member: "Astra".into(), location: "Abstract".into(),
            kind: "Edited".into(), reason: "Clarified the figures".into(), validation: false,
        }],
        pdf: Some("sample-paper.pdf".into()),
        ..Default::default()
    });
    state.ux.seams.paper = Some(service);
    state.ux.page = Some(Page::Paper(session));
    let (window, _shell, _state) = open_shell(cx, state, (1920., 1200.), Lang::En);
    window.update(cx, |_, w, cx| w.render_frame(cx)).unwrap();
    cx.run_until_parked();
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        let boxes = ["paper.progress.passes", "paper.changelog.log", "paper.preview.document"]
            .map(|id| w.try_find(id).unwrap_or_else(|| panic!("missing {id}")).bounds());
        assert!(boxes.iter().all(|bounds| bounds.size.height > px(0.)), "{boxes:?}");
        for pair in boxes.windows(2) {
            assert!(pair[1].origin.y - pair[0].bottom() >= theme::space(theme::density(cx), theme::Step::Sm),
                "paper sections overlap or lack spacing: {pair:?}");
        }
    }).unwrap();
}

#[gpui_kit::test]
fn round5_paper_running_cancel_is_secondary(cx: &mut TestAppContext) {
    for (lang, label) in [(Lang::En, "Cancel this run"), (Lang::ZhTw, "取消本次執行")] {
        let (window, shell, state) = open_shell(cx, demo::state(), (1920., 1200.), lang);
        open_target(window, &shell, &state, cx, "paper.progress");
        window.update(cx, |_, w, cx| w.render_frame(cx)).unwrap();
        cx.run_until_parked();
        window.update(cx, |_, w, cx| {
            w.render_frame(cx);
            let button = w.try_find("paper-cancel").expect("cancel control");
            let bounds = button.bounds().scale(w.scale_factor());
            let nearby = w.painted_quads().into_iter().filter(|q| {
                q.bounds.contains(&bounds.center()) && q.bounds.size.width.0 <= bounds.size.width.0 + 4.0
            }).map(|q| q.background.as_solid()).collect::<Vec<_>>();
            let fill = cx.global::<theme::Tokens>().raised;
            assert!(nearby.contains(&Some(fill)), "cancel fill {fill:?} missing from {nearby:?} at {bounds:?}");
            assert!(gpui_kit::base::test_support::texts(w).iter().any(|t| t.text() == label), "missing {label}");
        }).unwrap();
    }
}
