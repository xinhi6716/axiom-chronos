use super::*;
// Named, because the glob above also brings in gpui's own `test` macro.
use std::prelude::v1::test;

#[test]
fn glows_do_not_restart_and_reverse_continuously() {
    let start = Instant::now();
    let pace = Pace::Glow;
    let mut glows = Glows::new(pace);
    let key = "item";
    glows.set(&key, 1.0, start, false);
    let middle = start + pace.duration() / 2;
    let mut driver = Driver::at(middle, false);
    let before = glows.value(&key, &mut driver);
    assert!(before > 0.0 && before < 1.0);
    assert!(driver.wants_frame()); // Negative control: a moving glow asks for frames.
    glows.set(&key, 1.0, middle, false);
    let later = start + pace.duration() * 3 / 4;
    let actual = glows.value(&key, &mut Driver::at(later, false));
    let mut uninterrupted = Glows::new(pace);
    uninterrupted.set(&key, 1.0, start, false);
    assert_eq!(
        actual,
        uninterrupted.value(&key, &mut Driver::at(later, false))
    );
    glows.set(&key, 0.0, middle, false);
    assert_eq!(glows.value(&key, &mut Driver::at(middle, false)), before);
    let mut end = Driver::at(middle + pace.duration(), false);
    assert_eq!(glows.value(&key, &mut end), 0.0);
    assert!(!end.wants_frame());
}

#[test]
fn glows_reduce_unknown_and_retain() {
    let now = Instant::now();
    let mut glows = Glows::new(Pace::Glow);
    let mut unknown = Driver::at(now, false);
    assert_eq!(glows.value(&"missing", &mut unknown), 0.0);
    assert!(!unknown.wants_frame());
    glows.set(&"kept", 1.0, now, true);
    glows.set(&"removed", 1.0, now, true);
    let mut reduced = Driver::at(now, true);
    assert_eq!(glows.value(&"kept", &mut reduced), 1.0);
    assert!(!reduced.wants_frame());
    // Reduced changes remain at rest even if motion is later re-enabled.
    assert_eq!(glows.value(&"kept", &mut Driver::at(now, false)), 1.0);
    glows.retain(|key| *key == "kept");
    assert_eq!(glows.value(&"removed", &mut Driver::at(now, false)), 0.0);
    assert_eq!(glows.value(&"kept", &mut Driver::at(now, false)), 1.0);
}

#[test]
fn spin_phase_wraps_every_eight_tenths_of_a_second() {
    assert_eq!(spin_phase(Duration::ZERO), 0.0);
    assert_eq!(spin_phase(Duration::from_millis(400)), 0.5);
    for ms in [800, 1600] {
        assert!(spin_phase(Duration::from_millis(ms)).abs() < 1e-6);
    }
    for nanos in (0..2_000_000_000u64).step_by(137_111) {
        assert!((0.0..1.0).contains(&spin_phase(Duration::from_nanos(nanos))));
    }
    assert!((0.0..1.0).contains(&spin_phase(SPIN_PERIOD - Duration::from_nanos(1))));
}

#[test]
fn capped_driver_still_respects_settled_and_reduced_motion() {
    let now = Instant::now();
    assert!(!Driver::at(now, false).wants_frame());
    assert!(!Driver::at(now, false).capped().wants_frame());
    let mut reduced = Driver::at(now, true).capped();
    reduced.keep(true);
    assert!(!reduced.wants_frame());
}

fn steps() -> impl Iterator<Item = f32> {
    (0..=200).map(|i| i as f32 / 200.0)
}

#[test]
fn every_curve_starts_at_rest_and_lands_exactly() {
    for curve in [Curve::EaseOut, Curve::Smooth, Curve::Spring] {
        assert!(
            curve.at(0.0).abs() < 1e-6,
            "{curve:?} at 0: {}",
            curve.at(0.0)
        );
        assert!(
            (curve.at(1.0) - 1.0).abs() < 1e-6,
            "{curve:?} at 1: {}",
            curve.at(1.0)
        );
        // Outside the range they hold their ends rather than running away.
        assert!(
            curve.at(-0.5).abs() < 1e-6 && (curve.at(1.7) - 1.0).abs() < 1e-6,
            "{curve:?}"
        );
    }
}

