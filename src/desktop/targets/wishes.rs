use super::*;
pub(super) fn targets() -> Vec<Target> {
    vec![entry("wishes", "wishes", Opening::Screen(Screen::Wishes))]
}
pub(super) fn prepare(t: &Target, s: CaptureState, state: &mut AppState) -> Result<(), Unregistered> {
    if t.id != "wishes" || !t.states.contains(&s) { return Err(super::unavailable(t, s)); }
    super::prepare_basic(t, s, state)
}
pub(crate) fn open(t: &Target, s: CaptureState, state: &gpui_kit::Entity<AppState>, _: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> Result<(), Unregistered> {
    if t.id != "wishes" || !t.states.contains(&s) { return Err(super::unavailable(t, s)); }
    state.update(cx, |state, cx| state.set_view(Screen::Wishes, cx));
    Ok(())
}
