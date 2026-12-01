use super::*;
use crate::desktop::ux::seams::storage::{DiskSpace, FakeStorage, StorageService as _};
use gpui_kit::AppContext as _;
use std::{cell::{Cell, RefCell}, rc::Rc, time::UNIX_EPOCH};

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

/// connect_service arms the quota clock when a batch brings a quota reading (AM-2026-12-01-248
/// G7): with the home idle, the next redraw comes from that clock, when the countdown changes.
#[test]
fn a_quota_batch_through_connect_service_redraws_at_the_countdown() {
    isolated_probe(
        concat!(module_path!(), "::a_quota_batch_through_connect_service_redraws_at_the_countdown"),
        |home| quota_batch_probe(home.to_owned()),
        |_| {},
    );
}

/// Seconds from the probe's start to the countdown's first change: past startup, the tick that
/// drops the wish, and a whole idle tick after it.
const COUNTDOWN_CHANGE_S: u64 = 20;
/// The labels these probes watch read differently once a minute. When setup under load is still
/// going in the idle tick before one change, a probe measures a later change instead, so no fixed
/// wall-clock timeline decides its result (AM-2026-12-01-249 G9 c, d); this many are on offer.
const LATER_CHANGES: u64 = 2;
const MINUTE: Duration = Duration::from_secs(60);
/// What a probe's headless app may take past the last change it can measure: that change's check,
/// the engine's shutdown and the app's exit.
const PAST_LAST_CHANGE: Duration = Duration::from_secs(60);

/// No redraw for a whole engine tick: the last one, if any, is older than that.
fn quiet(last_redraw: Option<SystemTime>) -> bool {
    last_redraw.is_some_and(|at| at.elapsed().is_ok_and(|idle| idle > IDLE_POLL + Duration::from_secs(1)))
}

/// Waits until `settled` says the setup is done and the home is idle, then returns the first of
/// `changes` (ascending) from then on, so the whole idle tick before it comes after every setup
/// redraw. A home that has not settled by the idle tick before the last change gets that change,
/// and the probe's assertions report what was still redrawing.
async fn change_to_measure(
    cx: &mut gpui_kit::AsyncApp,
    changes: &[SystemTime],
    mut settled: impl FnMut(&mut gpui_kit::AsyncApp) -> bool,
) -> SystemTime {
    let last = *changes.last().expect("a change to measure");
    loop {
        let now = SystemTime::now();
        if settled(cx) {
            return changes.iter().copied().find(|change| *change >= now).unwrap_or(last);
        }
        if now + IDLE_POLL + Duration::from_secs(1) >= last {
            return last;
        }
        cx.background_executor().timer(Duration::from_millis(50)).await;
    }
}

