use super::*;
use crate::desktop::components::{Button, DialogFrame, Tokened as _};
use crate::desktop::control::{open_control_dialog, open_interjection_dialog};
use crate::desktop::i18n::{tr, Table};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{div, App, Entity, InteractiveElement as _, ParentElement as _, Window};

const EVOLVE_NOTICE: Table = &[
    ("Auto-evolve", "自動演進"),
    ("Planned (3.1)", "預計於 3.1 推出"),
    ("Close", "關閉"),
];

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
        Opening::Dialog("evolve") => open_evolve_notice(window, cx),
        _ => return Err(unavailable(target, capture)),
    }
    Ok(())
}

fn open_evolve_notice(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        let tokens = cx.tokens();
        let notice = tr(cx, EVOLVE_NOTICE, "Planned (3.1)");
        dialog
            .title(tr(cx, EVOLVE_NOTICE, "Auto-evolve"))
            .close_button(false)
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .id("dialog.evolve.prompt")
                    .test_support()
                    .child(DialogFrame::new("evolve-notice-frame", &tokens)
                    .child(
                        div()
                            .id("evolve-planned-notice")
                            .child(notice.test_text(notice))
                            .test_support(),
                    )
                    .footer(
                        div()
                            .id("action:dialog.evolve.cancel")
                            .child(
                                Button::new(
                                    "action:dialog.evolve.confirm",
                                    tr(cx, EVOLVE_NOTICE, "Close"),
                                    &tokens,
                                )
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .test_support(),
                    )),
            )
    });
}
