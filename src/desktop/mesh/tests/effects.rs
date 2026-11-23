use super::{WIDTHS, run_of};
use crate::desktop::demo::sample_run;
use crate::desktop::mesh::animation::{CEREMONY_SECONDS, Ceremonies, Moment, Watch, animates, hourglass_turn, orbit_visibility};
use crate::desktop::mesh::geometry::Pt;
use crate::desktop::mesh::layout::{Wire, layout};
use crate::desktop::mesh::nodes::{look_between, node_look};
use crate::desktop::mesh::paint::{Lit, orbit_radii, particle_count, particle_t, wire_layers};
use crate::desktop::mesh::text::{TABLE, planning_line};
use crate::desktop::model::{Phase, Run, RunStatus, Selection, UnitState, UnitState::*};
use gpui_kit::{Hsla, Rgba, SharedString};
use std::{collections::HashMap, time::{Duration, Instant}};

fn run_as(session: &'static str, status: RunStatus, hosted: bool) -> Run {
    let mut run = run_of(&[&[Verified]]);
    run.session = session.into();
    run.status = status;
    run.hosted = hosted;
    run
}

fn no_renames() -> HashMap<SharedString, SharedString> {
    HashMap::new()
}

#[test]
fn nothing_plays_for_runs_that_were_there_when_the_app_opened() {
    let mut watch = Watch::default();
    watch.observe(&[run_as("a", RunStatus::Active, true), run_as("b", RunStatus::Done, true)], &no_renames());
    let same = [run_as("a", RunStatus::Active, true), run_as("b", RunStatus::Done, true)];
    assert!(watch.observe(&same, &no_renames()).is_empty());
}

#[test]
fn a_wish_started_here_plays_the_orbit_once_and_only_when_unfinished() {
    let mut watch = Watch::default();
    watch.observe(&[], &no_renames());
    let runs = [run_as("new", RunStatus::Active, true)];
    assert_eq!(watch.observe(&runs, &no_renames()), vec![Moment::Started("new".into())]);
    assert!(watch.observe(&runs, &no_renames()).is_empty(), "the same wish never starts twice");
    let history = [run_as("new", RunStatus::Active, true), run_as("old", RunStatus::Done, true)];
    assert!(watch.observe(&history, &no_renames()).is_empty(), "a finished run found later is history");
    let elsewhere = [run_as("new", RunStatus::Active, true), run_as("term", RunStatus::Active, false)];
    assert!(watch.observe(&elsewhere, &no_renames()).is_empty(), "a run from a terminal is not a wish started here");
}

#[test]
fn a_provisional_id_becoming_the_real_one_is_not_a_second_start() {
    let mut watch = Watch::default();
    watch.observe(&[], &no_renames());
    assert_eq!(watch.observe(&[run_as("temp", RunStatus::Active, true)], &no_renames()).len(), 1);
    let renames: HashMap<SharedString, SharedString> = [("real".into(), "temp".into())].into();
    assert!(watch.observe(&[run_as("real", RunStatus::Active, true)], &renames).is_empty());
}

#[test]
fn the_hourglass_turns_once_when_a_run_seen_unfinished_ends() {
    let mut watch = Watch::default();
    watch.observe(&[run_as("a", RunStatus::Active, true), run_as("b", RunStatus::Done, true)], &no_renames());
    let ended = [run_as("a", RunStatus::Done, true), run_as("b", RunStatus::Done, true)];
    assert_eq!(watch.observe(&ended, &no_renames()), vec![Moment::Ended("a".into())]);
    assert!(watch.observe(&ended, &no_renames()).is_empty());
    // A run first seen already finished, even after the app has been running, never turns it.
    let late = [run_as("c", RunStatus::Done, false)];
    assert!(watch.observe(&late, &no_renames()).is_empty());
}

#[test]
fn ceremonies_last_about_a_second_and_a_half_play_once_and_then_stop_asking_for_frames() {
    assert!((1.2..=2.0).contains(&CEREMONY_SECONDS));
    let session: SharedString = "a".into();
    let t0 = Instant::now();
    let at = |secs: f32| t0 + Duration::from_secs_f32(secs);
    let mut c = Ceremonies::default();
    c.observe(&[], &no_renames(), false, t0);
    c.observe(&[run_as("a", RunStatus::Active, true)], &no_renames(), false, t0);
    assert!(c.playing(&session, false, at(0.0)));
    assert_eq!(c.orbit(&session, false, at(5.0)), Some(0.0), "the clock starts when the graph is first drawn");
    assert!(c.orbit(&session, false, at(5.8)).is_some_and(|p| p > 0.4 && p < 0.6));
    assert!(c.orbit(&session, false, at(5.0 + CEREMONY_SECONDS + 0.01)).is_none());
    assert!(!c.playing(&session, false, at(9.0)), "settled: no more frames");
    assert!(c.orbit(&session, false, at(9.1)).is_none(), "it does not play again");
    c.observe(&[run_as("a", RunStatus::Done, true)], &no_renames(), false, at(10.0));
    assert!(c.turn(&session, false, at(10.8)).is_some());
    assert!(c.turn(&session, false, at(10.0 + CEREMONY_SECONDS + 0.01)).is_none());
    assert!(!c.playing(&session, false, at(13.0)));
    assert!(c.turn(&session, false, at(10.5)).is_none(), "once over it never replays");
}

