mod ux_support;
use axiom::desktop::{demo, i18n::Lang, model::Screen, ux::Page};
use gpui_kit::{AnyWindowHandle, ElementId, TestAppContext};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &str) {
    let id: ElementId = id.to_owned().into();
    cx.update_window(window, |_, window, cx| {
        let bounds = window.elements().iter().find(|el| el.path().contains(&id))
            .map(|el| el.bounds());
        assert!(bounds.is_some(), "mode picker must expose Routine: {id:?}");
        let bounds = bounds.unwrap();
        window.pointer_down(bounds.center(), gpui_kit::MouseButton::Left, cx);
        window.pointer_up(bounds.center(), gpui_kit::MouseButton::Left, cx);
    }).unwrap();
    ux_support::capture(cx, window);
}

#[gpui_kit::test]
fn routine_is_reachable_from_mode_picker(cx: &mut TestAppContext) {
    let (window, state) = ux_support::open(cx, Lang::En, demo::state(), Screen::Run);
    state.update(cx, |state, cx| state.set_composing(true, cx));
    ux_support::capture(cx, window);
    click(cx, window, "mode-routine");
    assert_eq!(state.read_with(cx, |state, _| state.ux.page.clone()), Some(Page::Routine));
    let lines = ux_support::capture(cx, window);
    assert!(lines.iter().any(|line| line.path.iter().any(|id| id == "routine.page")),
        "Routine page must render after picker selection");
}
