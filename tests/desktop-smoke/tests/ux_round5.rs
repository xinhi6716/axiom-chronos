use axiom::desktop::{
    demo, i18n::{self, Lang}, model::{AppState, Screen}, targets::{self, CaptureState},
    theme, Shell, Store,
};
use gpui_kit::{component::ThemeMode, test::{TestQueryExt as _, TestWindowExt as _}, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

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
fn round5_frame_palette_scrim_distinguishes_static_and_held_capture(cx: &mut TestAppContext) {
    for (scene, visible) in [("capture", true), ("palette-at-0", false)] {
        let mut state = demo::state();
        state.scene = Some(scene.into());
        let (window, shell, state) = open_shell(cx, state, (1100., 700.), Lang::En);
        open_target(window, &shell, &state, cx, "palette");
        window.update(cx, |_, w, cx| {
            w.render_frame(cx);
            let scrim = theme::night().canvas.opacity(0.72);
            assert_eq!(w.painted_quads().iter().any(|quad| {
                quad.bounds.size == w.viewport_size().scale(w.scale_factor())
                    && quad.background.as_solid() == Some(scrim)
            }), visible, "{scene}: full scrim opacity");
        }).unwrap();
    }
}

#[gpui_kit::test]
fn round5_frame_shell_capture_paints_the_destination(cx: &mut TestAppContext) {
    let mut state = demo::state();
    state.scene = Some("capture".into());
    state.view = Screen::Run;
    let (window, _shell, state) = open_shell(cx, state, (1100., 700.), Lang::En);
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("run-brief").is_some());
        state.update(cx, |state, cx| state.set_view(Screen::Doctor, cx));
    }).unwrap();
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("settings.page").is_some());
        assert!(w.try_find("run-brief").is_none(), "the outgoing Run screen is still drawn");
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
    entry.title = "Long memory title with unusually detailed context ".repeat(28).trim().into();
    entry.body = "First line of memory.\nSecond line of memory.\nThird line of memory.".into();
    let id = entry.id as u64;
    let (window, _shell, _state) = open_shell(cx, state, (1100., 700.), Lang::En);
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        let body = w.try_find(("memory-body", id)).expect("selected memory body").bounds();
        // Two 18px body-text lines at the default density.
        assert!(body.size.height >= px(36.), "{body:?}");
    }).unwrap();
}

#[gpui_kit::test]
fn round5_frame_composer_keeps_the_research_summary_in_view(cx: &mut TestAppContext) {
    let mut state = demo::state();
    state.scene = Some("capture".into());
    state.reduce_motion = true;
    let (window, shell, state) = open_shell(cx, state, (1100., 700.), Lang::ZhTw);
    open_target(window, &shell, &state, cx, "dialog.composer");
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        w.click("composer-research-switch", cx);
    }).unwrap();
    cx.run_until_parked();
    window.update(cx, |_, w, cx| {
        w.render_frame(cx);
        let body = w.try_find("dialog.composer.form").expect("composer viewport").bounds();
        let summary = w.try_find("composer-research-summary").expect("research summary").bounds();
        assert!(summary.origin.y >= body.origin.y && summary.bottom() <= body.bottom().min(w.viewport_size().height),
            "research summary {summary:?} overflows {body:?}");
        let above = w.try_find("composer-creative-row").expect("creative row").bounds();
        let card = w.try_find("composer-research").expect("research card").bounds();
        assert!(card.origin.y - above.bottom() <= px(8.), "research card starts at {card:?} below {above:?}");
    }).unwrap();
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
            assert!(w.painted_quads().iter().any(|q| q.bounds == bounds &&
                q.background.as_solid() == Some(theme::night().raised)), "cancel must use the secondary fill");
            assert!(gpui_kit::base::test_support::texts(w).iter().any(|t| t.text() == label), "missing {label}");
        }).unwrap();
    }
}
