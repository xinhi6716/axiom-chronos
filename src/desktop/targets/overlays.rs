use super::*;
use crate::desktop::control::{open_control_dialog, open_interjection_dialog};
use crate::desktop::evolve::open_evolve_dialog;
use gpui_kit::{App, Entity, Window};

const TARGETS: &[(&str, Opening)] = &[
    ("palette", Opening::Overlay("palette")),
    ("composer", Opening::Overlay("composer")),
    ("dialog.close", Opening::Dialog("close")),
    ("dialog.control", Opening::Dialog("control")),
    ("dialog.interjection", Opening::Dialog("interjection")),
    ("dialog.composer", Opening::Dialog("composer")),
    ("dialog.evolve", Opening::Dialog("evolve")),
];

pub(super) fn targets() -> Vec<Target> {
    TARGETS.iter().map(|&(id, ref opening)| {
        let mut target = entry(id, "overlays", opening.clone());
        if matches!(opening, Opening::Dialog("control" | "interjection" | "evolve")) {
            target.states = &[CaptureState::Live];
        }
        target
    }).collect()
}

fn validate(target: &Target, capture: CaptureState) -> Result<(), Unregistered> {
    if target.group == "overlays"
        && capture == CaptureState::Live
        && target.states.contains(&capture)
        && TARGETS.iter().any(|(id, opening)| {
            *id == target.id && *opening == target.opening
        })
    {
        Ok(())
    } else {
        Err(unavailable(target, capture))
    }
}

pub(super) fn prepare(
    target: &Target,
    capture: CaptureState,
    state: &mut AppState,
) -> Result<(), Unregistered> {
    validate(target, capture)?;
    match target.opening {
        Opening::Dialog("interjection") if state.run().is_none() => {
            Err(unavailable(target, capture))
        }
        Opening::Dialog("control" | "interjection") => {
            state.view = Screen::Run;
            state.ux.page = None;
            Ok(())
        }
        Opening::Dialog("evolve") => Ok(()),
        Opening::Dialog("composer") if state.scene.as_deref() == Some("capture") => {
            state.ux.composer_prefill = state.run().map(|run| run.wish.to_string());
            prepare_basic(target, capture, state)
        }
        _ => prepare_basic(target, capture, state),
    }
}

pub(crate) fn open(
    target: &Target,
    capture: CaptureState,
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), Unregistered> {
    validate(target, capture)?;
    match target.opening {
        Opening::Dialog("control") => open_control_dialog(state, window, cx),
        Opening::Dialog("interjection") if state.read(cx).run().is_some() => {
            open_interjection_dialog(state, window, cx);
        }
        Opening::Dialog("evolve") => open_evolve_dialog(state, window, cx),
        _ => return Err(unavailable(target, capture)),
    }
    Ok(())
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn review_dialog_composer_opens_a_draft() {
        let mut state = crate::desktop::demo::state();
        state.scene = Some("capture".into());
        prepare(&find("composer").unwrap(), CaptureState::Live, &mut state).unwrap();
        assert!(state.ux.composer_prefill.is_none());
        prepare(&find("dialog.composer").unwrap(), CaptureState::Live, &mut state).unwrap();
        assert!(state.ux.composer_prefill.as_ref().is_some_and(|draft| !draft.is_empty()),
            "the composer dialog must show a draft");
    }
}
