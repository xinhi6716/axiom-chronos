//! A checklist's done mark: a ring whose tick draws itself, short leg then long leg, when an item
//! becomes done. Until then it shows the item's own mark.
use crate::desktop::components::tokens::{TICK_POINTS, TICK_STROKE};
use crate::desktop::motion::{self, lerp, Driver, Tick};
use gpui_kit::{
    canvas, div, point, px, AnyElement, App, Bounds, ElementId, Hsla, IntoElement, ParentElement,
    PathBuilder, Pixels, Point, RenderOnce, Styled, Window,
};

/// The tick's stroke inside a mark of `size`, as drawn so far: the corner first, then the far end.
pub(super) fn tick_points(legs: (f32, f32), size: f32) -> Vec<(f32, f32)> {
    let [a, b, c] = TICK_POINTS.map(|(x, y)| (x * size, y * size));
    let (short, long) = (legs.0.clamp(0., 1.), legs.1.clamp(0., 1.));
    if short <= 0. {
        return Vec::new();
    }
    let along = |from: (f32, f32), to: (f32, f32), k: f32| (lerp(from.0, to.0, k), lerp(from.1, to.1, k));
    let mut points = vec![a, along(a, b, short)];
    if long > 0. {
        points.push(along(b, c, long));
    }
    points
}

fn paint(bounds: Bounds<Pixels>, points: &[(f32, f32)], color: Hsla, window: &mut Window) {
    let at = |(x, y): (f32, f32)| -> Point<Pixels> { bounds.origin + point(px(x), px(y)) };
    let mut path = PathBuilder::stroke(TICK_STROKE);
    let mut points = points.iter().copied();
    let Some(first) = points.next() else { return };
    path.move_to(at(first));
    for p in points {
        path.line_to(at(p));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[derive(IntoElement)]
pub struct CheckMark {
    id: ElementId,
    done: bool,
    size: f32,
    color: Hsla,
    otherwise: AnyElement,
}

impl CheckMark {
    /// `otherwise` is the mark shown while the item is not done.
    pub fn new(id: impl Into<ElementId>, done: bool, size: f32, color: Hsla, otherwise: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            done,
            size,
            color,
            otherwise: otherwise.into_any_element(),
        }
    }
}

impl RenderOnce for CheckMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let done = self.done;
        let tick = window.use_keyed_state(self.id, cx, |_, _| Tick::new(done));
        let now = motion::now(cx);
        let at_once = motion::lands_at_once(cx);
        tick.update(cx, |tick, _| tick.set(done, now, at_once));
        let mut driver = Driver::new(cx.reduce_motion(), cx);
        driver.track(tick.read(cx));
        let legs = tick.read(cx).legs(driver.now(), driver.reduce());
        driver.finish(window);
        if !done {
            return self.otherwise;
        }
        let (size, color) = (self.size, self.color);
        let points = tick_points(legs, size);
        div()
            .size(px(size))
            .rounded_full()
            .border(TICK_STROKE)
            .border_color(color)
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint(bounds, &points, color, window)).size_full())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::motion::{FrameAsk, Pace, Settling};
    use std::time::Instant;

    #[test]
    fn the_tick_draws_in_order_and_rests_whole() {
        let start = Instant::now();
        let size = 20.;
        let whole = tick_points((1., 1.), size);
        assert_eq!(whole.len(), 3);
        assert_eq!(whole[2], (TICK_POINTS[2].0 * size, TICK_POINTS[2].1 * size));
        let mut tick = Tick::new(false);
        tick.set(true, start, false);
        assert!(tick_points(tick.legs(start, false), size).is_empty(), "nothing drawn at the start");
        let mid = tick_points(tick.legs(start + Pace::Tick.duration().mul_f32(0.6), false), size);
        assert_eq!(mid.len(), 3, "the long leg has begun");
        assert_ne!(mid[2], whole[2], "but has not reached its end");
        let end = start + Pace::Tick.duration();
        assert_eq!(tick_points(tick.legs(end, false), size), whole);
        let mut driver = Driver::at(end, false);
        driver.track(&tick);
        assert_eq!(driver.ask(true), FrameAsk::Idle);
    }

    #[test]
    fn reduce_motion_and_first_sight_show_the_whole_tick() {
        let start = Instant::now();
        let whole = tick_points((1., 1.), 16.);
        assert_eq!(tick_points(Tick::new(true).legs(start, false), 16.), whole);
        let mut tick = Tick::new(false);
        tick.set(true, start, true);
        assert_eq!(tick_points(tick.legs(start, false), 16.), whole);
        assert!(tick.settled(start, false));
    }
}
