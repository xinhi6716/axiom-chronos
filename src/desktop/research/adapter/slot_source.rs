//! The feed side of the output Slots: polling, the unchanged fast path, and parking while no counted work
//! can write a Slot (AM-2026-12-01-246).
use super::{FeedValue, Slot};
use crate::{
    base::Res,
    desktop::data::{Cursor, Delta, Idle, Source},
};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    task::{Context, Poll, Waker},
};

/// Counts the work that may write an output Slot. A unit is counted when it is queued and finishes when its
/// [`Done`] drops, after its last write. A Slot read while every counted unit has finished stays final until
/// the next unit is counted, so feeds wait on [`Activity::after`] instead of polling.
#[derive(Default)]
pub(super) struct Activity {
    started: AtomicU64,
    finished: AtomicU64,
    parked: Mutex<Parked>,
}
#[derive(Default)]
struct Parked {
    next_id: u64,
    wakers: HashMap<u64, Waker>,
}
fn lock(parked: &Mutex<Parked>) -> MutexGuard<'_, Parked> {
    parked.lock().unwrap_or_else(|e| e.into_inner())
}

/// One counted unit of work; it finishes when this drops, on success, failure or unwind alike.
pub(super) struct Done(Arc<Activity>);
impl Drop for Done {
    fn drop(&mut self) {
        self.0.finished.fetch_add(1, Ordering::Release);
    }
}

impl Activity {
    /// Counts a unit before it is queued. Follow it with [`Activity::wake`] on the queueing thread; only work
    /// queued from inside another counted unit, whose count is still open, may skip the wake.
    pub(super) fn begin(self: &Arc<Self>) -> Done {
        self.started.fetch_add(1, Ordering::AcqRel);
        Done(self.clone())
    }
    /// Wakes the feeds parked on this activity. Never call it from the research worker or the session
    /// writer: the deterministic test scheduler rejects wakes from those OS threads.
    pub(super) fn wake(&self) {
        let wakers = std::mem::take(&mut lock(&self.parked).wakers);
        for waker in wakers.into_values() {
            waker.wake();
        }
    }
    /// `Some(started)` when every counted unit has finished. Read it before the Slot it vouches for.
    fn quiet(&self) -> Option<u64> {
        let finished = self.finished.load(Ordering::Acquire);
        let started = self.started.load(Ordering::Acquire);
        (started == finished).then_some(started)
    }
}

/// Resolves once a unit is counted after `seen`.
struct After {
    activity: Arc<Activity>,
    seen: u64,
    id: Option<u64>,
}
impl Future for After {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = &mut *self;
        let mut parked = lock(&this.activity.parked);
        if this.activity.started.load(Ordering::Acquire) != this.seen {
            if let Some(id) = this.id.take() {
                parked.wakers.remove(&id);
            }
            return Poll::Ready(());
        }
        let id = *this.id.get_or_insert_with(|| {
            parked.next_id += 1;
            parked.next_id
        });
        parked.wakers.insert(id, cx.waker().clone());
        Poll::Pending
    }
}
impl Drop for After {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            lock(&self.activity.parked).wakers.remove(&id);
        }
    }
}

pub(super) struct SlotSource<T> {
    slot: Slot<T>,
    previous: Option<(Cursor, T)>,
    activity: Option<Arc<Activity>>,
    /// What [`Activity::quiet`] said before the last Slot read.
    quiet: Option<u64>,
}
impl<T> SlotSource<T> {
    pub(super) fn new(slot: Slot<T>, activity: Option<Arc<Activity>>) -> Self {
        Self {
            slot,
            previous: None,
            activity,
            quiet: None,
        }
    }
    fn observe(&mut self) {
        self.quiet = self.activity.as_ref().and_then(|activity| activity.quiet());
    }
}
impl<T: FeedValue> Source<T> for SlotSource<T> {
    fn poll(&mut self, cursor: Cursor) -> Res<(Delta<T>, Cursor)> {
        self.observe();
        let inner = self.slot.0.lock().unwrap_or_else(|e| e.into_inner());
        let next = Cursor(inner.version);
        // A feed's cursor only ever names a version that polled Ok, so an equal one is unchanged.
        if cursor == next {
            return Ok((Delta::Unchanged, next));
        }
        let value = match inner.result.clone() {
            Ok(value) => value,
            Err(error) => T::capability(&error).ok_or(error)?,
        };
        drop(inner);
        let delta = match &self.previous {
            Some((prior_cursor, prior)) if *prior_cursor == cursor => {
                prior.append_delta(&value).map(Delta::Patch)
            }
            _ => None,
        }
        .unwrap_or_else(|| Delta::Replace(value.clone()));
        self.previous = Some((next, value));
        Ok((delta, next))
    }
    fn missing_is_empty(&self) -> bool {
        true
    }
    fn unchanged(&mut self, cursor: Cursor) -> bool {
        self.observe();
        self.slot.0.lock().unwrap_or_else(|e| e.into_inner()).version == cursor.0
    }
    fn idle(&mut self) -> Option<Idle> {
        let seen = self.quiet.take()?;
        let activity = self.activity.clone()?;
        Some(Box::pin(After {
            activity,
            seen,
            id: None,
        }))
    }
}
