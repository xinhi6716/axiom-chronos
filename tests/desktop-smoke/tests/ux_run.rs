mod ux_support;

use axiom::{
    base::Res,
    desktop::{
        demo,
        i18n::Lang,
        model::{AppState, Backend, Phase, RunStatus, Screen, Selection, UnitState, WishRequest},
        ux::{
            activity::{OpenActivity, Projection},
            events::{Notice, NoticeKind},
            seams::{FakeSessions, SessionKind, WorkerSession},
            Page,
        },
    },
};
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};
use std::{
    cell::RefCell,
    env, ffi::OsString, fs,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
};

struct TestHome {
    dir: tempfile::TempDir,
    prior: Option<OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl TestHome {
    fn new() -> Self {
        static HOME: Mutex<()> = Mutex::new(());
        let lock = HOME.lock().unwrap_or_else(|err| err.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let prior = env::var_os("AXIOM_HOME");
        env::set_var("AXIOM_HOME", dir.path());
        Self { dir, prior, _lock: lock }
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        match &self.prior {
            Some(prior) => env::set_var("AXIOM_HOME", prior),
            None => env::remove_var("AXIOM_HOME"),
        }
    }
}

const NOW: i64 = 1_000_000;
fn seed() -> AppState {
    let mut s = demo::state();
    s.ux.clock_ms = Some(NOW);
    let run = &mut s.runs[s.current.unwrap()];
    run.status = RunStatus::Active;
    for u in &mut run.units {
        u.state = UnitState::Built;
    }
    for stage in &mut run.stages {
        stage.phase = Phase::Waiting;
    }
    let key = run.session.clone();
    s.ux.notices.clear();
    s.ux.council.clear();
    s.ux.activity.insert(
        key,
        Projection {
            last_seen_ms: Some(NOW - 1000),
            last_activity_ms: Some(NOW - 12_000),
            open: vec![OpenActivity {
                id: "a".into(),
                module: "core".into(),
                actor: "core".into(),
                phase: "review".into(),
                since_ms: NOW - 12_000,
            }],
            ..Default::default()
        },
    );
    s
}
fn has(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool {
    let id: ElementId = id.to_owned().into();
    cx.update_window(w, |_, w, _| {
        w.elements().iter().any(|e| e.path().contains(&id))
    })
    .unwrap()
}
fn click_in(cx: &mut TestAppContext, w: AnyWindowHandle, scope: &str, button: &str) {
    let scope: ElementId = scope.to_owned().into();
    cx.update_window(w, |_, w, cx| {
        let b = w
            .elements()
            .iter()
            .find(|e| {
                e.path().contains(&scope)
                    && e.path().iter().any(|id| match id {
                        ElementId::Name(n) | ElementId::NamedInteger(n, _) => n.as_ref() == button,
                        _ => false,
                    })
            })
            .expect("button")
            .bounds();
        w.pointer_down(b.center(), gpui_kit::MouseButton::Left, cx);
        w.pointer_up(b.center(), gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    ux_support::capture(cx, w);
}
fn shows(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str, text: &str) -> bool {
    let lines = ux_support::capture(cx, w);
    let ok = ux_support::shows(&lines, id, text);
    if !ok {
        eprintln!(
            "MISSING {id}: {text}
{lines:#?}"
        );
    }
    ok
}
#[gpui_kit::test]
fn live_activity_and_watch(cx: &mut TestAppContext) {
    for lang in [Lang::En, Lang::ZhTw] {
        let (w, state) = ux_support::open(cx, lang, seed(), Screen::Run);
        assert!(shows(
            cx,
            w,
            "run-heartbeat",
            if lang == Lang::En {
                "12 s ago"
            } else {
                "12 秒前"
            }
        ));
        assert!(shows(
            cx,
            w,
            "run-live-stage",
            if lang == Lang::En {
                "Astra planning"
            } else {
                "Astra 規劃中"
            }
        ));
        assert!(!shows(cx, w, "run-live-stage", "waiting"));
        assert!(shows(
            cx,
            w,
            "run-claude-activity",
            if lang == Lang::En {
                "Core · reviewing"
            } else {
                "主控 · 審查中"
            }
        ));
        assert!(shows(
            cx,
            w,
            "who-running",
            if lang == Lang::En {
                "Working now"
            } else {
                "正在工作"
            }
        ));
        assert!(shows(cx, w, "who-row", "Claude"));
        state.update(cx, |s, cx| {
            let key = s.run().unwrap().session.clone();
            let p = s.ux.activity.get_mut(&key).unwrap();
            p.last_seen_ms = None;
            cx.notify();
        });
        assert!(shows(
            cx,
            w,
            "run-heartbeat",
            if lang == Lang::En {
                "unknown"
            } else {
                "未知"
            }
        ));
        state.update(cx, |s, cx| {
            let key = s.run().unwrap().session.clone();
            s.ux.activity.get_mut(&key).unwrap().last_seen_ms = Some(NOW - 180_000);
            cx.notify();
        });
        assert!(shows(
            cx,
            w,
            "run-heartbeat",
            if lang == Lang::En {
                "No signal for 3 min"
            } else {
                "3 分鐘沒有訊號"
            }
        ));
        state.update(cx, |s, cx| {
            let run = &mut s.runs[s.current.unwrap()];
            run.units[0].state = UnitState::Running;
            let key = run.session.to_string();
            let unit = run.units[0].id.to_string();
            s.ux.seams.sessions = Some(Arc::new(FakeSessions::new(vec![
                WorkerSession {
                    id: "wrong-run".into(),
                    run: "another-run".into(),
                    unit: Some(unit.clone()),
                    title: "wrong".into(),
                    kind: SessionKind::Terminal,
                },
                WorkerSession {
                    id: "watch-me".into(),
                    run: key,
                    unit: Some(unit),
                    title: "test".into(),
                    kind: SessionKind::Terminal,
                },
            ])));
            cx.notify();
        });
        assert!(!has(cx, w, "run-claude-activity"));
        assert!(shows(cx, w, "who-row", "Codex"));
        assert!(shows(
            cx,
            w,
            "watch-session",
            if lang == Lang::En { "Watch" } else { "觀看" }
        ));
        click_in(cx, w, "who-running", "watch-session");
        assert_eq!(
            state.read_with(cx, |s, _| s.ux.page.clone()),
            Some(Page::Session("watch-me".into()))
        );
        state.update(cx, |s, cx| {
            s.ux.page = None;
            s.ux.seams.sessions = None;
            cx.notify();
        });
        ux_support::capture(cx, w);
        assert!(!has(cx, w, "watch-session"));
        state.update(cx, |s, cx| {
            s.ux.activity.clear();
            s.ux.notices.clear();
            cx.notify();
        });
        ux_support::capture(cx, w);
        for id in [
            "run-heartbeat",
            "run-live-stage",
            "run-claude-activity",
            "who-running",
            "notice-max-turns",
            "notice-degraded-council",
            "notice-scope-failure",
        ] {
            assert!(!has(cx, w, id), "{id}");
        }
    }
}
struct BackendSpy(Rc<RefCell<Vec<(String, Option<String>)>>>);
impl Backend for BackendSpy {
    fn start_wish(&self, _: WishRequest) -> Res<()> {
        Ok(())
    }
    fn interject(&self, _: &str, _: &str) -> Res<()> {
        Ok(())
    }
    fn stop(&self, _: &str) -> Res<()> {
        Ok(())
    }
    fn resume(&self, session: &str, note: Option<&str>) -> Res<()> {
        self.0
            .borrow_mut()
            .push((session.into(), note.map(str::to_owned)));
        Ok(())
    }
    fn delete_memory(&self, _: i64) -> Res<()> {
        Ok(())
    }
    fn correct_memory(&self, _: i64, _: &str) -> Res<()> {
        Ok(())
    }
    fn refresh(&self) -> Res<()> {
        Ok(())
    }
    fn recheck(&self) -> Res<()> {
        Ok(())
    }
    fn follow(&self, _: &str) -> Res<()> {
        Ok(())
    }
}
#[gpui_kit::test]
fn notices_and_actions(cx: &mut TestAppContext) {
    for lang in [Lang::En, Lang::ZhTw] {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let mut s = seed();
        s.backend = Some(Box::new(BackendSpy(calls.clone())));
        let run = &mut s.runs[s.current.unwrap()];
        run.modules[0].id = "council".into();
        let key = run.session.clone();
        let unit = run.units[1].id.to_string();
        let notices = vec![
            Notice {
                key: "max".into(),
                kind: NoticeKind::MaxTurns {
                    turn_limit: Some(40),
                },
                at_ms: None,
            },
            Notice {
                key: "council".into(),
                kind: NoticeKind::DegradedCouncil {
                    member: "Fable".into(),
                    phase: "review".into(),
                    round: 1,
                    status: "failed".into(),
                    reason: "offline".into(),
                },
                at_ms: None,
            },
            Notice {
                key: "scope".into(),
                kind: NoticeKind::ScopeFailure {
                    unit,
                    allowed: vec!["src/a".into()],
                    outside: vec!["src/b".into()],
                    outside_count: 1,
                    ignored: vec![],
                },
                at_ms: None,
            },
        ];
        s.ux.activity.clear();
        s.ux.notices.insert(key.clone(), vec![notices[0].clone()]);
        let (w, state) = ux_support::open(cx, lang, s, Screen::Run);
        for (i, (id, title, action)) in [
            (
                "notice-max-turns",
                if lang == Lang::En {
                    "Stopped at the turn limit"
                } else {
                    "已達回合上限而停止"
                },
                if lang == Lang::En {
                    "Resume with more turns"
                } else {
                    "增加回合後接續"
                },
            ),
            (
                "notice-degraded-council",
                if lang == Lang::En {
                    "Council continued without Fable"
                } else {
                    "議會在缺少 Fable"
                },
                if lang == Lang::En {
                    "Open council"
                } else {
                    "開啟議會"
                },
            ),
            (
                "notice-scope-failure",
                if lang == Lang::En {
                    "Outside the allowed paths"
                } else {
                    "超出允許路徑"
                },
                if lang == Lang::En {
                    "Open unit"
                } else {
                    "開啟工作單元"
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            state.update(cx, |s, cx| {
                s.ux.notices.insert(key.clone(), vec![notices[i].clone()]);
                cx.notify();
            });
            assert!(shows(cx, w, id, title));
            assert!(shows(cx, w, id, action));
            let (cause, effect) = match (i, lang) {
                (0, Lang::En) => ("40 turns", "The session stopped"),
                (0, _) => ("40 回合", "工作階段已停止"),
                (1, Lang::En) => ("offline", "remaining members"),
                (1, _) => ("offline", "其餘成員"),
                (_, Lang::En) => ("src/b", "unit needs attention"),
                (_, _) => ("src/b", "工作單元需要處理"),
            };
            assert!(shows(cx, w, id, cause));
            assert!(shows(cx, w, id, effect));
            click_in(cx, w, id, "notice-action");
            match i {
                0 => assert_eq!(&*calls.borrow(), &[(key.to_string(), None)]),
                1 => assert_eq!(
                    state.read_with(cx, |s, _| s.selection.clone()),
                    Selection::Module(0)
                ),
                _ => assert_eq!(
                    state.read_with(cx, |s, _| s.selection.clone()),
                    Selection::Unit(1)
                ),
            }
        }
        state.update(cx, |s, cx| {
            s.runs[s.current.unwrap()].modules.clear();
            s.selection = Selection::Unit(0);
            s.ux.notices.insert(key.clone(), vec![notices[1].clone()]);
            cx.notify();
        });
        ux_support::capture(cx, w);
        click_in(cx, w, "notice-degraded-council", "notice-action");
        assert_eq!(
            state.read_with(cx, |s, _| s.selection.clone()),
            Selection::None
        );
    }
}

#[gpui_kit::test]
fn run_timelines_show_activity_and_keep_recent_notices(cx: &mut TestAppContext) {
    let s = seed();
    let session = s.run().unwrap().session.clone();
    let (w, state) = ux_support::open(cx, Lang::En, s, Screen::Run);
    assert!(
        shows(cx, w, "run-activity-timeline", "Core · reviewing"),
        "active work must paint in the Run timeline"
    );

    let notices = (0..=64)
        .map(|index| Notice {
            key: format!("window-{index}"),
            kind: NoticeKind::DegradedCouncil {
                member: format!("timeline-member-{index:02}"),
                phase: "review".into(),
                round: 1,
                status: "failed".into(),
                reason: "offline".into(),
            },
            at_ms: Some(NOW - 64 + index),
        })
        .collect();
    state.update(cx, |s, cx| {
        s.ux.activity.clear();
        s.ux.notices.insert(session, notices);
        cx.notify();
    });
    let lines = ux_support::capture(cx, w);
    assert!(
        !ux_support::shows(&lines, "run-notice-timeline", "timeline-member-00"),
        "the oldest notice must leave the rendered 64-notice window"
    );
    assert!(
        ux_support::shows(&lines, "run-notice-timeline", "timeline-member-01"),
        "the first retained notice must paint in the Run timeline"
    );
}

#[gpui_kit::test]
fn run_list_first_row_clear_of_filter_and_failed_tab_one_line(cx: &mut TestAppContext) {
    use axiom::desktop::{i18n, theme, Shell, Store};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{px, size, Bounds, Pixels, Point, WindowBounds, WindowOptions};

    let mut failures = Vec::new();
    for (width, height) in [(1100., 700.), (1920., 1080.)] {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::apply(ThemeMode::Dark, None, cx);
            i18n::set(Lang::En, cx);
            cx.set_global(Store::open(true).unwrap());
        });
        let mut s = seed();
        s.reduce_motion = true;
        s.selection = Selection::None;
        s.ux.activity.clear();
        s.ux.notices.clear();
        let run = &mut s.runs[s.current.unwrap()];
        run.needs.clear();
        run.warnings.clear();
        for (index, unit) in run.units.iter_mut().enumerate() {
            unit.state = if index == 0 {
                UnitState::Failed
            } else {
                UnitState::Verified
            };
        }
        assert_eq!(run.count(UnitState::Failed), 1, "the Failed tab fixture must contain exactly one failure");
        s.view = Screen::Run;
        let state = cx.new(|_| s);
        let shell_state = state.clone();
        let viewport = Bounds {
            origin: Point::default(),
            size: size(px(width), px(height)),
        };
        let (w, _) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(viewport)),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)),
                )
            })
            .expect("open in-process run Shell");
        for _ in 0..4 {
            ux_support::capture(cx, w);
        }
        assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Run);
        cx.update_window(w, |_, window, _| {
            assert_eq!(window.viewport_size(), viewport.size, "test must use the requested viewport");
            let elements = window.elements();
            let texts = gpui_kit::base::test_support::texts(window);
            let filters: Vec<_> = (0usize..4)
                .map(|index| ElementId::from(("todo-filter", index)))
                .collect();
            let button_bounds: Vec<_> = filters.iter().map(|id| {
                elements.iter()
                    .find(|e| e.path().last() == Some(id))
                    .unwrap_or_else(|| panic!("{width}x{height}: missing filter {id:?}"))
                    .bounds()
            }).collect();
            let filter_bottom = button_bounds.iter()
                .map(|b| b.origin.y + b.size.height).max().unwrap();
            let first_row = elements.iter().filter(|e| {
                matches!(e.path().last(), Some(ElementId::NamedInteger(name, _))
                    if matches!(name.as_ref(), "todo-goal" | "todo-section" | "todo-module" | "todo-unit"))
            }).map(|e| e.bounds()).min_by(|a, b| a.origin.y.partial_cmp(&b.origin.y).unwrap())
                .expect("the seeded checklist must paint at least one row");
            if first_row.origin.y < filter_bottom {
                failures.push(format!("{width}x{height}: first row top {:?} overlaps filter bottom {filter_bottom:?}", first_row.origin.y));
            }

            let all = texts.iter().find(|t| t.visible() && t.path().contains(&filters[0]) && t.text().starts_with("All "));
            let failed_texts: Vec<_> = texts.iter()
                .filter(|t| t.visible() && t.path().contains(&filters[3]))
                .collect();
            let label = failed_texts.iter().find(|t| t.text() == "Failed");
            let count = failed_texts.iter().find(|t| t.text() == "1");
            let combined = failed_texts.iter().find(|t| t.text() == "Failed 1");
            let mut observed_bounds = button_bounds.clone();
            observed_bounds.push(first_row);
            let failed_bounds = if let Some(text) = combined {
                Some((text.bounds(), text.bounds()))
            } else {
                label.zip(count).map(|(label, count)| (label.bounds(), count.bounds()))
            };
            if let (Some(all), Some((label, count))) = (all, failed_bounds) {
                let text_top = label.origin.y.min(count.origin.y);
                let text_bottom = (label.origin.y + label.size.height).max(count.origin.y + count.size.height);
                let single_line: Pixels = all.bounds().size.height;
                if single_line <= px(0.) || text_bottom - text_top != single_line {
                    failures.push(format!("{width}x{height}: Failed 1 text height {:?}, expected one line {single_line:?}", text_bottom - text_top));
                }
                if combined.is_none() && count.origin.x < label.origin.x + label.size.width {
                    failures.push(format!("{width}x{height}: Failed and 1 are not side by side: {label:?}, {count:?}"));
                }
                let tab = button_bounds[3];
                for text in [label, count] {
                    if text.origin.x < tab.origin.x || text.origin.y < tab.origin.y
                        || text.origin.x + text.size.width > tab.origin.x + tab.size.width
                        || text.origin.y + text.size.height > tab.origin.y + tab.size.height
                    {
                        failures.push(format!("{width}x{height}: Failed 1 text escapes its tab: {text:?}, tab {tab:?}"));
                    }
                }
                observed_bounds.extend([label, count]);
            } else {
                let viewport = window.viewport_size();
                let observed: Vec<_> = texts.iter().filter(|t| filters.iter().any(|id| t.path().contains(id))).map(|t| format!("{}: {:?}", t.text(), t.bounds())).collect();
                let overflow: Vec<_> = elements.iter().filter(|e| { let b=e.bounds(); b.origin.x < px(0.) || b.origin.y < px(0.) || b.origin.x+b.size.width > viewport.width || b.origin.y+b.size.height > viewport.height }).map(|e| format!("{:?}: {:?}", e.path().last(), e.bounds())).collect();
                failures.push(format!("{width}x{height}: missing observed All / Failed / 1 tab text; one-line height is unverified; observed={observed:#?}; overflow={overflow:#?}"));
            }
            for b in observed_bounds {
                if b.size.width <= px(0.) || b.size.height <= px(0.)
                    || b.origin.x < px(0.) || b.origin.y < px(0.)
                    || b.origin.x + b.size.width > viewport.size.width
                    || b.origin.y + b.size.height > viewport.size.height
                {
                    failures.push(format!("{width}x{height}: observed row/tab is not fully inside the viewport: {b:?}"));
                }
            }
        }).unwrap();
    }
    assert!(
        failures.is_empty(),
        "M2 layout violations:\n{}",
        failures.join("\n")
    );
}

