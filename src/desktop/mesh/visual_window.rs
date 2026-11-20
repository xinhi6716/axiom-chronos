use axiom::desktop::{
    demo, i18n::{self, Lang}, model::Screen, settings::{FocusPanel, WindowMode},
    theme, ux::{DualCore, DualCoreSource}, Shell, Store,
};
use gpui_kit::{
    component::ThemeMode, px, size, test::TestWindowExt as _, AnyWindowHandle, AppContext as _,
    Bounds, ElementId, Point, TestAppContext, WindowBounds, WindowOptions,
};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

#[derive(Default)]
struct CountingCore(AtomicUsize);

impl DualCoreSource for CountingCore {
    fn state(&self, _: &str) -> DualCore {
        self.0.fetch_add(1, Ordering::Relaxed);
        DualCore::Deciding { topic: "Choose a layout".into() }
    }
}

fn open_graph(cx: &mut TestAppContext, width: f32, height: f32, core: Arc<CountingCore>) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(Lang::En, cx);
        let mut store = Store::open(true);
        store.settings.mode = WindowMode::Focus(FocusPanel::Graph);
        cx.set_global(store);
        cx.set_reduce_motion(true);
    });
    let mut state = demo::state();
    state.view = Screen::Run;
    state.reduce_motion = true;
    state.ux.seams.dual_core = Some(core);
    let state = cx.new(|_| state);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(), size: size(px(width), px(height)),
        })),
        ..Default::default()
    };
    let (window, _) = cx.update(|cx| gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| Shell::new(state, false, window, cx))
    })).expect("open the virtual graph window");
    cx.run_until_parked();
    window
}

#[gpui_kit::test]
fn graph_draws_the_dual_core_it_measured(cx: &mut TestAppContext) {
    let reads = Arc::new(CountingCore::default());
    let window = open_graph(cx, 1100., 700., reads.clone());
    cx.update_window(window, |_, window, cx| {
        reads.0.store(0, Ordering::Relaxed);
        window.refresh();
        window.render_frame(cx);
        assert_eq!(reads.0.load(Ordering::Relaxed), 1,
            "one painted graph frame must read the dual-core source exactly once");
        assert!(window.find("dual-core").visible(), "the measured dual core must be painted");
    }).unwrap();
}

#[gpui_kit::test]
fn fitted_graph_paints_caption_and_status(cx: &mut TestAppContext) {
    let window = open_graph(cx, 520., 420., Arc::default());
    let mut below_sixty = false;
    for (width, height) in [(520., 420.), (1100., 700.), (1920., 1080.)] {
        cx.simulate_window_resize(window, size(px(width), px(height)));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            let panel = window.find("mesh-graph").bounds();
            let zoom = window.find("mesh-zoom-reset");
            let percent: u32 = zoom.label().unwrap().trim_end_matches('%').parse().unwrap();
            below_sixty |= percent < 60;
            let labels: Vec<_> = gpui_kit::base::test_support::texts(window).into_iter()
                .filter(|text| text.visible() && text.path().contains(&ElementId::from("mesh-caption")))
                .collect();
            assert!(labels.iter().any(|text| text.text() == "C H R O N O S"),
                "the rendered graph must paint the caption at {percent}% in {width}x{height}");
            assert!(labels.iter().any(|text| !text.text().is_empty() && text.text() != "C H R O N O S"),
                "the rendered graph must paint the current status with its caption");
            for label in labels {
                let bounds = label.bounds();
                assert!(!bounds.is_empty() && panel.contains(&bounds.origin) && panel.contains(&bounds.bottom_right()),
                    "caption and status must fit inside the graph at {percent}%");
            }
        }).unwrap();
    }
    assert!(below_sixty, "the virtual graph must exercise a fitted zoom below 60%");
}
