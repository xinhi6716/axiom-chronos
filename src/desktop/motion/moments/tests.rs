use super::*;
use crate::desktop::motion::{Driver, FrameAsk};
use std::time::Duration;

fn at(start: Instant, pace: Pace, share: f32) -> Instant {
    start + pace.duration().mul_f32(share)
}

fn asks(item: &impl Settling, now: Instant, reduce: bool) -> FrameAsk {
    let mut driver = Driver::at(now, reduce);
    driver.track(item);
    driver.ask(true)
}

#[test]
fn every_moment_finishes_inside_its_token() {
    for pace in Pace::MOMENTS {
        assert!(
            pace.duration() <= pace.token().get(),
            "{pace:?} runs {:?}, over its token {:?}",
            pace.duration(),
            pace.token().get()
        );
        assert!(pace.duration() > Duration::ZERO, "{pace:?} has no motion");
    }
    let start = Instant::now();
    let mut beat = Beat::new(Pace::Flight);
    beat.fire(start, false);
    let mut knob = Knob::new(false);
    knob.set(true, start, false);
    let mut slide = Slide::default();
    slide.place(0.0, 40.0, start, false);
    slide.place(120.0, 64.0, start, false);
    let mut count = Count::new(0.0);
    count.set(5_000.0, start, false);
    let mut tick = Tick::new(false);
    tick.set(true, start, false);
    let just_before = |pace: Pace| start + pace.duration() - Duration::from_millis(1);
    let end = |pace: Pace| start + pace.duration();
    assert!(!beat.settled(just_before(Pace::Flight), false), "flight still moving before its pace ends");
    assert!(!knob.settled(just_before(Pace::Toggle), false), "knob still moving before its pace ends");
    assert!(!slide.settled(just_before(Pace::Slide), false), "slide still moving before its pace ends");
    assert!(!count.settled(just_before(Pace::Count), false), "count still rolling before its pace ends");
    assert!(!tick.settled(just_before(Pace::Tick), false), "tick still drawing before its pace ends");
    assert!(beat.settled(end(Pace::Flight), false), "flight lands inside its token");
    assert!(knob.settled(end(Pace::Toggle), false), "knob lands inside its token");
    assert!(slide.settled(end(Pace::Slide), false), "slide lands inside its token");
    assert!(count.settled(end(Pace::Count), false), "count lands inside its token");
    assert!(tick.settled(end(Pace::Tick), false), "tick lands inside its token");
}

#[test]
fn knob_stretches_mid_travel_and_rests_on_its_side() {
    let start = Instant::now();
    let mut knob = Knob::new(false);
    assert_eq!(knob.pose(start, false), KnobPose { at: 0.0, stretch: 1.0 });
    knob.set(true, start, false);
    let mid = knob.pose(at(start, Pace::Toggle, 0.5), false);
    assert!(mid.at > 0.2 && mid.at < 1.05, "knob is on its way: {mid:?}");
    assert!(mid.stretch > 1.0 + KNOB_STRETCH * 0.5, "knob stretches mid-way: {mid:?}");
    assert_eq!(asks(&knob, at(start, Pace::Toggle, 0.5), false), FrameAsk::Next);
    let end = start + Pace::Toggle.duration();
    assert_eq!(knob.pose(end, false), KnobPose { at: 1.0, stretch: 1.0 }, "settled on the on side");
    assert_eq!(asks(&knob, end, false), FrameAsk::Idle, "a settled knob asks for no frame");
    knob.set(false, end, false);
    let back = end + Pace::Toggle.duration();
    assert_eq!(knob.pose(back, false), KnobPose { at: 0.0, stretch: 1.0 }, "settled on the off side");
}

#[test]
fn knob_snaps_under_reduce_motion() {
    let start = Instant::now();
    let mut knob = Knob::new(false);
    knob.set(true, start, true);
    assert_eq!(knob.pose(start, false), KnobPose { at: 1.0, stretch: 1.0 }, "reduce lands the knob at once");
    assert!(knob.settled(start, false), "a reduced knob is settled even when read without reduce");
    assert_eq!(asks(&knob, start, true), FrameAsk::Idle);
}

#[test]
fn slide_jumps_first_then_glides_and_lands() {
    let start = Instant::now();
    let mut slide = Slide::default();
    assert_eq!(slide.pose(start, false), None);
    slide.place(10.0, 40.0, start, false);
    assert_eq!(slide.pose(start, false), Some((10.0, 40.0)), "the first place is taken at once");
    assert!(slide.settled(start, false));
    slide.place(110.0, 60.0, start, false);
    let (left, width) = slide.pose(at(start, Pace::Slide, 0.4), false).unwrap();
    assert!(left > 10.0 && left < 110.0, "indicator glides between tabs: {left}");
    assert!(width > 40.0 && width < 62.0, "its width follows: {width}");
    assert_eq!(asks(&slide, at(start, Pace::Slide, 0.4), false), FrameAsk::Next);
    let end = start + Pace::Slide.duration();
    assert_eq!(slide.pose(end, false), Some((110.0, 60.0)), "indicator lands under the new tab");
    assert_eq!(asks(&slide, end, false), FrameAsk::Idle);
    slide.place(0.0, 30.0, end, true);
    assert_eq!(slide.pose(end, false), Some((0.0, 30.0)), "reduce snaps the indicator");
    assert!(slide.settled(end, false));
}