/// A missing status is no visible chip: a quiet mark whose tooltip and accessible name say what
/// is missing.
fn assert_status_missing_is_a_quiet_mark(cx: &mut TestAppContext, w: AnyWindowHandle, lines: &[ux_support::CaptureLine], case: &str) {
    let text: Vec<_> = lines.iter().filter(|l| l.path.iter().any(|id| id == "run-status-feed")).map(|l| l.text.clone()).collect();
    assert!(text.is_empty(), "{case}: a missing status shows no stray label: {text:?}");
    let label = cx.update_window(w, |_, w, _| w.find("run-status-feed").label().map(str::to_owned)).unwrap();
    assert!(label.as_deref().is_some_and(|l| l.contains("status.json")), "{case}: the mark names what is missing: {label:?}");
}

#[gpui_kit::test]
fn run_status_degrades_independently_under_file_and_backend_faults(cx: &mut TestAppContext) {
    use axiom::{
        base::wish_store,
        desktop::data::faults::{self, Fault, FaultPlan},
    };
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    let home = TestHome::new();
    let wish = "w-1794742052141-5b5cb8";
    let current = "The selected Watch status";
    let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis())
        .unwrap();
    let fixture = |wish, generated, summary| json!({
        "version": 1, "wish": wish, "generated_ms": generated,
        "running": [], "stuck": [], "remaining": {"units": 17, "modules": 3},
        "eta": null, "alerts": [], "summary": summary
    });
    for (case, fault) in [
        ("ready", None),
        ("missing", None),
        ("corrupt", None),
        ("offline", Some(Fault::Offline)),
        ("stale", None),
    ] {
        let project = format!("status-{case}");
        let store = wish_store(home.dir.path(), &project, Some(wish)).unwrap();
        fs::create_dir_all(&store).unwrap();
        let path = store.join("status.json");
        match case {
            "missing" => (),
            "corrupt" => fs::write(path, "{broken").unwrap(),
            _ => fs::write(path, fixture(wish, if case == "stale" { 1 } else { now }, current).to_string()).unwrap(),
        }
        fs::write(store.parent().unwrap().join("status.json"), fixture(wish, now, "The project-level decoy").to_string()).unwrap();
        cx.update(|cx| {
            let plan = fault.into_iter().map(|fault| ("run.status".to_owned(), fault)).collect();
            faults::install(FaultPlan(plan), cx);
        });

        let mut s = seed();
        s.reduce_motion = true;
        let run = &mut s.runs[s.current.unwrap()];
        run.project = project.into();
        s.ux.wish_ids.insert(run.session.clone(), wish.into());
        let (window, _) = ux_support::open(cx, Lang::En, s, Screen::Run);
        let capture = ux_support::capture(cx, window);
        if case == "ready" {
            assert!(ux_support::shows(&capture, "run-status-feed", "Remaining: 17 units, 3 modules"), "{case}: the Run status panel shows the status");
        } else {
            assert_status_missing_is_a_quiet_mark(cx, window, &capture, case);
        }
        assert!(!ux_support::shows(&capture, "run-status-feed", "The project-level decoy"));
        assert!(has(cx, window, "action:run.make-wish"), "{case}: Run actions must remain usable");
        cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    }
}

