use super::*;
use crate::desktop::model::facade::keys::{self, GlobalBinding};

pub(in crate::desktop) use keys::{in_area, keys_of, overlay_rows, Area, Global, Shortcut, SHORTCUTS};
#[cfg(test)]
pub(super) use keys::primary;

pub(in crate::desktop) fn global_bindings() -> Vec<KeyBinding> {
    keys::global_bindings()
        .into_iter()
        .map(|GlobalBinding { global, keys, context }| match global {
            Global::Palette => KeyBinding::new(keys, OpenPalette, context),
            Global::NewWish => KeyBinding::new(keys, NewWish, context),
            Global::Shortcuts => KeyBinding::new(keys, ShowShortcuts, context),
            Global::Undo => KeyBinding::new(keys, Undo, context),
            Global::ToggleFocus => KeyBinding::new(keys, ToggleFocus, context),
            Global::ToggleMini => KeyBinding::new(keys, ToggleMini, context),
            Global::ToggleDensity => KeyBinding::new(keys, ToggleDensity, context),
            Global::ContextMenu => KeyBinding::new(keys, ContextMenu, context),
        })
        .collect()
}

#[derive(IntoElement)]
struct KeyCap(&'static str);

impl RenderOnce for KeyCap {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        keys::key_cap(self.0, &cx.tokens())
    }
}

pub(in crate::desktop) fn key_cap(keys: &'static str) -> impl IntoElement {
    KeyCap(keys)
}
