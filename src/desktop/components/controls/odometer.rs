//! A figure that rolls to each new value, digit by digit, like an odometer. At rest it is plain
//! text reading exactly the formatted figure; an unknown figure is shown as given and never rolls.
use crate::desktop::motion::{self, wheels, Count, Driver};
use gpui_kit::{
    div, relative, AnyElement, App, ElementId, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window,
};
use std::rc::Rc;
use std::time::Instant;

type Format = Rc<dyn Fn(f64) -> String>;

#[derive(Debug, PartialEq)]
pub(super) enum Reading {
    Still(SharedString),
    Rolling(Vec<(char, f32)>),
}

/// What the odometer shows at `now`: the given text at rest, or each glyph of the figure on
/// show with how far below its line it rides.
pub(super) fn reading(
    count: &Count,
    text: &SharedString,
    format: &dyn Fn(f64) -> String,
    now: Instant,
    reduce: bool,
) -> Reading {
    let (shown, k) = count.shown(now, reduce);
    if k >= 1.0 {
        return Reading::Still(text.clone());
    }
    Reading::Rolling(wheels(&format(shown), &format(count.target()), k))
}

#[derive(IntoElement)]
pub struct Odometer {
    id: ElementId,
    value: Option<f64>,
    text: SharedString,
    format: Format,
}

impl Odometer {
    /// `text` is the figure as it reads at rest; `format` writes any figure on the way to it.
    pub fn new(
        id: impl Into<ElementId>,
        value: Option<f64>,
        text: impl Into<SharedString>,
        format: impl Fn(f64) -> String + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.filter(|v| v.is_finite()),
            text: text.into(),
            format: Rc::new(format),
        }
    }
}

impl RenderOnce for Odometer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(value) = self.value else {
            return div().child(self.text).into_any_element();
        };
        let count = window.use_keyed_state(self.id, cx, |_, _| Count::new(value));
        let now = motion::now(cx);
        let at_once = motion::lands_at_once(cx);
        count.update(cx, |count, _| count.set(value, now, at_once));
        let mut driver = Driver::new(cx.reduce_motion(), cx);
        driver.track(count.read(cx));
        let shown = reading(
            count.read(cx),
            &self.text,
            self.format.as_ref(),
            driver.now(),
            driver.reduce(),
        );
        driver.finish(window);
        match shown {
            Reading::Still(text) => div().child(text).into_any_element(),
            Reading::Rolling(glyphs) => div()
                .flex()
                .children(glyphs.into_iter().map(glyph))
                .into_any_element(),
        }
    }
}

fn glyph((c, drop): (char, f32)) -> AnyElement {
    div()
        .relative()
        .overflow_hidden()
        .child(div().relative().top(relative(drop)).child(c.to_string()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::motion::{FrameAsk, Pace, Settling};

    fn money(v: f64) -> String {
        format!("${v:.2}")
    }

    #[test]
    fn rolls_then_rests_as_the_exact_text() {
        let start = Instant::now();
        let text = SharedString::from("$12.50");
        let mut count = Count::new(10.0);
        assert_eq!(reading(&count, &text, &money, start, false), Reading::Still(text.clone()));
        count.set(12.5, start, false);
        let Reading::Rolling(glyphs) = reading(&count, &text, &money, start + Pace::Count.duration() / 2, false)
        else {
            panic!("a changed figure rolls");
        };
        assert!(glyphs.iter().any(|(_, d)| *d > 0.0), "changed digits ride below the line");
        assert_eq!(glyphs[0], ('$', 0.0), "the unit sign stays put");
        let end = start + Pace::Count.duration();
        assert_eq!(reading(&count, &text, &money, end, false), Reading::Still(text.clone()));
        let mut driver = Driver::at(end, false);
        driver.track(&count);
        assert_eq!(driver.ask(true), FrameAsk::Idle);
        assert!(Pace::Count.duration() <= Pace::Count.token().get());
    }

    #[test]
    fn reduce_motion_shows_the_figure_at_once_and_unknown_never_rolls() {
        let start = Instant::now();
        let text = SharedString::from("$3.00");
        let mut count = Count::new(1.0);
        count.set(3.0, start, true);
        assert_eq!(reading(&count, &text, &money, start, false), Reading::Still(text));
        assert!(count.settled(start, false));
        let unknown = Odometer::new("cost", None, "—", money);
        assert_eq!(unknown.value, None, "an unknown figure has no value to roll");
        assert_eq!(Odometer::new("cost", Some(f64::NAN), "—", money).value, None);
    }
}
