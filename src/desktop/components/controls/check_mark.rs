//! A checklist's done mark. When an item becomes done a ring appears and its check draws itself
//! from left to right; once drawn, the item's own done mark takes its place. Until the item is
//! done, the item's own mark is shown.
use crate::desktop::components::tokens::{TICK_GLYPH, TICK_STROKE};
use crate::desktop::motion::{self, lerp, Driver, Tick, TICK_SHORT_LEG};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::{
    div, px, relative, AnyElement, App, ElementId, Hsla, IntoElement, ParentElement, RenderOnce,
    Styled, Window,
};

/// How much of the check is revealed, 0..1, from how far its two legs are drawn.
/// The short leg ends at the check's corner, which sits at the short leg's share of its width.
pub(super) fn wipe(legs: (f32, f32)) -> f32 {
    let (short, long) = (legs.0.clamp(0., 1.), legs.1.clamp(0., 1.));
    if long > 0. {
        lerp(TICK_SHORT_LEG, 1., long)
    } else {
        lerp(0., TICK_SHORT_LEG, short)
    }
}

#[derive(IntoElement)]
pub struct CheckMark {
    id: ElementId,
    done: bool,
    size: f32,
    color: Hsla,
    shown: AnyElement,
}

impl CheckMark {
    /// `shown` is the item's own mark, drawn whenever the check is not mid-way through drawing.
    pub fn new(id: impl Into<ElementId>, done: bool, size: f32, color: Hsla, shown: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            done,
            size,
            color,
            shown: shown.into_any_element(),
        }
    }
}

impl RenderOnce for CheckMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let done = self.done;
        let tick = window.use_keyed_state(self.id, cx, |_, _| Tick::new(done));
        let now = motion::now(cx);
        let at_once = motion::lands_at_once(cx);
        tick.update(cx, |tick, _| tick.set(done, now, at_once));
        let mut driver = Driver::new(cx.reduce_motion(), cx);
        driver.track(tick.read(cx));
        let legs = tick.read(cx).legs(driver.now(), driver.reduce());
        driver.finish(window);
        if !done || legs == (1., 1.) {
            return self.shown;
        }
        let glyph = px(self.size * TICK_GLYPH);
        div()
            .size(px(self.size))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border(TICK_STROKE)
            .border_color(self.color)
            .child(
                div().size(glyph).child(
                    div().h_full().w(relative(wipe(legs))).overflow_hidden().child(
                        Icon::new(IconName::Check)
                            .with_size(glyph)
                            .text_color(self.color),
                    ),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::motion::{FrameAsk, Pace, Settling};
    use std::time::Instant;

    #[test]
    fn the_check_reveals_left_to_right_and_rests_whole() {
        let start = Instant::now();
        let mut tick = Tick::new(false);
        tick.set(true, start, false);
        assert_eq!(wipe(tick.legs(start, false)), 0., "nothing drawn at the start");
        let mut last = 0.;
        for i in 1..=10 {
            let w = wipe(tick.legs(start + Pace::Tick.duration().mul_f32(i as f32 / 10.), false));
            assert!(w >= last, "the check only grows: {w} after {last}");
            last = w;
        }
        let mid = wipe(tick.legs(start + Pace::Tick.duration().mul_f32(0.6), false));
        assert!(mid > 0. && mid < 1., "part way at 60%: {mid}");
        let end = start + Pace::Tick.duration();
        assert_eq!(tick.legs(end, false), (1., 1.), "fully drawn, so the item's own mark shows");
        assert_eq!(wipe((1., 1.)), 1.);
        let mut driver = Driver::at(end, false);
        driver.track(&tick);
        assert_eq!(driver.ask(true), FrameAsk::Idle);
    }

    #[test]
    fn reduce_motion_and_first_sight_show_the_done_mark() {
        let start = Instant::now();
        assert_eq!(Tick::new(true).legs(start, false), (1., 1.));
        let mut tick = Tick::new(false);
        tick.set(true, start, true);
        assert_eq!(tick.legs(start, false), (1., 1.));
        assert!(tick.settled(start, false));
    }
}