#[test]
fn a_rename_hands_the_ceremonies_to_the_real_session() {
    let t0 = Instant::now();
    let at = |secs: f32| t0 + Duration::from_secs_f32(secs);
    let renames: HashMap<SharedString, SharedString> = [("real".into(), "temp".into())].into();
    let (temp, real): (SharedString, SharedString) = ("temp".into(), "real".into());
    // Renamed after the wish is created and before the graph first draws.
    let mut c = Ceremonies::default();
    c.observe(&[], &no_renames(), false, t0);
    c.observe(&[run_as("temp", RunStatus::Active, true)], &no_renames(), false, t0);
    c.observe(&[run_as("real", RunStatus::Active, true)], &renames, false, at(1.0));
    assert!(c.playing(&real, false, at(1.0)), "the orbit is waiting for the real session's graph");
    assert_eq!(c.orbit(&real, false, at(2.0)), Some(0.0));
    assert!(c.orbit(&temp, false, at(2.0)).is_none());
    // Renamed in the middle of the orbit: it carries on instead of stopping.
    let mut c = Ceremonies::default();
    c.observe(&[], &no_renames(), false, t0);
    c.observe(&[run_as("temp", RunStatus::Active, true)], &no_renames(), false, t0);
    assert_eq!(c.orbit(&temp, false, at(0.0)), Some(0.0));
    c.observe(&[run_as("real", RunStatus::Active, true)], &renames, false, at(0.5));
    assert!(c.orbit(&real, false, at(0.8)).is_some_and(|p| p > 0.0));
    // The turn at the end follows a rename too.
    let mut c = Ceremonies::default();
    c.observe(&[run_as("temp", RunStatus::Active, true)], &no_renames(), false, t0);
    c.observe(&[run_as("temp", RunStatus::Done, true)], &no_renames(), false, at(1.0));
    c.observe(&[run_as("real", RunStatus::Done, true)], &renames, false, at(1.2));
    assert!(c.turn(&real, false, at(1.5)).is_some());
}

#[test]
fn a_node_changing_state_blends_from_the_old_look_to_the_new() {
    for t in crate::desktop::theme::both() {
        let from = node_look(&t, UnitState::Running, t.surface, true);
        let to = node_look(&t, UnitState::Verified, t.surface, true);
        let start = look_between(&from, &to, 0.0);
        let end = look_between(&from, &to, 1.0);
        assert_eq!((Rgba::from(start.border), Rgba::from(start.fill)), (Rgba::from(from.border), Rgba::from(from.fill)));
        assert_eq!((Rgba::from(end.border), Rgba::from(end.fill)), (Rgba::from(to.border), Rgba::from(to.fill)));
        // The running glow fades out rather than vanishing at once.
        let half = look_between(&from, &to, 0.5).glow.expect("still glowing halfway");
        assert!(half.a > 0.0 && half.a < from.glow.unwrap().a);
        assert!(end.glow.is_none_or(|g| g.a < 1e-6));
    }
}

#[test]
fn reduce_motion_skips_both_ceremonies() {
    let session: SharedString = "a".into();
    let t0 = Instant::now();
    let mut c = Ceremonies::default();
    c.observe(&[run_as("a", RunStatus::Active, true)], &no_renames(), true, t0);
    c.observe(&[run_as("n", RunStatus::Active, true), run_as("a", RunStatus::Active, true)], &no_renames(), true, t0);
    c.observe(&[run_as("n", RunStatus::Done, true), run_as("a", RunStatus::Done, true)], &no_renames(), true, t0);
    assert!(!c.playing(&"n".into(), true, t0) && !c.playing(&session, true, t0));
    assert!(c.orbit(&"n".into(), true, t0).is_none() && c.turn(&session, true, t0).is_none());
    // And turning reduce_motion on mid-ceremony stops it at once.
    let mut c = Ceremonies::default();
    c.observe(&[run_as("a", RunStatus::Active, true)], &no_renames(), false, t0);
    c.observe(&[run_as("a", RunStatus::Done, true)], &no_renames(), false, t0);
    assert!(!c.playing(&session, true, t0));
    assert!(c.turn(&session, true, t0).is_none());
}

#[test]
fn a_ceremony_belongs_to_its_own_run() {
    let t0 = Instant::now();
    let mut c = Ceremonies::default();
    c.observe(&[run_as("a", RunStatus::Active, true)], &no_renames(), false, t0);
    c.observe(&[run_as("a", RunStatus::Done, true)], &no_renames(), false, t0);
    assert!(c.turn(&"other".into(), false, t0).is_none());
    assert!(!c.playing(&"other".into(), false, t0));
}

