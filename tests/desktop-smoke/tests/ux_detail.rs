mod ux_support;

use axiom::desktop::{
    demo,
    i18n::Lang,
    model::{AppState, LogLevel, LogLine, Screen, Selection, UnitState},
    ux::{
        seams::{
            ApprovalCard, ApprovalService, FakeApprovals, FakeSessions, FakeUnitActions,
            SessionKind, UnitEvidence, WorkerSession,
        },
        Page,
    },
};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};
use std::sync::Arc;

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, id: impl Into<ElementId>) {
    cx.update_window(w, |_, w, cx| w.click(id, cx)).unwrap();
    ux_support::capture(cx, w);
}
fn press(cx: &mut TestAppContext, w: AnyWindowHandle, key: &str) {
    cx.update_window(w, |_, w, cx| w.press(key, cx)).unwrap();
    ux_support::capture(cx, w);
}
fn input(cx: &mut TestAppContext, w: AnyWindowHandle, id: &'static str, text: &str) {
    let editor: ElementId = (ElementId::from(id), "input").into();
    click(cx, w, editor.clone());
    cx.update_window(w, |_, w, cx| w.input(text, cx)).unwrap();
    ux_support::capture(cx, w);
    let value = cx
        .update_window(w, |_, w, _| {
            w.elements()
                .into_iter()
                .find(|e| e.path().contains(&editor) && e.value().is_some())
                .and_then(|e| e.value().map(str::to_owned))
        })
        .unwrap();
    assert!(
        value.as_deref().is_some_and(|v| v.contains(text)),
        "input {id} value {value:?}"
    );
}
fn shows(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str, text: &str) {
    let lines = ux_support::capture(cx, w);
    assert!(ux_support::shows(&lines, id, text), "missing {id}: {text}");
}
fn disabled(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str, expected: bool) {
    ux_support::capture(cx, w);
    let id: ElementId = id.to_owned().into();
    let (found, is_disabled) = cx
        .update_window(w, |_, w, _| {
            let elements = w.elements();
            let matches: Vec<_> = elements.iter().filter(|e| e.path().contains(&id)).collect();
            (
                !matches.is_empty(),
                matches.iter().any(|e| e.disabled() == Some(true)),
            )
        })
        .unwrap();
    assert!(found, "missing {id:?}");
    assert_eq!(is_disabled, expected, "{id:?} disabled state");
}
fn clean() -> AppState {
    let mut s = demo::state();
    let current = s.current.unwrap();
    let run = s.runs[current].clone();
    s.runs = vec![run];
    s.current = Some(0);
    s.ux.activity.clear();
    s.ux.notices.clear();
    s.ux.seams.interjections = None;
    let run = &mut s.runs[0];
    run.needs.clear();
    run.warnings.clear();
    run.decisions.clear();
    run.log.clear();
    s.selection = Selection::None;
    s
}
fn card(s: &AppState, id: &str) -> ApprovalCard {
    ApprovalCard {
        action_id: id.into(),
        version: 1,
        session: s.run().unwrap().session.to_string(),
        action: "Publish".into(),
        target: "Report".into(),
        scope: "Report only".into(),
        cost_usd: Some(1.0),
    }
}
fn tr(lang: Lang, en: &'static str, zh: &'static str) -> &'static str {
    if lang == Lang::En {
        en
    } else {
        zh
    }
}