#[gpui_kit::test]
fn run_restores_columns_from_layout_on_first_open(cx: &mut TestAppContext) {
    let home = TestHome::new();
    let desktop = home.dir.path().join("desktop");
    fs::create_dir(&desktop).unwrap();
    fs::write(desktop.join("layout.json"), r#"{"version":1,"panels":{"run.columns":[420,460]}}"#).unwrap();

    let (w, _) = ux_support::open(cx, Lang::En, seed(), Screen::Run);
    let widths = cx.update_window(w, |_, w, _| {
        ["run.checklist", "run.details"].map(|id| f32::from(w.find(id).bounds().size.width))
    }).unwrap();
    assert_eq!(widths, [420.0, 460.0],
        "first Run render must restore both widths from layout.json without legacy settings");
}

#[gpui_kit::test]
fn blocked_brief_and_watch_unavailable_remain_visible_in_run_and_focus(cx: &mut TestAppContext) {
    use axiom::desktop::{
        model::{Need, NeedKind},
        settings::{self, FocusPanel, WindowMode},
    };

    let mut s = seed();
    let run = &mut s.runs[s.current.unwrap()];
    run.status = RunStatus::Blocked;
    run.needs = vec![Need {
        kind: NeedKind::Blocked,
        title: "Approve the migration".into(),
        note: "".into(),
    }];
    let (w, _) = ux_support::open(cx, Lang::En, s, Screen::Run);
    for (name, mode, marker) in [
        ("Run", WindowMode::Full, "action:run.make-wish"),
        ("Graph focus", WindowMode::Focus(FocusPanel::Graph), "action:focus.graph.exit"),
        ("Checklist focus", WindowMode::Focus(FocusPanel::Checklist), "action:focus.checklist.exit"),
    ] {
        cx.update(|cx| settings::set_mode(mode, cx));
        let lines = ux_support::capture(cx, w);
        assert!(has(cx, w, marker), "{name}: the requested view must be open");
        assert!(ux_support::shows(&lines, "run-brief-text", "Approve the migration"),
            "{name}: the blocked Run brief must retain its AppState reason");
        assert_status_missing_is_a_quiet_mark(cx, w, &lines, name);
    }
}

#[gpui_kit::test]
fn checklist_shift_f10_opens_a_menu_and_escape_restores_focus(cx: &mut TestAppContext) {
    let mut s = seed();
    s.selection = Selection::Unit(0);
    let (w, _) = ux_support::open(cx, Lang::En, s, Screen::Run);
    let press = |cx: &mut TestAppContext, key| {
        cx.update_window(w, |_, w, cx| w.press(key, cx)).unwrap();
        ux_support::capture(cx, w);
    };
    let focus = |cx: &mut TestAppContext| cx.update_window(w, |_, w, cx| w.focused(cx)).unwrap();
    let in_checklist = |cx: &mut TestAppContext| cx.update_window(w, |_, w, _| {
        w.context_stack().iter().any(|context| {
            context.primary().is_some_and(|entry| entry.key.as_ref() == "ChecklistList")
        })
    }).unwrap();
    assert!((0..60).any(|_| {
        press(cx, "tab");
        in_checklist(cx)
    }), "Tab must reach the Checklist's focus scope");
    let invoker = focus(cx).expect("the Checklist owns keyboard focus");
    press(cx, "shift-f10");
    ux_support::capture(cx, w);
    ux_support::capture(cx, w);
    let checklist_menu = cx.update_window(w, |_, w, _| {
        w.try_find("popup-menu").is_some_and(|menu| menu.path().contains(&"todo-list".into()))
    }).unwrap();
    assert!(checklist_menu, "Shift+F10 must open the focused Checklist's popup menu");
    assert!(cx.update_window(w, |_, w, _| {
        w.elements().iter().any(|element| element.path().contains(&"popup-menu".into())
            && element.role() == Some(gpui_kit::Role::MenuItem)
            && element.label() == Some("Open details"))
    }).unwrap(), "the focused unit's menu contains its details action");
    assert_ne!(focus(cx), Some(invoker.clone()), "the popup takes keyboard focus");
    press(cx, "escape");
    assert!(!has(cx, w, "popup-menu"), "Escape closes the Checklist popup");
    assert_eq!(focus(cx), Some(invoker), "Escape restores the invoking Checklist focus");
}

#[gpui_kit::test]
fn watch_notifies_for_each_history_entry_even_when_the_text_matches(cx: &mut TestAppContext) {
    use axiom::{base::wish_store, orch::watch};
    use gpui_kit::component::WindowExt as _;
    use serde_json::{json, Value};

    let home = TestHome::new();
    let wish = "w-1794742052141-5b5cb8";
    let store = wish_store(home.dir.path(), "run-alert-history", Some(wish)).unwrap();
    fs::create_dir_all(&store).unwrap();
    let history = |unit: &str| json!({
        "key": unit, "unit": unit, "what": "dispatcher",
        "why": "stall", "action": "inspect", "at_ms": 10,
    });
    let publish = |units: &[&str]| {
        let rows: Vec<_> = units.iter().map(|unit| history(*unit).to_string()).collect();
        fs::write(store.join("watch-events.jsonl"), rows.join("\n") + "\n").unwrap();
        let path = watch::write_status(&store).unwrap();
        let status: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let alerts = status["alerts"].as_array().unwrap();
        assert_eq!(alerts.len(), units.len(), "Watch publishes every fixture incident");
        assert!(alerts.windows(2).all(|pair| {
            ["kind", "at_ms", "text"].iter().all(|field| pair[0][*field] == pair[1][*field])
        }));
    };
    publish(&["unit-a", "unit-b"]);

    let mut s = seed();
    let run = &mut s.runs[s.current.unwrap()];
    run.project = "run-alert-history".into();
    s.ux.wish_ids.insert(run.session.clone(), wish.into());
    let selected = s.current.unwrap();
    let other = s.runs.iter().enumerate().find(|(i, _)| *i != selected).unwrap().0;
    let (w, state) = ux_support::open(cx, Lang::En, s, Screen::Run);
    let notifications = |cx: &mut TestAppContext| {
        ux_support::capture(cx, w);
        ux_support::capture(cx, w);
        cx.update_window(w, |_, w, cx| w.notifications(cx)).unwrap()
    };
    let reread = |cx: &mut TestAppContext| {
        state.update(cx, |s, cx| s.open_run(other, cx));
        ux_support::capture(cx, w);
        state.update(cx, |s, cx| s.open_run(selected, cx));
        notifications(cx)
    };

    let first = notifications(cx);
    assert_eq!(first.len(), 2, "two distinct Watch incidents with identical display fields must each notify");
    assert_eq!(reread(cx).as_ref(), first.as_ref(),
        "polling unchanged Watch history must preserve the two original notifications");
    publish(&["unit-a", "unit-b", "unit-c"]);
    let updated = reread(cx);
    assert_eq!(updated.len(), 3, "a new matching incident must add one notification");
    assert!(first.iter().all(|old| updated.contains(old)), "the updated history must not replay old incidents");
}

/// English dates ("Nov 3, 05:15") and durations ("4 h 36 m", "<1 m") in a visible line.
fn english_time(text: &str) -> bool {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let words: Vec<&str> = text.split_whitespace().collect();
    let number = |w: &str| w.trim_start_matches('<').trim_end_matches(',').parse::<u32>().is_ok();
    words.windows(2).any(|p| (MONTHS.contains(&p[0]) && number(p[1])) || (number(p[0]) && matches!(p[1], "h" | "m")))
}

#[gpui_kit::test]
fn a_zh_tw_demo_draws_run_and_memory_in_one_language(cx: &mut TestAppContext) {
    let mut s = demo::state();
    demo::localize(&mut s, Lang::ZhTw);
    let runs = s.runs.len();
    let (w, state) = ux_support::open(cx, Lang::ZhTw, s, Screen::Run);
    let mut english = Vec::new();
    let mut header = Vec::new();
    for index in 0..runs {
        state.update(cx, |s, cx| s.open_run(index, cx));
        for _ in 0..3 { ux_support::capture(cx, w); }
        let lines = ux_support::capture(cx, w);
        english.extend(lines.iter().filter(|l| english_time(&l.text)).map(|l| format!("run {index}: {}", l.text)));
        header.extend(lines.into_iter().map(|l| l.text).filter(|t| t.contains("小時") || t.starts_with("開始於")));
    }
    state.update(cx, |s, cx| s.set_view(Screen::Memory, cx));
    for _ in 0..3 { ux_support::capture(cx, w); }
    let lines = ux_support::capture(cx, w);
    english.extend(lines.iter().filter(|l| english_time(&l.text)).map(|l| format!("memory: {}", l.text)));
    let names: Vec<String> = lines.iter().filter(|l| l.path.iter().any(|p| p == "memory-graph-node")).map(|l| l.text.clone()).collect();
    assert!(!names.is_empty(), "the Memory screen draws the first entry's graph names: {:?}", lines.iter().map(|l| (l.path.last().cloned(), l.text.clone())).collect::<Vec<_>>());
    let cjk = |t: &str| t.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    english.extend(names.iter().filter(|t| !cjk(t) && !t.contains('/')).map(|t| format!("memory graph: {t}")));
    assert!(english.is_empty(), "the zh-TW screens still draw English: {english:?}");
    assert!(header.iter().any(|t| t == "4 小時 36 分"), "the Run header draws the elapsed time in zh-TW: {header:?}");
    assert!(header.iter().any(|t| t == "開始於 11月3日 05:15"), "the Run header draws the start in zh-TW: {header:?}");
}

const LONG_CHECKLIST: usize = 60;
fn long_checklist(running: usize) -> AppState {
    use axiom::desktop::model::{GoalItem, Module};
    let mut s = seed();
    s.reduce_motion = true;
    s.selection = Selection::None;
    s.ux.activity.clear();
    let run = &mut s.runs[s.current.unwrap()];
    run.needs.clear();
    run.warnings.clear();
    let proto = run.units[0].clone();
    run.units = (0..LONG_CHECKLIST).map(|index| axiom::desktop::model::Unit {
        id: format!("u{index:02}").into(),
        title: format!("Checklist unit {index:02}").into(),
        module: 0,
        state: if index == running { UnitState::Running } else { UnitState::Verified },
        ..proto.clone()
    }).collect();
    run.modules = vec![Module {
        id: "core".into(), purpose: "Core".into(), depends: vec![], units: (0..LONG_CHECKLIST).collect(), contract: None,
    }];
    run.goals = vec![GoalItem { id: "G1".into(), title: "Long goal".into(), modules: vec![0] }];
    s
}

/// The checklist's frame, the unit rows built in it, and whether it offers the jump back.
struct ChecklistPaint {
    frame: gpui_kit::Bounds<gpui_kit::Pixels>,
    units: Vec<(usize, gpui_kit::Bounds<gpui_kit::Pixels>)>,
    jump: bool,
}
fn checklist_paint(cx: &mut TestAppContext, w: AnyWindowHandle) -> ChecklistPaint {
    ux_support::capture(cx, w);
    cx.update_window(w, |_, window, _| {
        let list: ElementId = "todo-list".into();
        let frame = window.elements().iter()
            .find(|e| e.path().last() == Some(&list))
            .expect("the Run screen paints the checklist")
            .bounds();
        let units = window.elements().iter()
            .filter_map(|e| match e.path().last() {
                Some(ElementId::NamedInteger(name, code)) if name.as_ref() == "todo-unit" => Some(((code & 0xFF_FFFF) as usize, e.bounds())),
                _ => None,
            })
            .collect();
        let jump = gpui_kit::base::test_support::texts(window).iter().any(|t| t.visible() && t.text() == "Back to active work");
        ChecklistPaint { frame, units, jump }
    }).unwrap()
}
fn focus_checklist(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let in_checklist = |cx: &mut TestAppContext| cx.update_window(w, |_, w, _| {
        w.context_stack().iter().any(|context| {
            context.primary().is_some_and(|entry| entry.key.as_ref() == "ChecklistList")
        })
    }).unwrap();
    assert!((0..60).any(|_| {
        cx.update_window(w, |_, w, cx| w.press("tab", cx)).unwrap();
        ux_support::capture(cx, w);
        in_checklist(cx)
    }), "Tab must reach the Checklist's focus scope");
}
fn rows_area(cx: &mut TestAppContext, w: AnyWindowHandle) -> (gpui_kit::Pixels, gpui_kit::Pixels) {
    use axiom::desktop::theme;
    let inset = cx.update(|cx| theme::space(theme::density(cx), theme::Step::Xs));
    let frame = checklist_paint(cx, w).frame;
    (frame.origin.y + inset, frame.origin.y + frame.size.height - inset)
}

#[gpui_kit::test]
fn checklist_end_and_down_past_the_last_visible_row_keep_the_cursor_row_whole(cx: &mut TestAppContext) {
    let (w, _) = ux_support::open(cx, Lang::En, long_checklist(0), Screen::Run);
    focus_checklist(cx, w);
    let (top, bottom) = rows_area(cx, w);
    let whole = |paint: &ChecklistPaint, unit: usize| paint.units.iter().any(|(n, b)| {
        *n == unit && b.origin.y >= top && b.origin.y + b.size.height <= bottom
    });

    cx.update_window(w, |_, w, cx| w.press("home", cx)).unwrap();
    let home = checklist_paint(cx, w);
    let last_shown = home.units.iter().map(|(n, _)| *n).max().expect("the checklist paints unit rows");
    assert!(last_shown + 1 < LONG_CHECKLIST, "the fixture must scroll: {last_shown} of {LONG_CHECKLIST} shown");
    let goal_and_module = 2;
    for _ in 0..last_shown + goal_and_module {
        cx.update_window(w, |_, w, cx| w.press("down", cx)).unwrap();
    }
    let down = checklist_paint(cx, w);
    assert!(whole(&down, last_shown),
        "Down onto the last visible row must keep it whole in the rows area {top:?}..{bottom:?}: {:?}", down.units);
    cx.update_window(w, |_, w, cx| w.press("down", cx)).unwrap();
    let past = checklist_paint(cx, w);
    assert!(whole(&past, last_shown + 1),
        "Down past the last visible row must bring unit {} whole into the rows area {top:?}..{bottom:?}: {:?}",
        last_shown + 1, past.units);

    cx.update_window(w, |_, w, cx| w.press("end", cx)).unwrap();
    let end = checklist_paint(cx, w);
    assert!(whole(&end, LONG_CHECKLIST - 1),
        "End must leave the last row whole and visible in the rows area {top:?}..{bottom:?}: {:?}", end.units);
}

#[gpui_kit::test]
fn checklist_follow_target_hidden_by_the_whole_row_cut_offers_back_to_active_work(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (target, rows_above) = (30, 11);
    let starting_height = px(860.);
    let (w, _) = ux_support::open_sized(cx, Lang::En, long_checklist(target), Screen::Run, size(px(1440.), starting_height));
    let (top, bottom) = rows_area(cx, w);
    let row = checklist_paint(cx, w).units.first().map(|(_, b)| b.size.height).expect("the checklist paints unit rows");
    let band_bottom = row * (rows_above + 1) as f32;
    let grow = band_bottom - px(2.) - (bottom - top);
    assert!(grow >= px(0.), "the fixture must grow the window: rows area {:?}, row {row:?}", bottom - top);
    let (w, _) = ux_support::open_sized(cx, Lang::En, long_checklist(target), Screen::Run, size(px(1440.), starting_height + grow));
    focus_checklist(cx, w);
    let (top, bottom) = rows_area(cx, w);
    let frame = checklist_paint(cx, w).frame;
    assert!(bottom - top < band_bottom && band_bottom <= frame.size.height - (top - frame.origin.y),
        "the fixture must put the running unit's bottom in the inset band: rows area {:?}, frame {frame:?}, unit bottom {band_bottom:?}",
        bottom - top);

    cx.update_window(w, |_, w, cx| w.press("end", cx)).unwrap();
    for _ in 0..(LONG_CHECKLIST - 1 - (target - rows_above)) {
        cx.update_window(w, |_, w, cx| w.press("up", cx)).unwrap();
    }
    let paint = checklist_paint(cx, w);
    assert!(paint.units.iter().any(|(n, b)| *n == target - rows_above && b.origin.y == top),
        "Up onto unit {} scrolls it to the top of the rows area {top:?}: {:?}", target - rows_above, paint.units);
    assert!(!paint.units.iter().any(|(n, _)| *n == target),
        "the running unit sits in the inset band, so the whole-row list does not build it: {:?}", paint.units);
    assert!(paint.jump,
        "a running unit the whole-row cut hides is not in view, so the checklist must offer 'Back to active work'");
}
