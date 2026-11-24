use super::*;
use crate::usage::pools::{self, Pool, PoolStrip};
#[cfg(windows)]
use gpui_kit::AppContext;
use std::panic::{catch_unwind, AssertUnwindSafe};

pub(in crate::desktop) fn with_app(test: impl FnOnce(&mut App) + Send + 'static) {
    static APP_LOCK: Mutex<()> = Mutex::new(());
    let _lock = APP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // The Windows platform must run and quit on its creating thread, even on failure.
    std::thread::spawn(move || {
        let result = Arc::new(Mutex::new(None));
        let outcome = result.clone();
        gpui_kit::platform::headless().run(move |cx| {
            *outcome.lock().unwrap() = Some(catch_unwind(AssertUnwindSafe(|| test(cx))));
            cx.spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
        if let Err(panic) = result
            .lock()
            .unwrap()
            .take()
            .expect("app callback did not run")
        {
            std::panic::resume_unwind(panic);
        };
    })
    .join()
    .unwrap();
}

fn used_tokens(cx: &App, pool: Pool) -> Option<u64> {
    cx.try_global::<PoolStrip>()?
        .0
        .iter()
        .find(|status| status.pool == pool)?
        .used_tokens
}

#[test]
fn pools_refresh_publishes_charged_pool() {
    with_app(|cx| {
        let home = tempfile::tempdir().unwrap();
        pools::charge(
            home.path(),
            pools::HYDROGEN_XHIGH,
            Some(12_300),
            None,
            "test",
        )
        .unwrap();
        let mut state = tests::state_with(vec![]);

        apply_batch(
            &mut state,
            vec![
                Update::Quota(Quotas::default()),
                Update::Pools(quota::pool_snapshot(home.path(), 0)),
            ],
            cx,
        );

        assert!(state.feeds.quota.loaded);
        assert_eq!(
            used_tokens(cx, Pool::HydrogenFlash),
            Some(12_300),
            "live refresh must publish the charged pool"
        );
    });
}

#[test]
fn pools_refresh_keeps_hydrogen_flash_argon_and_neon_separate() {
    with_app(|cx| {
        let home = tempfile::tempdir().unwrap();
        for (model, tokens) in [
            (pools::HYDROGEN_XHIGH, 100),
            ("gemini-3.8-flash", 25),
            ("gemini-4-argon-high", 900),
            ("gemini-4-neon-high", 275),
        ] {
            pools::charge(home.path(), model, Some(tokens), None, "test").unwrap();
        }
        let mut state = tests::state_with(vec![]);

        apply_batch(
            &mut state,
            vec![
                Update::Quota(Quotas::default()),
                Update::Pools(quota::pool_snapshot(home.path(), 0)),
            ],
            cx,
        );

        assert_eq!(cx.try_global::<PoolStrip>().unwrap().0.len(), Pool::ALL.len());
        assert_eq!(used_tokens(cx, Pool::HydrogenFlash), Some(125));
        assert_eq!(used_tokens(cx, Pool::Argon), Some(900));
        assert_eq!(used_tokens(cx, Pool::Neon), Some(275));

        pools::charge(home.path(), "gemini-4-argon-high", Some(50), None, "test").unwrap();
        apply_batch(
            &mut state,
            vec![
                Update::Quota(Quotas::default()),
                Update::Pools(quota::pool_snapshot(home.path(), 0)),
            ],
            cx,
        );

        assert_eq!(used_tokens(cx, Pool::HydrogenFlash), Some(125));
        assert_eq!(used_tokens(cx, Pool::Argon), Some(950));
        assert_eq!(used_tokens(cx, Pool::Neon), Some(275));
    });
}

#[test]
fn pools_refresh_without_quota_change_publishes_updated_snapshot() {
    with_app(|cx| {
        let home = tempfile::tempdir().unwrap();
        let mut state = tests::state_with(vec![]);
        pools::charge(home.path(), pools::HYDROGEN_XHIGH, Some(100), None, "test").unwrap();
        apply_batch(
            &mut state,
            vec![
                Update::Quota(Quotas::default()),
                Update::Pools(quota::pool_snapshot(home.path(), 0)),
            ],
            cx,
        );
        assert_eq!(used_tokens(cx, Pool::HydrogenFlash), Some(100));
        let quota = state.quota.clone();

        pools::charge(home.path(), pools::HYDROGEN_XHIGH, Some(23), None, "test").unwrap();
        apply_batch(
            &mut state,
            vec![
                Update::CodexSlots(Some(2)),
                Update::Pools(quota::pool_snapshot(home.path(), 0)),
            ],
            cx,
        );

        assert_eq!(state.quota, quota);
        assert_eq!(state.codex_slots, Some(2));
        assert_eq!(used_tokens(cx, Pool::HydrogenFlash), Some(123));
        assert_eq!(used_tokens(cx, Pool::Argon), Some(0));
    });
}

#[test]
fn foreground_publishes_last_snapshot_after_ledger_removed() {
    with_app(|cx| {
        let home = tempfile::tempdir().unwrap();
        pools::charge(home.path(), pools::HYDROGEN_XHIGH, Some(77), None, "test").unwrap();
        let snapshot = quota::pool_snapshot(home.path(), 0);
        std::fs::remove_file(home.path().join("usage/pools.jsonl")).unwrap();
        let mut state = tests::state_with(vec![]);
        apply_batch(
            &mut state,
            vec![
                Update::Pools(crate::desktop::quota::unknown_pools()),
                Update::Pools(snapshot.clone()),
            ],
            cx,
        );
        assert_eq!(cx.try_global::<PoolStrip>().unwrap().0, snapshot);
        assert_eq!(used_tokens(cx, Pool::HydrogenFlash), Some(77));
    });
}

#[test]
fn engine_publishes_changed_pools_with_other_updates() {
    let home = tempfile::tempdir().unwrap();
    let (commands, _) = mpsc::channel();
    let inbox = Inbox::default();
    let config_home = home.path().to_path_buf();
    let mut engine = Engine::new(
        home.path().to_owned(),
        home.path().join("projects"),
        Box::new(move || Config::with_home(config_home.clone())),
        commands,
        inbox.clone(),
    );
    engine.refresh_pools(true);
    assert!(matches!(inbox.lock().updates.pop(), Some(Update::Pools(_))));
    pools::charge(home.path(), pools::HYDROGEN_XHIGH, Some(123), None, "test").unwrap();
    engine.tick();
    let updates = std::mem::take(&mut inbox.lock().updates);
    assert!(updates.iter().any(|u| matches!(u, Update::Pools(statuses) if statuses.iter().any(|s| s.pool == Pool::HydrogenFlash && s.used_tokens == Some(123)))));
    engine.tick();
    assert!(!inbox
        .lock()
        .updates
        .iter()
        .any(|u| matches!(u, Update::Pools(_))));
}

#[cfg(windows)]
#[test]
fn foreground_functions_do_not_read_pool_status() {
    tests::isolated_probe(
        concat!(
            module_path!(),
            "::foreground_functions_do_not_read_pool_status"
        ),
        |home| {
            pools::charge(home, pools::HYDROGEN_XHIGH, Some(77), None, "test").unwrap();
            let snapshot = quota::pool_snapshot(home, 0);
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(home.join("usage/pools.jsonl"))
                .unwrap();
            file.lock().unwrap();
            let (foreground_done, observe) = mpsc::channel();
            let lock = std::thread::spawn(move || {
                let done = observe.recv_timeout(Duration::from_secs(10)).is_ok();
                file.unlock().unwrap();
                done
            });
            let home = home.to_owned();
            with_app(move |cx| {
                cx.set_global(crate::desktop::settings::Store::at(None));
                let mut state = tests::state_with(vec![]);
                state.ux.seams.background = Some(Arc::new(
                    crate::desktop::ux::seams::FakeBackground::new(true),
                ));
                let state = cx.new(|_| state);
                connect_service(state.clone(), home, None, cx);
                state.update(cx, |state, cx| {
                    apply_batch(state, vec![Update::Pools(snapshot)], cx);
                });
                let _ = foreground_done.send(());
                let completed_while_locked = lock.join().unwrap();
                state
                    .read(cx)
                    .backend
                    .as_ref()
                    .unwrap()
                    .shutdown(Duration::from_secs(10));
                assert!(completed_while_locked,
                    "connect_service and apply_batch must return before the pool ledger can be read");
                assert_eq!(used_tokens(cx, Pool::HydrogenFlash), Some(77));
            });
        },
        |_| {},
    );
}

// Audited connect, connect_service, apply_batch, apply, follow_current, replace_runs,
// report, feed::apply, feed::rename and model render data: no foreground disk reads.
// Engine::compose -> map_wish -> structure -> unit_title -> read_start and review_text
// perform their reads on the engine worker, as do feed::Feed::poll and read_memory.
#[test]
fn pools_refresh_negative_control_apply_alone_does_not_publish() {
    with_app(|cx| {
        let home = tempfile::tempdir().unwrap();
        pools::charge(
            home.path(),
            pools::HYDROGEN_XHIGH,
            Some(12_300),
            None,
            "test",
        )
        .unwrap();
        let mut state = tests::state_with(vec![]);

        apply(&mut state, vec![Update::Quota(Quotas::default())]);

        assert!(state.feeds.quota.loaded);
        assert_eq!(
            pools::status(home.path(), 0).unwrap()[0].used_tokens,
            Some(12_300)
        );
        assert!(cx.try_global::<PoolStrip>().is_none());
        assert_ne!(used_tokens(cx, Pool::HydrogenFlash), Some(12_300));
    });
}
