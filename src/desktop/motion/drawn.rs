//! The measured animations a frame drew. A view that draws the wish launch or a write's
//! traversal names it here as it renders, and the perf log tags that frame with the names, so a
//! frame-time scenario samples exactly the frames that played the animation.
use gpui_kit::{App, Global};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub struct Drawn(BTreeSet<&'static str>);

impl Global for Drawn {}

impl Drawn {
    /// The names drawn since the last call, in name order.
    pub fn take(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.0).into_iter().collect()
    }
}

/// Notes that the frame being drawn plays the measured animation `name`.
pub fn drew(name: &'static str, cx: &mut App) {
    cx.default_global::<Drawn>().0.insert(name);
}
