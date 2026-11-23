use std::time::Duration;

/// One full turn of a spinner.
pub const SPIN_PERIOD: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dur {
    Instant,
    Quick,
    Standard,
    Gentle,
    Slow,
}

impl Dur {
    pub const fn get(self) -> Duration {
        Duration::from_millis(match self {
            Self::Instant => 0,
            Self::Quick => 120,
            Self::Standard => 220,
            Self::Gentle => 360,
            Self::Slow => 600,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

impl Spring {
    pub const SNAPPY: Self = Self {
        stiffness: 900.0,
        damping: 60.0,
        mass: 1.0,
    };
    pub const GENTLE: Self = Self {
        stiffness: 625.0,
        damping: 50.0,
        mass: 1.0,
    };
    pub const SOFT: Self = Self {
        stiffness: 400.0,
        damping: 40.0,
        mass: 1.0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Out,
    In,
    InOut,
    Smooth,
}

impl Ease {
    pub fn at(self, x: f32) -> f32 {
        match self {
            Self::Out => super::ease_out(x),
            Self::In => super::ease_in(x),
            Self::InOut => super::ease_in_out(x),
            Self::Smooth => super::smooth(x),
        }
    }
}

/// How much longer a toggle's knob grows at the middle of its travel, as a share of its width.
pub const KNOB_STRETCH: f32 = 0.45;
/// How far a sent arrow climbs before it is gone, in pixels.
pub const FLIGHT_RISE: f32 = 14.0;
/// How far a sent arrow drifts sideways as it climbs, in pixels.
pub const FLIGHT_RUN: f32 = 4.0;
/// The share of a flight spent leaving; the rest brings a fresh arrow back to rest.
pub const FLIGHT_LEAVE: f32 = 0.55;
/// The widest swing of an arriving notice's mark, in degrees.
pub const SWING_DEGREES: f32 = 14.0;
/// How many back-and-forth swings an arriving notice's mark makes as it comes to rest.
pub const SWING_TURNS: f32 = 2.0;
/// The share of a tick spent drawing its short leg.
pub const TICK_SHORT_LEG: f32 = 0.38;
/// How far a changed digit starts below its line, as a share of the line height.
pub const DIGIT_DROP: f32 = 0.6;
