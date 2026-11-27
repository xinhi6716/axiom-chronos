//! Mini's composition seam: the window opening (placement, perf root), the shell-owned
//! actions and the composed parts the Mini view draws (title bar, quota strip, board line).
use super::*;
use crate::base::{Failure, Res};
use crate::desktop::{
    mini::{self, window_plan, MiniView},
    perf, quota, run_view, shell,
    model::facade::settings::{self, FocusPanel, WindowMode},
};
use gpui_kit::component::TitleBar;
use gpui_kit::{
    px, size, AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Entity, IntoElement, ParentElement as _,
    DisplayId, Pixels, Window, WindowBounds, WindowKind, WindowOptions,
};

pub(super) fn targets() -> Vec<Target> { vec![
 entry("mini", "mini", Opening::Window("mini")),
 entry("focus.graph", "mini", Opening::Window("focus.graph")),
 entry("focus.checklist", "mini", Opening::Window("focus.checklist"))
] }
pub(super) fn prepare(t: &Target, s: CaptureState, state: &mut AppState) -> Result<(), Unregistered> { super::prepare_basic(t,s,state) }

/// The window mode that shows a group-mini target; the Shell applies it.
fn mode_for(target: &Target, state: CaptureState) -> Result<WindowMode, Unregistered> {
 if !target.states.contains(&state) {
  return Err(super::unavailable(target, state));
 }
 match target.opening {
  Opening::Window("mini") => Ok(WindowMode::Mini),
  Opening::Window("focus.graph") => Ok(WindowMode::Focus(FocusPanel::Graph)),
  Opening::Window("focus.checklist") => Ok(WindowMode::Focus(FocusPanel::Checklist)),
  _ => Err(super::unavailable(target, state)),
 }
}

/// Every group-mini target declares only the live state; it opens by asking the Shell for its
/// window mode (the Shell owns window switching and applies the saved mode when it changes).
pub(crate) fn open(t: &Target, s: CaptureState, _state: &Entity<AppState>, _window: &mut Window, cx: &mut App) -> Result<(), Unregistered> {
 settings::set_mode(mode_for(t, s)?, cx);
 Ok(())
}

pub(crate) const MINI_WIDTH: f32 = 380.;
pub(crate) const MINI_HEIGHT: f32 = 520.;
const MINI_MIN_WIDTH: f32 = 320.;
const MINI_MIN_HEIGHT: f32 = 400.;

pub(crate) fn kind_for(on_top: bool) -> WindowKind {
 if on_top { WindowKind::PopUp } else { WindowKind::Normal }
}

/// The Shell path also goes through open_mini_at, then adds one perf root.
/// Startup already instruments the handle in desktop::run.
pub(crate) fn open_from_shell(
 state: Entity<AppState>, on_top: bool,
 on_failure: impl FnOnce(AnyWindowHandle, Failure, &mut App) + 'static,
 cx: &mut App,
) -> Res<AnyWindowHandle> {
 let handle = mini::open_mini_at(state, on_top, false, on_failure, cx)?;
 handle.update(cx, |_, window, cx| {
  let view = gpui_kit::base::Root::read(window, cx).view().clone();
  let instrumented = cx.new(|_| perf::Root::new(view));
  window.replace_root(cx, |window, cx| gpui_kit::base::Root::new(instrumented, window, cx));
 }).map_err(|error| Failure::new("window_open", error.to_string()))?;
 Ok(handle)
}

fn window_options(
 plan: mini::MiniPlan,
 on_top: bool,
 find_display: impl FnOnce(u32) -> Option<DisplayId>,
 default_bounds: impl FnOnce() -> Bounds<Pixels>,
) -> Res<WindowOptions> {
 let display_id = match plan.display_id {
  Some(id) => Some(find_display(id)
   .ok_or_else(|| Failure::new("window_open", format!("placement failed: display {id} is no longer available")))?),
  None => None,
 };
 Ok(WindowOptions {
  window_bounds: Some(WindowBounds::Windowed(plan.bounds.unwrap_or_else(default_bounds))),
  display_id,
  window_min_size: Some(size(px(MINI_MIN_WIDTH), px(MINI_MIN_HEIGHT))),
  titlebar: Some(TitleBar::title_bar_options()),
  show: plan.show,
  focus: plan.focus,
  kind: kind_for(on_top),
  ..Default::default()
 })
}

/// Opens hidden when a placement is installed; the native verifier alone may show it.
pub(crate) fn open_window(
 state: Entity<AppState>, on_top: bool, offscreen: bool,
 on_failure: impl FnOnce(AnyWindowHandle, Failure, &mut App) + 'static,
 cx: &mut App,
) -> Res<AnyWindowHandle> {
 let window_size = size(px(MINI_WIDTH), px(MINI_HEIGHT));
 let placement = place::installed(cx);
 let options = window_options(
  window_plan(placement.as_ref(), offscreen, window_size),
  on_top,
  |id| cx.displays().iter().find(|display| place::display_id(display.as_ref()) == id).map(|display| display.id()),
  || Bounds::centered(None, window_size, cx),
 )?;
 #[cfg(windows)]
 let display_id = options.display_id;
 #[cfg(windows)]
 let previous_windows = if placement.is_some() && !cx.is_test() {
  place::process_windows().map_err(|error| Failure::new("window_open", format!("placement failed: {error}")))?
 } else { Vec::new() };
 let focus = options.focus;
 let handle = gpui_kit::open_window(options, cx, move |window, cx| {
  cx.new(|cx| MiniView::new(state, focus, window, cx))
 }).map(|(handle, _)| handle).map_err(|error| Failure::new("window_open", error.to_string()))?;
 if cx.has_global::<mini::PlacementProbe>() {
  let mini::PlacementProbe(observe) = cx.remove_global::<mini::PlacementProbe>();
  observe(Box::new(move |result, cx| finish_placement(handle, result, on_failure, cx)));
  return Ok(handle);
 }
 #[cfg(windows)]
 if let Some(chosen) = placement.filter(|_| !cx.is_test()) {
  let scale = handle.update(cx, |_, window, _| window.scale_factor()).unwrap_or(1.);
  let displays = place::display_infos(cx);
  cx.spawn(async move |cx| {
   let result = place::verify_and_show(
    &chosen, display_id, window_size, &displays, scale, &previous_windows, place::WindowRole::Mini,
   ).map_err(|error| Failure::new("window_open", format!("placement {chosen:?} failed: {error}")));
   let _ = cx.update(|cx| finish_placement(handle, result, on_failure, cx));
  }).detach();
 }
 Ok(handle)
}

