mod research_support;
use axiom::{
    desktop::{
        i18n::Lang,
        research::{LoadState, ResearchRef as UiResearchRef, ResearchSeams, Tab, Workbench},
        ux::Page,
    },
    research_workspace::{
        index::{Filter, Op},
        seams::{FakeRenderer, PageImage, PageRenderer},
        session::{self, ResearchRef},
    },
    seams::SystemClock,
};
use gpui_kit::{
    component::ThemeMode,
    test::{TestQueryExt as _, TestWindowExt as _},
    AppContext as _, TestAppContext,
};
use research_support::*;
use std::{path::Path, sync::Arc, time::Duration};

fn seams(home: &Path) -> ResearchSeams {
    ResearchSeams {
        research_home: Some(home.to_owned()),
        ..Default::default()
    }
}
fn wait_saved_tab(home: &Path, tab: &str) -> session::SessionPrefs {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let prefs = session::load(home);
        if prefs.views.values().any(|view| view.tab == tab) {
            return prefs;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "session did not save tab {tab}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
const PALETTE: &str = if cfg!(target_os = "macos") {
    "cmd-k"
} else {
    "ctrl-k"
};

#[gpui_kit::test]
fn empty_state_has_one_message(cx: &mut TestAppContext) {
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        ResearchSeams::default(),
        true,
    );
    let lines = capture(cx, window);
    assert_eq!(
        lines
            .iter()
            .filter(|(_, text)| text == "No research open")
            .count(),
        1,
        "Research must show No research open exactly once"
    );
}

#[gpui_kit::test]
fn folder_form_has_one_open_action(cx: &mut TestAppContext) {
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        ResearchSeams::default(),
        true,
    );
    cx.update_window(window, |_, window, _| {
        let count = ["research-open-button", "research-primary"]
            .into_iter()
            .filter(|id| window.try_find(*id).is_some())
            .count();
        assert_eq!(count, 1, "Research must have one folder-open action");
    })
    .unwrap();
}

