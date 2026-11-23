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
        self.since = (!reduce).then_some(now);
    }

    /// How far through the beat it is; 1 at rest.
    pub fn phase(&self, now: Instant, reduce: bool) -> f32 {
        match self.since {
            Some(since) if !reduce => progress(since, self.pace, now).clamp(0.0, 1.0),
            _ => 1.0,
        }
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
        self.tween.set(on_value(on), now, reduce);
    }

    pub fn pose(&self, now: Instant, reduce: bool) -> KnobPose {
        let p = self.tween.progress(now, reduce);
        KnobPose {
            at: self.tween.value(now, reduce),
            stretch: 1.0 + KNOB_STRETCH * 4.0 * p * (1.0 - p),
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
        if self.placed {
            self.left.set(left, now, reduce);
            self.width.set(width, now, reduce);
        } else {
            self.left.jump(left);
            self.width.jump(width);
            self.placed = true;
        }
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
        if to == self.to && !reduce {
            return;
        }
        self.from = self.shown(now, reduce).0;
        self.to = to;
        self.roll = Tween::rest(0.0, Pace::Count, Curve::EaseOut);
        self.roll.set(1.0, now, reduce);
        if reduce {
            self.from = to;
        }
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    /// The figure on show and how far the roll has come, 0..1.
    pub fn shown(&self, now: Instant, reduce: bool) -> (f64, f32) {
        let k = self.roll.value(now, reduce);
        if self.roll.settled(now, reduce) || k >= 1.0 {
            return (self.to, 1.0);
        }
        (self.from + (self.to - self.from) * f64::from(k), k)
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
    let drop = DIGIT_DROP * (1.0 - k.clamp(0.0, 1.0));
    let shown: Vec<char> = shown.chars().collect();
    let target: Vec<char> = target.chars().collect();
    let same_length = shown.len() == target.len();
    shown
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let from_right = shown.len() - 1 - i;
            let settled = same_length
                && target
                    .len()
                    .checked_sub(1 + from_right)
                    .is_some_and(|j| target[j] == c);
            (c, if settled { 0.0 } else { drop })
        })
        .collect()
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
        if done {
            self.tween.set(1.0, now, reduce);
        } else {
            self.tween.jump(0.0);
        }
    }

    /// How much of the short leg and of the long leg is drawn, each 0..1.
    pub fn legs(&self, now: Instant, reduce: bool) -> (f32, f32) {
        let d = self.tween.value(now, reduce).clamp(0.0, 1.0);
        (seg(d, 0.0, TICK_SHORT_LEG), seg(d, TICK_SHORT_LEG, 1.0))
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
        let phase = if phase.is_nan() { 1.0 } else { phase.clamp(0.0, 1.0) };
        if phase >= 1.0 {
            return Self::REST;
        }
        if phase < FLIGHT_LEAVE {
            let q = ease_in(seg(phase, 0.0, FLIGHT_LEAVE));
            return Self {
                dx: FLIGHT_RUN * q,
                dy: -FLIGHT_RISE * q,
                alpha: 1.0 - q,
            };
        }
        let q = ease_out(seg(phase, FLIGHT_LEAVE, 1.0));
        Self {
            dx: 0.0,
            dy: lerp(FLIGHT_RISE * 0.5, 0.0, q),
            alpha: q,
        }
    }
}

/// The swing of an arriving notice's mark, in radians, damped to rest at the end of its beat.
pub fn swing(phase: f32) -> f32 {
    if phase.is_nan() || phase <= 0.0 || phase >= 1.0 {
        return 0.0;
    }
    SWING_DEGREES.to_radians() * (1.0 - phase).powi(2) * (TAU * SWING_TURNS * phase).sin()
}

#[cfg(test)]
mod tests;
