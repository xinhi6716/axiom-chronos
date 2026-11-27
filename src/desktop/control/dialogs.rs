use crate::desktop::{control::Control, data::FaultPanel, i18n::{tr, Table}, model::AppState, theme};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{div, App, AppContext as _, Entity, InteractiveElement as _, ParentElement as _, Pixels, Styled as _, Window};

const T: Table = &[("Control", "控制")];

fn body_height(compact: bool, density: theme::Density) -> Pixels {
    if compact {
        theme::row_height(density) + 2. * theme::space(density, theme::Step::Sm)
    } else {
        crate::desktop::components::LOG_HEIGHT
    }
}

#[test]
fn review_control_toolbar_does_not_reserve_the_event_log_height() {
    let density = theme::Density::Comfortable;
    assert!(body_height(true, density) <= theme::row_height(density) + theme::space(density, theme::Step::Md) * 2.,
        "the collapsed control dialog should fit its single toolbar row");
}

pub(crate) fn open_control_dialog(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    let control = cx.new(|cx| Control::new(state.clone(), window, cx).in_dialog());
    window.open_dialog(cx, move |dialog, _, cx| {
        let app = state.read(cx);
        let compact = app.ux.seams.interjections.is_some() && app.run().is_some_and(|run| {
            run.status == crate::desktop::model::RunStatus::Active
        });
        dialog.w(theme::READ_WIDTH).title(tr(cx, T, "Control"))
            .on_ok(|_, _, _| false)
            .child(div().id("control-dialog-body").test_support().child(
                div().id("dialog.control.panel").test_support()
                    .child(FaultPanel::new("dialog.control.panel",
                        div().h(body_height(compact, theme::density(cx))).child(control.clone()))),
            ))
    });
}
