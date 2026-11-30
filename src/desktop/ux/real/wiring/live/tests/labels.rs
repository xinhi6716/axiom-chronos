use super::*;
use gpui_kit::AppContext as _;
use std::{cell::Cell, rc::Rc};

/// Idle engine ticks no longer redraw the app (AM-2026-12-01-246 F5), so the quota clock must
/// notify AppState itself when a countdown on the strip next changes.
#[test]
fn the_quota_clock_redraws_when_a_countdown_label_changes() {
    let (done, finished) = mpsc::channel();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            let now = SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let mut state = crate::desktop::demo::state_at(now);
            let weekly = state.quota.codex.weekly.as_mut().unwrap();
            weekly.used = 1.0;
            // "resets in 2 min" now, "1 min" from the next whole second.
            weekly.resets_at = Some(now + 61);
            let state = cx.new(|_| state);
            let notified = Rc::new(Cell::new(0));
            let seen = notified.clone();
            cx.observe(&state, move |_, _| seen.set(seen.get() + 1)).detach();
            let clock = quota_clock(state.downgrade(), cx);
            let started = Instant::now();
            cx.spawn(async move |cx| {
                while notified.get() == 0 && started.elapsed() < Duration::from_secs(5) {
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }
                drop((clock, state));
                let _ = done.send(notified.get());
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    });
    let notified = finished
        .recv_timeout(Duration::from_secs(30))
        .expect("the headless app finished its check");
    app.join().unwrap();
    assert!(notified >= 1, "the quota strip was not redrawn when its countdown changed");
}

#[test]
fn the_quota_clock_stops_when_nothing_on_the_strip_waits_on_the_clock() {
    let (done, finished) = mpsc::channel();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            let mut state = crate::desktop::demo::state();
            state.quota = Default::default();
            let state = cx.new(|_| state);
            let clock = quota_clock(state.downgrade(), cx);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let _ = done.send(clock.is_ready());
                drop(state);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    });
    let ended = finished
        .recv_timeout(Duration::from_secs(30))
        .expect("the headless app finished its check");
    app.join().unwrap();
    assert!(ended, "with no quota data the clock must end instead of keeping a timer");
}
