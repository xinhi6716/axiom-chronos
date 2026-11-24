//! Token-coloured notifications with per-kind token durations. Each arrives with its bell
//! swinging once to rest, so a new notice is noticed without a sound.
use super::toolbar::Toolbar;
use crate::desktop::components::tokens::{font, ButtonVariant, Tokens, TypeSize, NOTICE_MARK_SIZE};
use crate::desktop::motion::{self, swing, Beat, Driver, Dur, Pace};
use crate::desktop::theme;
use gpui_kit::component::{notification::Notification as KitNotification, Icon as KitIcon, IconName, Sizable as _, WindowExt as _};
use gpui_kit::{
    div, radians, App, ElementId, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Transformation, Window,
};
use std::sync::atomic::{AtomicUsize, Ordering};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    Info,
    Success,
    Warning,
    Error,
}
impl NotificationKind {
    pub fn color(self, t: &Tokens) -> Hsla {
        match self {
            Self::Info => t.run,
            Self::Success => t.ok,
            Self::Warning => t.review,
            Self::Error => t.fail,
        }
    }
    pub fn duration(self) -> Dur {
        match self {
            Self::Info => Dur::Standard,
            Self::Success => Dur::Gentle,
            Self::Warning | Self::Error => Dur::Slow,
        }
    }
}
#[derive(IntoElement)]
pub struct Notification {
    id: ElementId,
    message: SharedString,
    kind: NotificationKind,
    tokens: Tokens,
}
impl Notification {
    fn resolved_style(&self, d: theme::Density) -> (Hsla, gpui_kit::Pixels) {
        (self.color(), font(d, TypeSize::Body))
    }

    pub fn new(
        id: impl Into<ElementId>,
        message: impl Into<SharedString>,
        kind: NotificationKind,
        tokens: &Tokens,
    ) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            kind,
            tokens: *tokens,
        }
    }
    pub fn color(&self) -> Hsla {
        self.kind.color(&self.tokens)
    }
    pub fn duration(&self) -> Dur {
        self.kind.duration()
    }
}
impl Notification {
    fn into_toolbar(self, d: theme::Density, angle: f32) -> Toolbar {
        let (color, size) = self.resolved_style(d);
        let bell = KitIcon::new(IconName::Bell)
            .with_size(NOTICE_MARK_SIZE)
            .text_color(color)
            .transform(Transformation::rotate(radians(angle)));
        Toolbar::new(self.id, &self.tokens)
            .variant(ButtonVariant::Secondary)
            .child(bell)
            .child(div().text_color(color).text_size(size).child(self.message))
    }
}
/// The bell's beat starts when the notice is first drawn.
pub(super) fn arrival(now: std::time::Instant, at_once: bool) -> Beat {
    let mut beat = Beat::new(Pace::Swing);
    beat.fire(now, at_once);
    beat
}
impl RenderOnce for Notification {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = motion::now(cx);
        let at_once = motion::lands_at_once(cx);
        let beat = window.use_keyed_state((self.id.clone(), "bell"), cx, |_, _| arrival(now, at_once));
        let mut driver = Driver::new(cx.reduce_motion(), cx);
        driver.track(beat.read(cx));
        let angle = swing(beat.read(cx).phase(driver.now(), driver.reduce()));
        driver.finish(window);
        self.into_toolbar(theme::density(cx), angle)
    }
}
fn notification_key(id: &ElementId, sequence: usize) -> ElementId {
    (id.clone(), sequence.to_string()).into()
}
fn dismiss_duration(kind: NotificationKind) -> std::time::Duration {
    kind.duration().get()
}
/// Show a notification and dismiss this particular instance after its token duration.
pub fn notify(window: &mut Window, cx: &mut App, n: Notification) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let key = notification_key(&n.id, NEXT.fetch_add(1, Ordering::Relaxed));
    let duration = dismiss_duration(n.kind);
    let id = key.clone();
    let message = n.message.clone();
    let kind = n.kind;
    let tokens = n.tokens;
    let note = KitNotification::new()
        .id1::<Notification>(key.clone())
        .autohide(false)
        .bg(tokens.surface)
        .border_color(kind.color(&tokens))
        .content(move |_, _, _| {
            Notification::new(id.clone(), message.clone(), kind, &tokens).into_any_element()
        });
    // needs=smoke: live push, timer, and dismissal require a GPUI window.
    window.push_notification(note, cx);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(duration).await;
        let _ = handle.update(cx, |_, window, cx| {
            window.remove_notification1::<Notification>(key, cx)
        });
    })
    .detach();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_keys_are_distinct() {
        for _ in theme::both() {
            let id = ElementId::from("notice");
            assert_ne!(notification_key(&id, 0), notification_key(&id, 1));
            assert_ne!(
                notification_key(&id, 0),
                notification_key(&ElementId::from("other"), 0)
            );
        }
    }
    #[test]
    fn dismissal_uses_each_kind_duration() {
        for _ in theme::both() {
            for kind in [
                NotificationKind::Info,
                NotificationKind::Success,
                NotificationKind::Warning,
                NotificationKind::Error,
            ] {
                assert_eq!(dismiss_duration(kind), kind.duration().get());
            }
        }
    }
    #[test]
    fn resolved_notification_style_and_dismissal() {
        for t in theme::both() {
            for d in [theme::Density::Comfortable, theme::Density::Dense] {
                for (kind, color, duration) in [
                    (NotificationKind::Info, t.run, Dur::Standard),
                    (NotificationKind::Success, t.ok, Dur::Gentle),
                    (NotificationKind::Warning, t.review, Dur::Slow),
                    (NotificationKind::Error, t.fail, Dur::Slow),
                ] {
                    let n = Notification::new("notice", "Message", kind, &t);
                    assert_eq!(n.resolved_style(d), (color, font(d, TypeSize::Body)));
                    assert_eq!(n.duration(), duration);
                    assert_eq!(dismiss_duration(kind), kind.duration().get());
                    assert_eq!(n.into_toolbar(d, 0.).id, ElementId::from("notice"));
                }
            }
            let id = ElementId::from("notice");
            assert_ne!(notification_key(&id, 0), notification_key(&id, 1));
            assert_ne!(
                notification_key(&id, 0),
                notification_key(&ElementId::from("other"), 0)
            );
        }
    }
}
#[cfg(test)]
mod bell_tests {
    use super::*;
    use crate::desktop::motion::{FrameAsk, Settling};
    use std::time::Instant;
    const SWING_DEGREES_RAD_HALF: f32 = 0.05;

    #[test]
    fn the_bell_swings_on_arrival_and_rests_upright() {
        let start = Instant::now();
        let beat = arrival(start, false);
        let mid = swing(beat.phase(start + Pace::Swing.duration() / 8, false));
        assert!(mid.abs() > SWING_DEGREES_RAD_HALF, "the bell swings as the notice arrives: {mid}");
        let end = start + Pace::Swing.duration();
        assert_eq!(swing(beat.phase(end, false)), 0.0, "and rests upright");
        assert!(Pace::Swing.duration() <= Pace::Swing.token().get());
        let mut driver = Driver::at(end, false);
        driver.track(&beat);
        assert_eq!(driver.ask(true), FrameAsk::Idle);
    }

    #[test]
    fn reduce_motion_keeps_the_bell_still() {
        let start = Instant::now();
        let beat = arrival(start, true);
        assert_eq!(swing(beat.phase(start, false)), 0.0);
        assert!(beat.settled(start, false));
    }
}