#[test]
fn the_turn_is_one_full_turn_and_the_fade_ends_fully_visible() {
    assert_eq!(hourglass_turn(None), 0.0);
    assert!((hourglass_turn(Some(1.0)) - std::f32::consts::TAU).abs() < 1e-5);
    assert_eq!(orbit_visibility(None), 1.0);
    assert_eq!(orbit_visibility(Some(0.0)), 0.0);
    assert!((orbit_visibility(Some(1.0)) - 1.0).abs() < 1e-6);
}

#[test]
fn nothing_animates_unless_a_unit_is_running_in_an_active_run() {
    let mut run = run_of(&[&[Running]]);
    assert!(animates(&run, false));
    assert!(!animates(&run, true));
    for status in [RunStatus::Waiting, RunStatus::Blocked, RunStatus::Done] {
        run.status = status;
        assert!(!animates(&run, false));
    }
    assert!(!animates(&run_of(&[&[Verified]]), false));
}

#[test]
fn wires_are_orbit_hairlines_that_turn_gold_only_along_running_work() {
    let same = |a: Hsla, b: Hsla| a.h == b.h && a.s == b.s && a.l == b.l;
    for (t, dark) in crate::desktop::theme::both().into_iter().zip([true, false]) {
        for state in [Pending, Verified, Built, Failed] {
            for (width, color) in wire_layers(&t, state, Lit::No, dark) {
                assert!(same(color, t.orbit), "{state:?} wire is not an orbit line");
                assert!(width <= 1.0, "{state:?} wire is not a hairline");
            }
        }
        assert!(wire_layers(&t, Running, Lit::No, dark).iter().all(|(_, c)| same(*c, t.gold)));
        assert!(wire_layers(&t, Pending, Lit::Selected, dark).iter().all(|(_, c)| same(*c, t.gold)));
    }
}

#[test]
fn faint_orbits_circle_the_core_through_the_modules_and_the_units() {
    for width in WIDTHS {
        let graph = layout(&sample_run(), width, 600.0, &Selection::None);
        let radii = orbit_radii(&graph);
        assert!((1..=3).contains(&radii.len()), "{} orbits at width {width}", radii.len());
        assert!(radii.windows(2).all(|pair| pair[1] > pair[0]), "{radii:?}");
        let card = graph.modules[0].rect;
        let first = graph.core_x + radii[0];
        assert!(first > card.x && first < card.right(), "the first orbit misses the module bodies");
        assert!(radii[0] > graph.core_r);
        assert!(graph.core_x + radii[radii.len() - 1] < width, "an orbit leaves the panel at width {width}");
    }
    assert!(orbit_radii(&layout(&run_of(&[]), 640.0, 600.0, &Selection::None)).is_empty());
    let wide = layout(&sample_run(), 1120.0, 600.0, &Selection::None);
    assert!(orbit_radii(&wide).len() >= 2);
}

#[test]
fn particles_stay_on_the_wire_and_advance() {
    let wire = Wire { from: Pt { x: 0.0, y: 0.0 }, knee: 100.0, to: Pt { x: 160.0, y: 50.0 } };
    for i in 0..4 {
        let t = particle_t(3.7, wire.length(), i, 4);
        assert!((0.0..1.0).contains(&t));
    }
    let (a, b) = (particle_t(0.0, 200.0, 0, 4), particle_t(0.5, 200.0, 0, 4));
    assert!(b > a);
    let knee_share = wire.curve_len() / wire.length();
    let at_knee = wire.at(knee_share);
    assert!((at_knee.x - 100.0).abs() < 0.01 && (at_knee.y - 50.0).abs() < 0.01);
    assert!(particle_count(40.0) >= 2 && particle_count(4000.0) <= 8);
}

#[test]
fn planning_says_what_is_happening() {
    let mut run = run_of(&[]);
    for stage in &mut run.stages {
        stage.phase = Phase::Waiting;
    }
    assert_eq!(planning_line(&run), "Getting ready…");
    run.stages[0].phase = Phase::Running;
    assert_eq!(planning_line(&run), "Astra is planning…");
    run.stages[0].phase = Phase::Done;
    run.stages[2].phase = Phase::Running;
    assert_eq!(planning_line(&run), "The architect is splitting the work into modules…");
    run.status = RunStatus::Blocked;
    assert_eq!(planning_line(&run), "Stopped before a plan was made.");
}

#[test]
fn every_text_key_has_a_translation() {
    for line in [
        "Astra is planning…",
        "The critic is checking the plan…",
        "The architect is splitting the work into modules…",
        "Getting ready…",
        "Waiting for the background batch…",
        "Stopped before a plan was made.",
        "This run ended without a plan.",
    ] {
        assert!(TABLE.iter().any(|(key, _)| *key == line), "{line}");
    }
}