#[gpui_kit::test]
fn empty_tabs_keep_registered_panels_visible(cx: &mut TestAppContext) {
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        ResearchSeams::default(),
        true,
    );
    for tab in ["map", "sources", "evidence", "dataset", "exports"] {
        click(cx, window, &format!("research-tab-{tab}"));
        cx.update_window(window, |_, window, _| {
            assert!(
                window
                    .try_find(format!("research.{tab}.panel"))
                    .is_some_and(|panel| panel.visible()),
                "empty Research tabs must keep their registered panels visible: {tab}"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn feeds_report_independent_tab_results(cx: &mut TestAppContext) {
    use axiom::desktop::{
        components::panel::PanelState, research::adapter::ResearchAdapter,
        ux::seams::research::ResearchPort as _,
    };
    let root = fixture_copy("rram");
    std::fs::write(root.join("project/data/literature_inventory.csv"), b"\xff").unwrap();
    let adapter = ResearchAdapter::new(ResearchSeams::default(), None);
    adapter.open(root.join("project"), Some(root.join("store")));
    let feeds = cx.update(|cx| adapter.feeds(cx));
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let states = loop {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        let states = [
            feeds.map.snapshot().state,
            feeds.sources.snapshot().state,
            feeds.evidence.snapshot().state,
            feeds.dataset.snapshot().state,
            feeds.exports.snapshot().state,
        ];
        if matches!(
            states[1],
            PanelState::Failed { .. } | PanelState::Corrupt { .. }
        ) && states.iter().all(|state| *state != PanelState::Loading)
        {
            break states;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "malformed inventory must fail only the sources feed: {states:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(states[0], PanelState::Ready);
    assert_eq!(states[2], PanelState::Ready);
    assert_eq!(states[3], PanelState::Ready);
    assert_eq!(states[4], PanelState::Ready);
}

#[gpui_kit::test]
fn back_control_does_not_span_the_page(cx: &mut TestAppContext) {
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        ResearchSeams::default(),
        true,
    );
    cx.update_window(window, |_, window, _| {
        let back = window.try_find("research-back");
        assert!(
            back.is_none_or(|back| back.bounds().size.width < gpui_kit::px(180.)),
            "Research Back must be absent or compact"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn corrupt_session_preferences_keep_research_usable(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let home = temp_dir();
    let settings = home.join("session.json");
    let corrupt = b"{not json";
    std::fs::write(&settings, corrupt).unwrap();
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        seams(&home),
        true,
    );
    start_open(cx, window, &copy.join("project"));

    let start = std::time::Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(250));
        let lines = capture(cx, window);
        let failed_page = cx
            .update_window(window, |_, window, _| {
                window.try_find("retry:research.page").is_some()
            })
            .unwrap();
        assert!(
            !failed_page,
            "preference save failure must keep the Research panel Ready"
        );
        if start.elapsed() >= Duration::from_millis(250)
            && shows(&lines, "research-load", "Ready")
            && shows(&lines, "research-notice", "Could not save research preferences")
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "Research must become Ready and show a preference save notice: {lines:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    for tab in ["sources", "evidence", "dataset", "exports", "map"] {
        click(cx, window, &format!("research-tab-{tab}"));
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find(format!("research.{tab}.panel")).is_some(),
                "the {tab} tab must remain usable after a failed preference save"
            );
        })
        .unwrap();
    }
    assert_eq!(std::fs::read(settings).unwrap(), corrupt);
}

#[gpui_kit::test]
fn preferences_leave_overlapping_research_source_unchanged(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let root = copy.join("project");
    let before = tree_hash(&copy);
    let (window, _) = open_research(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        &root,
        seams(&root),
    );
    click(cx, window, "research-tab-dataset");
    assert!(
        shows(&capture(cx, window), "research-load", "Ready"),
        "a read-only research source must remain usable"
    );
    assert_eq!(
        tree_hash(&copy),
        before,
        "research preference saves must leave an overlapping source unchanged"
    );
}

#[cfg(windows)]
fn open_with_named_source(
    cx: &mut TestAppContext,
    home: &Path,
) -> (gpui_kit::AnyWindowHandle, std::path::PathBuf) {
    let root = fixture_copy("rawonly");
    let named = root.join("named");
    std::fs::create_dir(&named).unwrap();
    let manifest = root.join("research-manifest.json");
    let mut content: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    content["roots"] = serde_json::json!({"external": "named"});
    std::fs::write(&manifest, serde_json::to_vec(&content).unwrap()).unwrap();
    let (window, _) = open_research(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1920., 1200.),
        &root,
        seams(home),
    );
    assert!(shows(&capture(cx, window), "research-load", "Ready"));
    click(cx, window, "research-tab-dataset");
    wait_saved_tab(home, "dataset");
    (window, named)
}

#[cfg(windows)]
fn retarget_source(named: &Path, home: &Path) {
    std::fs::remove_dir(named).unwrap();
    let result = axiom::base::proc::cmd("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(named)
        .arg(home)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "fixture must redirect the named source: {:?}",
        result
    );
    assert_eq!(std::fs::canonicalize(named).unwrap(), std::fs::canonicalize(home).unwrap());
}

#[cfg(windows)]
#[gpui_kit::test]
fn preferences_recheck_a_retargeted_source(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (window, named) = open_with_named_source(cx, home.path());
    retarget_source(&named, home.path());
    let settings = named.join("session.json");
    let before = std::fs::read(&settings).unwrap();
    click(cx, window, "research-tab-evidence");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let after = loop {
        cx.executor().advance_clock(Duration::from_millis(100));
        let after = std::fs::read(&settings).unwrap();
        if after != before
            || shows(
                &capture(cx, window),
                "research-notice",
                "Could not save research preferences",
            )
        {
            break after;
        }
        assert!(std::time::Instant::now() < deadline, "preference write must finish");
        std::thread::sleep(Duration::from_millis(2));
    };
    std::fs::remove_dir(named).unwrap();
    assert_eq!(after, before, "a retargeted source must not receive a session write");
    assert!(shows(&capture(cx, window), "research-load", "Ready"));
}

#[cfg(windows)]
#[gpui_kit::test]
fn layout_rechecks_a_retargeted_source(cx: &mut TestAppContext) {
    use axiom::desktop::layout::persist;
    use gpui_kit::{point, px};
    let home = tempfile::tempdir().unwrap();
    cx.update(|cx| persist::init(home.path(), cx));
    let (window, named) = open_with_named_source(cx, home.path());
    cx.update(|cx| persist::remember("run.columns", vec![500., 500.], cx)).unwrap();
    cx.update(|cx| persist::flush(cx)).unwrap();
    let destination = home.path().join("desktop");
    let before = tree_hash(&destination);
    let (entered, waiting) = std::sync::mpsc::channel();
    let (resume, paused) = std::sync::mpsc::channel();
    cx.update(|cx| {
        persist::remember_guarded("test.pause", vec![1.], move |_| {
            entered.send(()).unwrap();
            let _ = paused.recv_timeout(Duration::from_secs(10));
            Err(axiom::base::Failure::new("test_pause", "release test barrier"))
        }, cx)
    }).unwrap();
    waiting.recv_timeout(Duration::from_secs(3)).expect("layout worker reached the barrier");
    let moved = cx
        .update_window(window, |_, window, cx| {
            let bounds = window.find("research-dataset-split-frame").bounds();
            let start = bounds.origin + point(bounds.size.width / 2., px(10.));
            window.drag(start, start + point(px(4.), px(0.)), cx);
            bounds.origin.x
        })
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(
            window.find("research-dataset-split-frame").bounds().origin.x > moved,
            "the resize must stay usable while persistence is pending"
        );
    })
    .unwrap();
    retarget_source(&named, &destination);
    resume.send(()).unwrap();
    let _ = cx.update(|cx| persist::flush(cx));
    std::fs::remove_dir(named).unwrap();
    assert_eq!(
        tree_hash(&destination),
        before,
        "a source retargeted after a real resize was queued must retain its bytes and entries"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !shows(&capture(cx, window), "research-notice", "Could not save research preferences") {
        assert!(std::time::Instant::now() < deadline, "the rejected write must reach the workbench");
        cx.executor().advance_clock(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn research_navigation_is_selected(cx: &mut TestAppContext) {
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        ResearchSeams::default(),
        true,
    );
    cx.update_window(window, |_, window, _| {
        assert!(
            window
                .elements()
                .iter()
                .any(|e| e.label() == Some("Research") && e.selected() == Some(true)),
            "Research navigation must be present and selected on the Research page"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn palette_is_gated_and_opens_research(cx: &mut TestAppContext) {
    let home = temp_dir();
    let (window, state) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        ResearchSeams::default(),
        false,
    );
    press(cx, window, PALETTE);
    type_text(cx, window, "Research workbench");
    press(cx, window, "enter");
    assert_ne!(
        state.read_with(cx, |s, _| s.ux.page.clone()),
        Some(Page::Research)
    );
    press(cx, window, "escape");
    state.update(cx, |s, cx| {
        s.ux.research = seams(&home);
        cx.notify();
    });
    press(cx, window, PALETTE);
    type_text(cx, window, "Research workbench");
    press(cx, window, "enter");
    assert_eq!(
        state.read_with(cx, |s, _| s.ux.page.clone()),
        Some(Page::Research)
    );
    let lines = capture(cx, window);
    assert!(
        shows(&lines, "research-load", "No research open"),
        "{lines:?}"
    );
}

#[gpui_kit::test]
fn rram_blocker_is_visible_and_primary_returns_to_map(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let before = tree_hash(&copy);
    let home = temp_dir();
    let (window, _) = open_research(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1100., 700.),
        &copy.join("project"),
        seams(&home),
    );
    let lines = capture(cx, window);
    assert!(shows(&lines, "research-load", "Ready"), "{lines:?}");
    assert!(
        shows(&lines, "research-blocker", "Paused")
            && shows(&lines, "research-blocker", "rate limited"),
        "{lines:?}"
    );
    assert!(shows(&lines, "research-blocker", "Screening")
        && shows(&lines, "research-blocker", "152/172"), "{lines:?}");
    assert!(shows(&lines, "research-load", "research index"), "{lines:?}");
    assert!(
        shows(&lines, "research-primary", "Show what is blocking"),
        "{lines:?}"
    );
    assert!(visible(&lines, "research-blocker") && visible(&lines, "research-primary"));
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("research-map-panel").is_some());
        assert!(window.try_find("research-dataset-panel").is_none());
    })
    .unwrap();
    click(cx, window, "research-tab-dataset");
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("research-map-panel").is_none());
        assert!(window.try_find("research-dataset-panel").is_some());
    })
    .unwrap();
    wait_saved_tab(&home, "dataset");
    click(cx, window, "research-primary");
    wait_saved_tab(&home, "map");
    assert_eq!(tree_hash(&copy), before);
}

