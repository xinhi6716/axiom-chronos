use super::{
    faults::{self, Fault},
    Cursor, Delta, Idle, Snapshot, Source,
};
use crate::{
    base::{Failure, Res},
    desktop::components::panel::PanelState,
};
use gpui_kit::{App, AppContext, AsyncApp, Context, Entity, Subscription, Task};
use std::{
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    task::{Poll, Waker},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The shortest gap between two polls, whatever period the feed was given. A retry, a fault-plan change or
/// activation also polls after this gap rather than inside the update that asked for it.
const MIN_PERIOD_MS: u64 = 1;
/// Under the test scheduler, timers run on virtual time while a feed's deadline is real `Instant` time, so a
/// timed wait re-checks the deadline at least this often there, as every wait did before AM-2026-12-01-246.
/// On a real clock one timer to the deadline is exact.
const TEST_SLICE_MS: u64 = 50;

/// What one poll did to the feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// A newer reply had already won; this one was dropped.
    Superseded,
    /// Applied, and nothing an observer can show changed.
    Unchanged,
    /// Applied with a new value or a new panel state.
    Changed,
}
impl Applied {
    pub fn applied(self) -> bool {
        self != Self::Superseded
    }
    pub fn changed(self) -> bool {
        self == Self::Changed
    }
}

struct Inner<T> {
    generation: u64,
    applied: u64,
    cursor: Cursor,
    value: Option<Arc<T>>,
    version: u64,
    state: PanelState,
    updated_ms: Option<i64>,
    missing_is_empty: bool,
    stale_after: Option<Duration>,
}
pub struct FeedCore<T> {
    inner: Arc<Mutex<Inner<T>>>,
}
impl<T> Clone for FeedCore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}
impl<T: Clone> FeedCore<T> {
    pub fn new(missing_is_empty: bool, stale_after: Option<Duration>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                generation: 0,
                applied: 0,
                cursor: Cursor(0),
                value: None,
                version: 0,
                state: PanelState::Loading,
                updated_ms: None,
                missing_is_empty,
                stale_after,
            })),
        }
    }
    pub fn begin_poll(&self) -> u64 {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.generation = i
            .generation
            .checked_add(1)
            .expect("feed generation overflow");
        i.generation
    }
    pub fn cursor(&self) -> Cursor {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).cursor
    }
    pub fn snapshot(&self) -> Snapshot<T> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Snapshot {
            value: i.value.clone(),
            version: i.version,
            state: i.state.clone(),
            updated_ms: i.updated_ms,
        }
    }
    /// Observers redraw only on [`Applied::Changed`]: an unchanged poll used to notify too, so an idle window
    /// redrew on every feed tick (AM-2026-12-01-243).
    pub fn apply(
        &self,
        generation: u64,
        result: Res<(Delta<T>, Cursor)>,
        now_ms: i64,
        fault: Option<Fault>,
    ) -> Applied {
        let (value, updated, missing_is_empty, stale_after) = {
            let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if generation <= i.applied {
                return Applied::Superseded;
            }
            i.applied = generation;
            (
                i.value.clone(),
                i.updated_ms,
                i.missing_is_empty,
                i.stale_after,
            )
        };
        let forced_offline = matches!(fault, Some(Fault::Offline));
        let stale_since = match &fault {
            Some(Fault::Stale { age_ms }) => Some(now_ms.saturating_sub(*age_ms)),
            _ => None,
        };
        let fault = match fault {
            Some(Fault::Corrupt) => Some(Err(Failure::new("corrupt", "injected corrupt"))),
            Some(Fault::Missing) => Some(Err(Failure::new("missing", "injected missing"))),
            Some(Fault::Offline) => Some(Err(Failure::new("offline", "injected offline"))),
            _ => None,
        };
        let result = fault.unwrap_or(result);
        let (new_value, state, updated_ms, cursor) = if let Some(since_ms) = stale_since {
            (value, PanelState::Stale { since_ms }, updated, None)
        } else {
            match result {
                Ok((delta, cursor)) => {
                    let new_value = match delta {
                        Delta::Unchanged => value,
                        Delta::Replace(v) => Some(Arc::new(v)),
                        Delta::Patch(patch) => value.map(|v| {
                            let mut v = (*v).clone();
                            patch(&mut v);
                            Arc::new(v)
                        }),
                    };
                    let state = if new_value.is_some() {
                        PanelState::Ready
                    } else {
                        PanelState::Empty
                    };
                    let updated_ms = if new_value.is_some() {
                        Some(now_ms)
                    } else {
                        updated
                    };
                    (new_value, state, updated_ms, Some(cursor))
                }
                Err(e) => {
                    let kind = e.kind.as_str();
                    let expired = updated.zip(stale_after).is_some_and(|(then, limit)| {
                        now_ms.saturating_sub(then) > limit.as_millis().min(i64::MAX as u128) as i64
                    });
                    let state = match kind {
                        "missing" | "not_found" => {
                            if missing_is_empty {
                                PanelState::Empty
                            } else {
                                PanelState::Failed { reason: e.message }
                            }
                        }
                        "corrupt" | "corrupt_artifact" => PanelState::Corrupt { reason: e.message },
                        _ if expired && !forced_offline => PanelState::Stale {
                            since_ms: updated.unwrap(),
                        },
                        "offline" | "unreachable" => PanelState::Offline { reason: e.message },
                        _ => PanelState::Failed { reason: e.message },
                    };
                    (value, state, updated, None)
                }
            }
        };
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if i.applied != generation {
            return Applied::Superseded;
        }
        let same_value = match (&i.value, &new_value) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let changed = !same_value || i.state != state;
        let previous_value = std::mem::replace(&mut i.value, new_value);
        i.state = state;
        i.updated_ms = updated_ms;
        if let Some(cursor) = cursor {
            i.cursor = cursor;
        }
        i.version = i.version.checked_add(1).expect("feed version overflow");
        drop(i);
        drop(previous_value);
        if changed {
            Applied::Changed
        } else {
            Applied::Unchanged
        }
    }
}

