mod ux_support;
use axiom::desktop::{demo, i18n::Lang, model::Screen, ux::Page};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &str) {
    let id: ElementId = id.to_owned().into();
    cx.update_window(window, |_, window, cx| {
        let bounds = window.elements().iter().find(|el| el.path().contains(&id))
            .map(|el| el.bounds());
        assert!(bounds.is_some(), "mode picker must expose Routine: {id:?}");
        let bounds = bounds.unwrap();
        window.pointer_down(bounds.center(), gpui_kit::MouseButton::Left, cx);
        window.pointer_up(bounds.center(), gpui_kit::MouseButton::Left, cx);
    }).unwrap();
    ux_support::capture(cx, window);
}

#[gpui_kit::test]
fn routine_is_reachable_from_mode_picker(cx: &mut TestAppContext) {
    let (window, state) = ux_support::open(cx, Lang::En, demo::state(), Screen::Run);
    state.update(cx, |state, cx| state.set_composing(true, cx));
    ux_support::capture(cx, window);
    click(cx, window, "mode-routine");
    assert_eq!(state.read_with(cx, |state, _| state.ux.page.clone()), Some(Page::Routine));
    let lines = ux_support::capture(cx, window);
    assert!(lines.iter().any(|line| line.path.iter().any(|id| id == "routine.page")),
        "Routine page must render after picker selection");
}

