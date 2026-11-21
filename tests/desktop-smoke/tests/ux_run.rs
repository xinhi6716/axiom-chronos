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
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};
use std::{cell::RefCell, rc::Rc, sync::Arc};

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

#[gpui_kit::test]
fn run_status_degrades_independently_under_file_and_backend_faults(cx: &mut TestAppContext) {
    use axiom::{
        base::wish_store,
        desktop::data::faults::{self, Fault, FaultPlan},
    };
    use serde_json::json;
    use std::{env, ffi::OsString, fs, time::{SystemTime, UNIX_EPOCH}};

    struct RestoreHome(Option<OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(prior) => env::set_var("AXIOM_HOME", prior),
                None => env::remove_var("AXIOM_HOME"),
            }
        }
    }

    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(env::var_os("AXIOM_HOME"));
    env::set_var("AXIOM_HOME", home.path());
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
        let store = wish_store(home.path(), &project, Some(wish)).unwrap();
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
        let expected = if case == "ready" { "Remaining: 17 units, 3 modules" } else { "status not available" };
        assert!(
            ux_support::shows(&capture, "run-status-feed", expected),
            "{case}: the Run status panel must show {expected:?}"
        );
        assert!(!ux_support::shows(&capture, "run-status-feed", "The project-level decoy"));
        assert!(has(cx, window, "action:run.make-wish"), "{case}: Run actions must remain usable");
        cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    }
}