pub(super) fn slow_delay(fault: &Option<Fault>) -> Option<Duration> {
    match fault {
        Some(Fault::Slow { ms }) => Some(Duration::from_millis(*ms)),
        _ => None,
    }
}
pub struct Feed<T> {
    core: FeedCore<T>,
    watcher: Entity<Watcher>,
    signal: Arc<Signal>,
}
impl<T> Clone for Feed<T> {
    fn clone(&self) -> Self {
        Self {
            core: self.core.clone(),
            watcher: self.watcher.clone(),
            signal: self.signal.clone(),
        }
    }
}
impl<T: Clone + Send + Sync + 'static> Feed<T> {
    /// Polls `source` every `every`. Between polls the loop waits on one timer, or, while the source
    /// says nothing can change ([`Source::idle`]) or the feed is inactive, on no timer at all. A retry, a
    /// fault-plan change or activation ends the wait at once and polls after the shortest gap
    /// (AM-2026-12-01-246).
    pub fn spawn(
        panel: &'static str,
        mut source: impl Source<T>,
        every: Duration,
        cx: &mut App,
    ) -> Self {
        let core = FeedCore::new(source.missing_is_empty(), source.stale_after());
        let weak_core = Arc::downgrade(&core.inner);
        let signal = Arc::new(Signal::new());
        let fault_signal = signal.clone();
        let faults = cx.observe_global::<faults::FaultPlan>(move |_| fault_signal.wake());
        let watcher = cx.new(|_| Watcher {
            signal: signal.clone(),
            _faults: faults,
        });
        let weak_watcher = watcher.downgrade();
        let worker = signal.clone();
        let gap = Duration::from_millis(MIN_PERIOD_MS);
        let period = every.max(gap);
        cx.spawn(async move |cx: &mut AsyncApp| {
            let slice = cx
                .background_executor()
                .is_test()
                .then(|| Duration::from_millis(TEST_SLICE_MS));
            let mut next = Instant::now();
            // The fault the last completed poll ran under; None until the first poll completes.
            let mut settled: Option<Option<Fault>> = None;
            let mut forced = false;
            loop {
                let Some(inner) = weak_core.upgrade() else {
                    break;
                };
                let core = FeedCore { inner };
                if worker.take() {
                    drop(core);
                    cx.background_executor().timer(gap).await;
                    forced = true;
                    continue;
                }
                let hidden = settled.is_some() && !worker.active();
                if !forced && (hidden || Instant::now() < next) {
                    drop(core);
                    let idle = (!hidden && settled == Some(None))
                        .then(|| source.idle())
                        .flatten();
                    let timer = (!hidden && idle.is_none()).then(|| {
                        let remaining = next.saturating_duration_since(Instant::now());
                        let wait = slice.map_or(remaining, |slice| remaining.min(slice));
                        cx.background_executor().timer(wait)
                    });
                    if worker.wait(idle, timer).await == Woke::Source {
                        next = Instant::now();
                    }
                    continue;
                }
                let skippable = !std::mem::take(&mut forced);
                let fault = cx.update(|cx| faults::active(panel, cx));
                if skippable
                    && fault.is_none()
                    && settled == Some(None)
                    && source.unchanged(core.cursor())
                {
                    next = Instant::now() + period;
                    continue;
                }
                let generation = core.begin_poll();
                let cursor = core.cursor();
                if let Some(delay) = slow_delay(&fault) {
                    cx.background_executor().timer(delay).await;
                }
                let polled_under = fault.clone();
                let (returned, applied) = cx
                    .background_spawn(async move {
                        let result = source.poll(cursor);
                        let now = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis()
                            .min(i64::MAX as u128) as i64;
                        (source, core.apply(generation, result, now, fault))
                    })
                    .await;
                source = returned;
                settled = Some(polled_under);
                if applied.changed() {
                    if let Some(watcher) = weak_watcher.upgrade() {
                        let _ = cx.update(|cx| watcher.update(cx, |_, cx| cx.notify()));
                    }
                }
                next = Instant::now() + period;
            }
        })
        .detach();
        Self {
            core,
            watcher,
            signal,
        }
    }
    pub fn snapshot(&self) -> Snapshot<T> {
        self.core.snapshot()
    }
    /// Polls after the shortest gap, whatever is left of the period. Call it on the UI thread.
    pub fn retry(&self) {
        self.signal.wake();
    }
    /// An inactive feed stops polling until it is activated again, which polls after the shortest gap. It
    /// keeps its last value, and a feed made inactive before its first poll completes still completes that
    /// poll, so it always holds a value. Call it on the UI thread.
    pub fn set_active(&self, active: bool) {
        if self.signal.active.swap(active, Ordering::AcqRel) != active && active {
            self.signal.wake();
        }
    }
    pub fn observe<V: 'static>(&self, cx: &mut Context<V>) {
        cx.observe(&self.watcher, |_, _, cx| cx.notify()).detach();
    }
}

