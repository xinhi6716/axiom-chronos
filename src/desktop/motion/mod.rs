//! Motion for the whole app: the easing curves, the named durations, values that glide to a new
//! figure, things that appear and leave, and the driver that asks for frames.
//!
//! Every animation reads its time from here and asks for its next frame through a [`Driver`], so
//! three rules hold everywhere: a frame is requested only while something is still moving, a
//! settled screen asks for nothing and so uses no CPU, and `reduce_motion` shows every animation's
//! end state at once.
use gpui_kit::component::{Icon, IconName, Sizable as _, Size};
pub use gpui_kit::ease_in_out;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::hash::Hash;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(test)]
mod accept;
mod moments;
mod spring;
mod tokens;
mod drawn;
pub mod trail;
pub mod writes;
pub use moments::{swing, wheels, Beat, Count, FlightPose, Knob, KnobPose, Slide, Tick};
pub use spring::SpringValue;
pub use tokens::{Dur, Ease, Spring, TICK_SHORT_LEG, ASSEMBLY_HANDOVER, ASSEMBLY_MAX, ASSEMBLY_MIN, ASSEMBLY_REGISTER, ASSEMBLY_STEP, TRAIL_MAX, TRAIL_REST};
pub use drawn::{drew, Drawn};
pub use trail::Trail;
pub use writes::Writes;
use tokens::SPIN_PERIOD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameAsk {
    Next,
    Idle,
}

pub fn frame_ask(moving: bool, window_visible: bool, view_visible: bool) -> FrameAsk {
    if moving && window_visible && view_visible {
        FrameAsk::Next
    } else {
        FrameAsk::Idle
    }
}

/// Named durations. Everything in ordinary use stays at or under 300 ms; only the launch, a
/// ceremony that plays once, is longer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// A dialog, overlay or toast leaving: out of the way fast.
    Close,
    /// Hover and selection glows fading in or out.
    Glow,
    /// A row arriving in a list.
    Row,
    /// A screen switch: the crossfade and its drift.
    Screen,
    /// A value, a count or a state colour moving to its new figure.
    Change,
    /// A dialog or the command palette opening, with its soft spring.
    Open,
    /// The launch ritual.
    Launch,
    /// A toggle's knob crossing its track.
    Toggle,
    /// A tab or segment indicator sliding to the new choice.
    Slide,
    /// A counter rolling to its new figure.
    Count,
    /// A checklist mark drawing itself.
    Tick,
    /// A sent message's arrow leaving and a fresh one settling back.
    Flight,
    /// An arriving notice's mark swinging to rest.
    Swing,
    /// A progress bar or ring flowing to its new share.
    Flow,
}

impl Pace {
    #[cfg(test)]
    pub const ALL: [Pace; 14] = [
        Pace::Close,
        Pace::Glow,
        Pace::Row,
        Pace::Screen,
        Pace::Change,
        Pace::Open,
        Pace::Launch,
        Pace::Toggle,
        Pace::Slide,
        Pace::Count,
        Pace::Tick,
        Pace::Flight,
        Pace::Swing,
        Pace::Flow,
    ];

    /// The micro-interactions; each finishes inside its token.
    #[cfg(test)]
    pub const MOMENTS: [Pace; 7] = [
        Pace::Toggle,
        Pace::Slide,
        Pace::Count,
        Pace::Tick,
        Pace::Flight,
        Pace::Swing,
        Pace::Flow,
    ];

    pub const fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Pace::Close => 120,
            Pace::Glow => 160,
            Pace::Row => 220,
            Pace::Screen => 240,
            Pace::Change => 260,
            Pace::Open => 300,
            Pace::Launch => 2400,
            Pace::Toggle | Pace::Slide | Pace::Tick => 220,
            Pace::Count | Pace::Flight | Pace::Swing | Pace::Flow => 300,
        })
    }

    pub const fn token(self) -> Dur {
        match self {
            Pace::Close | Pace::Glow => Dur::Quick,
            Pace::Row | Pace::Screen | Pace::Change => Dur::Standard,
            Pace::Open => Dur::Gentle,
            Pace::Launch => Dur::Slow,
            Pace::Toggle | Pace::Slide | Pace::Tick => Dur::Standard,
            Pace::Count | Pace::Flight | Pace::Swing | Pace::Flow => Dur::Gentle,
        }
    }

    pub fn seconds(self) -> f32 {
        self.duration().as_secs_f32()
    }
}

/// The part of `[from, to]` that `s` has covered, 0 before it and 1 after it.
pub fn seg(s: f32, from: f32, to: f32) -> f32 {
    if to <= from {
        return if s >= to { 1.0 } else { 0.0 };
    }
    ((s - from) / (to - from)).clamp(0.0, 1.0)
}

pub fn lerp(a: f32, b: f32, x: f32) -> f32 {
    a + (b - a) * x
}

