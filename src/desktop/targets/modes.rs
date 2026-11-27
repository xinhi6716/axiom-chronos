use super::*;
pub(crate) const CAPTURE_CHAT: &str = "capture-chat";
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
    super::prepare_basic(t, s, state)?;
    if state.scene.as_deref() != Some("capture") || state.backend.is_some() {
        return Ok(());
    }
    let Some(wish) = state.run().map(|run| run.wish.to_string()) else { return Ok(()) };
    let Some(modes) = state.ux.seams.modes.as_ref() else { return Ok(()) };
    match t.id {
        "chat" => modes.chat_send(CAPTURE_CHAT, &wish).map_err(|_| unavailable(t, s))?,
        "quick" => state.ux.composer_prefill = Some(wish),
        "plaza" => {
            modes.plaza_send("plaza", &crate::desktop::ux::seams::PlazaAsk::Round { text: wish })
                .map_err(|_| unavailable(t, s))?;
        }
        _ => {}
    }
    Ok(())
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

#[test]
fn review_modes_show_live_fixture_content() {
    let mut state = crate::desktop::demo::state();
    state.scene = Some("capture".into());
    for name in ["chat", "quick", "plaza"] {
        prepare(&find(name).unwrap(), CaptureState::Live, &mut state).unwrap();
    }
    let engine = state.ux.seams.modes.as_ref().unwrap();
    assert!(!engine.chat("capture-chat").messages.is_empty(), "Chat must open with an example exchange");
    assert!(!engine.plaza("plaza").messages.is_empty(), "Plaza must open with an example discussion");
    assert!(state.ux.composer_prefill.is_some(), "Quick task must open with a draft");
}