/// What observers watch. It drops with the last [`Feed`] handle, which ends the feed's loop.
struct Watcher {
    signal: Arc<Signal>,
    _faults: Subscription,
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.signal.wake();
    }
}

/// What ended a feed's wait between polls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Woke {
    Signal,
    Source,
    Timer,
}

/// Ends a feed's wait at once: a retry, a fault-plan change, activation, or the feed being dropped. Every
/// caller runs on the UI thread, because the deterministic test scheduler rejects wakes from other threads.
struct Signal {
    poll_now: AtomicBool,
    active: AtomicBool,
    waker: Mutex<Option<Waker>>,
}
impl Signal {
    fn new() -> Self {
        Self {
            poll_now: AtomicBool::new(false),
            active: AtomicBool::new(true),
            waker: Mutex::new(None),
        }
    }
    fn wake(&self) {
        self.poll_now.store(true, Ordering::Release);
        let waker = self.waker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
    fn take(&self) -> bool {
        self.poll_now.swap(false, Ordering::AcqRel)
    }
    fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    /// Waits for this signal, the source's idle future or the timer, whichever comes first.
    fn wait(
        &self,
        mut idle: Option<Idle>,
        mut timer: Option<Task<()>>,
    ) -> impl Future<Output = Woke> + '_ {
        std::future::poll_fn(move |cx| {
            {
                let mut waker = self.waker.lock().unwrap_or_else(|e| e.into_inner());
                if !waker.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
                    *waker = Some(cx.waker().clone());
                }
            }
            if self.poll_now.load(Ordering::Acquire) {
                Poll::Ready(Woke::Signal)
            } else if idle.as_mut().is_some_and(|idle| idle.as_mut().poll(cx).is_ready()) {
                Poll::Ready(Woke::Source)
            } else if timer.as_mut().is_some_and(|timer| Pin::new(timer).poll(cx).is_ready()) {
                Poll::Ready(Woke::Timer)
            } else {
                Poll::Pending
            }
        })
    }
}
