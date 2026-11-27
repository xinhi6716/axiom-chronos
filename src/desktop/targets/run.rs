//! Group "run": the run view and its checklist render the shell group's run target and the
//! mini group's focus panels, so this group registers no target of its own. This file is the
//! group's composition seam: it builds the views of other groups that the Run screen shows, so
//! run_view.rs names no other group.
use super::*;
use gpui_kit::AppContext as _;
pub(super) fn targets() -> Vec<Target> { vec![

] }
pub(super) fn prepare(t: &Target, s: CaptureState, state: &mut AppState) -> Result<(), super::Unregistered> { super::prepare_basic(t, s, state) }
pub(crate) fn open(t: &Target, s: CaptureState, _: &gpui_kit::Entity<AppState>, _: &mut gpui_kit::Window, _: &mut gpui_kit::App) -> Result<(), super::Unregistered> { { let _ = (t, s); Ok(()) } }

/// The control bar at the foot of the Run screen (group wishes).
pub(crate) fn control_view(state: gpui_kit::Entity<AppState>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> gpui_kit::AnyView {
 cx.new(|cx| crate::desktop::control::Control::new(state, window, cx)).into()
}

/// The details panel for the selected run, module or unit (group wishes).
pub(crate) fn detail_view(state: gpui_kit::Entity<AppState>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> gpui_kit::AnyView {
 cx.new(|cx| crate::desktop::detail::Detail::new(state, window, cx)).into()
}

/// The approval snapshot shared by the Detail panel and the Run banner.
pub(crate) fn approvals<'a>(
    detail: &gpui_kit::AnyView, cx: &'a gpui_kit::App,
) -> (&'a [crate::desktop::ux::seams::ApprovalCard], bool) {
    detail.clone().downcast::<crate::desktop::detail::Detail>().ok()
        .map_or((&[], true), |detail| detail.read(cx).approvals())
}

/// The module graph (group mesh).
pub(crate) fn mesh_view(state: gpui_kit::Entity<AppState>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> gpui_kit::AnyView {
 cx.new(|cx| crate::desktop::mesh::Mesh::new(state, window, cx)).into()
}

/// Where the module graph last drew its cards for `session` (group mesh), which the wish launch
/// lands on; `None` when `mesh` is not the module graph or has not drawn that run.
pub(crate) fn mesh_stars(mesh: &gpui_kit::AnyView, session: &gpui_kit::SharedString, cx: &gpui_kit::App) -> Option<crate::desktop::model::Stars> {
 mesh.clone().downcast::<crate::desktop::mesh::Mesh>().ok().and_then(|mesh| mesh.read(cx).stars(session))
}