fn finish_placement(
 handle: AnyWindowHandle,
 result: Res<()>,
 on_failure: impl FnOnce(AnyWindowHandle, Failure, &mut App),
 cx: &mut App,
) {
 if let Err(error) = result {
  let _ = handle.update(cx, |_, window, _| window.remove_window());
  on_failure(handle, error, cx);
 }
}

/// Back to the full window, recorded for undo like every other window-mode change.
pub(crate) fn back_to_full(state: &Entity<AppState>, cx: &mut App) {
 let (mode, next) = mini::back_transition();
 let prior = settings::set_mode(mode, cx);
 shell::record_change(state, prior, next, cx);
}

pub(crate) fn toggle_pin(state: &Entity<AppState>, on: bool, cx: &mut App) {
 let prior = settings::set_mini_on_top(!on, cx);
 shell::record_change(state, prior, mini::pin_prior(on), cx);
}

/// The board's one-line status for a run, as the run view words it.
pub(crate) fn board_line(state: &AppState, index: usize, cx: &App) -> String {
 run_view::board::compact_line(state, index, cx)
}

pub(crate) fn board_runs(state: &AppState, prefs: &crate::desktop::ux::prefs::UxPrefs, lang: crate::desktop::i18n::Lang) -> Vec<usize> {
 run_view::board::board_runs(state, prefs, lang)
}

pub(crate) fn summary_line(state: &AppState, cx: &App) -> Option<String> {
 run_view::banner::summary_line(state, cx)
}

pub(crate) fn load_approvals(state: &Entity<AppState>, cx: &mut App) {
 state.update(cx, |state, cx| {
  if state.ux.approvals.cards.is_none() { crate::desktop::detail::load_cards(state, cx); }
 });
}

pub(crate) fn quota_strip(state: &Entity<AppState>, window: &Window, cx: &App) -> AnyElement {
 quota::compact_strip_with(state, 0.0, window, cx)
}

/// The platform title bar around Mini's own header row; closing the window goes back to full.
pub(crate) fn title_bar(content: AnyElement, on_close: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
 TitleBar::new().on_close_window(move |_, window, cx| on_close(window, cx)).child(content).into_any_element()
}

#[cfg(test)]
mod contract_tests {
 use super::*;
 use std::prelude::v1::test;

 #[test]
 fn opener_options_keep_installed_placement_hidden_and_unfocused() {
  let window_size = size(px(MINI_WIDTH), px(MINI_HEIGHT));
  let bounds = Bounds { origin: gpui_kit::point(px(100.), px(100.)), size: window_size };
  let plan = window_plan(Some(&place::Chosen::Offscreen), false, window_size);
  let placed = window_options(plan, false, |_| None, || bounds)
   .expect("installed offscreen placement resolves");
  assert_eq!((placed.show, placed.focus), (false, false), "C17: the GPUI opener must receive hidden and unfocused flags");

  let plan = window_plan(None, false, window_size);
  let normal = window_options(plan, false, |_| None, || bounds).expect("normal Mini options");
  assert_eq!((normal.show, normal.focus), (true, true), "normal Mini starts shown and focused");

  let missing = place::Chosen::Display { id: u32::MAX, origin: bounds.origin };
  let plan = window_plan(Some(&missing), false, window_size);
  let invalid = window_options(plan, false, |_| None, || bounds);
  assert!(invalid.is_err(), "C17: a missing display must not fall back to the primary display");
 }

 #[test]
 fn registered_live_targets_select_their_window_modes() {
  for (id, expected) in [
   ("mini", WindowMode::Mini),
   ("focus.graph", WindowMode::Focus(FocusPanel::Graph)),
   ("focus.checklist", WindowMode::Focus(FocusPanel::Checklist)),
  ] {
   let target = find(id).expect("registered Mini target");
   assert_eq!(target.states, &[CaptureState::Live], "Mini target {id} declares its live state");
   assert_eq!(mode_for(&target, CaptureState::Live), Ok(expected), "Mini target {id} must select its registered window mode");
   for state in [CaptureState::Empty, CaptureState::Error, CaptureState::Action] {
    assert_eq!(
     mode_for(&target, state),
     Err(Unregistered { target: id.into(), state }),
     "Mini target {id} must reject undeclared state {state:?}"
    );
   }
  }

  let mut target = find("mini").expect("registered Mini target");
  target.opening = Opening::Window("unknown");
  assert!(mode_for(&target, CaptureState::Live).is_err(), "Mini must reject an unknown window opening");
 }
}
