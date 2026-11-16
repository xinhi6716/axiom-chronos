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

/// The module graph (group mesh).
pub(crate) fn mesh_view(state: gpui_kit::Entity<AppState>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> gpui_kit::AnyView {
 cx.new(|cx| crate::desktop::mesh::Mesh::new(state, window, cx)).into()
}

#[cfg(test)]
mod seam_tests {
 use std::prelude::v1::test;
 fn production() -> &'static str {
  let source = include_str!("run.rs");
  &source[..source.find("#[cfg(test)]").expect("test module")]
 }
 #[test]
 fn run_registers_no_target() {
  // The run screen is the shell group's target and the focus panels are the mini group's.
  assert!(super::targets().is_empty());
  assert!(super::all().iter().all(|t| t.group != "run"));
 }
 #[test]
 fn seam_builds_each_foreign_view_once_and_reexports_nothing() {
  let source = production();
  for view in ["control::Control::new", "detail::Detail::new", "mesh::Mesh::new"] {
   assert_eq!(source.matches(view).count(), 1, "{view}");
  }
  // A `pub use` of a view item would make run_view.rs reach that view through this file.
  assert!(!source.contains("pub use"), "the seam returns AnyView and re-exports no view item");
  assert!(!source.contains("pub(crate) use"));
 }
}
