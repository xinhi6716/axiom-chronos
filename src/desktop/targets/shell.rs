use super::*;

pub(super) fn targets() -> Vec<Target> {
    [
        ("run", Screen::Run),
        ("memory", Screen::Memory),
        ("usage", Screen::Usage),
    ]
    .into_iter()
    .map(|(id, screen)| entry(id, "shell", Opening::Screen(screen)))
    .collect()
}

fn registered(target: &Target, state: CaptureState) -> Result<(), Unregistered> {
    if targets().iter().any(|registered| {
        registered.id == target.id
            && registered.opening == target.opening
            && registered.states.contains(&state)
    }) {
        Ok(())
    } else {
        Err(super::unavailable(target, state))
    }
}

pub(super) fn prepare(
    target: &Target,
    state: CaptureState,
    app: &mut AppState,
) -> Result<(), Unregistered> {
    registered(target, state)?;
    super::prepare_basic(target, state, app)
}

pub(crate) fn open(
    target: &Target,
    state: CaptureState,
    _: &gpui_kit::Entity<AppState>,
    _: &mut gpui_kit::Window,
    _: &mut gpui_kit::App,
) -> Result<(), Unregistered> {
    registered(target, state)
}
