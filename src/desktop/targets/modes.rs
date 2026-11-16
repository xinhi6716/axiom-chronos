use super::*;
pub(super) fn targets() -> Vec<Target> {
    let mut routine = entry("routine", "modes", Opening::Page("routine"));
    routine.actions = &["action:routine.save", "action:routine.new"];
    vec![
        entry("storage", "modes", Opening::Page("storage")),
        entry("chat", "modes", Opening::Page("chat")),
        entry("quick", "modes", Opening::Page("quick")),
        entry("plaza", "modes", Opening::Page("plaza")),
        routine,
    ]
}
pub(super) fn prepare(
    t: &Target,
    s: CaptureState,
    state: &mut AppState,
) -> Result<(), Unregistered> {
    super::prepare_basic(t, s, state)
}
pub(crate) fn open(
    t: &Target,
    s: CaptureState,
    state: &gpui_kit::Entity<AppState>,
    _: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) -> Result<(), Unregistered> {
    let page = match (t.id, s) {
        ("storage", CaptureState::Live) => Page::Storage,
        ("chat", CaptureState::Live) => Page::Chat,
        ("quick", CaptureState::Live) => Page::QuickTask,
        ("plaza", CaptureState::Live) => Page::Plaza,
        ("routine", CaptureState::Live) => Page::Routine,
        _ => return Err(super::unavailable(t, s)),
    };
    state.update(cx, |state, cx| state.open_page(page, cx));
    Ok(())
}
