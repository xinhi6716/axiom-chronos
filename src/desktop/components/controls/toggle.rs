//! Controlled, keyboard-operable toggle. Its switch's knob crosses on a spring and stretches
//! mid-way, so the change reads as a physical flip.
use super::button::Button;
use crate::desktop::components::tokens::{
    radius, ButtonVariant, Radius, Tokens, SWITCH_INSET, SWITCH_KNOB, SWITCH_TRACK_HEIGHT,
    SWITCH_TRACK_WIDTH,
};
use crate::desktop::motion::{self, Driver, Knob, KnobPose};
use gpui_kit::{
    div, App, ElementId, FocusHandle, Hsla, IntoElement, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window,
};
use std::rc::Rc;

type Change = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub(super) fn variant(_checked: bool) -> ButtonVariant {
    ButtonVariant::Secondary
}

/// The knob's left edge inside the track and its width; at rest it is round and touches one end.
pub(super) fn knob_box(pose: KnobPose) -> (Pixels, Pixels) {
    let room = SWITCH_TRACK_WIDTH - SWITCH_INSET * 2.;
    let width = (SWITCH_KNOB * pose.stretch.max(1.)).min(room);
    let at = pose.at.clamp(0., 1.);
    (SWITCH_INSET + (room - width) * at, width)
}

pub(super) fn track_color(at: f32, t: &Tokens) -> Hsla {
    motion::mix(t.border, t.gold, at.clamp(0., 1.))
}

fn switch(pose: KnobPose, t: &Tokens) -> impl IntoElement {
    let (left, width) = knob_box(pose);
    div()
        .relative()
        .flex_none()
        .w(SWITCH_TRACK_WIDTH)
        .h(SWITCH_TRACK_HEIGHT)
        .rounded(radius(Radius::Sm))
        .bg(track_color(pose.at, t))
        .child(
            div()
                .absolute()
                .top(SWITCH_INSET)
                .left(left)
                .w(width)
                .h(SWITCH_KNOB)
                .rounded(radius(Radius::Sm))
                .bg(motion::mix(t.muted, t.canvas, pose.at.clamp(0., 1.))),
        )
}

pub(super) fn next_value(checked: bool) -> bool {
    !checked
}

#[derive(IntoElement)]
pub struct Toggle {
    button: Button,
    checked: bool,
    bare: bool,
    on_change: Option<Change>,
}
impl Toggle {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, tokens: &Tokens) -> Self {
        Self {
            button: Button::new(id, label, tokens).rounded(Radius::Md),
            checked: false,
            bare: false,
            on_change: None,
        }
    }
    /// Only the switch shows, for a row whose own label names it; the name stays the accessible label.
    pub fn switch_only(mut self) -> Self {
        let label = std::mem::take(&mut self.button.label);
        if self.button.accessibility_label.is_none() {
            self.button.accessibility_label = Some(label);
        }
        self.bare = true;
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.button = self.button.accessibility_label(label);
        self
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.button = self.button.tooltip(text);
        self
    }
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.button = self.button.track_focus(focus);
        self
    }
    /// The owner updates `checked` after receiving the requested value.
    pub fn on_change(mut self, callback: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }
}
impl Toggle {
    pub(super) fn into_button(self) -> Button {
        let mut button = self
            .button
            .toggled(self.checked)
            .variant(if self.bare { ButtonVariant::Ghost } else { variant(self.checked) });
        if let Some(callback) = self.on_change {
            let next = next_value(self.checked);
            button = button.on_click(move |_, window, cx| callback(next, window, cx));
        }
        button
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let checked = self.checked;
        let tokens = self.button.tokens;
        let knob = window.use_keyed_state((self.button.id.clone(), "knob"), cx, |_, _| {
            Knob::new(checked)
        });
        let now = motion::now(cx);
        let at_once = motion::lands_at_once(cx);
        knob.update(cx, |knob, _| knob.set(checked, now, at_once));
        let mut driver = Driver::new(cx.reduce_motion(), cx);
        driver.track(knob.read(cx));
        let pose = knob.read(cx).pose(driver.now(), driver.reduce());
        driver.finish(window);
        self.into_button().child(switch(pose, &tokens))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configured_button_and_next_value() {
        for t in crate::desktop::theme::both() {
            for checked in [false, true] {
                let button = Toggle::new("toggle", "Toggle", &t)
                    .checked(checked)
                    .on_change(|_, _, _| {})
                    .into_button();
                assert_eq!(button.id, ElementId::from("toggle"));
                assert_eq!(button.variant, ButtonVariant::Secondary, "the switch, not the fill, shows the state");
                assert_eq!(button.toggled, Some(checked));
                assert_eq!(button.rounded, Radius::Md, "controls keep right angles");
                assert_eq!(next_value(checked), !checked);
            }
        }
    }
    #[test]
    fn a_switch_only_toggle_keeps_its_name_for_assistive_tech() {
        let t = crate::desktop::theme::night();
        let button = Toggle::new("extreme", "Extreme mode", &t).switch_only().checked(true).into_button();
        assert_eq!(button.label.as_ref(), "", "the row's own label names it; the switch shows no second copy");
        assert_eq!(button.accessibility_label.as_deref(), Some("Extreme mode"));
        assert_eq!(button.variant, ButtonVariant::Ghost, "no filled bar behind the switch");
        assert_eq!(button.toggled, Some(true));
    }
}

#[cfg(test)]
mod switch_tests {
    use super::*;
    use crate::desktop::motion::{Driver, FrameAsk, Pace};
    use std::time::Instant;

    #[test]
    fn knob_flips_with_a_stretch_and_rests_round_at_the_far_end() {
        let t = crate::desktop::theme::night();
        let start = Instant::now();
        let mut knob = Knob::new(false);
        assert_eq!(knob_box(knob.pose(start, false)), (SWITCH_INSET, SWITCH_KNOB), "off rests at the left");
        knob.set(true, start, false);
        let mid = knob.pose(start + Pace::Toggle.duration() / 2, false);
        let (_, width) = knob_box(mid);
        assert!(width > SWITCH_KNOB, "the knob stretches while it crosses: {width:?}");
        let end = start + Pace::Toggle.duration();
        let (left, width) = knob_box(knob.pose(end, false));
        assert_eq!(width, SWITCH_KNOB, "the knob is round again once it lands");
        assert_eq!(left + width + SWITCH_INSET, SWITCH_TRACK_WIDTH, "on rests at the right");
        assert_eq!(track_color(knob.pose(end, false).at, &t), t.gold);
        let mut driver = Driver::at(end, false);
        driver.track(&knob);
        assert_eq!(driver.ask(true), FrameAsk::Idle);
    }

    #[test]
    fn reduce_motion_snaps_the_switch() {
        let start = Instant::now();
        let mut knob = Knob::new(false);
        knob.set(true, start, true);
        let (left, width) = knob_box(knob.pose(start, false));
        assert_eq!((left + width + SWITCH_INSET, width), (SWITCH_TRACK_WIDTH, SWITCH_KNOB));
        assert!(knob_box(KnobPose { at: 0.5, stretch: 9. }).1 <= SWITCH_TRACK_WIDTH - SWITCH_INSET * 2.);
    }
}
