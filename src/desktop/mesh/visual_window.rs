#![cfg(test)]

use axiom::desktop::{
    demo, i18n::{self, Lang}, model::Screen, settings::{FocusPanel, WindowMode},
    theme, ux::{seams::paper::FakePaper, DualCore, DualCoreSource}, Shell, Store,
};
use gpui_kit::{
    component::ThemeMode, px, size, test::{TestQueryExt as _, TestWindowExt as _}, AnyWindowHandle, AppContext as _,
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
        let mut store = Store::open(true).unwrap();
        store.settings.mode = WindowMode::Focus(FocusPanel::Graph);
        cx.set_global(store);
        cx.set_reduce_motion(true);
    });
    let mut state = demo::state();
    state.view = Screen::Run;
    state.reduce_motion = true;
    state.ux.seams.dual_core = Some(core);
    state.ux.seams.paper = Some(Arc::new(FakePaper::new()));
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

#[test]
fn section_heading_renders_tracked_text_in_both_languages() {
    use axiom::desktop::components::section_heading;
    use gpui_kit::{
        div, Context, FontWeight, HeadlessAppContext, InteractiveElement as _, IntoElement, ParentElement as _,
        Render, Styled as _, TestSupportExt as _, Window,
    };

    const HEADINGS: [(&str, &str); 3] = [
        ("Needs you 1", "N\u{200a}E\u{200a}E\u{200a}D\u{200a}S Y\u{200a}O\u{200a}U 1"),
        ("Cost by model", "C\u{200a}O\u{200a}S\u{200a}T B\u{200a}Y M\u{200a}O\u{200a}D\u{200a}E\u{200a}L"),
        ("需要你 1 個項目", "需\u{200a}要\u{200a}你 1 個\u{200a}項\u{200a}目"),
    ];

    struct Headings;
    impl Render for Headings {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let tokens = theme::night();
            let caption = theme::font(theme::Density::default(), theme::TypeSize::Caption);
            div().flex().flex_col().items_start().children(
                HEADINGS.into_iter().enumerate().flat_map(|(index, (label, expected))| {
                    [
                        section_heading(&tokens, label).id(("section-heading", index)).test_support(),
                        div().text_size(caption).font_weight(FontWeight::SEMIBOLD).child(expected).id(("reference-heading", index)).test_support(),
                    ]
                }),
            )
        }
    }

    let fonts = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::new(fonts);
    cx.update(gpui_kit::init);
    let handle = cx.open_window(size(px(800.), px(500.)), |_, cx| cx.new(|_| Headings)).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let bounds = |id| {
            HEADINGS.iter().enumerate().map(|(index, (label, _))| {
                let heading = window.try_find((id, index)).filter(|heading| heading.visible());
                (*label, heading.map(|heading| heading.bounds().size))
            }).collect::<Vec<_>>()
        };
        let expected = bounds("reference-heading");
        assert!(expected.iter().all(|(_, size)| size.is_some()), "the reference headings must be visible");
        assert_eq!(bounds("section-heading"), expected,
            "section_heading must render its tracked child text in English and Traditional Chinese");
    }).unwrap();
}

fn components_window() -> gpui_kit::HeadlessAppContext {
    let fonts = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = gpui_kit::HeadlessAppContext::new(fonts);
    cx.update(gpui_kit::init);
    cx
}

#[test]
fn button_label_is_observed_when_painted() {
    use axiom::desktop::components::Button;
    use gpui_kit::{Context, IntoElement, Render, Window};

    struct Label;
    impl Render for Label {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Button::new("observed-button", "Apply changes", &theme::night())
        }
    }

    let mut cx = components_window();
    let handle = cx.open_window(size(px(320.), px(120.)), |_, cx| cx.new(|_| Label)).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find_by_label("Apply changes").label(), Some("Apply changes"));
        assert!(
            gpui_kit::base::test_support::texts(window).iter().any(|text| text.text() == "Apply changes"),
            "the painted Button label must be present in text queries"
        );
    }).unwrap();
}

#[test]
fn rich_list_item_preserves_the_control() {
    use axiom::desktop::components::ListItem;
    use gpui_kit::{
        base::{test_support::texts, TestTextExt as _}, div, Context, FocusHandle,
        IntoElement, ParentElement as _, Render, Role, Window,
    };

    struct RichRow(FocusHandle);
    impl Render for RichRow {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.focus(window, cx);
            div().child(ListItem::new("rich-item", "Checklist entry", &theme::night())
                .track_focus(&self.0)
                .tooltip("Open details")
                .content(px(64.), div().child("Ready for review".test_text("Ready for review"))))
        }
    }

    let mut cx = components_window();
    let handle = cx.open_window(size(px(320.), px(160.)), |_, cx| {
        cx.new(|cx| RichRow(cx.focus_handle()))
    }).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            texts(window).iter().any(|text| text.text() == "Ready for review"),
            "the shared ListItem must paint the caller's rich slot"
        );
        let item = window.find_by_label("Checklist entry");
        assert_eq!(item.bounds().size.height, px(64.), "the caller controls the rich row height");
        assert_eq!(item.description(), Some("Open details"), "the tooltip stays on the control");
        assert_eq!(item.role(), Some(Role::Button));
        assert_eq!(item.focused(), Some(true), "the rich slot retains the control focus binding");
    }).unwrap();
}