#[gpui_kit::test]
fn recent_events_are_summaries_with_expandable_evidence(cx: &mut TestAppContext) {
    for lang in [Lang::En, Lang::ZhTw] {
        let mut s = clean();
        s.ux.seams.approvals = None;
        s.runs[s.current.unwrap()].log = vec![LogLine {
            time: "10:00".into(),
            source: "chronos".into(),
            text: r#"{"type":"chronos","subtype":"max_turns","turn_limit":40}"#.into(),
            level: LogLevel::Warn,
        }];
        let (w, _) = ux_support::open(cx, lang, s, Screen::Run);
        let lines = ux_support::capture(cx, w);
        assert!(
            ux_support::shows(
                &lines,
                "event-summary",
                tr(lang, "Stopped at the turn limit", "已達回合上限而停止")
            ),
            "{lines:#?}"
        );
        assert!(!lines
            .iter()
            .any(|l| l.path.iter().any(|id| id == "event") && l.text.starts_with("{\"")));
        assert!(!ux_support::shows(&lines, "event-raw", "turn_limit"));
        click(cx, w, "event-raw-toggle");
        shows(cx, w, "event-raw", "turn_limit");
        click(cx, w, "event-raw-toggle");
        assert!(!ux_support::shows(
            &ux_support::capture(cx, w),
            "event-raw",
            "turn_limit"
        ));
    }
}

