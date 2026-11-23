use super::{Mesh, layout::{Graph, Node}};
use crate::desktop::{model::{Run, RunStatus, UnitState}, motion::{self, Curve, Pace, Tween}};
use gpui_kit::{App, SharedString};
use std::{collections::HashMap, time::{Duration, Instant}};

pub(super) fn glow_targets(selected: Option<Node>, hovered: Option<Node>, node: Node) -> (f32, f32) {
    (if selected == Some(node) { 1.0 } else { 0.0 }, if hovered == Some(node) { 1.0 } else { 0.0 })
}

pub(super) fn animates(run: &Run, reduce_motion: bool) -> bool {
    run.is_live() && !reduce_motion
}

/// How long each ceremony lasts, in seconds: inside the 1.2 to 2 s the design allows.
pub(super) const CEREMONY_SECONDS: f32 = 1.6;

/// What the ceremonies need to know about a moment in a ceremony: 0..1 through it, or `None` when
/// it is over (or has not begun), so a settled graph is drawn exactly as a static one.
fn ceremony_progress(elapsed: Duration) -> Option<f32> {
    let p = elapsed.as_secs_f32() / CEREMONY_SECONDS;
    (p < 1.0).then_some(p)
}

fn ease(p: f32) -> f32 {
    p * p * (3.0 - 2.0 * p)
}

/// How visible the orbit is: fading in during its ceremony, fully drawn at rest.
pub(super) fn orbit_visibility(progress: Option<f32>) -> f32 {
    progress.map_or(1.0, ease)
}

/// The hourglass's turn: one full turn, so it ends exactly as it began.
pub(super) fn hourglass_turn(progress: Option<f32>) -> f32 {
    progress.map_or(0.0, |p| ease(p) * std::f32::consts::TAU)
}

/// Which runs the ceremonies have already seen, so they play for what happens while the app is
/// open and never for what was already true when it was first looked at.
#[derive(Default)]
pub(super) struct Watch {
    known: HashMap<SharedString, RunStatus>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Moment {
    /// A wish started from this app has appeared.
    Started(SharedString),
    /// A run that was seen unfinished has finished.
    Ended(SharedString),
}

impl Watch {
    pub(super) fn observe(&mut self, runs: &[Run], renames: &HashMap<SharedString, SharedString>) -> Vec<Moment> {
        let mut moments = vec![];
        let mut now = HashMap::with_capacity(runs.len());
        for run in runs {
            // A wish keeps its place when its provisional id is replaced by the real one.
            let before = self.known.get(&run.session).or_else(|| renames.get(&run.session).and_then(|old| self.known.get(old)));
            match before {
                None if run.hosted && run.status != RunStatus::Done => moments.push(Moment::Started(run.session.clone())),
                Some(&was) if was != RunStatus::Done && run.status == RunStatus::Done => {
                    moments.push(Moment::Ended(run.session.clone()))
                }
                _ => {}
            }
            now.insert(run.session.clone(), run.status);
        }
        self.known = now;
        moments
    }
}

/// The two ceremonies and when they play.
#[derive(Default)]
pub(super) struct Ceremonies {
    pub(super) watch: Watch,
    /// The wish whose orbit has yet to fade in, and when it began to (the first frame the graph exists).
    orbit: Option<(SharedString, Option<Instant>)>,
    turn: Option<(SharedString, Instant)>,
}

impl Ceremonies {
    pub(super) fn observe(&mut self, runs: &[Run], renames: &HashMap<SharedString, SharedString>, reduce_motion: bool, now: Instant) {
        // A ceremony belongs to the wish, not to the id it had at the time: when the provisional id
        // is replaced by the real one, the orbit and the turn move over with it.
        for run in runs {
            let Some(old) = renames.get(&run.session) else { continue };
            if let Some((owner, _)) = self.orbit.as_mut().filter(|(owner, _)| owner == old) {
                *owner = run.session.clone();
            }
            if let Some((owner, _)) = self.turn.as_mut().filter(|(owner, _)| owner == old) {
                *owner = run.session.clone();
            }
        }
        for moment in self.watch.observe(runs, renames) {
            if reduce_motion {
                continue;
            }
            match moment {
                Moment::Started(session) => self.orbit = Some((session, None)),
                Moment::Ended(session) => self.turn = Some((session, now)),
            }
        }
    }