#[test]
fn virtual_list_renders_variable_height_rows_from_its_entity() {
    use axiom::desktop::components::{VirtualList, VirtualListHandle};
    use gpui_kit::{
        base::TestSupportExt as _, div, Context, InteractiveElement as _, IntoElement,
        ParentElement as _, Render, Styled as _, Window,
    };
    use std::{cell::RefCell, rc::Rc};

    struct Rows {
        handle: VirtualListHandle,
        rendered: Rc<RefCell<Vec<usize>>>,
    }
    impl Render for Rows {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().h(px(128.)).child(VirtualList::for_entity(
                "entity-list", self.handle.clone(), &theme::night(), cx.entity(),
                |rows, index, _, _| {
                    rows.rendered.borrow_mut().push(index);
                    div().size_full().id(("entity-row", index)).test_support()
                },
            ))
        }
    }

    let mut cx = components_window();
    let rendered = Rc::new(RefCell::new(Vec::new()));
    let scroll = VirtualListHandle::variable(
        (0..1_000).map(|i| if i % 2 == 0 { 20. } else { 42. }).collect(),
    );
    let handle = cx.open_window(size(px(320.), px(160.)), |_, cx| {
        cx.new(|_| Rows {
            handle: scroll.clone(),
            rendered: rendered.clone(),
        })
    }).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let row0 = window.try_find(("entity-row", 0usize)).map(|row| row.bounds().size.height);
        let row1 = window.try_find(("entity-row", 1usize)).map(|row| row.bounds().size.height);
        assert_eq!((row0, row1), (Some(px(20.)), Some(px(42.))),
            "the entity callback paints rows with their declared variable heights, rendered indices: {:?}",
            rendered.borrow());
        assert!(rendered.borrow().iter().all(|&index| index < 12),
            "only rows near the viewport reach the entity renderer");

        rendered.borrow_mut().clear();
        scroll.set_offset(30_999.);
        window.refresh();
        window.render_frame(cx);
        assert!(
            window.try_find(("entity-row", 997usize)).is_some_and(|row| row.visible())
                && window.try_find(("entity-row", 999usize)).is_some_and(|row| row.visible()),
            "restoring a pixel offset at the end paints the rows that backfill the viewport"
        );
        assert!(rendered.borrow().iter().all(|&index| index >= 988),
            "jumping to the end renders only rows near the new viewport");
    }).unwrap();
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
fn shift_f10_opens_the_graph_unit_popup(cx: &mut TestAppContext) {
    let handle = open_graph(cx, 1100., 700., Arc::default());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("mesh-chip-node", 0_usize), cx);
        window.render_frame(cx);
        window.press("f10", cx);
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none(), "F10 alone must leave the graph menu closed");
        window.press("shift-f10", cx);
    }).unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let popup = window.try_find("popup-menu");
        assert!(popup.as_ref().is_some_and(|menu| menu.visible()
            && menu.role() == Some(gpui_kit::Role::Menu)
            && menu.path().contains(&ElementId::from("mesh-graph"))),
            "Shift+F10 on the graph unit must paint the graph's PopupMenu");
        let copy = ("mesh-menu-item", 1_usize);
        assert_eq!(window.find(copy).label(), Some("Copy"));
        window.click(copy, cx);
    }).unwrap();
    let run = demo::sample_run();
    let unit = &run.units[run.modules[0].units[0]];
    let expected = format!("{} — {}", unit.id, unit.title);
    assert_eq!(cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text())), Some(expected),
        "Copy must act on the graph unit that received Shift+F10");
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

#[gpui_kit::test]
fn painted_labels_clear_nodes_and_the_module_column(cx: &mut TestAppContext) {
    let window = open_graph(cx, 1100., 700., Arc::default());
    for panel_size in [size(px(1100.), px(700.)), size(px(1920.), px(1080.))] {
        let viewport = cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            let graph = window.find("mesh-graph").bounds().size;
            let viewport = window.viewport_size();
            size(viewport.width + panel_size.width - graph.width, viewport.height + panel_size.height - graph.height)
        }).unwrap();
        cx.simulate_window_resize(window, viewport);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            let panel = window.find("mesh-graph").bounds();
            assert_eq!(panel.size, panel_size, "measure the requested graph panel itself");
            let caption = gpui_kit::base::test_support::texts(window).into_iter()
                .filter(|text| text.visible() && text.path().contains(&ElementId::from("mesh-caption")))
                .map(|text| text.bounds()).reduce(|a, b| a.union(&b)).expect("painted caption and status");
            let labels = [("mesh-caption", caption), ("research-emblem", window.find("research-emblem").bounds()),
                ("dual-core", window.find("dual-core").bounds()), ("write-paper", window.find("write-paper").bounds())];
            let mut modules = Vec::new();
            let mut chips = Vec::new();
            for element in window.elements() {
                if let Some(ElementId::NamedInteger(name, _)) = element.path().last() {
                    match name.as_ref() {
                        "mesh-module-node" => modules.push(element.bounds()),
                        "mesh-chip-node" => chips.push(element.bounds()),
                        _ => {}
                    }
                }
            }
            let column = modules.iter().copied().reduce(|a, b| a.union(&b)).expect("painted module cards");
            assert!(!chips.is_empty(), "the demo must paint unit chips");
            for (i, (id, bounds)) in labels.iter().enumerate() {
                assert!(!bounds.is_empty() && bounds.is_contained_within(&panel), "{id} must fit in {panel_size:?}");
                for (other, next) in &labels[i + 1..] {
                    assert!(!bounds.intersects(next), "painted labels {id} and {other} overlap in {panel_size:?}");
                }
                assert!(bounds.right() <= column.left() || bounds.left() >= column.right(),
                    "{id} overlaps the painted module column in {panel_size:?}");
                assert!(chips.iter().all(|chip| !bounds.intersects(chip)), "{id} overlaps a unit chip in {panel_size:?}");
            }
        }).unwrap();
    }
}