/// Blends two colours through RGB, so a blend never swings through an unrelated hue.
pub fn mix(a: Hsla, b: Hsla, x: f32) -> Hsla {
    if x.is_nan() || x <= 0.0 {
        return a;
    }
    if x >= 1.0 {
        return b;
    }
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    Rgba {
        r: lerp(a.r, b.r, x),
        g: lerp(a.g, b.g, x),
        b: lerp(a.b, b.b, x),
        a: lerp(a.a, b.a, x),
    }
    .into()
}

/// The gentle ease-out everything uses by default: quick to answer, slow to arrive.
pub fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

/// Accelerating away: for things that leave.
pub fn ease_in(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x
}

/// Slow at both ends.
pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A soft spring: starts as briskly as the ease-out, passes its rest by about two percent, and
/// settles back exactly at 1. It never bounces.
pub fn spring(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3) * (PI * x).cos()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    EaseOut,
    Smooth,
    Spring,
}

impl Curve {
    pub fn at(self, x: f32) -> f32 {
        match self {
            Curve::EaseOut => ease_out(x),
            Curve::Smooth => smooth(x),
            Curve::Spring => spring(x),
        }
    }
}

/// How every dialog enters and leaves: a short fade with a little travel, over [`Pace::Close`],
/// which `theme::apply` sets as the kit's dialog duration. Its content then settles with the
/// spring, through [`settle_in`].
pub const DIALOG_ENTRANCE: gpui_kit::component::dialog::DialogEntrance =
    gpui_kit::component::dialog::DialogEntrance::FadeSlide;

/// How far a dialog's content rises as it settles.
const SETTLE_RISE: f32 = 10.0;
/// The opacity a dialog's content starts from as it settles.
const SETTLE_FADE_FROM: f32 = 0.3;

/// Content that settles into place with the soft spring as its dialog opens. gpui's animation
/// element drives it: it asks for frames only until it lands, and under reduce motion (which the
/// app keeps in step with its own setting) it is simply there.
pub fn settle_in(id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div().relative().child(content).with_animation(
        id,
        Animation::new(Pace::Open.duration()).with_easing(|x| Curve::Spring.at(x)),
        |el, k| {
            let rise = SETTLE_RISE * (1.0 - k);
            let alpha = lerp(SETTLE_FADE_FROM, 1.0, k).min(1.0);
            el.top(px(rise)).opacity(alpha)
        },
    )
}

/// The motion clock. Demo scenes freeze it, so one moment of an animation can be captured; a
/// frozen clock never asks for frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    frozen: Option<Instant>,
}

impl Global for Clock {}

pub fn now(cx: &App) -> Instant {
    cx.try_global::<Clock>()
        .and_then(|clock| clock.frozen)
        .unwrap_or_else(Instant::now)
}

/// Whether a state change should land at once: under reduce motion, or on a frozen demo clock,
/// where a started animation could never finish and a capture must show the end state.
pub fn lands_at_once(cx: &App) -> bool {
    cx.reduce_motion() || is_frozen(cx)
}

pub fn is_frozen(cx: &App) -> bool {
    cx.try_global::<Clock>()
        .is_some_and(|clock| clock.frozen.is_some())
}

pub(super) fn capture_motion_reduced(reduced: bool, scene: Option<&str>, frozen: bool) -> bool {
    reduced || (frozen && scene == Some("capture"))
}

/// Demo only: holds every animation at `at`.
pub fn freeze(at: Instant, cx: &mut App) {
    cx.set_global(Clock { frozen: Some(at) });
    cx.refresh_windows();
}

/// Anything that moves for a while and then rests.
pub trait Settling {
    fn settled(&self, now: Instant, reduce: bool) -> bool;
}

fn progress(since: Instant, pace: Pace, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32() / pace.seconds()
}

// Offset the selected curve with a Hermite basis. It preserves the incoming velocity
// at retargeting while both the offset and its slope vanish at the destination.
fn curve_slope(curve: Curve, p: f32) -> f32 {
    match curve {
        Curve::EaseOut => 3.0 * (1.0 - p).powi(2),
        Curve::Smooth => 6.0 * p * (1.0 - p),
        Curve::Spring => {
            3.0 * (1.0 - p).powi(2) * (PI * p).cos() + PI * (1.0 - p).powi(3) * (PI * p).sin()
        }
    }
}

fn sample(from: f32, to: f32, velocity: f32, duration: f32, p: f32, curve: Curve) -> (f32, f32) {
    if p >= 1.0 {
        return (to, 0.0);
    }
    let p = p.max(0.0);
    let delta = to - from;
    let offset = velocity * duration - delta * curve_slope(curve, 0.0);
    let n = if curve == Curve::Spring { 5 } else { 2 };
    let basis = p * (1.0 - p).powi(n);
    let slope = (1.0 - p).powi(n - 1) * (1.0 - (n + 1) as f32 * p);
    (
        from + delta * curve.at(p) + offset * basis,
        (delta * curve_slope(curve, p) + offset * slope) / duration,
    )
}

