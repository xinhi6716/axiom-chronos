use super::*;
use crate::desktop::ux::seams::storage::{DiskSpace, FakeStorage, StorageService as _};
use gpui_kit::AppContext as _;
use std::{cell::Cell, rc::Rc};

/// The strip's low-disk notice reads the disk when it is drawn, and idle engine ticks no longer
/// redraw the app (AM-2026-12-01-246 F5), so the disk filling up in an idle home must still reach
/// the UI.
#[test]
fn the_disk_filling_up_in_an_idle_home_reaches_the_strip() {
    isolated_probe(
        concat!(module_path!(), "::the_disk_filling_up_in_an_idle_home_reaches_the_strip"),
        |home| disk_probe(home.to_owned()),
        |_| {},
    );
}

fn disk_probe(home: PathBuf) {
    let healthy = DiskSpace { free_bytes: 64 << 30, total_bytes: 512 << 30 };
    let low = DiskSpace { free_bytes: 1 << 30, total_bytes: 512 << 30 };
    let (done, finished) = mpsc::channel();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            cx.set_global(crate::desktop::settings::Store::at(None));
            let storage = Arc::new(FakeStorage::new(vec![], Some(healthy)));
            let mut state = state_with(vec![]);
            state.ux.seams.storage = Some(storage.clone());
            state.ux.seams.background = Some(Arc::new(crate::desktop::ux::seams::FakeBackground::new(true)));
            let state = cx.new(|_| state);
            // A notify redraws the strip, which reads the disk through the storage seam.
            let last_redraw = Rc::new(Cell::new(None::<Instant>));
            let redrawn_low = Rc::new(Cell::new(false));
            let (redraw, seen, probe) = (last_redraw.clone(), redrawn_low.clone(), storage.clone());
            cx.observe(&state, move |_, _| {
                redraw.set(Some(Instant::now()));
                if probe.space() == Some(low) {
                    seen.set(true);
                }
            })
            .detach();
            connect_service(state.clone(), home, None, cx);
            cx.spawn(async move |cx| {
                // Startup redraws first, then the home goes idle: a whole engine tick passes with
                // no redraw.
                let started = Instant::now();
                while last_redraw.get().is_none_or(|at| at.elapsed() <= IDLE_POLL + Duration::from_secs(1))
                    && started.elapsed() < Duration::from_secs(30)
                {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                storage.set_space(low);
                let filled = Instant::now();
                while !redrawn_low.get() && filled.elapsed() < Duration::from_secs(12) {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                cx.update(|cx| {
                    if let Some(backend) = state.read(cx).backend.as_ref() {
                        backend.shutdown(Duration::from_secs(10));
                    }
                });
                let _ = done.send(redrawn_low.get());
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    });
    let reached = finished
        .recv_timeout(Duration::from_secs(60))
        .expect("the headless app finished its check");
    app.join().unwrap();
    assert!(reached, "the disk filling up in an idle home never reached the strip");
}

/// Idle engine ticks no longer redraw the app (AM-2026-12-01-246 F5), so the quota clock must
/// notify AppState itself when a countdown on the strip next changes. The clock it reads is held
/// 100 ms before that change, so neither setup time nor the fractional second can move the change
/// out of the wait (AM-2026-12-01-248 G6).
#[test]
fn the_quota_clock_redraws_when_a_countdown_label_changes() {
    const NOW: i64 = 1_704_067_200;
    let (done, finished) = mpsc::channel();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            let mut state = crate::desktop::demo::state_at(NOW);
            let weekly = state.quota.codex.weekly.as_mut().unwrap();
            weekly.used = 1.0;
            // "resets in 2 min" until NOW + 1, then "1 min".
            weekly.resets_at = Some(NOW + 61);
            let state = cx.new(|_| state);
            let notified = Rc::new(Cell::new(0));
            let seen = notified.clone();
            cx.observe(&state, move |_, _| seen.set(seen.get() + 1)).detach();
            let held = || Duration::from_secs(NOW as u64) + Duration::from_millis(900);
            let clock = quota_clock(state.downgrade(), held, cx);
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
            let clock = quota_clock(state.downgrade(), crate::desktop::quota::wall_clock, cx);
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
