use super::*;
pub(super) fn targets() -> Vec<Target> { vec![
 entry("mini", "mini", Opening::Window("mini")),
 entry("focus.graph", "mini", Opening::Window("focus.graph")),
 entry("focus.checklist", "mini", Opening::Window("focus.checklist"))
] }
pub(super) fn prepare(t: &Target, s: CaptureState, state: &mut AppState) -> Result<(), Unregistered> { super::prepare_basic(t,s,state) }

pub(crate) fn open(t: &Target, s: CaptureState, state: &gpui_kit::Entity<AppState>, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> Result<(), Unregistered> {
 let _ = (state, window, cx);
 Err(super::unavailable(t, s))
}

#[cfg(test)]
mod contract_tests {
 use std::prelude::v1::test;

 #[test]
 fn opener_uses_hidden_placement_and_native_verification() {
  let source = include_str!("mini.rs").split("#[cfg(test)]").next().unwrap();
  for required in ["place::installed(cx)", "show: plan.show", "focus: plan.focus", "place::verify_and_show(", "window.remove_window()"] {
   assert!(source.contains(required), "C17: Mini opener missing {required}");
  }
 }

 #[test]
 fn target_open_dispatches_declared_window_modes() {
  let source = include_str!("mini.rs").split("#[cfg(test)]").next().unwrap();
  for required in ["WindowMode::Mini", "WindowMode::Focus(FocusPanel::Graph)", "WindowMode::Focus(FocusPanel::Checklist)", "settings::set_mode(mode, cx)", "!t.states.contains(&s)"] {
   assert!(source.contains(required), "Mini target open missing {required}");
  }
 }
}