/// A figure that glides to each new value instead of jumping: a bar's width, a count, a blend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Option<Instant>,
    pace: Pace,
    curve: Curve,
    velocity: f32,
}

impl Tween {
    /// At rest on `value`; the first [`Tween::set`] to another value starts it moving.
    pub fn rest(value: f32, pace: Pace, curve: Curve) -> Self {
        Self {
            from: value,
            to: value,
            start: None,
            pace,
            curve,
            velocity: 0.0,
        }
    }

    /// How far through its move it is, 0..1; 1 at rest.
    pub fn progress(&self, now: Instant, reduce: bool) -> f32 {
        match self.start {
            Some(start) if !reduce => progress(start, self.pace, now).min(1.0),
            _ => 1.0,
        }
    }

    pub fn value(&self, now: Instant, reduce: bool) -> f32 {
        if reduce {
            return self.to;
        }
        self.sample(now).0
    }

    fn sample(&self, now: Instant) -> (f32, f32) {
        sample(
            self.from,
            self.to,
            self.velocity,
            self.pace.seconds(),
            self.progress(now, false),
            self.curve,
        )
    }

    /// Retargets without discontinuity in position or velocity.
    pub fn set(&mut self, to: f32, now: Instant, reduce: bool) {
        if reduce {
            *self = Self::rest(to, self.pace, self.curve);
            return;
        }
        if to == self.to {
            return;
        }
        let (value, velocity) = self.sample(now);
        self.from = value;
        self.velocity = velocity;
        self.to = to;
        self.start = Some(now);
    }

    /// Jumps to `value` with no motion, as when the subject itself changes.
    pub fn jump(&mut self, value: f32) {
        *self = Self::rest(value, self.pace, self.curve);
    }
}

impl Settling for Tween {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.progress(now, reduce) >= 1.0
    }
}

/// Independent glow tweens keyed by the items they illuminate.
pub struct Glows<K: Eq + Hash + Clone> {
    tweens: HashMap<K, Tween>,
    pace: Pace,
}

impl<K: Eq + Hash + Clone> Glows<K> {
    pub fn new(pace: Pace) -> Self {
        Self {
            tweens: HashMap::new(),
            pace,
        }
    }

    pub fn set(&mut self, key: &K, target: f32, now: Instant, reduce: bool) {
        self.tweens
            .entry(key.clone())
            .or_insert_with(|| Tween::rest(0.0, self.pace, Curve::EaseOut))
            .set(target, now, reduce);
    }

    pub fn value(&self, key: &K, driver: &mut Driver) -> f32 {
        self.tweens
            .get(key)
            .map_or(0.0, |tween| driver.value(tween))
    }

    pub fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        self.tweens.retain(|key, _| keep(key));
    }
}

/// Something that appears and leaves, such as an overlay: it opens with the soft spring over
/// [`Pace::Open`] and closes quickly over [`Pace::Close`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Presence {
    shown: bool,
    since: Option<Instant>,
    from: f32,
    velocity: f32,
}

impl Presence {
    pub fn show(&mut self, now: Instant) {
        self.retarget(true, now);
    }

    pub fn hide(&mut self, now: Instant) {
        self.retarget(false, now);
    }

    fn retarget(&mut self, shown: bool, now: Instant) {
        if self.shown == shown {
            return;
        }
        let (value, velocity) = self.sample(now);
        self.shown = shown;
        self.from = value;
        self.velocity = velocity;
        self.since = Some(now);
    }

    fn pace(&self) -> Pace {
        if self.shown {
            Pace::Open
        } else {
            Pace::Close
        }
    }

    fn sample(&self, now: Instant) -> (f32, f32) {
        let end = if self.shown { 1.0 } else { 0.0 };
        let Some(since) = self.since else {
            return (end, 0.0);
        };
        let p = progress(since, self.pace(), now);
        if self.shown {
            sample(
                self.from,
                end,
                self.velocity,
                self.pace().seconds(),
                p,
                Curve::Spring,
            )
        } else {
            // The original closing curve is x².
            if p >= 1.0 {
                return (end, 0.0);
            }
            let p = p.max(0.0);
            let offset = self.velocity * self.pace().seconds();
            let delta = end - self.from;
            (
                self.from + delta * ease_in(p) + offset * p * (1.0 - p).powi(2),
                (2.0 * delta * p + offset * (1.0 - p) * (1.0 - 3.0 * p)) / self.pace().seconds(),
            )
        }
    }