    /// How far through the orbit's fade the graph of `session` is; starts the clock on the first call.
    pub(super) fn orbit(&mut self, session: &SharedString, reduce_motion: bool, now: Instant) -> Option<f32> {
        let (owner, started) = self.orbit.as_mut()?;
        if owner != session {
            return None;
        }
        let progress = ceremony_progress(now.saturating_duration_since(*started.get_or_insert(now)));
        if progress.is_none() || reduce_motion {
            self.orbit = None;
            return None;
        }
        progress
    }

    pub(super) fn turn(&mut self, session: &SharedString, reduce_motion: bool, now: Instant) -> Option<f32> {
        let (owner, at) = self.turn.as_ref()?;
        let progress = ceremony_progress(now.saturating_duration_since(*at));
        if progress.is_none() || reduce_motion {
            self.turn = None;
            return None;
        }
        (owner == session).then_some(progress).flatten()
    }

    /// True while a frame must still be drawn for this run's ceremonies.
    pub(super) fn playing(&self, session: &SharedString, reduce_motion: bool, now: Instant) -> bool {
        if reduce_motion {
            return false;
        }
        let orbit = self.orbit.as_ref().is_some_and(|(owner, started)| {
            owner == session && started.map_or(true, |at| ceremony_progress(now.saturating_duration_since(at)).is_some())
        });
        let turn = self
            .turn
            .as_ref()
            .is_some_and(|(owner, at)| owner == session && ceremony_progress(now.saturating_duration_since(*at)).is_some());
        orbit || turn
    }
}

impl Mesh {
    /// Notes nodes whose state changed since the last layout, so they blend into the new state.
    /// A run seen for the first time, or reduce motion, just shows the states as they are.
    pub(super) fn track_blends(&mut self, graph: &Graph, session: &SharedString, reduce: bool, now: Instant) {
        let fresh = self.blend_session.as_ref() != Some(session);
        let states: HashMap<Node, UnitState> = graph
            .modules
            .iter()
            .map(|m| (Node::Module(m.index), m.state))
            .chain(graph.chips.iter().map(|c| (c.node, c.state)))
            .collect();
        if fresh || reduce {
            self.blends.clear();
            self.arrivals.clear();
            self.writes.clear();
        } else {
            for (node, state) in &states {
                match self.node_states.get(node) {
                    Some(&before) if before != *state => {
                        self.blends.insert(*node, (before, now));
                        if *state == UnitState::Running && matches!(node, Node::Unit(_)) {
                            self.writes.insert(*node, now);
                        }
                    }
                    None => {
                        self.arrivals.insert(*node, now);
                    }
                    _ => {}
                }
            }
            self.blends.retain(|_, (_, at)| now.saturating_duration_since(*at) < Pace::Change.duration());
            self.arrivals.retain(|_, at| now.saturating_duration_since(*at) < Pace::Row.duration());
            self.writes.retain(|node, at| states.contains_key(node) && now.saturating_duration_since(*at) < write_span());
        }
        self.blend_session = Some(session.clone());
        self.node_states = states;
    }

    /// How visible a node is: 1, or less while it fades in after appearing.
    pub(super) fn presence_of(&self, node: Node, cx: &App) -> f32 {
        let Some(&at) = self.arrivals.get(&node) else { return 1.0 };
        let reduce = self.state.read(cx).reduce_motion;
        let mut arrive = Tween::rest(0.0, Pace::Row, Curve::EaseOut);
        arrive.set(1.0, at, reduce);
        arrive.value(motion::now(cx), reduce)
    }

    /// How far a node is through its change of state, while it is changing.
    pub(super) fn blend_of(&self, node: Node, cx: &App) -> Option<(UnitState, f32)> {
        let &(from, at) = self.blends.get(&node)?;
        let reduce = self.state.read(cx).reduce_motion;
        let mut change = Tween::rest(0.0, Pace::Change, Curve::Smooth);
        change.set(1.0, at, reduce);
        let k = change.value(motion::now(cx), reduce);
        (k < 1.0).then_some((from, k))
    }
}

/// How long a write's path stays lit: the traversal, then a glow's fade.
pub(super) fn write_span() -> Duration {
    motion::Trail::start(2, Instant::now()).duration() + Pace::Glow.duration()
}

/// How brightly a write's path still shows, fading out after its traversal.
pub(super) fn write_fade(at: Instant, now: Instant) -> f32 {
    let trail = motion::Trail::start(2, at).duration();
    1.0 - motion::seg(now.saturating_duration_since(at).as_secs_f32(), trail.as_secs_f32(), write_span().as_secs_f32())
}