#[gpui_kit::test]
fn routine_page_shows_refusals_failures_and_scheduler_retry(cx: &mut TestAppContext) {
    use axiom::{
        base::{Failure, Res},
        desktop::ux::real::routines::StoreRoutines,
        routines::{self, store::Store, FakeLauncher, LaunchRequest, Routine, Schedule, WishLauncher},
        seams::{FakeApproval, FakeClock},
        service::scheduler::SchedulerConfig,
    };
    use std::{sync::Arc, time::{Duration, Instant}};
    struct Fail;
    impl WishLauncher for Fail {
        fn launch(&self, _: &LaunchRequest) -> Res<String> {
            Err(Failure::new("fixture_failure", "fixture launch failed"))
        }
    }
    for denied in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(home.path()).unwrap();
        store.put(&Routine { id: "audit".into(), project_dir: home.path().into(), wish: "Review changes".into(),
            enabled: true, schedule: Some(Schedule { every_minutes: 10, start_ms: 0 }), triggers: vec![] }).unwrap();
        let clock = Arc::new(FakeClock::new(0));
        let launcher = Arc::new(FakeLauncher::new());
        if denied {
            routines::runner::tick(&store, &*clock, &[], &*launcher, &FakeApproval::denying()).unwrap();
        } else {
            routines::runner::tick(&store, &*clock, &[], &Fail, &FakeApproval::approving()).unwrap();
        }
        let mut app = demo::state();
        app.ux.page = Some(Page::Routine);
        app.ux.seams.routines = Some(Arc::new(StoreRoutines::with_scheduler(home.path().into(), SchedulerConfig {
            clock, launcher: Some(launcher.clone()), approval: Arc::new(FakeApproval::approving()), interval: Duration::from_secs(60),
        })));
        let (window, _) = ux_support::open(cx, Lang::En, app, Screen::Run);
        let expected = if denied { "denied" } else { "failed" };
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut shown = false;
        while Instant::now() < deadline {
            let lines = ux_support::capture(cx, window);
            shown = lines.iter().any(|line| line.path.iter().any(|id| id == "routine-status") && line.text.contains(expected));
            if shown { break; }
            std::thread::yield_now();
        }
        assert!(shown, "Routine page must show the stored {expected} launch");
        let lines = ux_support::capture(cx, window);
        assert!(lines.iter().any(|line| line.path.iter().any(|id| id == "routine-launch-error")),
            "Routine page must show the refusal or failure reason");
        click(cx, window, "action:routine.retry:audit");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut launched = false;
        while Instant::now() < deadline {
            cx.executor().advance_clock(Duration::from_millis(60));
            let lines = ux_support::capture(cx, window);
            launched = lines.iter().any(|line| line.path.iter().any(|id| id == "routine-status") && line.text.contains("launched"));
            if launched { break; }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(launched, "Routine page must settle to launched after retry");
        assert_eq!(launcher.launched().len(), 1, "one Routine retry click must use the scheduler once");
        assert_eq!(store.state().unwrap().log.len(), 2);
        click(cx, window, "action:routine.retry:audit");
        let settle_deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < settle_deadline {
            cx.executor().advance_clock(Duration::from_millis(60));
            ux_support::capture(cx, window);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(launcher.launched().len(), 1, "a completed retry must not relaunch after settling");
        assert_eq!(store.state().unwrap().log.len(), 2);
    }
}

#[gpui_kit::test]
fn routine_page_surfaces_already_retried_refusal_without_relaunching(cx: &mut TestAppContext) {
    use axiom::{
        base::{Failure, Res},
        desktop::ux::real::routines::StoreRoutines,
        routines::{self, store::Store, FakeLauncher, LaunchRequest, Routine, Schedule, WishLauncher},
        seams::{FakeApproval, FakeClock},
        service::scheduler::{self, SchedulerConfig},
    };
    use std::{sync::Arc, time::{Duration, Instant}};
    struct Fail;
    impl WishLauncher for Fail {
        fn launch(&self, _: &LaunchRequest) -> Res<String> {
            Err(Failure::new("fixture_failure", "fixture launch failed"))
        }
    }
    let home = tempfile::tempdir().unwrap();
    let store = Store::open(home.path()).unwrap();
    store.put(&Routine {
        id: "audit".into(),
        project_dir: home.path().into(),
        wish: "Review changes".into(),
        enabled: true,
        schedule: Some(Schedule { every_minutes: 10, start_ms: 0 }),
        triggers: vec![],
    }).unwrap();
    let clock = Arc::new(FakeClock::new(0));
    let launcher = Arc::new(FakeLauncher::new());
    routines::runner::tick(&store, &*clock, &[], &Fail, &FakeApproval::approving()).unwrap();
    let mk_sched = || SchedulerConfig {
        clock: clock.clone(),
        launcher: Some(launcher.clone()),
        approval: Arc::new(FakeApproval::approving()),
        interval: Duration::from_secs(60),
    };
    let mut app = demo::state();
    app.ux.page = Some(Page::Routine);
    app.ux.seams.routines = Some(Arc::new(StoreRoutines::with_scheduler(home.path().into(), mk_sched())));
    let (window, _) = ux_support::open(cx, Lang::En, app, Screen::Run);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut shown = false;
    while Instant::now() < deadline {
        let lines = ux_support::capture(cx, window);
        shown = lines.iter().any(|line| line.path.iter().any(|id| id == "routine-status") && line.text.contains("failed"));
        if shown { break; }
        std::thread::yield_now();
    }
    assert!(shown, "Routine page must show the stored failed launch before retry");
    scheduler::retry_routine(home.path(), &mk_sched(), "audit").unwrap();
    assert_eq!(launcher.launched().len(), 1);
    click(cx, window, "action:routine.retry:audit");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut refused = false;
    let mut launched = false;
    while Instant::now() < deadline {
        cx.executor().advance_clock(Duration::from_millis(60));
        let lines = ux_support::capture(cx, window);
        refused = lines.iter().any(|line| line.path.iter().any(|id| id == "routine-error") && line.text.contains("already retried"));
        launched = lines.iter().any(|line| line.path.iter().any(|id| id == "routine-status") && line.text.contains("launched"));
        if refused && launched { break; }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(refused, "second retry click on an already-retried slot must surface a visible already_retried refusal");
    assert!(launched, "Routine status must settle to launched after refusal");
    assert_eq!(launcher.launched().len(), 1, "already-retried click must not relaunch");
    assert_eq!(store.state().unwrap().log.len(), 2);
}