#[test]
fn the_ease_out_is_gentle_monotone_and_answers_quickly() {
    let mut last = 0.0;
    for x in steps() {
        let y = ease_out(x);
        assert!(y >= last - 1e-6, "ease_out falls at {x}");
        assert!(y <= 1.0 + 1e-6, "ease_out overshoots at {x}");
        last = y;
    }
    // A third of the way in, most of the distance is covered: the click feels answered.
    assert!(ease_out(1.0 / 3.0) > 0.65);
    // And the last tenth moves very little: it arrives softly.
    assert!(1.0 - ease_out(0.9) < 0.002);
}

#[test]
fn the_spring_overshoots_a_little_once_and_never_bounces() {
    let peak = steps().map(spring).fold(0.0f32, f32::max);
    assert!(
        peak > 1.005,
        "a spring with no overshoot is just an ease: {peak}"
    );
    assert!(peak < 1.04, "overshoot must stay a soft settle: {peak}");
    // One pass beyond rest, then a monotone return: no second crossing below 1.
    let values: Vec<f32> = steps().map(spring).collect();
    let first_over = values
        .iter()
        .position(|&y| y > 1.0)
        .expect("it passes rest");
    assert!(
        values[first_over..].iter().all(|&y| y >= 1.0 - 1e-6),
        "the spring bounces back below rest"
    );
    let crest = values
        .iter()
        .cloned()
        .enumerate()
        .fold((0, 0.0), |a, (i, y)| if y > a.1 { (i, y) } else { a })
        .0;
    assert!(
        values[crest..].windows(2).all(|w| w[1] <= w[0] + 1e-6),
        "after its crest it only settles"
    );
    // Before the crest it only rises.
    assert!(values[..crest].windows(2).all(|w| w[1] >= w[0] - 1e-6));
}

#[test]
fn durations_are_named_and_stay_under_300ms_except_the_launch() {
    for pace in Pace::ALL {
        let ms = pace.duration().as_millis();
        if pace == Pace::Launch {
            assert!((2000..=2500).contains(&ms), "launch {ms} ms");
        } else {
            assert!((80..=300).contains(&ms), "{pace:?} {ms} ms");
        }
    }
    assert!(
        Pace::Close.duration() < Pace::Open.duration(),
        "closing is quicker than opening"
    );
}

#[test]
fn seg_and_mix_hold_their_ends() {
    assert_eq!(seg(0.2, 0.5, 1.0), 0.0);
    assert_eq!(seg(0.75, 0.5, 1.0), 0.5);
    assert_eq!(seg(4.0, 0.5, 1.0), 1.0);
    assert_eq!(seg(1.0, 1.0, 1.0), 1.0);
    let (a, b): (Hsla, Hsla) = (rgb(0x0c1826).into(), rgb(0xdcc28a).into());
    let half = Rgba::from(mix(a, b, 0.5));
    assert!((half.r - (Rgba::from(a).r + Rgba::from(b).r) / 2.0).abs() < 1e-3);
    assert_eq!(Rgba::from(mix(a, b, 7.0)), Rgba::from(b));
}

#[test]
fn mix_returns_the_exact_endpoint_including_alpha() {
    let (mut a, mut b): (Hsla, Hsla) = (rgb(0x0c1826).into(), rgb(0xdcc28a).into());
    a.a = 0.35;
    b.a = 0.65;
    for x in [-1.0, 0.0, f32::NAN] {
        assert_eq!(mix(a, b, x), a, "x = {x}");
    }
    for x in [1.0, 2.0] {
        assert_eq!(mix(a, b, x), b, "x = {x}");
    }
}

#[test]
fn a_tween_glides_to_its_target_and_retargets_without_jumping() {
    let t0 = Instant::now();
    let mut tween = Tween::rest(2.0, Pace::Change, Curve::EaseOut);
    assert_eq!(tween.value(t0, false), 2.0);
    assert!(tween.settled(t0, false));
    tween.set(6.0, t0, false);
    assert!(!tween.settled(t0, false));
    assert_eq!(
        tween.value(t0, false),
        2.0,
        "a move starts where the value was"
    );
    let mid = t0 + Pace::Change.duration() / 2;
    let at_mid = tween.value(mid, false);
    assert!(at_mid > 2.0 && at_mid < 6.0);
    // Turning back halfway starts from the halfway value.
    tween.set(3.0, mid, false);
    assert!((tween.value(mid, false) - at_mid).abs() < 1e-5);
    let end = mid + Pace::Change.duration();
    assert_eq!(tween.value(end, false), 3.0);
    assert!(tween.settled(end, false));
    // Setting the same target again does not restart it.
    tween.set(3.0, end, false);
    assert!(tween.settled(end, false));
}

