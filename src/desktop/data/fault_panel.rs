//! Fault isolation for panels that have no feed of their own: overlays, dialogs and focus panels.
use super::faults::{self, Fault};
use crate::desktop::components::panel::{Panel, PanelState};
use gpui_kit::{AnyElement, App, ClickEvent, ElementId, IntoElement, RenderOnce, Window};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slow {
    ms: u64,
    generation: u64,
    elapsed: bool,
}

/// Keeps an injected fault's state, and a caught render panic, on screen until Retry is pressed,
/// so the retry action cannot vanish under the pointer.
#[derive(Debug, Default)]
pub struct FaultLatch {
    held: Option<PanelState>,
    panicked: bool,
    slow: Option<Slow>,
    generation: u64,
}

impl FaultLatch {
    /// The state to show under `fault`, and the (delay, generation) of a slow delay this call started.
    pub fn resolve(&mut self, fault: Option<&Fault>, now_ms: i64) -> (PanelState, Option<(u64, u64)>) {
        let mut started = None;
        let slow_elapsed = match fault {
            Some(Fault::Slow { ms }) => {
                if self.slow.map(|slow| slow.ms) != Some(*ms) {
                    self.generation = self.generation.wrapping_add(1);
                    self.slow = Some(Slow { ms: *ms, generation: self.generation, elapsed: *ms == 0 });
                    if *ms > 0 {
                        started = Some((*ms, self.generation));
                    }
                }
                self.slow.is_some_and(|slow| slow.elapsed)
            }
            _ => {
                self.slow = None;
                false
            }
        };
        let mut state = match fault {
            Some(Fault::Slow { .. }) if !slow_elapsed => PanelState::Loading,
            Some(Fault::Corrupt) => PanelState::Corrupt { reason: "injected corrupt".into() },
            Some(Fault::Missing) => PanelState::Empty,
            Some(Fault::Stale { age_ms }) => PanelState::Stale { since_ms: now_ms.saturating_sub(*age_ms) },
            Some(Fault::Offline) => PanelState::Offline { reason: "injected offline".into() },
            _ => PanelState::Ready,
        };
        match fault {
            Some(Fault::Panic) => self.held = None,
            Some(Fault::Slow { .. }) if slow_elapsed => self.held = None,
            Some(_) => self.held = Some(state.clone()),
            None => {
                if let Some(held) = &self.held {
                    state = held.clone();
                }
            }
        }
        let panic_active = fault == Some(&Fault::Panic);
        if panic_active && state == PanelState::Ready {
            self.panicked = true;
        }
        if self.panicked && !panic_active {
            state = PanelState::Failed { reason: "panel rendering failed".into() };
        }
        (state, started)
    }

    /// Marks the slow delay of `generation` as over; false when a retry or a new delay replaced it.
    pub fn slow_elapsed(&mut self, generation: u64) -> bool {
        match &mut self.slow {
            Some(slow) if slow.generation == generation && !slow.elapsed => {
                slow.elapsed = true;
                true
            }
            _ => false,
        }
    }

    pub fn retry(&mut self) {
        *self = Self { generation: self.generation, ..Self::default() };
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

type Retry = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A `Panel` whose state comes from the fault plan alone, latched per panel id while it is rendered.
#[derive(IntoElement)]
pub struct FaultPanel {
    id: &'static str,
    content: AnyElement,
    retry: Option<Retry>,
}

impl FaultPanel {
    pub fn new(id: &'static str, content: impl IntoElement) -> Self {
        Self { id, content: content.into_any_element(), retry: None }
    }

    /// Runs after the latch clears, for views that also reload their own data.
    pub fn on_retry(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.retry = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for FaultPanel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, content, retry } = self;
        let key = ElementId::Name(format!("fault-latch:{id}").into());
        let latch = window.use_keyed_state(key, cx, |_, _| FaultLatch::default());
        let fault = faults::active(id, cx);
        let (state, started) = latch.update(cx, |latch, _| latch.resolve(fault.as_ref(), now_ms()));
        if let Some((ms, generation)) = started {
            latch.update(cx, |_, cx| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(ms)).await;
                    let _ = this.update(cx, |latch, cx| {
                        if latch.slow_elapsed(generation) {
                            cx.notify();
                        }
                    });
                })
                .detach();
            });
        }
        Panel::new(id, &state)
            .retry(move |event, window, cx| {
                latch.update(cx, |latch, cx| {
                    latch.retry();
                    cx.notify();
                });
                if let Some(retry) = &retry {
                    retry(event, window, cx);
                }
            })
            .content(move |_, _| content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn each_fault_holds_until_retry() {
        for (fault, expected) in [
            (Fault::Corrupt, PanelState::Corrupt { reason: "injected corrupt".into() }),
            (Fault::Missing, PanelState::Empty),
            (Fault::Stale { age_ms: 40 }, PanelState::Stale { since_ms: 960 }),
            (Fault::Offline, PanelState::Offline { reason: "injected offline".into() }),
            (Fault::Slow { ms: 100 }, PanelState::Loading),
        ] {
            let mut latch = FaultLatch::default();
            assert_eq!(latch.resolve(Some(&fault), 1000).0, expected, "{fault:?}");
            assert_eq!(latch.resolve(None, 2000).0, expected, "{fault:?} must hold after the fault clears");
            latch.retry();
            assert_eq!(latch.resolve(None, 2000).0, PanelState::Ready, "{fault:?}");
        }
        assert_eq!(FaultLatch::default().resolve(None, 0).0, PanelState::Ready);
    }

    #[test]
    fn a_caught_panic_shows_failed_until_retry() {
        let mut latch = FaultLatch::default();
        assert_eq!(latch.resolve(Some(&Fault::Panic), 0).0, PanelState::Ready);
        let (state, _) = latch.resolve(None, 0);
        assert!(matches!(state, PanelState::Failed { .. }), "{state:?}");
        latch.retry();
        assert_eq!(latch.resolve(None, 0).0, PanelState::Ready);
    }

    #[test]
    fn slow_starts_once_per_delay_and_ignores_replaced_timers() {
        let mut latch = FaultLatch::default();
        let slow = Fault::Slow { ms: 100 };
        let (_, first) = latch.resolve(Some(&slow), 0);
        let (_, generation) = first.expect("the first sight of a slow fault starts its delay");
        assert_eq!(latch.resolve(Some(&slow), 0).1, None, "the same delay is not restarted");
        assert!(latch.slow_elapsed(generation));
        assert_eq!(latch.resolve(Some(&slow), 0).0, PanelState::Ready);
        latch.retry();
        let (_, second) = latch.resolve(Some(&slow), 0);
        assert_ne!(second.map(|(_, g)| g), Some(generation));
        assert!(!latch.slow_elapsed(generation), "a timer from before the retry is ignored");
        assert_eq!(latch.resolve(Some(&slow), 0).0, PanelState::Loading);
        assert_eq!(FaultLatch::default().resolve(Some(&Fault::Slow { ms: 0 }), 0), (PanelState::Ready, None));
    }
}
