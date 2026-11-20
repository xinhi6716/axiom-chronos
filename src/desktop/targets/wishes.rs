use super::*;

fn registration() -> Target {
    entry("wishes", "wishes", Opening::Screen(Screen::Wishes))
}

pub(super) fn targets() -> Vec<Target> {
    vec![registration()]
}

fn validate(target: &Target, capture: CaptureState) -> Result<(), Unregistered> {
    let registered = registration();
    if target.id == registered.id
        && target.group == registered.group
        && target.opening == registered.opening
        && target.states.contains(&capture)
        && registered.states.contains(&capture)
    {
        Ok(())
    } else {
        Err(super::unavailable(target, capture))
    }
}

pub(super) fn prepare(
    target: &Target,
    capture: CaptureState,
    state: &mut AppState,
) -> Result<(), Unregistered> {
    validate(target, capture)?;
    super::prepare_basic(target, capture, state)
}

pub(crate) fn open(
    target: &Target,
    capture: CaptureState,
    state: &gpui_kit::Entity<AppState>,
    _: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) -> Result<(), Unregistered> {
    validate(target, capture)?;
    state.update(cx, |state, cx| state.set_view(Screen::Wishes, cx));
    Ok(())
}