#[gpui_kit::test]
fn corrupt_manifest_reports_kind_and_retry(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let home = temp_dir();
    std::fs::write(copy.join("project/research-manifest.json"), "{").unwrap();
    let before = tree_hash(&copy);
    let (window, _) = open_research(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1100., 700.),
        &copy.join("project"),
        seams(&home),
    );
    let lines = capture(cx, window);
    assert!(
        shows(&lines, "research-load", "Failed: invalid_manifest"),
        "{lines:?}"
    );
    assert!(
        shows(&lines, "research-primary", "Retry opening"),
        "{lines:?}"
    );
    click(cx, window, "research-primary");
    wait_load(cx, window);
    assert!(shows(
        &capture(cx, window),
        "research-load",
        "Failed: invalid_manifest"
    ));
    assert_eq!(tree_hash(&copy), before);
}

#[gpui_kit::test]
fn headers_are_localized(cx: &mut TestAppContext) {
    for (lang, ready, dataset, blocker) in [
        (Lang::En, "Ready", "Dataset", "Paused"),
        (Lang::ZhTw, "已就緒", "資料集", "已暫停"),
    ] {
        let copy = fixture_copy("rram");
        let home = temp_dir();
        let hash = tree_hash(&copy);
        let (window, _) = open_research(
            cx,
            lang,
            ThemeMode::Dark,
            (1440., 900.),
            &copy.join("project"),
            seams(&home),
        );
        let lines = capture(cx, window);
        assert!(
            shows(&lines, "research-load", ready)
                && shows(&lines, "research-tab-dataset", dataset)
                && shows(&lines, "research-blocker", blocker),
            "{lines:?}"
        );
        if lang == Lang::ZhTw {
            assert!(
                !lines
                    .iter()
                    .any(|(_, t)| t.contains("Nothing is blocking this research")
                        || t.contains("Show what is blocking")),
                "{lines:?}"
            );
        }
        assert_eq!(tree_hash(&copy), hash);
    }
}

