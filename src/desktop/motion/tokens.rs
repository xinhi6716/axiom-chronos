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

/// The wish launch: the shortest and longest it may play, and the time each module adds.
pub const ASSEMBLY_MIN: Duration = Duration::from_millis(3000);
pub const ASSEMBLY_MAX: Duration = Duration::from_millis(5000);
pub const ASSEMBLY_STEP: Duration = Duration::from_millis(260);
/// The share of the launch spent registering modules; the rest settles and hands over.
pub const ASSEMBLY_REGISTER: f32 = 0.62;
/// The share at the end over which the launch fades into the live Run view.
pub const ASSEMBLY_HANDOVER: f32 = 0.16;

/// A traversal through a graph: the time each edge of the path takes to glow, and the most a
/// whole path may take however long it is.
pub const TRAIL_STEP: Duration = Duration::from_millis(140);
pub const TRAIL_MAX: Duration = Duration::from_millis(900);
/// How brightly a traversed path stays lit once the traversal has passed.
pub const TRAIL_REST: f32 = 0.55;
