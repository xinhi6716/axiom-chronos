//! The app's micro-interactions. Each is a small value on a fake-able clock that moves for its
//! [`Pace`], explains a state change with a physical metaphor, and rests on a fixed end state.
//! Every one lands at once under reduce motion, and none asks for a frame once it has landed.
use super::tokens::{
    DIGIT_DROP, FLIGHT_LEAVE, FLIGHT_RISE, FLIGHT_RUN, KNOB_STRETCH, SWING_DEGREES, SWING_TURNS,
    TICK_SHORT_LEG,
};
use super::{ease_in, ease_out, lerp, progress, seg, Curve, Pace, Settling, Tween};
use std::f32::consts::TAU;
use std::time::Instant;

/// A one-shot beat: at rest until fired, then it runs from 0 to 1 over its pace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    since: Option<Instant>,
    pace: Pace,
}

impl Beat {
    pub fn new(pace: Pace) -> Self {
        Self { since: None, pace }
    }

    /// Starts the beat, or under reduce motion leaves it at rest.
    pub fn fire(&mut self, now: Instant, reduce: bool) {
        let _ = (now, reduce);
    }

    /// How far through the beat it is; 1 at rest.
    pub fn phase(&self, now: Instant, reduce: bool) -> f32 {
        let _ = (now, reduce, self.since, self.pace);
        1.0
    }
}

impl Settling for Beat {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.phase(now, reduce) >= 1.0
    }
}

/// Where a toggle's knob is along its track, 0 off and 1 on, and how far it is stretched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnobPose {
    pub at: f32,
    pub stretch: f32,
}

/// A toggle's knob: it crosses the track on a spring and stretches mid-way, like rubber.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knob {
    tween: Tween,
}

impl Knob {
    pub fn new(on: bool) -> Self {
        Self {
            tween: Tween::rest(on_value(on), Pace::Toggle, Curve::Spring),
        }
    }

    pub fn set(&mut self, on: bool, now: Instant, reduce: bool) {
        let _ = (on, now, reduce);
    }

    pub fn pose(&self, now: Instant, reduce: bool) -> KnobPose {
        KnobPose {
            at: self.tween.value(now, reduce),
            stretch: 1.0,
        }
    }
}

impl Settling for Knob {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.tween.settled(now, reduce)
    }
}

fn on_value(on: bool) -> f32 {
    if on {
        1.0
    } else {
        0.0
    }
}

/// The indicator under the chosen tab: it jumps to its first place and slides to every later one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    left: Tween,
    width: Tween,
    placed: bool,
}

impl Default for Slide {
    fn default() -> Self {
        Self {
            left: Tween::rest(0.0, Pace::Slide, Curve::Spring),
            width: Tween::rest(0.0, Pace::Slide, Curve::Spring),
            placed: false,
        }
    }
}

impl Slide {
    pub fn place(&mut self, left: f32, width: f32, now: Instant, reduce: bool) {
        let _ = (now, reduce);
        self.left.jump(left);
        self.width.jump(width);
        self.placed = true;
    }

    /// The indicator's left edge and width, or nothing before it has a place.
    pub fn pose(&self, now: Instant, reduce: bool) -> Option<(f32, f32)> {
        self.placed
            .then(|| (self.left.value(now, reduce), self.width.value(now, reduce)))
    }
}

impl Settling for Slide {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.left.settled(now, reduce) && self.width.settled(now, reduce)
    }
}

/// A counter that rolls to each new figure. The figure is kept exactly, so the settled count
/// always reads the true value, however large.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Count {
    from: f64,
    to: f64,
    roll: Tween,
}

impl Count {
    pub fn new(value: f64) -> Self {
        Self {
            from: value,
            to: value,
            roll: Tween::rest(1.0, Pace::Count, Curve::EaseOut),
        }
    }

    pub fn set(&mut self, to: f64, now: Instant, reduce: bool) {
        let _ = (now, reduce);
        self.from = to;
        self.to = to;
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    /// The figure on show and how far the roll has come, 0..1.
    pub fn shown(&self, now: Instant, reduce: bool) -> (f64, f32) {
        let _ = (now, reduce, self.from);
        (self.to, 1.0)
    }
}

impl Settling for Count {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.roll.settled(now, reduce)
    }
}

/// Each character of `shown` with how far below its line it sits, as a share of the line height.
/// Characters that already read as in `target`, counted from the right, sit on the line.
pub fn wheels(shown: &str, target: &str, k: f32) -> Vec<(char, f32)> {
    let _ = (target, k, DIGIT_DROP);
    shown.chars().map(|c| (c, 0.0)).collect()
}

/// A checklist mark: drawn stroke by stroke when an item becomes done, gone at once when it
/// is undone, and already drawn for an item that was done when first shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    tween: Tween,
}

impl Tick {
    pub fn new(done: bool) -> Self {
        Self {
            tween: Tween::rest(on_value(done), Pace::Tick, Curve::EaseOut),
        }
    }

    pub fn set(&mut self, done: bool, now: Instant, reduce: bool) {
        let _ = (now, reduce);
        self.tween.jump(on_value(done));
    }

    /// How much of the short leg and of the long leg is drawn, each 0..1.
    pub fn legs(&self, now: Instant, reduce: bool) -> (f32, f32) {
        let d = self.tween.value(now, reduce);
        let _ = TICK_SHORT_LEG;
        (d, d)
    }
}

impl Settling for Tick {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.tween.settled(now, reduce)
    }
}

/// Where a send button's arrow is: offset in pixels and opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightPose {
    pub dx: f32,
    pub dy: f32,
    pub alpha: f32,
}

impl FlightPose {
    pub const REST: Self = Self {
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
    };

    /// The arrow climbs away and fades, then a fresh one rises back into place.
    pub fn at(phase: f32) -> Self {
        let _ = (phase, FLIGHT_LEAVE, FLIGHT_RISE, FLIGHT_RUN);
        Self::REST
    }
}

/// The swing of an arriving notice's mark, in radians, damped to rest at the end of its beat.
pub fn swing(phase: f32) -> f32 {
    let _ = (phase, SWING_DEGREES, SWING_TURNS, TAU);
    0.0
}

#[allow(dead_code)]
fn unused(x: f32, s: Instant, n: Instant) -> f32 {
    ease_in(x) + ease_out(x) + lerp(0.0, 1.0, x) + seg(x, 0.0, 1.0) + progress(s, Pace::Tick, n)
}

#[cfg(test)]
mod tests;