#[test]
fn production_paths() {
    let home = Path::new("test-home");
    let s = ResearchSeams::production(home);
    assert_eq!(
        s.research_home.as_deref(),
        Some(home.join("research").as_path())
    );
    assert_eq!(
        s.orch_home.as_deref(),
        Some(home.join("orchestrate").as_path())
    );
    assert_eq!(s.goals_home.as_deref(), Some(home));
    assert!(s.renderer.is_some());
    assert_eq!(s.page_cache_bytes, 256 * 1024 * 1024);
}

struct SlowRenderer(FakeRenderer);
impl PageRenderer for SlowRenderer {
    fn render(
        &self,
        pdf: &Path,
        sha: &str,
        page: u32,
        scale: f32,
        out: &Path,
    ) -> axiom::base::Res<PageImage> {
        std::thread::sleep(Duration::from_millis(100));
        self.0.render(pdf, sha, page, scale, out)
    }
}

#[gpui_kit::test]
fn frames_render_during_indexing(cx: &mut TestAppContext) {
    let copy = fixture_copy("rawonly");
    let home = temp_dir();
    let mut data = String::from("row_id,device,value\n");
    for i in 0..200_000 {
        data.push_str(&format!("{i},device{i},{i}\n"));
    }
    std::fs::write(copy.join("data/raw_measurements.csv"), data).unwrap();
    let before = tree_hash(&copy);
    let mut s = seams(&home);
    s.renderer = Some(Arc::new(SlowRenderer(FakeRenderer::new())));
    let (window, _) = open_shell(cx, Lang::En, ThemeMode::Dark, (1100., 700.), s, true);
    start_open_unparked(cx, window, &copy);
    // Advance the deterministic executor one task at a time so its queued
    // progress events cannot all be drained before an intervening frame.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut frames = 0;
    loop {
        let (load, blocker, primary) = cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            let texts = gpui_kit::base::test_support::texts(window);
            let select = |name: &str| texts.iter()
                .filter(|t| t.visible() && t.path().iter().any(|id| matches!(id, gpui_kit::ElementId::Name(n) if n.as_ref() == name)))
                .map(|t| t.text().to_owned()).collect::<Vec<_>>();
            (select("research-load"), select("research-blocker"), window.try_find("research-primary").and_then(|b| b.label().map(|s| s.to_string())))
        }).unwrap();
        assert!(
            load.iter()
                .any(|t| t.contains("Opening") || t.contains("Indexing")),
            "unexpected load: {load:?}"
        );
        assert!(
            blocker
                .iter()
                .any(|t| t.contains("Reading the research...")),
            "{blocker:?}"
        );
        assert_eq!(
            primary.as_deref(),
            None,
            "opening uses the single folder form"
        );
        if load.iter().any(|t| t.contains("Indexing")) {
            frames += 1;
            break;
        }
        assert!(
            !load
                .iter()
                .any(|t| t.contains("Ready") || t.contains("Failed")),
            "no indexing frame: {load:?}"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "indexing timed out: {load:?}"
        );
        cx.dispatcher.tick(false);
    }
    assert!(frames >= 1, "no frame rendered during indexing");
    wait_load(cx, window);
    let lines = capture(cx, window);
    assert!(shows(&lines, "research-load", "Ready"), "{lines:?}");
    assert_eq!(tree_hash(&copy), before);
}

