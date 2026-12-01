//! What the Shell keeps running while it draws something else (AM-2026-12-01-248): the settings
//! feed polls only while Settings is drawn, and a window mode chosen under a close prompt is
//! applied once that prompt closes.
mod ux_support;

use axiom::desktop::{
    components::POLL_INTERVAL,
    demo,
    i18n::Lang,
    model::Screen,
    settings::{self, FocusPanel, WindowMode},
    ux::seams::{BackgroundService, FakeBackground, FastCost, TurnPolicy, TurnSettings},
};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext, VisualTestContext};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// AXIOM_HOME is process-global, and the Settings screen reads it when the Shell is built and on
/// every poll of its feed, so a test that draws Settings keeps a temporary home of its own.
static HOME_LOCK: Mutex<()> = Mutex::new(());
struct Home {
    _lock: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    prior: Option<std::ffi::OsString>,
}
impl Home {
    fn new() -> Self {
        let lock = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("temporary Axiom home");
        let prior = std::env::var_os("AXIOM_HOME");
        std::env::set_var("AXIOM_HOME", dir.path());
        Self { _lock: lock, dir, prior }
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

/// 60 ms of virtual time, then 55 ms of real time, because feeds measure their period with
/// `std::time::Instant`.
fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(55));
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

/// Ticks until the settings feed has polled more than `after` times.
fn polls_after(cx: &mut TestAppContext, policy: &CountingPolicy, after: usize, message: &str) {
    let deadline = Instant::now() + POLL_INTERVAL * 20;
    while policy.reads() <= after {
        assert!(Instant::now() < deadline, "{message}");
        tick(cx);
    }
}

/// Ticks for longer than two settings periods and checks the feed did not poll.
fn stays_quiet(cx: &mut TestAppContext, policy: &CountingPolicy, message: &str) {
    let before = policy.reads();
    for _ in 0..20 {
        tick(cx);
    }
    assert_eq!(policy.reads(), before, "{message}");
}

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle, id: &str) -> bool {
    let id: ElementId = id.to_owned().into();
    cx.update_window(window, |_, window, _| window.try_find(id.clone()).is_some())
        .unwrap()
}

fn set_mode(cx: &mut TestAppContext, mode: WindowMode) {
    cx.update(|cx| {
        settings::set_mode(mode, cx);
    });
    cx.run_until_parked();
}

/// Focus draws Run whatever screen is current, so Settings left as the current screen is not on
/// screen and its feed must not poll; the mode alone decides that when a close prompt holds the
/// screen where it was (AM-2026-12-01-248 G2).
#[gpui_kit::test]
fn settings_left_current_under_focus_does_not_poll(cx: &mut TestAppContext) {
    let home = Home::new();
    assert_eq!(settings::axiom_home().ok().as_deref(), Some(home.dir.path()),
        "the Settings screen this test draws must read a temporary home of its own");
    let policy = Arc::new(CountingPolicy::default());
    let mut state = demo::state();
    state.ux.seams.turn_policy = Some(policy.clone());
    // Without a background service, closing asks to stop the running demo wishes.
    state.ux.seams.background = None;
    let (window, state) = ux_support::open(cx, Lang::En, state, Screen::Doctor);
    polls_after(cx, &policy, 0, "the settings feed must poll once at start");
    polls_after(cx, &policy, policy.reads(), "Settings on screen keeps polling");

    // The close prompt holds the screen, so only the mode change says Settings is gone.
    assert!(!VisualTestContext::from_window(window, cx).simulate_close(), "running wishes ask before closing");
    cx.run_until_parked();
    set_mode(cx, WindowMode::Focus(FocusPanel::Graph));
    assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Doctor, "the close prompt holds the screen");
    stays_quiet(cx, &policy, "Focus draws Run, so Settings left as the current screen must not poll");

    cx.update_window(window, |_, window, cx| window.click("keep-working", cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Run, "closing the prompt applies Focus");
    // In Focus, Open Settings in the palette or a setup toast still makes Settings the current screen.
    state.update(cx, |s, cx| s.set_view(Screen::Doctor, cx));
    cx.run_until_parked();
    stays_quiet(cx, &policy, "Focus draws Run, so opening Settings under it must not poll");

    // Back in the full window, the same screen is drawn again, with no change to AppState.
    let hidden = policy.reads();
    set_mode(cx, WindowMode::Full);
    assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Doctor);
    polls_after(cx, &policy, hidden, "leaving Focus onto Settings must poll again");
}

/// F6 stopped notifying unchanged Store edits, which used to re-run `apply_wanted` after the
/// background-close prompt; its Cancel and its close now apply the mode themselves, as the
/// quit prompt's Keep working does (AM-2026-12-01-248 G5).
#[gpui_kit::test]
fn a_mode_chosen_under_the_background_close_prompt_applies_when_it_closes(cx: &mut TestAppContext) {
    // The Shell builds the Settings screen, which reads AXIOM_HOME, so this test holds the lock too.
    let _home = Home::new();
    let mut initial = demo::state();
    initial.ux.seams.background = Some(Arc::new(FakeBackground::new(true)) as Arc<dyn BackgroundService>);
    let (window, state) = ux_support::open(cx, Lang::En, initial, Screen::Wishes);
    for close in ["cancel", "escape"] {
        assert!(!VisualTestContext::from_window(window, cx).simulate_close(), "running wishes ask before closing");
        cx.run_until_parked();
        assert!(shown(cx, window, "close-keeps-working"), "the background-close prompt is open ({close})");
        set_mode(cx, WindowMode::Focus(FocusPanel::Graph));
        assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Wishes, "the prompt holds the mode back ({close})");
        cx.update_window(window, |_, window, cx| match close {
            "cancel" => window.click("keep-open", cx),
            _ => window.press("escape", cx),
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!shown(cx, window, "close-keeps-working"), "the prompt closed ({close})");
        assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Run,
            "the Focus chosen under the background-close prompt must apply once it closes ({close})");
        set_mode(cx, WindowMode::Full);
        state.update(cx, |s, cx| s.set_view(Screen::Wishes, cx));
        cx.run_until_parked();
    }
}