#[test]
fn reduce_motion_shows_every_end_state_at_once() {
    let t0 = Instant::now();
    let mut tween = Tween::rest(0.0, Pace::Change, Curve::Spring);
    tween.set(10.0, t0, true);
    assert_eq!(tween.value(t0, true), 10.0);
    assert!(tween.settled(t0, true));
    // A move already under way also shows its end when reduce motion is turned on.
    let mut moving = Tween::rest(0.0, Pace::Change, Curve::EaseOut);
    moving.set(4.0, t0, false);
    assert_eq!(moving.value(t0, true), 4.0);

    let mut overlay = Presence::default();
    overlay.show(t0);
    assert_eq!(overlay.level(t0, true), 1.0);
    assert!(overlay.settled(t0, true));
    overlay.hide(t0);
    assert_eq!(overlay.level(t0, true), 0.0);
    assert!(
        !overlay.visible(t0, true),
        "a closed overlay is gone at once"
    );

    let mut driver = Driver::at(t0, true);
    assert_eq!(driver.value(&moving), 4.0);
    driver.keep(true);
    assert!(!driver.wants_frame(), "nothing moves under reduce motion");
}

#[test]
fn an_overlay_opens_with_the_spring_and_closes_quickly() {
    let t0 = Instant::now();
    let mut overlay = Presence::default();
    assert_eq!(overlay.level(t0, false), 0.0);
    assert!(!overlay.visible(t0, false));
    overlay.show(t0);
    assert_eq!(overlay.level(t0, false), 0.0);
    let peak = (1..30)
        .map(|i| overlay.level(t0 + Pace::Open.duration() * i / 30, false))
        .fold(0.0f32, f32::max);
    assert!(peak > 1.0 && peak < 1.04, "opening settles softly: {peak}");
    let open = t0 + Pace::Open.duration();
    assert_eq!(overlay.level(open, false), 1.0);
    overlay.hide(open);
    assert!(
        overlay.visible(open, false),
        "it stays drawn while it leaves"
    );
    let half = overlay.level(open + Pace::Close.duration() / 2, false);
    assert!(half > 0.0 && half < 1.0);
    let gone = open + Pace::Close.duration();
    assert_eq!(overlay.level(gone, false), 0.0);
    assert!(!overlay.visible(gone, false));
}

#[test]
fn the_driver_asks_for_frames_only_until_everything_settles() {
    let t0 = Instant::now();
    let mut bar = Tween::rest(0.0, Pace::Change, Curve::EaseOut);
    let mut overlay = Presence::default();
    // At rest nothing asks for a frame: an idle screen costs no CPU.
    let mut idle = Driver::at(t0, false);
    idle.value(&bar);
    idle.level(&overlay);
    assert!(!idle.wants_frame());

    bar.set(1.0, t0, false);
    overlay.show(t0);
    let mut frames = 0;
    let mut at = t0;
    loop {
        let mut driver = Driver::at(at, false);
        driver.value(&bar);
        driver.level(&overlay);
        if !driver.wants_frame() {
            break;
        }
        frames += 1;
        assert!(frames < 100, "the driver never stopped asking for frames");
        at += Duration::from_millis(16);
    }
    // About 300 ms at 60 frames a second, and then it stops by itself.
    assert!((17..=21).contains(&frames), "{frames} frames");
    for later in [Duration::from_secs(1), Duration::from_secs(600)] {
        let mut driver = Driver::at(t0 + later, false);
        driver.value(&bar);
        driver.level(&overlay);
        assert!(!driver.wants_frame(), "still asking {later:?} later");
    }
}

#[test]
fn continuous_motion_keeps_the_driver_going_only_while_it_lasts() {
    let t0 = Instant::now();
    let mut driver = Driver::at(t0, false);
    driver.keep(false);
    assert!(!driver.wants_frame());
    driver.keep(true);
    assert!(driver.wants_frame());
}
