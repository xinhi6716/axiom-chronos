//! Writes: a unit that starts work is written to, and every view that shows it plays one
//! traversal from one moment. The mesh lights the edges from the core and then the node, the
//! checklist marks the row when the light reaches the unit, and the stage strip advances with
//! it. The book holds that moment, so the views cannot drift apart. Under reduced motion or a
//! frozen clock the write shows its end state at once.
use super::{seg, Pace, Trail};
use gpui_kit::{Global, SharedString};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Edges from the core to a unit: core to module, module to unit.
pub const WRITE_STEPS: usize = 2;

#[derive(Clone, Debug, Default)]
pub struct Writes {
    working: HashMap<SharedString, HashMap<SharedString, bool>>,
    started: HashMap<(SharedString, SharedString), Instant>,
    moment: Option<Instant>,
    began: usize,
}

impl Global for Writes {}

impl Writes {
    /// The moment the views of this frame draw: the first view to ask sets it, and the others
    /// read the same instant however long the frame takes, so the mesh, the row and the strip
    /// never straddle a step. Returns whether this call set it.
    pub fn moment(&mut self, now: Instant) -> (Instant, bool) {
        match self.moment {
            Some(at) => (at, false),
            None => (*self.moment.insert(now), true),
        }
    }

    /// Called by the window's root view as each frame starts, so it takes a new moment.
    pub fn begin_frame(&mut self) {
        self.moment = None;
    }

    /// Notes which units of a session are at work; a unit that was not before is written at
    /// `now`. The first look at a session is its baseline and writes nothing. Returns how many
    /// writes began.
    pub fn observe(&mut self, session: &SharedString, working: impl IntoIterator<Item = (SharedString, bool)>, now: Instant) -> usize {
        let fresh = !self.working.contains_key(session);
        let seen = self.working.entry(session.clone()).or_default();
        let mut began = 0;
        for (unit, on) in working {
            let before = seen.insert(unit.clone(), on);
            if on && !fresh && before != Some(true) {
                self.started.insert((session.clone(), unit), now);
                began += 1;
            }
        }
        self.started.retain(|_, at| now.saturating_duration_since(*at) < span());
        self.began = self.began.saturating_add(began);
        began
    }

    /// How many writes began since the last call.
    pub fn take_began(&mut self) -> usize {
        std::mem::take(&mut self.began)
    }

    /// When the write of `unit` began, while it still shows.
    pub fn of(&self, session: &SharedString, unit: &SharedString, now: Instant) -> Option<Instant> {
        self.started.get(&(session.clone(), unit.clone())).copied().filter(|at| now.saturating_duration_since(*at) < span())
    }

    /// The writes of a session that still show, newest last.
    pub fn showing(&self, session: &SharedString, now: Instant) -> Vec<(SharedString, Instant)> {
        let mut found: Vec<_> = self.started.iter()
            .filter(|((s, _), at)| s == session && now.saturating_duration_since(**at) < span())
            .map(|((_, unit), at)| (unit.clone(), *at)).collect();
        found.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        found
    }
}

/// How long a write shows: its traversal, then a glow's fade.
pub fn span() -> Duration {
    Trail::start(WRITE_STEPS, Instant::now()).duration() + Pace::Glow.duration()
}

/// The traversal of a write that began at `at`.
pub fn trail(at: Instant) -> Trail {
    Trail::start(WRITE_STEPS, at)
}

/// How brightly a write still shows: whole through its traversal, then fading. Under reduced
/// motion it holds whole and then is gone.
pub fn fade(at: Instant, now: Instant, reduce: bool) -> f32 {
    let elapsed = now.saturating_duration_since(at);
    if elapsed >= span() {
        return 0.0;
    }
    if reduce {
        return 1.0;
    }
    1.0 - seg(elapsed.as_secs_f32(), trail(at).duration().as_secs_f32(), span().as_secs_f32())
}

/// How lit the node `depth` edges from the core is: dark until the light reaches it, then lit
/// as the write fades. The unit itself is at depth `WRITE_STEPS`.
pub fn level(at: Instant, depth: usize, now: Instant, reduce: bool) -> f32 {
    if trail(at).reached(now, reduce) > depth { fade(at, now, reduce) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(on: &[(&'static str, bool)]) -> Vec<(SharedString, bool)> {
        on.iter().map(|(u, b)| (SharedString::from(*u), *b)).collect()
    }

    #[test]
    fn a_unit_that_starts_work_is_written_once_and_the_first_look_writes_nothing() {
        let s: SharedString = "s".into();
        let t0 = Instant::now();
        let mut w = Writes::default();
        assert_eq!(w.observe(&s, units(&[("a", true), ("b", false)]), t0), 0);
        assert!(w.showing(&s, t0).is_empty(), "the baseline");
        assert_eq!(w.observe(&s, units(&[("a", true), ("b", true)]), t0), 1, "b began");
        assert_eq!(w.observe(&s, units(&[("a", true), ("b", true)]), t0 + Duration::from_millis(5)), 0);
        assert_eq!((w.take_began(), w.take_began()), (1, 0), "each write is reported once");
        assert_eq!(w.showing(&s, t0), vec![("b".into(), t0)], "one write, from the moment it began");
        assert_eq!(w.of(&s, &"b".into(), t0 + span()), None, "gone once it has shown");
    }

    #[test]
    fn views_drawing_in_one_frame_read_one_moment() {
        let t0 = Instant::now();
        let mut w = Writes::default();
        assert_eq!(w.moment(t0), (t0, true), "the first view of a frame sets the moment");
        assert_eq!(w.moment(t0 + Duration::from_millis(40)), (t0, false), "a later view of a slow frame reads the same moment");
        w.begin_frame();
        let next = t0 + Duration::from_millis(56);
        assert_eq!(w.moment(next), (next, true), "the next frame moves on");
        w.begin_frame();
        assert_eq!(w.moment(t0), (t0, true), "a frozen or earlier clock is taken as it is");
    }

    #[test]
    fn the_node_and_its_row_light_only_when_the_path_reaches_the_unit() {
        let t0 = Instant::now();
        let step = trail(t0).step();
        assert_eq!(level(t0, WRITE_STEPS, t0, false), 0.0, "dark while the first edge lights");
        assert!(level(t0, 1, t0 + step, false) > 0.0, "the module lights after the first edge");
        assert_eq!(level(t0, WRITE_STEPS, t0 + step, false), 0.0);
        assert_eq!(level(t0, WRITE_STEPS, t0 + step * 2, false), 1.0, "lit when the path arrives");
        let rest = t0 + trail(t0).duration();
        assert_eq!(trail(t0).reached(rest, false), WRITE_STEPS + 1, "the strip has every step lit at rest");
        assert!(level(t0, WRITE_STEPS, t0 + span() - Duration::from_millis(1), false) < 0.1, "it fades at the end");
        assert_eq!(level(t0, WRITE_STEPS, t0 + span(), false), 0.0);
    }

    #[test]
    fn reduced_motion_shows_the_end_state_of_every_part_at_once() {
        let t0 = Instant::now();
        assert_eq!(level(t0, WRITE_STEPS, t0, true), 1.0);
        assert_eq!(level(t0, 1, t0, true), 1.0);
        assert_eq!(trail(t0).reached(t0, true), WRITE_STEPS + 1);
        assert_eq!(fade(t0, t0 + span(), true), 0.0);
    }

    #[test]
    fn a_write_finishes_inside_its_tokens() {
        assert!(trail(Instant::now()).duration() <= super::super::TRAIL_MAX);
        assert_eq!(span(), trail(Instant::now()).duration() + Pace::Glow.duration());
    }
}
