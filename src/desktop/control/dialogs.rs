use crate::desktop::{control::Control, data::FaultPanel, i18n::{tr, Table}, model::AppState, theme};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{div, App, AppContext as _, Entity, InteractiveElement as _, ParentElement as _, Styled as _, Window};

const T: Table = &[("Control", "控制")];

pub(crate) fn open_control_dialog(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    let control = cx.new(|cx| Control::new(state, window, cx).in_dialog());
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog.w(theme::READ_WIDTH).title(tr(cx, T, "Control"))
            .on_ok(|_, _, _| false)
            .child(div().id("control-dialog-body").test_support().child(
                div().id("dialog.control.panel").test_support()
                    .h(crate::desktop::components::LOG_HEIGHT)
                    .child(FaultPanel::new("dialog.control.panel", control.clone())),
            ))
    });
}