fn quota_batch_probe(home: PathBuf) {
    let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    // The seconds at which the countdown reads one minute less, a minute apart.
    let changes: Vec<SystemTime> = (0..=LATER_CHANGES as u32)
        .map(|later| UNIX_EPOCH + Duration::from_secs(started.as_secs() + COUNTDOWN_CHANGE_S) + MINUTE * later)
        .collect();
    // A finished wish whose log holds a Claude reading of a used-up week that resets a minute after
    // the last change: "resets in 4 min" until the first change, then one minute less at each.
    let reset = started.as_secs() + COUNTDOWN_CHANGE_S + MINUTE.as_secs() * (LATER_CHANGES + 1);
    // The reading is seen now: an RFC 3339 UTC time from the `YYYYMMDD-HHMMSS` log stamp.
    let stamp = crate::desktop::model::facade::usage::log_stamp(started.as_secs() as i64, 0);
    let seen_at = format!("{}-{}-{}T{}:{}:{}Z", &stamp[..4], &stamp[4..6], &stamp[6..8], &stamp[9..11], &stamp[11..13], &stamp[13..15]);
    let goal = home.join("goals/s1.json");
    goal_file(&home, "s1", json!({"wish": "x", "status": "done", "amendments": []}));
    write(
        &home.join("logs/20261110-120000-wish-1.jsonl"),
        &format!(
            "{}\n{}\n{}\n",
            json!({"type": "system", "subtype": "init", "session_id": "s1"}),
            json!({"type": "user", "timestamp": seen_at}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"unifiedWindows": {
                "seven_day": {"utilization": 1.0, "resetsAt": reset, "status": "rejected"}}}}),
        ),
    );
    let budget = changes.last().unwrap().duration_since(SystemTime::now()).unwrap_or_default() + PAST_LAST_CHANGE;
    let (done, finished) = mpsc::channel();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            cx.set_global(crate::desktop::settings::Store::at(None));
            let mut state = state_with(vec![]);
            state.quota = Default::default();
            state.ux.seams.background = Some(Arc::new(crate::desktop::ux::seams::FakeBackground::new(true)));
            let state = cx.new(|_| state);
            // Every redraw: when it came, whether the Claude reading had reached the state, and
            // whether the wish was still there.
            let redraws = Rc::new(RefCell::new(Vec::<(SystemTime, bool, bool)>::new()));
            let seen = redraws.clone();
            cx.observe(&state, move |state, cx| {
                let state = state.read(cx);
                let wish = state.runs.iter().any(|run| run.session.as_ref() == "s1");
                seen.borrow_mut().push((SystemTime::now(), state.quota.claude.weekly.is_some(), wish));
            })
            .detach();
            connect_service(state.clone(), home, None, cx);
            // Following the wish reads its log in full, and the reading in it, at once.
            let followed = state.read(cx).backend.as_ref().map(|backend| backend.follow("s1"));
            cx.spawn(async move |cx| {
                let mut dropped = None;
                let change = change_to_measure(cx, &changes, |cx| {
                    // Once the reading is in, the wish goes, so only the quota clock is left to
                    // redraw: the engine keeps the reading and the home falls idle.
                    if dropped.is_none()
                        && cx.update(|cx| state.read(cx).quota.claude.weekly.is_some())
                        && std::fs::remove_file(&goal).is_ok()
                    {
                        dropped = Some(SystemTime::now());
                    }
                    // The reading can land before the wish is drawn, so the wish has gone once it
                    // was drawn and the last redraw no longer has it.
                    let redraws = redraws.borrow();
                    let gone = redraws.iter().any(|(_, _, wish)| *wish) && redraws.last().is_some_and(|(_, _, wish)| !wish);
                    dropped.is_some() && gone && quiet(redraws.last().map(|(at, ..)| *at))
                })
                .await;
                while SystemTime::now() < change + Duration::from_secs(3) {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                cx.update(|cx| {
                    if let Some(backend) = state.read(cx).backend.as_ref() {
                        backend.shutdown(Duration::from_secs(10));
                    }
                });
                let set_up = followed.is_some_and(|sent| sent.is_ok()) && dropped.is_some();
                let _ = done.send((set_up, change, redraws.borrow().clone()));
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    });
    let (set_up, change, redraws) = finished
        .recv_timeout(budget)
        .expect("the headless app finished its check");
    app.join().unwrap();
    assert!(set_up, "the backend must follow the wish, and its goal must go once the reading is in");
    let landed = redraws.iter().find(|(_, read, _)| *read).map(|(at, ..)| *at);
    let idle_from = change - (IDLE_POLL + Duration::from_secs(1));
    assert!(landed.is_some_and(|at| at < idle_from),
        "the Claude reading must reach the state before the home falls idle: {redraws:?}");
    assert!(!redraws.iter().any(|(at, ..)| *at >= idle_from && *at < change),
        "a whole engine tick before the countdown changes must pass with no redraw: {redraws:?}");
    assert!(redraws.iter().any(|(at, ..)| *at >= change && *at < change + Duration::from_secs(2)),
        "after a quota batch, the strip must be redrawn when its countdown changes: {redraws:?}");
}

/// A finished wish reads the same on every idle tick, so the engine pushes nothing and the window
/// is not redrawn. The open wish's last-activity line formats the wall clock when it is drawn, so
/// it is redrawn when that line changes (review of r14/idle-d).
#[test]
fn an_unchanged_wish_is_redrawn_only_when_its_activity_line_changes() {
    isolated_probe(
        concat!(module_path!(), "::an_unchanged_wish_is_redrawn_only_when_its_activity_line_changes"),
        |home| activity_line_probe(home.to_owned()),
        |_| {},
    );
}

/// Seconds from writing the wish to its last-activity line's first change: past the tick that
/// finds it, the reads that tick starts, and a whole idle tick after them.
const LINE_CHANGE_S: u64 = 25;
/// How long the empty home may take to go idle before the wish is written.
const STARTUP: Duration = Duration::from_secs(30);