#[gpui_kit::test]
fn raw_evidence_taller_than_the_overview_opens_at_its_summary(cx: &mut TestAppContext) {
    let fields: Vec<String> = (0..90).map(|index| format!(r#""field_{index:02}":"value {index}""#)).collect();
    let mut s = clean();
    s.ux.seams.approvals = None;
    s.runs[0].log = vec![LogLine {
        time: "10:00".into(),
        source: "chronos".into(),
        text: format!(r#"{{"type":"chronos","subtype":"max_turns","turn_limit":40,{}}}"#, fields.join(",")).into(),
        level: LogLevel::Warn,
    }];
    let (w, _) = ux_support::open(cx, Lang::En, s, Screen::Run);
    ux_support::capture(cx, w);
    click(cx, w, "event-raw-toggle");
    for _ in 0..3 {
        ux_support::capture(cx, w);
    }
    cx.update_window(w, |_, window, _| {
        let viewport: ElementId = "detail-events-viewport".into();
        let region = window.elements().iter()
            .find(|e| e.path().last() == Some(&viewport))
            .expect("the Run screen paints the event overview")
            .bounds();
        let (top, bottom) = (region.origin.y, region.origin.y + region.size.height);
        let texts = gpui_kit::base::test_support::texts(window);
        let painted = |id: &str| {
            let id: ElementId = id.to_owned().into();
            texts.iter().find(|t| t.visible() && t.path().contains(&id)).map(|t| t.bounds())
        };
        let raw = painted("event-raw").expect("the expanded raw evidence is painted");
        assert!(raw.size.height > region.size.height,
            "the fixture's raw evidence must be taller than the overview: {raw:?} in {region:?}");
        let summary = painted("event-summary").filter(|b| b.origin.y >= top && b.origin.y + b.size.height <= bottom);
        assert!(summary.is_some(), "the event summary must stay in view when its raw evidence is taller than the overview {region:?}");
        let toggle = painted("event-raw-toggle").filter(|b| b.origin.y >= top && b.origin.y + b.size.height <= bottom);
        assert!(toggle.is_some(), "the raw evidence toggle must stay in view when the evidence is taller than the overview {region:?}");
        let line = summary.map_or(raw.size.height, |b| b.size.height);
        assert!(raw.origin.y >= top && raw.origin.y + line <= bottom,
            "the first raw line must be in view: raw {raw:?}, overview {region:?}");
    }).unwrap();
}

#[gpui_kit::test]
fn approvals_are_idempotent_and_require_fresh_review(cx: &mut TestAppContext) {
    fn receipt_on_run(
        cx: &mut TestAppContext,
        w: AnyWindowHandle,
        state: &gpui_kit::Entity<AppState>,
        lang: Lang,
        expected: &str,
    ) {
        assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Run);
        assert_eq!(
            state.read_with(cx, |s, _| s.selection.clone()),
            Selection::None
        );
        let lines = ux_support::capture(cx, w);
        assert!(ux_support::shows(&lines, "approval-receipt", expected),
            "{lang:?}: run page omitted approval receipt {expected:?}: {lines:#?}");
        cx.update_window(w, |_, window, _| {
            let id: ElementId = "approval-receipt".into();
            let viewport = window.viewport_size();
            let texts = gpui_kit::base::test_support::texts(window);
            let text = texts
                .iter()
                .find(|t| t.visible() && t.path().contains(&id) && t.text().contains(expected))
                .expect("receipt must be painted, not merely retained in approval state");
            let b = text.bounds();
            assert!(
                b.size.width > gpui_kit::px(0.)
                    && b.size.height > gpui_kit::px(0.)
                    && b.origin.x >= gpui_kit::px(0.)
                    && b.origin.y >= gpui_kit::px(0.)
                    && b.origin.x + b.size.width <= viewport.width
                    && b.origin.y + b.size.height <= viewport.height,
                "{lang:?}: approval receipt must be fully inside the run viewport: {b:?}"
            );
        })
        .unwrap();
    }

    for lang in [Lang::En, Lang::ZhTw] {
        let mut s = clean();
        let approvals = Arc::new(FakeApprovals::new(vec![card(&s, "approve")]));
        s.ux.seams.approvals = Some(approvals.clone());
        let (w, state) = ux_support::open(cx, lang, s, Screen::Run);
        shows(cx, w, "approval-action", "sample-lab · Publish Report");
        click(cx, w, "approval-approve");
        press(cx, w, "enter");
        receipt_on_run(
            cx,
            w,
            &state,
            lang,
            tr(lang, "Done: Publish: Report", "已執行：Publish: Report"),
        );
        click(cx, w, "approval-approve");
        assert_eq!(approvals.executions("approve"), 1);
        let index = state.read_with(cx, |s, _| {
            s.run()
                .unwrap()
                .units
                .iter()
                .position(|u| u.state == UnitState::Failed)
                .unwrap()
        });
        state.update(cx, |s, cx| s.select(Selection::Unit(index), cx));
        ux_support::capture(cx, w);
        click(cx, w, "detail-back");
        receipt_on_run(cx, w, &state, lang, tr(lang, "Done:", "已執行："));
        click(cx, w, "approval-approve");
        assert_eq!(approvals.executions("approve"), 1);

        let mut s = clean();
        let reject = Arc::new(FakeApprovals::new(vec![card(&s, "reject")]));
        s.ux.seams.approvals = Some(reject.clone());
        let (w, state) = ux_support::open(cx, lang, s, Screen::Run);
        disabled(cx, w, "approval-reject", true);
        click(cx, w, "approval-reject");
        assert_eq!(reject.pending().len(), 1);
        input(cx, w, "approval-reason", "not yet");
        disabled(cx, w, "approval-reject", false);
        click(cx, w, "approval-reject");
        receipt_on_run(cx, w, &state, lang, tr(lang, "Rejected", "已拒絕"));
        assert_eq!(reject.executions("reject"), 0);

        let mut s = clean();
        let stale = Arc::new(FakeApprovals::new(vec![card(&s, "stale")]));
        s.ux.seams.approvals = Some(stale.clone());
        let (w, state) = ux_support::open(cx, lang, s, Screen::Run);
        shows(cx, w, "approval-card", "Publish");
        stale.bump_version("stale");
        click(cx, w, "approval-approve");
        receipt_on_run(
            cx,
            w,
            &state,
            lang,
            tr(
                lang,
                "Changed since you looked. Review it again.",
                "內容已變更，請重新檢視。",
            ),
        );
        assert_eq!(stale.executions("stale"), 0);
        assert_eq!(stale.pending()[0].version, 2);
        click(cx, w, "approval-approve");
        receipt_on_run(cx, w, &state, lang, tr(lang, "Done:", "已執行："));
        assert_eq!(stale.executions("stale"), 1);
    }
}

#[gpui_kit::test]
fn an_approval_in_one_wish_keeps_another_wishs_live_overview(cx: &mut TestAppContext) {
    use axiom::desktop::ux::{
        activity::Projection,
        events::{Notice, NoticeKind},
    };

    let mut s = clean();
    let approvals = Arc::new(FakeApprovals::new(vec![card(&s, "approve")]));
    s.ux.seams.approvals = Some(approvals.clone());
    let mut other = s.runs[0].clone();
    let (w, state) = ux_support::open_sized(cx, Lang::En, s, Screen::Run, gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(1200.)));
    shows(cx, w, "run-brief-text", "1 pending approval");
    state.update(cx, |s, cx| s.select(Selection::Unit(0), cx));
    ux_support::capture(cx, w);
    click(cx, w, "run-review-approvals");
    assert_eq!(state.read_with(cx, |s, _| s.selection.clone()), Selection::None);
    click(cx, w, "approval-approve");
    press(cx, w, "enter");
    assert_eq!(approvals.executions("approve"), 1, "record a real approval before switching wishes");
    shows(cx, w, "approval-receipt", "Done: Publish: Report");

    other.session = "other-live-wish".into();
    other.status = axiom::desktop::model::RunStatus::Active;
    other.units[0].state = axiom::desktop::model::UnitState::Running;
    let session = other.session.clone();
    state.update(cx, |s, cx| {
        s.ux.activity.insert(session.clone(), Projection::default());
        s.ux.notices.insert(session.clone(), vec![Notice {
            key: "other-wish-scope".into(),
            at_ms: None,
            kind: NoticeKind::ScopeFailure {
                unit: other.units[0].id.to_string(),
                allowed: vec![],
                outside: vec!["live-wish.txt".into()],
                outside_count: 1,
                ignored: vec![],
            },
        }]);
        s.ux.seams.sessions = Some(Arc::new(FakeSessions::new(vec![WorkerSession {
            id: "other-worker-session".into(),
            run: session.to_string(),
            unit: Some(other.units[0].id.to_string()),
            title: "Other worker".into(),
            kind: SessionKind::Terminal,
        }])));
        s.runs.push(other);
        s.open_run(1, cx);
    });
    let lines = ux_support::capture(cx, w);
    assert!(ux_support::shows(&lines, "who-running", "Working now"),
        "another wish's approval receipt must leave the worker activity visible");
    assert!(ux_support::shows(&lines, "watch-session", "Watch"));
    assert!(ux_support::shows(&lines, "notice-scope-failure", "live-wish.txt"));
    assert!(!ux_support::shows(&lines, "approval-receipt", "Done: Publish: Report"));
    assert!(cx.update_window(w, |_, window, _| {
        window.elements().iter().any(|element| element.path().contains(&"overview-board".into()))
    }).unwrap(), "another wish's approval receipt must leave the board visible");
    state.update(cx, |s, cx| s.open_run(0, cx));
    shows(cx, w, "approval-receipt", "Done: Publish: Report");
}

fn failed_state() -> (AppState, Arc<FakeUnitActions>, String) {
    let mut s = clean();
    let run = s.run().unwrap();
    let index = run
        .units
        .iter()
        .position(|u| u.state == UnitState::Failed)
        .unwrap();
    let unit = run.units[index].id.to_string();
    let session = run.session.to_string();
    let actions = Arc::new(FakeUnitActions::new());
    actions.set_evidence(
        &session,
        &unit,
        UnitEvidence {
            failure: Some("verification failed".into()),
            ..Default::default()
        },
    );
    s.selection = Selection::Unit(index);
    s.ux.seams.unit_actions = Some(actions.clone());
    (s, actions, unit)
}

#[gpui_kit::test]
fn failed_unit_retry_and_waiver(cx: &mut TestAppContext) {
    for lang in [Lang::En, Lang::ZhTw] {
        let (s, actions, unit) = failed_state();
        let (w, _) = ux_support::open(cx, lang, s, Screen::Run);
        shows(cx, w, "unit-evidence", "verification failed");
        click(cx, w, "unit-retry");
        shows(cx, w, "unit-action-receipt", "retry accepted");
        click(cx, w, "unit-retry");
        assert_eq!(actions.count(&unit, "retry"), 1);

        let (s, actions, unit) = failed_state();
        let (w, _) = ux_support::open(cx, lang, s, Screen::Run);
        click(cx, w, "unit-waive");
        disabled(cx, w, "unit-waive-confirm", true);
        click(cx, w, "unit-waive-confirm");
        assert_eq!(actions.count(&unit, "waive"), 0);
        input(cx, w, "unit-waive-reason", " ");
        disabled(cx, w, "unit-waive-confirm", true);
        input(cx, w, "unit-waive-reason", "accepted risk");
        disabled(cx, w, "unit-waive-confirm", false);
        click(cx, w, "unit-waive-confirm");
        shows(cx, w, "unit-action-receipt", "waive accepted");
        assert_eq!(actions.count(&unit, "waive"), 1);
    }
}

fn watch_session_opens_the_selected_worker_session(cx: &mut TestAppContext, lang: Lang) {
    let mut s = clean();
    let run = s.run().unwrap();
    let index = run
        .units
        .iter()
        .position(|u| u.state == UnitState::Running)
        .unwrap();
    let session = WorkerSession {
        id: "terminal".into(),
        run: run.session.to_string(),
        unit: Some(run.units[index].id.to_string()),
        title: "Terminal".into(),
        kind: SessionKind::Terminal,
    };
    let sessions = Arc::new(FakeSessions::new(vec![session]));
    s.selection = Selection::Unit(index);
    s.ux.seams.sessions = Some(sessions);
    let (w, state) = ux_support::open(cx, lang, s, Screen::Run);
    let label = cx.update_window(w, |_, w, _| {
        w.try_find("watch-session")
            .filter(|button| button.visible())
            .and_then(|button| button.label().map(str::to_owned))
    }).unwrap();
    assert_eq!(
        label.as_deref(),
        Some(tr(lang, "Watch session", "觀看工作階段")),
        "{lang:?}: the visible Watch action must expose its localized name"
    );
    click(cx, w, "watch-session");
    assert_eq!(
        state.read_with(cx, |s, _| s.ux.page.clone()),
        Some(Page::Session("terminal".into()))
    );
}

#[gpui_kit::test]
fn session_en(cx: &mut TestAppContext) {
    watch_session_opens_the_selected_worker_session(cx, Lang::En);
}
#[gpui_kit::test]
fn session_zh_tw(cx: &mut TestAppContext) {
    watch_session_opens_the_selected_worker_session(cx, Lang::ZhTw);
}

/// Counts `pending` reads, which the Detail approval poll makes every interval.
#[derive(Default)]
struct CountingApprovals(std::sync::atomic::AtomicUsize);

impl CountingApprovals {
    fn reads(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl ApprovalService for CountingApprovals {
    fn pending(&self) -> Vec<ApprovalCard> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Vec::new()
    }
    fn decide(&self, _: &axiom::desktop::ux::seams::Decision) -> axiom::base::Res<axiom::desktop::ux::seams::ApprovalReceipt> {
        Err(axiom::base::Failure::new("unsupported", "this fake only counts reads"))
    }
}

/// AM-2026-12-01-246 F4: approval cards come only from wish stores, so with no run the poll
/// would read an empty directory twice a second for nothing.
#[gpui_kit::test]
fn the_approval_poll_waits_for_a_run(cx: &mut TestAppContext) {
    let mut s = clean();
    let run = s.runs.remove(0);
    s.current = None;
    let approvals = Arc::new(CountingApprovals::default());
    s.ux.seams.approvals = Some(approvals.clone());
    let (_, state) = ux_support::open(cx, Lang::En, s, Screen::Run);
    let at_ready = approvals.reads();
    for _ in 0..10 {
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
    }
    assert_eq!(approvals.reads(), at_ready, "approval poll ran with no runs");
    state.update(cx, |s, cx| {
        s.runs = vec![run];
        s.current = Some(0);
        cx.notify();
    });
    cx.run_until_parked();
    let resumed = approvals.reads();
    assert!(resumed > at_ready, "a run appearing must load its approvals");
    for _ in 0..2 {
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
    }
    assert!(approvals.reads() > resumed, "the approval poll must run again while a run exists");
}
