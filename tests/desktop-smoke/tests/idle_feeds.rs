//! Idle wake-ups of background feeds (AM-2026-12-01-246): a window with nothing new to show must
//! not keep polling. The idle_cpu gate measures the cost; these tests pin the behaviour behind it.
mod research_support;
use axiom::desktop::{
    components::panel::PanelState,
    demo, i18n,
    model::Screen,
    research::{
        adapter::{ResearchAdapter, ResearchFeeds},
        ResearchSeams,
    },
    theme,
    ux::{
        seams::{research::ResearchPort as _, FastCost, TurnPolicy, TurnSettings},
        Page,
    },
    Shell, Store,
};
use gpui_kit::{
    component::ThemeMode, px, size, AppContext as _, Bounds, Point,
    TestAppContext, WindowBounds, WindowOptions,
};
use research_support::fixture_copy;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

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

#[derive(Default)]
struct CountingPolicy {
    fast_cost_reads: AtomicUsize,
}
impl CountingPolicy {
    fn reads(&self) -> usize {
        self.fast_cost_reads.load(Ordering::SeqCst)
    }
}
impl TurnPolicy for CountingPolicy {
    fn current(&self) -> TurnSettings {
        TurnSettings::default()
    }
    fn set_extreme(&self, _on: bool) -> TurnSettings {
        TurnSettings::default()
    }
    fn begin_turn(&self) -> TurnSettings {
        TurnSettings::default()
    }
    /// The settings feed reads this once per poll, so the count is the number of settings polls.
    fn fast_cost(&self) -> Option<FastCost> {
        self.fast_cost_reads.fetch_add(1, Ordering::SeqCst);
        None
    }
}

/// AXIOM_HOME is process-global: the settings page reads it when the Shell is built.
static HOME_LOCK: Mutex<()> = Mutex::new(());
struct Home {
    _lock: std::sync::MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    prior: Option<std::ffi::OsString>,
}
impl Home {
    fn new() -> Self {
        let lock = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("temporary Axiom home");
        let prior = std::env::var_os("AXIOM_HOME");
        std::env::set_var("AXIOM_HOME", dir.path());
        Self { _lock: lock, _dir: dir, prior }
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        match &self.prior {
            Some(prior) => std::env::set_var("AXIOM_HOME", prior),
            None => std::env::remove_var("AXIOM_HOME"),
        }
    }
}

#[gpui_kit::test]
fn hidden_settings_screen_does_not_poll(cx: &mut TestAppContext) {
    let _home = Home::new();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let policy = Arc::new(CountingPolicy::default());
    let mut state = demo::state();
    state.ux.seams.turn_policy = Some(policy.clone());
    state.ux.page = Some(Page::Research);
    let state = cx.new(|_| state);
    let shell_state = state.clone();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(1440.), px(900.)),
        })),
        ..Default::default()
    };
    cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Shell::new(shell_state, false, window, cx))
        })
    })
    .expect("open Shell");
    let deadline = Instant::now() + Duration::from_secs(10);
    cx.run_until_parked();
    while policy.reads() == 0 {
        assert!(Instant::now() < deadline, "the settings feed must poll once at start");
        tick(cx);
    }
    let at_ready = policy.reads();
    for _ in 0..20 {
        tick(cx);
    }
    assert_eq!(policy.reads(), at_ready, "hidden settings screen kept polling");
    // Opening Settings polls after the shortest gap, without waiting for the settings period.
    state.update(cx, |state, cx| {
        state.ux.page = None;
        state.set_view(Screen::Doctor, cx);
    });
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(policy.reads() > at_ready, "showing Settings must poll the settings feed at once");
}