#[test]
fn count_rolls_and_settles_on_the_exact_figure() {
    let start = Instant::now();
    let huge = 9_007_199_254_740.0;
    let mut count = Count::new(0.0);
    count.set(huge, start, false);
    let (mid, k) = count.shown(at(start, Pace::Count, 0.5), false);
    assert!(mid > 0.0 && mid < huge, "the figure rolls up: {mid}");
    assert!(k > 0.0 && k < 1.0, "the roll is part way: {k}");
    let end = start + Pace::Count.duration();
    assert_eq!(count.shown(end, false), (huge, 1.0), "settles on the exact figure");
    assert_eq!(asks(&count, end, false), FrameAsk::Idle);
    count.set(7.0, end, true);
    assert_eq!(count.shown(end, false), (7.0, 1.0), "reduce lands the figure at once");
    assert_eq!(count.target(), 7.0);
    let mut retarget = Count::new(0.0);
    retarget.set(100.0, start, false);
    let half = at(start, Pace::Count, 0.5);
    let before = retarget.shown(half, false).0;
    retarget.set(200.0, half, false);
    assert_eq!(retarget.shown(half, false).0, before, "a new figure rolls on from where it was");
}

#[test]
fn wheels_drop_only_the_changed_digits() {
    let rolled = wheels("1,234", "1,240", 0.5);
    let drops: Vec<f32> = rolled.iter().map(|(_, d)| *d).collect();
    assert_eq!(rolled.iter().map(|(c, _)| *c).collect::<String>(), "1,234");
    assert_eq!(&drops[..3], &[0.0, 0.0, 0.0], "unchanged leading digits stay on the line");
    assert!(drops[3] > 0.0 && drops[4] > 0.0, "changed digits ride below the line: {drops:?}");
    assert!(drops[3] <= DIGIT_DROP, "never further than the token drop");
    assert!(wheels("1,240", "1,240", 1.0).iter().all(|(_, d)| *d == 0.0), "settled: all on the line");
    assert!(wheels("99", "100", 0.0).iter().all(|(_, d)| *d == DIGIT_DROP), "a longer target moves every digit");
}

#[test]
fn tick_draws_short_leg_then_long_leg() {
    let start = Instant::now();
    assert_eq!(Tick::new(true).legs(start, false), (1.0, 1.0), "an item done when first shown is drawn");
    assert!(Tick::new(true).settled(start, false));
    let mut tick = Tick::new(false);
    tick.set(true, start, false);
    assert_eq!(tick.legs(start, false), (0.0, 0.0), "drawing starts empty");
    let (short, long) = tick.legs(at(start, Pace::Tick, 0.6), false);
    assert_eq!(short, 1.0, "the short leg finishes first");
    assert!(long > 0.0 && long < 1.0, "the long leg follows: {long}");
    assert_eq!(asks(&tick, at(start, Pace::Tick, 0.6), false), FrameAsk::Next);
    let end = start + Pace::Tick.duration();
    assert_eq!(tick.legs(end, false), (1.0, 1.0));
    assert_eq!(asks(&tick, end, false), FrameAsk::Idle);
    tick.set(false, end, false);
    assert_eq!(tick.legs(end, false), (0.0, 0.0), "undoing removes the mark at once");
    tick.set(true, end, true);
    assert_eq!(tick.legs(end, false), (1.0, 1.0), "reduce draws the mark at once");
}

#[test]
fn flight_leaves_and_a_fresh_arrow_returns_to_rest() {
    let start = Instant::now();
    let mut beat = Beat::new(Pace::Flight);
    assert_eq!(beat.phase(start, false), 1.0, "an unfired beat rests");
    beat.fire(start, false);
    assert_eq!(beat.phase(start, false), 0.0, "a fired beat starts at 0");
    assert_eq!(asks(&beat, at(start, Pace::Flight, 0.3), false), FrameAsk::Next);
    assert_eq!(FlightPose::at(0.0), FlightPose::REST, "the arrow starts at rest");
    let gone = FlightPose::at(FLIGHT_LEAVE * 0.99);
    assert!(gone.dy < -FLIGHT_RISE * 0.9, "the arrow has climbed away: {gone:?}");
    assert!(gone.dx > 0.0, "and drifted forward: {gone:?}");
    assert!(gone.alpha < 0.1, "and faded: {gone:?}");
    let back = FlightPose::at(FLIGHT_LEAVE + 0.2 * (1.0 - FLIGHT_LEAVE));
    assert!(back.dy > 0.0 && back.alpha > 0.0 && back.alpha < 1.0, "a fresh arrow rises in: {back:?}");
    let end = start + Pace::Flight.duration();
    assert_eq!(FlightPose::at(beat.phase(end, false)), FlightPose::REST, "lands at rest");
    assert_eq!(asks(&beat, end, false), FrameAsk::Idle);
    let mut reduced = Beat::new(Pace::Flight);
    reduced.fire(start, true);
    assert_eq!(reduced.phase(start, false), 1.0, "reduce never starts the flight");
}

#[test]
fn swing_is_damped_and_rests_at_zero() {
    assert_eq!(swing(0.0), 0.0);
    assert_eq!(swing(1.0), 0.0, "rests upright");
    let samples: Vec<f32> = (0..=200).map(|i| swing(i as f32 / 200.0)).collect();
    let peak = samples.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > SWING_DEGREES.to_radians() * 0.4, "it visibly swings: {peak}");
    assert!(peak <= SWING_DEGREES.to_radians(), "never past the token angle: {peak}");
    let first: f32 = samples[..100].iter().fold(0f32, |m, v| m.max(v.abs()));
    let second: f32 = samples[100..].iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(second < first, "each swing is smaller than the last");
    assert!(samples.iter().any(|v| *v < 0.0) && samples.iter().any(|v| *v > 0.0), "back and forth");
}
