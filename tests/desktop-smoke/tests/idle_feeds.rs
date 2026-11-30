//! Idle wake-ups of background feeds (AM-2026-12-01-246): a window with nothing new to show must
//! not keep polling. The idle_cpu gate measures the cost; these tests pin the behaviour behind it.
mod research_support;
use axiom::desktop::{
    components::panel::PanelState,
    research::{
        adapter::{ResearchAdapter, ResearchFeeds},
        ResearchSeams,
    },
    ux::seams::research::ResearchPort as _,
};
use gpui_kit::{PlatformDispatcher as _, TestAppContext};
use research_support::fixture_copy;
use std::time::{Duration, Instant};

/// One step of the fault_matrix clock: 60 ms of virtual time, then 55 ms of real time, because feeds
/// measure their period with `std::time::Instant`.
fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(55));
}

/// Whether anything is left for the scheduler to run: a runnable task or an armed timer.
fn wakes_pending(cx: &mut TestAppContext) -> bool {
    cx.run_until_parked();
    cx.executor()
        .dispatcher()
        .as_test()
        .expect("test dispatcher")
        .scheduler()
        .has_pending_tasks()
}

fn versions(feeds: &ResearchFeeds) -> [u64; 6] {
    [
        feeds.page.snapshot().version,
        feeds.map.snapshot().version,
        feeds.sources.snapshot().version,
        feeds.evidence.snapshot().version,
        feeds.dataset.snapshot().version,
        feeds.exports.snapshot().version,
    ]
}

fn states(feeds: &ResearchFeeds) -> [PanelState; 6] {
    [
        feeds.page.snapshot().state,
        feeds.map.snapshot().state,
        feeds.sources.snapshot().state,
        feeds.evidence.snapshot().state,
        feeds.dataset.snapshot().state,
        feeds.exports.snapshot().state,
    ]
}

fn idle_research(cx: &mut TestAppContext) -> (ResearchAdapter, ResearchFeeds) {
    let adapter = ResearchAdapter::new(ResearchSeams::default(), None);
    let feeds = cx.update(|cx| adapter.feeds(cx));
    let deadline = Instant::now() + Duration::from_secs(30);
    cx.run_until_parked();
    while states(&feeds).contains(&PanelState::Loading) {
        assert!(Instant::now() < deadline, "research feeds never left Loading: {:?}", states(&feeds));
        tick(cx);
    }
    (adapter, feeds)
}

#[gpui_kit::test]
fn idle_research_feed_does_not_repoll(cx: &mut TestAppContext) {
    let (_adapter, feeds) = idle_research(cx);
    let settled = versions(&feeds);
    for _ in 0..20 {
        tick(cx);
    }
    assert_eq!(versions(&feeds), settled, "an unchanged Slot was polled again");
}

#[gpui_kit::test]
fn quiet_research_feeds_schedule_no_wake(cx: &mut TestAppContext) {
    let (adapter, feeds) = idle_research(cx);
    assert!(
        !wakes_pending(cx),
        "research feeds kept a wake-up scheduled while the research worker was quiet"
    );
    // Work sent after the quiet period still reaches every feed: the send wakes them.
    let root = fixture_copy("rram");
    let blank = feeds.map.snapshot().value;
    adapter.open(root.join("project"), Some(root.join("store")));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        tick(cx);
        let map = feeds.map.snapshot();
        if map.state == PanelState::Ready && map.value != blank {
            break;
        }
        assert!(Instant::now() < deadline, "the opened research never reached the map feed: {:?}", map.state);
    }
    assert!(
        !states(&feeds).contains(&PanelState::Loading),
        "every research feed must hold a value after the open: {:?}",
        states(&feeds)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while wakes_pending(cx) {
        assert!(
            Instant::now() < deadline,
            "research feeds kept waking after the research worker went quiet again"
        );
        tick(cx);
    }
}