    /// 0 gone, 1 fully present; opening may briefly overshoot.
    pub fn level(&self, now: Instant, reduce: bool) -> f32 {
        if reduce {
            if self.shown {
                1.0
            } else {
                0.0
            }
        } else {
            self.sample(now).0
        }
    }

    pub fn visible(&self, now: Instant, reduce: bool) -> bool {
        self.shown || !self.settled(now, reduce)
    }
}

impl Settling for Presence {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        reduce
            || self
                .since
                .is_none_or(|since| progress(since, self.pace(), now) >= 1.0)
    }
}

/// Asks for frames for one view. A render makes one, reads every moving value through it, and
/// ends with [`Driver::finish`], which requests the next frame only if something is still moving.
/// So an animation that settles stops costing anything on the very next frame.
#[derive(Clone, Copy, Debug)]
pub struct Driver {
    now: Instant,
    reduce: bool,
    held: bool,
    moving: bool,
    view_visible: bool,
}

impl Driver {
    pub fn new(reduce: bool, cx: &App) -> Self {
        Self {
            now: now(cx),
            reduce,
            held: is_frozen(cx),
            moving: false,
            view_visible: true,
        }
    }

    /// A driver at a given moment, for tests.
    #[cfg(test)]
    pub fn at(now: Instant, reduce: bool) -> Self {
        Self {
            now,
            reduce,
            held: false,
            moving: false,
            view_visible: true,
        }
    }

    pub fn capped(self) -> Self {
        self
    }

    pub fn view_visible(&mut self, on: bool) {
        self.view_visible = on;
    }

    pub fn ask(&self, window_visible: bool) -> FrameAsk {
        frame_ask(
            self.moving && !self.reduce && !self.held,
            window_visible,
            self.view_visible,
        )
    }

    pub fn now(&self) -> Instant {
        self.now
    }

    pub fn reduce(&self) -> bool {
        self.reduce
    }

    pub fn track(&mut self, item: &impl Settling) {
        if !item.settled(self.now, self.reduce) {
            self.moving = true;
        }
    }

    pub fn value(&mut self, tween: &Tween) -> f32 {
        self.track(tween);
        tween.value(self.now, self.reduce)
    }

    pub fn level(&mut self, presence: &Presence) -> f32 {
        self.track(presence);
        presence.level(self.now, self.reduce)
    }

    /// For motion that lasts as long as its subject, such as running work breathing. The caller
    /// says whether it is moving; under `reduce_motion` it never is.
    pub fn keep(&mut self, moving: bool) {
        if moving && !self.reduce {
            self.moving = true;
        }
    }

    /// Whether the view needs another frame. Never while settled, and never on a frozen clock.
    pub fn wants_frame(&self) -> bool {
        self.ask(true) == FrameAsk::Next
    }

    pub fn finish(self, window: &mut Window) -> bool {
        let wants_frame = self.ask(window.is_visible()) == FrameAsk::Next;
        if wants_frame {
            window.request_animation_frame();
        }
        wants_frame
    }
}

static SPIN_EPOCH: OnceLock<Instant> = OnceLock::new();

pub fn spin_phase(elapsed: Duration) -> f32 {
    let phase =
        (elapsed.as_nanos() % SPIN_PERIOD.as_nanos()) as f64 / SPIN_PERIOD.as_nanos() as f64;
    (phase as f32).min(f32::from_bits(1.0f32.to_bits() - 1))
}

#[derive(IntoElement)]
pub struct Spin {
    icon: IconName,
    size: Option<Pixels>,
    color: Option<Hsla>,
}

impl Spin {
    pub fn new(icon: IconName) -> Self {
        Self {
            icon,
            size: None,
            color: None,
        }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for Spin {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = now(cx);
        let reduced = cx.reduce_motion()
            || cx
                .try_global::<super::settings::Store>()
                .is_some_and(|store| store.settings.reduce_motion == Some(true));
        let phase = if reduced || is_frozen(cx) {
            0.0
        } else {
            let epoch = *SPIN_EPOCH.get_or_init(|| now);
            let phase = spin_phase(now.saturating_duration_since(epoch));
            if frame_ask(true, window.is_visible(), true) == FrameAsk::Next {
                window.request_animation_frame();
            }
            phase
        };
        let icon = Icon::new(self.icon)
            .with_size(self.size.map(Size::from).unwrap_or(Size::Medium))
            .when_some(self.color, |icon, color| icon.text_color(color))
            .transform(Transformation::rotate(percentage(ease_in_out(phase))));
        div().child(icon)
    }
}

/// Redraws the whole window when it is activated or becomes visible, so paused animation resumes.
pub fn watch_window<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> [Subscription; 2] {
    [
        cx.observe_window_activation(window, |_, window, _| window.refresh()),
        window.observe_window_visibility(|_, window, _| window.refresh()),
    ]
}

#[cfg(test)]
mod tests;
