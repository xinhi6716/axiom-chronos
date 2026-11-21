mod ux_support;
use axiom::{
    base::{Failure, Res},
    desktop::{demo, i18n::Lang, model::Screen, ux::{real::routines::StoreRoutines, seams::{RoutineRow, RoutineSeam}, Page}},
    routines::{self, store::Store, FakeLauncher, LaunchRequest, Routine, Schedule, WishLauncher},
    seams::{FakeApproval, FakeClock},
    service::scheduler::SchedulerConfig,
};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use std::{sync::{Arc, Mutex}, time::{Duration, Instant}};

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

struct FailedLaunch;
impl WishLauncher for FailedLaunch {
    fn launch(&self, _: &LaunchRequest) -> Res<String> {
        Err(Failure::new("fixture_failure", "fixture launch failed"))
    }
}

struct RoutineFixture {
    _home: tempfile::TempDir,
    store: Store,
    launcher: Arc<FakeLauncher>,
    service: Arc<StoreRoutines>,
}

fn routine_fixture(denied: bool) -> RoutineFixture {
    axiom::compose_routines();
    let home = tempfile::tempdir().unwrap();
    let store = Store::open(home.path()).unwrap();
    store.put(&Routine {
        id: "audit".into(),
        project_dir: home.path().into(),
        wish: "Investigate the audit fixture".into(),
        enabled: true,
        schedule: Some(Schedule { every_minutes: 10, start_ms: 0 }),
        triggers: vec![],
    }).unwrap();
    let clock = Arc::new(FakeClock::new(0));
    let approval = if denied { FakeApproval::denying() } else { FakeApproval::approving() };
    routines::runner::tick(&store, &*clock, &[], &FailedLaunch, &approval).unwrap();
    let log = store.state().unwrap().log;
    assert!(matches!(log.as_slice(), [record] if match &record.outcome {
        routines::store::Outcome::Denied => denied,
        routines::store::Outcome::Failed { message } => !denied && message.contains("fixture launch failed"),
        routines::store::Outcome::Launched { .. } => false,
    }), "the initial slot must reach approval or the failing launcher: {log:?}");
    let launcher = Arc::new(FakeLauncher::new());
    let service = Arc::new(StoreRoutines::with_scheduler(home.path().into(), SchedulerConfig {
        clock,
        launcher: Some(launcher.clone()),
        approval: Arc::new(FakeApproval::approving()),
        interval: Duration::from_secs(60),
    }));
    RoutineFixture { _home: home, store, launcher, service }
}

fn open_routine(cx: &mut TestAppContext, service: Arc<dyn RoutineSeam>) -> AnyWindowHandle {
    let mut app = demo::state();
    app.ux.page = Some(Page::Routine);
    app.ux.seams.routines = Some(service);
    ux_support::open(cx, Lang::En, app, Screen::Run).0
}

fn settled_row(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    status: &str,
    refusal: Option<&str>,
) -> Vec<ux_support::CaptureLine> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        cx.executor().advance_clock(Duration::from_millis(60));
        let lines = ux_support::capture(cx, window);
        if ux_support::shows(&lines, "routine-status", status)
            && refusal.is_none_or(|text| ux_support::shows(&lines, "routine-error", text))
            && cx.update_window(window, |_, w, _| {
                let configure = w.find("action:routine.edit:audit");
                configure.label() == Some("Configure") && configure.disabled() != Some(true)
            }).unwrap()
        {
            return lines;
        }
        assert!(Instant::now() < deadline,
            "Routine ticket must settle with visible status {status} and refusal {refusal:?}");
        std::thread::yield_now();
    }
}

#[gpui_kit::test]
fn routine_page_shows_refusals_failures_and_scheduler_retry(cx: &mut TestAppContext) {
    for denied in [true, false] {
        let fixture = routine_fixture(denied);
        let window = open_routine(cx, fixture.service.clone());
        let lines = settled_row(cx, window, if denied { "denied" } else { "failed" }, None);
        assert!(ux_support::shows(&lines, "routine-launch-error", if denied { "denied" } else { "fixture launch failed" }),
            "Routine page must show the stored launch refusal or failure");
        click(cx, window, "action:routine.retry:audit");
        settled_row(cx, window, "launched", None);
        cx.update_window(window, |_, w, _| {
            assert_eq!(w.find("action:routine.retry:audit").disabled(), Some(true),
                "Retry must be disabled once the launch and its ticket have settled");
        }).unwrap();
        click(cx, window, "action:routine.retry:audit");
        settled_row(cx, window, "launched", None);
        assert_eq!(fixture.launcher.launched().len(), 1, "a completed retry must not relaunch");
        assert_eq!(fixture.store.state().unwrap().log.len(), 2);
    }
}

struct StaleRoutineList {
    service: Arc<StoreRoutines>,
    displayed: Mutex<Option<Vec<RoutineRow>>>,
}
impl RoutineSeam for StaleRoutineList {
    fn list(&self) -> Res<Vec<RoutineRow>> {
        match self.displayed.lock().unwrap().as_ref() {
            Some(rows) => Ok(rows.clone()),
            None => self.service.list(),
        }
    }
    fn put(&self, row: &RoutineRow) -> Res<()> { self.service.put(row) }
    fn set_enabled(&self, id: &str, on: bool) -> Res<()> { self.service.set_enabled(id, on) }
    fn remove(&self, id: &str) -> Res<()> { self.service.remove(id) }
    fn retry(&self, id: &str) -> Res<()> {
        let outcome = self.service.retry(id);
        self.displayed.lock().unwrap().take();
        outcome
    }
}

#[gpui_kit::test]
fn routine_page_surfaces_already_retried_refusal_without_relaunching(cx: &mut TestAppContext) {
    let fixture = routine_fixture(false);
    let current = open_routine(cx, fixture.service.clone());
    let stale = open_routine(cx, Arc::new(StaleRoutineList {
        displayed: Mutex::new(Some(fixture.service.list().unwrap())),
        service: fixture.service.clone(),
    }));
    settled_row(cx, current, "failed", None);
    settled_row(cx, stale, "failed", None);
    click(cx, current, "action:routine.retry:audit");
    settled_row(cx, current, "launched", None);
    assert_eq!(fixture.launcher.launched().len(), 1);
    click(cx, stale, "action:routine.retry:audit");
    settled_row(cx, stale, "launched", Some("already retried"));
    assert_eq!(fixture.launcher.launched().len(), 1, "a stale retry click must not relaunch");
    assert_eq!(fixture.store.state().unwrap().log.len(), 2);
}
