//! A traversal through a graph: when the agent reads or writes a node, the path to it lights
//! edge by edge, the node lights when the path reaches it, and the path rests softly lit.
//! Under reduced motion, or a frozen clock, the path is drawn at rest at once.
use super::tokens::{TRAIL_MAX, TRAIL_REST, TRAIL_STEP};
use super::{ease_out, lerp, Settling};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trail {
    started: Option<Instant>,
    steps: usize,
}

impl Trail {
    /// A path of `steps` edges that starts lighting at `now`.
    pub fn start(steps: usize, now: Instant) -> Self {
        Self { started: Some(now), steps }
    }

    /// The time one edge takes; a long path shares the whole budget so it never runs over it.
    pub fn step(&self) -> Duration {
        let slots = u32::try_from(self.steps + 1).unwrap_or(u32::MAX);
        TRAIL_STEP.min(TRAIL_MAX / slots)
    }

    /// The whole traversal, from the first edge lighting to the last one coming to rest.
    pub fn duration(&self) -> Duration {
        self.step() * u32::try_from(self.steps + 1).unwrap_or(u32::MAX)
    }

    fn position(&self, now: Instant, reduce: bool) -> Option<f32> {
        let started = self.started?;
        if reduce {
            return None;
        }
        let elapsed = now.saturating_duration_since(started);
        (elapsed < self.duration()).then(|| elapsed.as_secs_f32() / self.step().as_secs_f32())
    }

    /// How brightly edge `index` (0 nearest the start) glows: dark before the path reaches it,
    /// full as the path passes, then at rest. Edges past the path never glow.
    pub fn level(&self, index: usize, now: Instant, reduce: bool) -> f32 {
        if self.started.is_none() || index >= self.steps {
            return 0.0;
        }
        let Some(at) = self.position(now, reduce) else { return TRAIL_REST };
        let local = at - index as f32;
        if local < 0.0 {
            0.0
        } else if local < 1.0 {
            ease_out(local)
        } else if local < 2.0 {
            lerp(1.0, TRAIL_REST, local - 1.0)
        } else {
            TRAIL_REST
        }
    }

    /// Where the light's head is on edge `index`, 0..1, while that edge is lighting.
    pub fn head(&self, index: usize, now: Instant, reduce: bool) -> Option<f32> {
        let at = self.position(now, reduce)?;
        let local = at - index as f32;
        (index < self.steps && (0.0..1.0).contains(&local)).then(|| ease_out(local))
    }

    /// How many nodes along the path the traversal has reached: the start counts as one, and
    /// each edge adds the node at its end once the edge has lit.
    pub fn reached(&self, now: Instant, reduce: bool) -> usize {
        if self.started.is_none() {
            return 0;
        }
        match self.position(now, reduce) {
            None => self.steps + 1,
            Some(at) => (1 + at.floor().max(0.0) as usize).min(self.steps + 1),
        }
    }
}

impl Settling for Trail {
    fn settled(&self, now: Instant, reduce: bool) -> bool {
        self.position(now, reduce).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_light_in_order_and_the_path_comes_to_rest() {
        let start = Instant::now();
        let trail = Trail::start(3, start);
        let step = trail.step();
        let mid_first = start + step / 2;
        assert!(trail.level(0, mid_first, false) > 0.0, "the first edge is lighting");
        assert_eq!(trail.level(1, mid_first, false), 0.0, "the second edge waits for the first");
        assert_eq!(trail.reached(mid_first, false), 1, "only the start is reached");
        let mid_second = start + step + step / 2;
        assert!(trail.level(1, mid_second, false) > trail.level(2, mid_second, false), "edges glow in sequence");
        assert_eq!(trail.reached(mid_second, false), 2);
        let end = start + trail.duration();
        assert!(trail.settled(end, false));
        for i in 0..3 { assert_eq!(trail.level(i, end, false), TRAIL_REST, "edge {i} rests lit"); }
        assert_eq!(trail.level(3, end, false), 0.0, "past the path nothing glows");
        assert_eq!(trail.reached(end, false), 4);
    }

    #[test]
    fn reduced_motion_draws_the_path_at_rest_at_once() {
        let start = Instant::now();
        let trail = Trail::start(4, start);
        assert!(trail.settled(start, true));
        for i in 0..4 { assert_eq!(trail.level(i, start, true), TRAIL_REST); }
        assert_eq!(trail.reached(start, true), 5);
        assert_eq!(Trail::default().level(0, start, false), 0.0, "no traversal, no glow");
        assert_eq!(Trail::default().reached(start, false), 0);
    }

    #[test]
    fn a_traversal_finishes_inside_its_token_however_long_the_path() {
        for steps in [0, 1, 3, 8, 40, 500] {
            let trail = Trail::start(steps, Instant::now());
            assert!(trail.duration() <= TRAIL_MAX, "{steps} edges: {:?}", trail.duration());
            assert!(trail.step() <= TRAIL_STEP);
        }
    }
}