fn wait_workbench(cx: &mut TestAppContext, wb: &gpui_kit::Entity<Workbench>) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let status = wb.read_with(cx, |wb, _| match &wb.load {
            LoadState::Ready => 1,
            LoadState::Failed { kind, message } => panic!("{kind}: {message}"),
            _ => 0,
        });
        if status == 1 {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "workbench timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[gpui_kit::test]
fn workbench_reopens_saved_tab_filters_and_offset(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let home = temp_dir();
    let reference = UiResearchRef {
        root: copy.join("project"),
        store: Some(copy.join("store")),
    };
    let wb = cx.new(|cx| Workbench::new(seams(&home), None, Arc::new(SystemClock), cx));
    wb.update(cx, |wb, cx| wb.open(reference.clone(), cx));
    assert!(wb.read_with(cx, |wb, _| matches!(
        wb.load,
        LoadState::Opening | LoadState::Indexing { .. }
    )));
    wait_workbench(cx, &wb);
    let filter = axiom::desktop::ux::seams::research::Filter {
        column: "device".into(),
        op: axiom::desktop::ux::seams::research::FilterOp::Eq("RRAM".into()),
    };
    wb.update(cx, |wb, cx| {
        wb.set_tab(Tab::Dataset, cx);
        wb.set_view(
            Tab::Dataset,
            |view| {
                view.filters = vec![filter.clone()];
                view.offset = 42;
            },
            cx,
        );
    });
    let reopened = cx.new(|cx| Workbench::new(seams(&home), None, Arc::new(SystemClock), cx));
    wait_workbench(cx, &reopened);
    reopened.read_with(cx, |wb, _| {
        assert_eq!(wb.tab, Tab::Dataset);
        assert_eq!(wb.view(Tab::Dataset).filters, vec![filter]);
        assert_eq!(wb.view(Tab::Dataset).offset, 42);
    });
}

#[gpui_kit::test]
fn recent_click_opens_research(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let home = temp_dir();
    let mut prefs = session::SessionPrefs::default();
    session::remember(
        &mut prefs,
        ResearchRef {
            root: copy.join("project"),
            store: Some(copy.join("store")),
        },
    );
    prefs.last = None;
    session::save(&home, &prefs).unwrap();
    let (window, _) = open_shell(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        seams(&home),
        true,
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let lines = capture(cx, window);
        if visible(&lines, "research-recent-0") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "recent item missing: {lines:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(shows(
        &capture(cx, window),
        "research-load",
        "No research open"
    ));
    click(cx, window, "research-recent-0");
    wait_load(cx, window);
    let lines = capture(cx, window);
    assert!(
        shows(&lines, "research-load", "Ready") && shows(&lines, "research-blocker", "Paused"),
        "{lines:?}"
    );
}

#[gpui_kit::test]
fn restores_dataset_tab_filters_and_offset(cx: &mut TestAppContext) {
    let copy = fixture_copy("rram");
    let home = temp_dir();
    let hash = tree_hash(&copy);
    let (window, state) = open_research(
        cx,
        Lang::En,
        ThemeMode::Dark,
        (1440., 900.),
        &copy.join("project"),
        seams(&home),
    );
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("research-view-state").is_none());
    })
    .unwrap();
    click(cx, window, "research-tab-dataset");
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("research-view-state").is_none());
    })
    .unwrap();
    let mut prefs = wait_saved_tab(&home, "dataset");
    let view = prefs
        .views
        .values_mut()
        .find(|v| v.tab == "dataset")
        .unwrap()
        .tabs
        .entry("dataset".into())
        .or_default();
    view.filters = vec![Filter {
        column: "device".into(),
        op: Op::Eq("RRAM".into()),
    }];
    view.offset = 42;
    click(cx, window, "research-back");
    session::save(&home, &prefs).unwrap();
    state.update(cx, |s, cx| {
        s.ux.page = Some(Page::Research);
        cx.notify();
    });
    frame(cx, window);
    wait_load(cx, window);
    let lines = capture(cx, window);
    assert!(
        shows(&lines, "research-tab-dataset", "Dataset"),
        "{lines:?}"
    );
    assert!(
        shows(&lines, "research-view-state", "device")
            && shows(&lines, "research-view-state", "RRAM")
            && shows(&lines, "research-view-state", "43"),
        "dataset filters and offset are not visible: {lines:?}"
    );
    assert_eq!(tree_hash(&copy), hash);
}
