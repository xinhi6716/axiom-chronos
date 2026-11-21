#[cfg(test)]
mod tests {
    use axiom::desktop::{
        demo,
        i18n::{self, Lang},
        model::{AppState, LogLevel, LogLine, Screen, Selection},
        theme, Shell, Store,
    };
    use gpui_kit::base::test_support::{texts, TextSnapshot};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        point, px, size, App, AppContext as _, Bounds, ElementId, InputEvent as _, Modifiers, Pixels, Point,
        ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, Window, WindowBounds,
        WindowOptions,
    };

    const ROWS: usize = 60_000;

    fn event_rows(window: &Window) -> Vec<(usize, TextSnapshot)> {
        texts(window)
            .into_iter()
            .filter(|text| text.visible())
            .filter_map(|text| {
                let row = text.text().strip_prefix("viewport-fixture-")?.parse().ok()?;
                Some((row, text))
            })
            .collect()
    }

    fn scroll(window: &mut Window, cx: &mut App, position: Point<Pixels>, amount: f32) {
        window.dispatch_event(
            ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), -px(amount))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    }

    fn run_state() -> AppState {
        let mut state = demo::state();
        state.view = Screen::Run;
        state.selection = Selection::None;
        state.ux.seams.approvals = None;
        let run = state.runs.remove(state.current.expect("demo wish"));
        state.runs = vec![run];
        state.current = Some(0);
        state.ux.activity.clear();
        state.ux.notices.clear();
        state.ux.seams.interjections = None;
        let run = &mut state.runs[0];
        run.needs.clear();
        run.warnings.clear();
        run.notes.clear();
        run.decisions.clear();
        run.log.clear();
        state
    }

    fn open_run(cx: &mut TestAppContext, state: AppState) -> gpui_kit::AnyWindowHandle {
        let (window, _) = cx
            .update(|cx| {
                gpui_kit::init(cx);
                theme::apply(ThemeMode::Dark, None, cx);
                i18n::set(Lang::En, cx);
                cx.set_global(Store::open(true).expect("in-memory store"));
                let state = cx.new(|_| state);
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Point::default(),
                        size: size(px(1440.), px(900.)),
                    })),
                    ..Default::default()
                };
                gpui_kit::open_window(options, cx, |window, cx| {
                    cx.new(|cx| Shell::new(state, false, window, cx))
                })
            })
            .expect("headless run window");

        cx.run_until_parked();
        window
    }

    #[cfg(debug_assertions)]
    fn check_event_construction(rows: &std::cell::Cell<usize>) -> usize {
        let built = rows.replace(0);
        assert!(
            built <= 40,
            "a Detail frame must construct at most 40 event rows, built {built}"
        );
        built
    }

    #[gpui_kit::test]
    fn detail_scroll_uses_the_actual_pane_for_sixty_thousand_events(cx: &mut TestAppContext) {
        let mut state = run_state();
        state.runs[0].log = (0..ROWS)
            .map(|i| LogLine {
                time: "10:00".into(),
                source: "chronos".into(),
                text: format!("viewport-fixture-{i}").into(),
                level: LogLevel::Info,
            })
            .collect();
        let window = open_run(cx, state);
        window
            .update(cx, |_, window, cx| {
                #[cfg(debug_assertions)]
                let measured_rows = AppState::observe_detail_event_rows(cx);
                window.refresh();
                window.render_frame(cx);
                #[cfg(debug_assertions)]
                let mut constructed = check_event_construction(&measured_rows) > 0;
                let before = event_rows(window);
                assert!(
                    before.iter().any(|(index, _)| *index == ROWS - 1),
                    "the newest event must initially be drawn in the run pane"
                );
                let panel = window.try_find("run.overview").expect("Run overview panel");
                let detail = ElementId::from("detail-events-viewport");
                let overflow = window.elements().into_iter().find(|element| {
                    element.path().contains(&detail)
                        && element.bounds().right() > panel.bounds().right()
                });
                assert!(
                    overflow.is_none(),
                    "Detail rows must fit the Run overview horizontally: {overflow:?}"
                );
                let position = before[0].1.bounds().center();
                for _ in 0..12 {
                    scroll(window, cx, position, 195.);
                    #[cfg(debug_assertions)]
                    { constructed |= check_event_construction(&measured_rows) > 0; }
                }
                let after = event_rows(window);
                assert!(
                    after.iter().any(|(index, _)| *index < ROWS - 8),
                    "scrolling Detail must draw events older than the previous eight-row cutoff"
                );
                for _ in 0..4 {
                    scroll(window, cx, position, 6_000_000.);
                    #[cfg(debug_assertions)]
                    { constructed |= check_event_construction(&measured_rows) > 0; }
                }
                let end = event_rows(window);
                assert!(
                    end.iter().any(|(index, _)| *index == 0),
                    "scrolling to the end must reach the oldest event in the 60,000-row log"
                );
                assert!(
                    before.len() <= 40 && after.len() <= 40 && end.len() <= 40,
                    "only events intersecting the 900px run viewport should be painted"
                );
                #[cfg(debug_assertions)]
                assert!(constructed, "the frame counter must observe actual Detail event construction");
            })
            .expect("inspect displayed events");
    }

    #[gpui_kit::test]
    fn detail_module_page_scroll_reaches_its_last_unit(cx: &mut TestAppContext) {
        let mut state = run_state();
        state.selection = Selection::Module(0);
        let run = &mut state.runs[0];
        let template = run.units[0].clone();
        let start = run.units.len();
        let additional_units = 80;
        run.units.extend((0..additional_units).map(|i| {
            let mut unit = template.clone();
            unit.id = format!("extra-unit-{i}").into();
            unit.title = unit.id.clone();
            unit
        }));
        run.modules[0].units.extend(start..run.units.len());

        let window = open_run(cx, state);
        window
            .update(cx, |_, window, cx| {
                window.refresh();
                window.render_frame(cx);
                let page = ElementId::from(("module-page", 0usize));
                let last = ElementId::from(("unit-row", start + additional_units - 1));
                let last_visible = |window: &Window| {
                    window.elements().iter().any(|element| {
                        element.visible()
                            && element.path().contains(&page)
                            && element.path().contains(&last)
                    })
                };
                assert!(!last_visible(window), "the last unit must start below the module viewport");
                let back = ElementId::from("detail-back");
                let position = window
                    .elements()
                    .into_iter()
                    .find(|element| {
                        element.visible()
                            && element.path().contains(&page)
                            && element.path().contains(&back)
                    })
                    .expect("the module page must show its back button before scrolling")
                    .bounds()
                    .center();
                scroll(window, cx, position, 12_000.);
                assert!(
                    last_visible(window),
                    "scrolling the module page must reach its last unit"
                );
            })
            .expect("inspect module units");
    }
}