fn activity_line_probe(home: PathBuf) {
    const WISH: &str = "w-1234567890123-abcdef";
    let (done, finished) = mpsc::channel();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            cx.set_global(crate::desktop::settings::Store::at(None));
            let mut state = state_with(vec![]);
            // A real home's state: the line reads the wall clock, not the demo's fixed one.
            state.ux = Default::default();
            state.ux.seams.background = Some(Arc::new(crate::desktop::ux::seams::FakeBackground::new(true)));
            let state = cx.new(|_| state);
            // Every redraw, when it came and what the open wish's last-activity line read then.
            let redraws = Rc::new(RefCell::new(Vec::<(SystemTime, Option<String>)>::new()));
            let seen = redraws.clone();
            cx.observe(&state, move |state, cx| {
                let state = state.read(cx);
                let now = state.ux.now_ms();
                let line = state.run().and_then(|run| state.ux.activity.get(&run.session)).map(|p| {
                    crate::desktop::model::facade::work::heartbeat_text(p.pulse(now), now, crate::desktop::i18n::Lang::En)
                });
                seen.borrow_mut().push((SystemTime::now(), line));
            })
            .detach();
            connect_service(state.clone(), home.clone(), None, cx);
            cx.spawn(async move |cx| {
                // Startup redraws first, then the empty home goes idle.
                let started = Instant::now();
                let last_redraw = || redraws.borrow().last().map(|(at, _)| *at);
                while !quiet(last_redraw()) && started.elapsed() < STARTUP {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                // A finished wish whose last signal is three minutes old at the first change: its
                // line reads "No signal for 2 min" until then, and one minute more at each change.
                let first = SystemTime::now() + Duration::from_secs(LINE_CHANGE_S);
                let first_ms = first.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
                let signal_ms = first_ms - 180_000;
                let first = UNIX_EPOCH + Duration::from_millis(first_ms as u64);
                let changes: Vec<SystemTime> = (0..=LATER_CHANGES as u32).map(|later| first + MINUTE * later).collect();
                goal_file(&home, "s1", json!({"wish": "x", "wish_id": WISH, "project": "proj", "status": "done", "amendments": []}));
                write(&home.join("logs/20261110-120000-wish-1.jsonl"), &format!("{}\n", json!({"type": "system", "subtype": "init", "session_id": "s1"})));
                write(
                    &home.join("orchestrate/proj").join(WISH).join("events.jsonl"),
                    &format!("{}\n", json!({"seq": 1, "ts": "", "ts_ms": signal_ms, "kind": "heartbeat", "wish": WISH, "module": null, "unit": null, "data": {}})),
                );
                // Settled once the wish and its lost signal are drawn and a whole tick passed.
                let change = change_to_measure(cx, &changes, |_| {
                    let redraws = redraws.borrow();
                    let shown = redraws.iter().any(|(_, line)| line.as_deref().is_some_and(|line| line.starts_with("No signal for")));
                    shown && quiet(redraws.last().map(|(at, _)| *at))
                })
                .await;
                while SystemTime::now() < change + Duration::from_secs(3) {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                }
                cx.update(|cx| {
                    if let Some(backend) = state.read(cx).backend.as_ref() {
                        backend.shutdown(Duration::from_secs(10));
                    }
                });
                let _ = done.send((signal_ms, change, redraws.borrow().clone()));
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    });
    let budget = STARTUP + Duration::from_secs(LINE_CHANGE_S) + MINUTE * LATER_CHANGES as u32 + PAST_LAST_CHANGE;
    let (signal_ms, change, redraws) = finished
        .recv_timeout(budget)
        .expect("the headless app finished its check");
    app.join().unwrap();
    // The line counts whole minutes since the last signal: one less just before `change`.
    let line = |at: SystemTime| {
        let at_ms = at.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        format!("No signal for {} min", (at_ms - signal_ms) / 60_000)
    };
    let (before, after) = (line(change - Duration::from_millis(1)), line(change));
    let idle_from = change - (IDLE_POLL + Duration::from_secs(1));
    assert!(redraws.iter().any(|(at, line)| *at < idle_from && line.as_deref() == Some(before.as_str())),
        "the wish and its last signal must reach the state before the home falls idle: {redraws:?}");
    assert!(!redraws.iter().any(|(at, _)| *at >= idle_from && *at < change),
        "a whole engine tick before the activity line changes must pass with no redraw: {redraws:?}");
    assert!(redraws.iter().any(|(at, line)| *at >= change && *at < change + Duration::from_secs(2)
            && line.as_deref() == Some(after.as_str())),
        "the open wish must be redrawn when its activity line changes: {redraws:?}");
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
