//! The feed side of the output Slots: polling, the unchanged fast path, and parking while no counted work
//! can write a Slot (AM-2026-12-01-246).
use super::{FeedValue, Res, Slot};
use crate::desktop::data::{Cursor, Delta, Idle, Source};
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
        let stored = self.slot.lock();
        // The version is stored under this lock, so it names the value read here.
        let next = Cursor(self.slot.version());
        // A feed's cursor only ever names a version that polled Ok, so an equal one is unchanged.
        if cursor == next {
            return Ok((Delta::Unchanged, next));
        }
        let value = match stored.clone() {
            Ok(value) => value,
            Err(error) => T::capability(&error).ok_or(error)?,
        };
        drop(stored);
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
    /// Runs on the UI thread and takes no lock. A write in progress still reads as the version before it, and
    /// its unit is still counted, so the feed stays on its period and sees the write at a later check.
    fn unchanged(&mut self, cursor: Cursor) -> bool {
        self.observe();
        self.slot.version() == cursor.0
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

#[cfg(test)]
mod tests {
    use super::super::{FeedValue, Slot};
    use crate::desktop::data::{Cursor, Source};
    use std::{
        sync::{mpsc, Arc, Barrier},
        time::Duration,
    };

    /// A display whose comparison a test can hold open, which stops a writer inside `Slot::set`.
    #[derive(Clone, Default)]
    struct Held {
        value: u32,
        /// The writer meets the test at the first barrier once it is comparing, and waits at the second.
        hold: Option<Arc<[Barrier; 2]>>,
    }
    impl PartialEq for Held {
        fn eq(&self, other: &Self) -> bool {
            for hold in [&self.hold, &other.hold].into_iter().flatten() {
                hold[0].wait();
                hold[1].wait();
            }
            self.value == other.value
        }
    }
    impl FeedValue for Held {
        fn append_delta(&self, _newer: &Self) -> Option<Box<dyn FnOnce(&mut Self) + Send>> {
            None
        }
    }

    /// The feed runs `unchanged` on the UI thread before each periodic poll, so it must answer while the
    /// research worker is inside a write to the same Slot (AM-2026-12-01-248 G1).
    #[test]
    fn unchanged_does_not_wait_for_a_write_in_progress() {
        let slot = Slot::<Held>::default();
        let mut source = slot.source();
        let (_, cursor) = source.poll(Cursor(0)).expect("first poll");
        let hold = Arc::new([Barrier::new(2), Barrier::new(2)]);
        let writer = {
            let (slot, hold) = (slot.clone(), hold.clone());
            std::thread::spawn(move || {
                slot.replace(Held {
                    value: 1,
                    hold: Some(hold),
                })
            })
        };
        hold[0].wait();
        let (answer, answered) = mpsc::channel();
        let checker = std::thread::spawn(move || {
            let _ = answer.send(source.unchanged(cursor));
            source
        });
        let during_write = answered.recv_timeout(Duration::from_secs(10));
        hold[1].wait();
        writer.join().expect("writer");
        let mut source = checker.join().expect("checker");
        assert_eq!(
            during_write,
            Ok(true),
            "unchanged() waited for the research worker's write to the Slot"
        );
        assert!(!source.unchanged(cursor), "a finished write must show as a change");
    }
}
