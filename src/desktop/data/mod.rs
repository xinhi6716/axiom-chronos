#[cfg(test)]
mod accept;
pub mod fault_panel;
pub mod faults;
pub mod feed;
pub mod io;
pub mod outbox;
pub mod outboxes;

use crate::base::Res;
use crate::desktop::components::panel::PanelState;
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub struct Snapshot<T> {
    pub value: Option<Arc<T>>,
    pub version: u64,
    pub state: PanelState,
    pub updated_ms: Option<i64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor(pub u64);
pub enum Delta<T> {
    Unchanged,
    Replace(T),
    Patch(Box<dyn FnOnce(&mut T) + Send>),
}
/// What a feed waits on, instead of its period, while its source knows its value cannot change.
pub type Idle = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;
pub trait Source<T>: Send + 'static {
    fn poll(&mut self, cursor: Cursor) -> Res<(Delta<T>, Cursor)>;
    fn missing_is_empty(&self) -> bool {
        true
    }
    fn stale_after(&self) -> Option<Duration> {
        None
    }
    /// A cheap check the feed runs on the UI thread before a periodic poll: true only when `poll(cursor)`
    /// would return `Delta::Unchanged` and the same cursor, so the feed skips the poll.
    fn unchanged(&mut self, _cursor: Cursor) -> bool {
        false
    }
    /// After a poll or an `unchanged` check, a future that resolves once the value may change again, for a
    /// source that can tell. The feed waits on it with no timer. None keeps the feed on its period.
    fn idle(&mut self) -> Option<Idle> {
        None
    }
}
pub use fault_panel::FaultPanel;
pub use feed::Feed;
pub use outbox::{Outbox, Outcome, Ticket, TicketState};
pub use outboxes::{approval_outbox_for, interjection_outbox_for, unit_action_outbox_for};

/// Call once for each newly received orchestrator event, immediately before
/// `Projection::apply` in `desktop/live/feed.rs::Feed::poll`.
pub use super::perf::event_received;
/// Call when an animation a frame-time scenario measures begins: the wish launch, a write's traversal.
pub fn motion_started(name: &str) {
    super::perf::motion_started(name);
}
/// A transcript feed's source that tells the perf recorder of each newer item it delivers: `sequences` reads
/// the items' sequence numbers from a value, and `source` names the feed in the record.
pub(crate) fn transcript_source<T: 'static>(
    inner: impl Source<T>,
    source: &'static str,
    sequences: impl Fn(&T) -> Vec<u64> + Send + 'static,
) -> impl Source<T> {
    super::perf::TranscriptSource::new(inner, source, sequences)
}
/// The record a perf fixture asks the `source` view to open, while the perf recorder runs with one.
pub(crate) fn perf_fixture_target(source: &str) -> Option<String> {
    super::perf::fixture_target(source)
}
/// Call when the Paper progress feed delivers a changed pass list, numbered by `seq`.
pub(crate) fn paper_progress(seq: u64) {
    super::perf::paper_progress(seq);
}
