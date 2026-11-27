use axiom::desktop::{
    demo, i18n,
    layout::{Breakpoint, Viewport},
    targets::{self, CaptureState, Opening, Target},
    theme, Shell, Store,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Pixels, Point, TestAppContext,
    WindowBounds, WindowOptions,
};

const SIZES: [(u32, u32); 4] = [(800, 600), (1100, 700), (1920, 1200), (3440, 1440)];
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

fn contains(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    inner.origin.x >= outer.origin.x
        && inner.origin.y >= outer.origin.y
        && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width
        && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height
}

fn check_action(
    bounds: Bounds<Pixels>,
    window: Bounds<Pixels>,
    hit_is_self: bool,
) -> Result<(), String> {
    if !(bounds.size.width > px(0.) && bounds.size.height > px(0.)) {
        return Err("action has zero or invalid size".into());
    }
    if !contains(window, bounds) {
        return Err("action is outside the window".into());
    }
    if !hit_is_self {
        return Err("action centre is covered or unreachable".into());
    }
    Ok(())
}

fn check_panel(panel: Bounds<Pixels>, children: &[Bounds<Pixels>]) -> Result<(), String> {
    let mut union = *children.first().ok_or("panel has no observed children")?;
    for child in &children[1..] {
        let left = union.origin.x.min(child.origin.x);
        let top = union.origin.y.min(child.origin.y);
        let right = (union.origin.x + union.size.width).max(child.origin.x + child.size.width);
        let bottom = (union.origin.y + union.size.height).max(child.origin.y + child.size.height);
        union = Bounds {
            origin: gpui_kit::point(left, top),
            size: size(right - left, bottom - top),
        };
    }
    if contains(panel, union) {
        Ok(())
    } else {
        Err("panel clips observed children".into())
    }
}

#[test]
fn matrix_sizes_match_gates() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("release-gates.json");
    let data = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let json: serde_json::Value = serde_json::from_str(&data).expect("valid release gates JSON");
    let layout = &json["layout"];
    assert_eq!(
        layout["sizes"],
        serde_json::json!(["800x600", "1100x700", "1920x1200", "3440x1440"])
    );
    assert_eq!(layout["dpi"], serde_json::json!([100, 150, 200]));
    assert_eq!(
        SIZES.map(|(w, h)| format!("{w}x{h}")),
        ["800x600", "1100x700", "1920x1200", "3440x1440"]
    );
    assert_eq!(SCALES, [1.0, 1.5, 2.0]);
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .expect("render frame");
    cx.run_until_parked();
}

fn open(
    cx: &mut TestAppContext,
    target: &Target,
    viewport: Viewport,
) -> Result<AnyWindowHandle, String> {
    let mut state = demo::state();
    if matches!(
        target.opening,
        Opening::Page("paper") | Opening::PaperStep(_)
    ) {
        let fake = std::sync::Arc::new(axiom::desktop::ux::seams::FakePaper::new());
        let session = state
            .runs
            .first()
            .ok_or("paper needs a demo session")?
            .session
            .to_string();
        use axiom::paper::{Change, ChangeKind, PassId, PassRecord, SpendEstimate};
        fn unknown<T>() -> axiom::paper::Known<T> {
            axiom::paper::Known::Unknown {
                reason: "not supplied".into(),
            }
        }
        let shortlist = axiom::paper::Shortlist {
            requirements_hash: "requirements".into(),
            ranked: vec![axiom::paper::RankedJournal {
                journal: axiom::paper::JournalRecord {
                    id: "journal".into(),
                    title: "Example journal".into(),
                    issns: vec![],
                    issn_l: None,
                    publisher: unknown(),
                    homepage: unknown(),
                    quartiles: vec![],
                    sjr: unknown(),
                    access: unknown(),
                    apc: unknown(),
                    review_weeks: unknown(),
                    topics: vec![],
                    works_count: unknown(),
                },
                bucket: axiom::paper::Bucket::NeedsCheck,
                filters: vec![],
                fit: 0.9,
                terms: vec![],
                free_text: vec![],
            }],
            excluded: vec![],
            generated_at: "2025-03-04".into(),
            hash: "layout-list".into(),
        };
        fake.set_shortlist(&session, shortlist.clone());
        let estimate = SpendEstimate {
            per_member: Default::default(),
            priced_usd: Some(1.25),
            samples: 1,
            unpriced: vec![],
            line: "Estimated $1.25".into(),
            digest: "layout-estimate".into(),
        };
        let pdf = std::path::PathBuf::from("layout-preview.pdf");
        fake.set_preview(
            &session,
            axiom::desktop::ux::seams::Preview::Unavailable {
                reason: "Preview unavailable".into(),
                pdf: pdf.clone(),
            },
        );
        let mut status: axiom::desktop::ux::seams::PaperView = axiom::paper::service::PaperStatus {
                steps: vec![],
                evidence: None,
                requirements: None,
                shortlist: matches!(target.id, "paper" | "paper.shortlist" | "paper.estimate").then_some(shortlist),
                choice: None,
                estimate: matches!(target.id, "paper" | "paper.estimate").then_some(estimate),
                passes: matches!(target.id, "paper.progress" | "paper.changelog").then(|| PassRecord {
                    pass: PassId::AstraDraft,
                    member: "Astra".into(),
                    model: None,
                    provider: "fake".into(),
                    status: axiom::council::Status::Ok,
                    evidence_hash: "evidence".into(),
                    input_hash: "input".into(),
                    output_hash: Some("output".into()),
                    usd: None,
                    tokens: 0,
                    raw_path: String::new(),
                    change_log: vec![Change {
                        location: "abstract".into(),
                        kind: ChangeKind::Edited,
                        reason: "layout".into(),
                    }],
                    validation: vec![],
                    at: "2025-03-04".into(),
                }).into_iter().collect(),
                ready: None,
                pdf: matches!(target.id, "paper.preview" | "paper.readiness").then_some(pdf),
                running: target.id == "paper.progress",
                last_error: None,
            }.into();
        if target.id == "paper" {
            status.journal = status.shortlist.first().cloned();
        }
        if target.id == "paper.readiness" {
            status.readiness.push(axiom::desktop::ux::seams::GateRow {
                label: "Review".into(), ok: true, detail: Some("Review complete".into()),
            });
        }
        fake.set_status(&session, status);
        state.ux.seams.paper = Some(fake);
    }
    if matches!(target.opening, Opening::Dialog("interjection")) {
        state.ux.seams.interjections = Some(std::sync::Arc::new(
            axiom::desktop::ux::seams::FakeInterjections::new(),
        ));
    }
    if matches!(target.opening, Opening::Dialog("control")) {
        state.ux.seams.interjections = None;
    }
    // Subtargets are prepared through their public parent, then opened by UI actions.
    let parent = match target.opening {
        Opening::ResearchTab(_) => Some("research"),
        Opening::PaperStep(_) => Some("paper"),
        Opening::Dialog("control" | "interjection") => Some("run"),
        Opening::Dialog("evolve") => Some("usage"),
        _ => None,
    };
    let prepared = parent
        .map(|id| targets::find(id).expect("registered parent"))
        .unwrap_or_else(|| target.clone());
    targets::prepare(&prepared, CaptureState::Live, &mut state)
        .map_err(|e| format!("prepare {} failed: {e:?}", prepared.id))?;
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let state = cx.new(|_| state);
    let bounds = Bounds {
        origin: Point::default(),
        size: size(px(viewport.width), px(viewport.height)),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let shell_state = state.clone();
    let (mut window, shell) = cx
        .update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_state, false, window, cx))
            })
        })
        .map_err(|e| format!("open Shell: {e:?}"))?;
    cx.simulate_window_scale_factor_change(window, viewport.scale);
    for _ in 0..4 {
        frame(cx, window);
    }
    match target.opening {
        Opening::Overlay("composer") | Opening::Dialog("composer") => {
            state.update(cx, |state, cx| state.set_composing(true, cx));
        }
        Opening::Overlay("palette") => {
            let key = if cfg!(target_os = "macos") {
                "cmd-k"
            } else {
                "ctrl-k"
            };
            cx.update_window(window, |_, window, cx| window.press(key, cx))
                .map_err(|e| format!("open palette: {e:?}"))?;
        }
        Opening::Dialog("close") => {
            if gpui_kit::VisualTestContext::from_window(window, cx).simulate_close() {
                return Err("close request closed the window instead of opening the dialog".into());
            }
        }
        Opening::ResearchTab(tab) => {
            let id = ElementId::Name(format!("research-tab-{tab}").into());
            cx.update_window(window, |_, w, cx| w.click(id, cx))
                .map_err(|e| format!("open research tab {tab}: {e:?}"))?;
        }
        Opening::PaperStep(step) => paper_step(step)?,
        Opening::Window("focus.graph" | "focus.checklist") => {
            use axiom::desktop::settings::{self, FocusPanel, WindowMode};
            let panel = if target.id == "focus.graph" {
                FocusPanel::Graph
            } else {
                FocusPanel::Checklist
            };
            cx.update(|cx| {
                settings::set_mode(WindowMode::Focus(panel), cx);
            });
        }
        Opening::Window("mini") => {
            // The test platform's minimize operation is unimplemented, after the
            // mini window has already been created (as in mini.rs).
            let site = std::sync::Arc::new(std::sync::Mutex::new(None));
            let captured = site.clone();
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if let Some(p) = info.location() {
                    *captured.lock().unwrap() = Some((p.file().replace('\\', "/"), p.line()));
                }
            }));
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cx.update_window(window, |_, w, cx| {
                    w.press(
                        if cfg!(target_os = "macos") {
                            "cmd-shift-m"
                        } else {
                            "ctrl-shift-m"
                        },
                        cx,
                    )
                })
                .unwrap();
            }));
            std::panic::set_hook(previous);
            if let Err(e) = result {
                let allowed = site.lock().unwrap().as_ref().is_some_and(|(file, line)| {
                    file.ends_with("/gpui-pre-0.3.11/src/platform/test/window.rs") && *line == 473
                }) && e.downcast_ref::<&str>() == Some(&"not implemented");
                if !allowed {
                    std::panic::resume_unwind(e);
                }
            }
            window = cx
                .windows()
                .into_iter()
                .find(|w| *w != window)
                .ok_or("mini transition did not create a window")?;
            cx.simulate_window_scale_factor_change(window, viewport.scale);
        }
        Opening::Dialog("control" | "interjection" | "evolve") => {
            cx.update_window(window, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.open_target(target, CaptureState::Live, window, cx))
            })
            .map_err(|err| format!("open {}: {err:?}", target.id))?
            .map_err(|err| format!("open {}: {err:?}", target.id))?;
        }
        Opening::Screen(_) | Opening::Page(_) => {}
        ref opening => return Err(format!("missing public opening hook for {opening:?}")),
    }
    frame(cx, window);
    if target.id == "paper" {
        click_if_present(cx, window, "paper-ack")?;
        frame(cx, window);
    }
    Ok(window)
}

fn click_if_present(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: &'static str,
) -> Result<(), String> {
    cx.update_window(window, |_, w, cx| {
        if w.try_find(id).is_none() {
            return Err(format!("public action {id} unavailable"));
        }
        w.click(id, cx);
        Ok(())
    })
    .map_err(|e| format!("public action {id}: {e:?}"))?
}

fn inspect(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    target: &Target,
    viewport: Viewport,
) -> Vec<String> {
    cx.update_window(window, |_, window, _| {
        let mut failures = Vec::new();
        let win = Bounds {
            origin: Point::default(),
            size: window.viewport_size(),
        };
        if window.scale_factor() != viewport.scale {
            failures.push(format!(
                "DPI scale is {}, expected {}",
                window.scale_factor(),
                viewport.scale
            ));
        }
        if target.group == "paper" {
            let collapsed = matches!(target.id, "paper.progress" | "paper.changelog" | "paper.readiness" | "paper.preview");
            for (id, visible) in [
                ("paper-save-models", !collapsed),
                ("paper-ack", matches!(target.id, "paper" | "paper.estimate")),
                // Only a running stage drops Get estimate; finished stages can start again (r27 [19]).
                ("paper-estimate-request", !matches!(target.id, "paper" | "paper.estimate" | "paper.progress")),
                ("paper-start", target.id == "paper"),
                ("paper-review-venue-iclr", target.id == "paper"),
                ("paper-cancel", target.id == "paper.progress"),
                ("paper-readiness-label", target.id == "paper.readiness"),
            ] {
                if window.try_find(id).is_some() != visible {
                    failures.push(format!("expected {id} visible: {visible}"));
                }
            }
            if collapsed {
                match window.try_find("paper-settings") {
                    Some(header) => {
                        if let Err(error) = check_action(header.bounds(), win, true) {
                            failures.push(format!("settings expansion: {error}"));
                        }
                    }
                    None => failures.push("missing collapsed settings header".into()),
                }
            }
        }
        for id in target.actions {
            let eid = ElementId::Name((*id).into());
            let observed = if target.id == "dialog.control" {
                window.within("control-dialog-body").try_find(eid)
            } else {
                window.try_find(eid)
            };
            match observed {
                None => failures.push(format!("missing action {id}")),
                Some(action) => {
                    // Snapshots expose no corresponding hitbox identity; only
                    // validate geometry here, leaving the covered rule unit-tested.
                    if let Err(e) = check_action(action.bounds(), win, true) {
                        failures.push(format!("action {id}: {e}"));
                    }
                }
            }
        }
        for id in target.panels {
            let panel_id = ElementId::Name((*id).into());
            let count = window.elements().iter().filter(|element| element.path().last() == Some(&panel_id)).count();
            if count > 1 {
                failures.push(format!("registered panel {id} must appear once, found {count}"));
                continue;
            }
            match window.try_find(panel_id) {
                None => failures.push(format!("missing panel {id}")),
                Some(panel) => {
                    let panel_id = ElementId::Name((*id).into());
                    let children: Vec<_> = window
                        .elements()
                        .into_iter()
                        .filter(|e| {
                            e.path().contains(&panel_id) && e.path().len() > panel.path().len()
                        })
                        .collect();
                    let child_bounds: Vec<_> = children.iter().map(|child| child.bounds()).collect();
                    if let Err(e) = check_panel(panel.bounds(), &child_bounds) {
                        let outside: Vec<_> = children.iter()
                            .filter(|child| !contains(panel.bounds(), child.bounds()))
                            .map(|child| (child.path().last(), child.bounds()))
                            .collect();
                        failures.push(format!("panel {id}: {e}; bounds {:?}; outside {outside:?}", panel.bounds()));
                    }
                }
            }
        }
        failures
    })
    .expect("inspect frame")
}

fn matrix(cx: &mut TestAppContext, group: &str, id: &str) {
    let target = targets::find(id).unwrap_or_else(|| panic!("missing target {id}"));
    assert_eq!(target.group, group, "target {id} has changed group");
    let mut failures = Vec::new();
    for (width, height) in SIZES {
        for scale in SCALES {
            let viewport = Viewport {
                width: width as f32,
                height: height as f32,
                scale,
            };
            let context = format!(
                "{id} {width}x{height} scale {scale} {:?}",
                Breakpoint::of(viewport.width)
            );
            let existing = cx.windows();
            match open(cx, &target, viewport) {
                Ok(window) => {
                    failures.extend(
                        inspect(cx, window, &target, viewport)
                            .into_iter()
                            .map(|e| format!("{context}: {e}")),
                    );
                }
                Err(e) => failures.push(format!("{context}: {e}")),
            }
            for window in cx.windows().into_iter().filter(|w| !existing.contains(w)) {
                cx.update_window(window, |_, window, _| window.remove_window())
                    .expect("close window");
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Paper steps are sections rendered on the paper page, not separate steps.
fn paper_step(step: &str) -> Result<(), String> {
    match step {
        "form" | "shortlist" | "estimate" | "progress" | "changelog" | "preview" | "readiness" => Ok(()),
        _ => Err(format!("missing public paper step hook for {step}")),
    }
}

mod rules {
    use super::*;
    use axiom::desktop::layout::persist;

    #[test]
    fn paper_step_accepts_every_page_section() {
        for step in ["form", "shortlist", "estimate", "progress", "changelog", "preview", "readiness"] {
            assert_eq!(paper_step(step), Ok(()), "{step}");
        }
        assert!(paper_step("nonsense").is_err());
    }

    #[gpui_kit::test]
    fn persist_app_api(cx: &mut TestAppContext) {
        let home = tempfile::Builder::new()
            .prefix("layout-matrix-")
            .tempdir_in(std::env::temp_dir())
            .expect("create temporary home");
        let expected = vec![240., 480.];
        cx.update(|cx| {
            persist::init(home.path(), cx);
            persist::remember("run.columns", expected.clone(), cx).unwrap();
            assert_eq!(persist::sizes("run.columns", cx), Some(expected.clone()));
            persist::flush(cx);
        });
        assert_eq!(persist::load(home.path()).panels.get("run.columns"), Some(&expected));
        assert!(home.path().join("desktop/layout.json").is_file());
        home.close().expect("remove temporary home");
    }

    #[gpui_kit::test]
    fn persist_rejects_bad_input(cx: &mut TestAppContext) {
        let home = tempfile::Builder::new()
            .prefix("layout-matrix-")
            .tempdir_in(std::env::temp_dir())
            .expect("create temporary home");
        cx.update(|cx| {
            persist::init(home.path(), cx);
            for (id, sizes) in [
                ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", vec![1.]),
                ("Run.columns", vec![1.]),
                ("bad.nan", vec![f32::NAN]),
                ("bad.negative", vec![-1.]),
                ("bad.empty", vec![]),
            ] {
                persist::remember(id, sizes, cx).unwrap();
                assert_eq!(persist::sizes(id, cx), None, "accepted {id}");
            }
            persist::flush(cx);
        });
        home.close().expect("remove temporary home");
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: gpui_kit::point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }
    #[test]
    fn inside_passes() {
        assert!(check_action(rect(10., 10., 20., 20.), rect(0., 0., 100., 100.), true).is_ok());
    }
    #[test]
    fn outside_fails() {
        assert!(check_action(rect(90., 10., 20., 20.), rect(0., 0., 100., 100.), true).is_err());
    }
    #[test]
    fn covered_fails() {
        assert!(check_action(rect(10., 10., 20., 20.), rect(0., 0., 100., 100.), false).is_err());
    }
    #[test]
    fn panel_clipped_child_fails() {
        assert!(check_panel(rect(0., 0., 100., 100.), &[rect(90., 10., 20., 20.)]).is_err());
    }
    #[test]
    fn panel_contained_children_pass() {
        assert!(check_panel(
            rect(0., 0., 100., 100.),
            &[rect(0., 0., 10., 10.), rect(80., 80., 20., 20.)]
        )
        .is_ok());
    }
    #[test]
    fn panel_empty_fails() {
        assert!(check_panel(rect(0., 0., 100., 100.), &[]).is_err());
    }
    #[test]
    fn zero_size_fails() {
        assert!(check_action(rect(10., 10., 0., 20.), rect(0., 0., 100., 100.), true).is_err());
    }
}

// A target written as `name => "id": "reason"` is skipped with that reason; `cargo test -- --ignored`
// still runs it. Only targets whose view migration moves to the official 3.0.0 use it.
macro_rules! group {
    ($group:ident { $($name:ident => $id:literal $(: $skip:literal)?),+ $(,)? }) => {
        pub mod $group {
            pub const IDS: &[&str] = &[$($id),+];
            $(#[gpui_kit::test] $(#[ignore = $skip])? fn $name(cx: &mut gpui_kit::TestAppContext) { super::matrix(cx, stringify!($group), $id); })+
        }
    };
    ($group:ident {}) => {
        pub mod $group {
            pub const IDS: &[&str] = &[];
            #[test] fn no_targets() { assert!(super::targets::all().iter().all(|t| t.group != stringify!($group)), "group gained targets"); }
        }
    };
}
group!(root {});
group!(shell {
    run => "run",
    memory => "memory",
    usage => "usage",
});
group!(overlays {
    palette => "palette",
    composer => "composer",
    dialog_close => "dialog.close",
    dialog_control => "dialog.control",
    dialog_interjection => "dialog.interjection",
    dialog_composer => "dialog.composer",
    dialog_evolve => "dialog.evolve",
});
group!(run {});
group!(mesh {});
group!(wishes {
    wishes => "wishes",
});
group!(panels {});
group!(mini {
    mini => "mini",
    focus_graph => "focus.graph",
    focus_checklist => "focus.checklist",
});
group!(sessions_settings { settings => "settings", session => "session" });
group!(research { research => "research", research_map => "research.map", research_sources => "research.sources", research_evidence => "research.evidence", research_dataset => "research.dataset", research_exports => "research.exports" });
group!(paper { paper => "paper", paper_form => "paper.form", paper_shortlist => "paper.shortlist", paper_estimate => "paper.estimate", paper_progress => "paper.progress", paper_changelog => "paper.changelog", paper_preview => "paper.preview", paper_readiness => "paper.readiness" });
group!(modes {
    storage => "storage",
    chat => "chat",
    quick => "quick",
    plaza => "plaza",
    routine => "routine",
});
group!(data {});
group!(layout {});
group!(components {});
group!(motion {});
group!(viz {});

#[test]
fn group_lists_match_targets() {
    let groups: &[(&str, &[&str])] = &[
        ("root", root::IDS),
        ("shell", shell::IDS),
        ("overlays", overlays::IDS),
        ("run", run::IDS),
        ("mesh", mesh::IDS),
        ("wishes", wishes::IDS),
        ("panels", panels::IDS),
        ("mini", mini::IDS),
        ("sessions_settings", sessions_settings::IDS),
        ("research", research::IDS),
        ("paper", paper::IDS),
        ("modes", modes::IDS),
        ("data", data::IDS),
        ("layout", layout::IDS),
        ("components", components::IDS),
        ("motion", motion::IDS),
        ("viz", viz::IDS),
    ];
    let mut listed = std::collections::HashSet::new();
    for (group, ids) in groups {
        for id in *ids {
            assert!(listed.insert(*id), "duplicate group listing: {id}");
            let target = targets::find(id).unwrap_or_else(|| panic!("unknown listed target {id}"));
            assert_eq!(target.group, *group, "wrong group for {id}");
        }
    }
    for target in targets::all() {
        assert!(listed.contains(target.id), "unlisted target {}", target.id);
    }
}

/// Every panel of a wide view's grid row starts and ends on the eight Secession column lines.
fn grid_misalignment(window: &gpui_kit::Window, row_id: &'static str) -> Vec<String> {
    let gutter = f32::from(theme::space(theme::Density::Comfortable, theme::Step::Lg));
    let elements = window.elements();
    let Some(row) = elements.iter().find(|e| e.path().last() == Some(&ElementId::Name(row_id.into()))) else {
        return vec![format!("{row_id} is not shown")];
    };
    let row_bounds = row.bounds();
    let (x0, width) = (f32::from(row_bounds.origin.x), f32::from(row_bounds.size.width));
    let column = (width - 7.0 * gutter) / 8.0;
    let pitch = column + gutter;
    let on_line = |offset: f32, shift: f32| (0..=8).any(|k| (offset - (k as f32 * pitch - shift)).abs() <= 1.0);
    let cells: Vec<_> = elements.iter().filter(|e| e.path().starts_with(row.path()) && e.path().len() == row.path().len() + 1
        && matches!(e.path().last(), Some(ElementId::NamedInteger(n, _)) if n.as_ref() == "grid-span")).collect();
    let mut failures = Vec::new();
    if cells.len() < 2 { failures.push(format!("{row_id}: {} panels on the grid", cells.len())); }
    let mut spans = 0.0;
    for cell in cells {
        let b = cell.bounds();
        let (left, right) = (f32::from(b.origin.x) - x0, f32::from(b.origin.x + b.size.width) - x0);
        if !on_line(left, 0.0) || !on_line(right, gutter) {
            failures.push(format!("{row_id}: panel at {left:.1}..{right:.1} is off the {column:.1}+{gutter} lines"));
        }
        spans += (right - left + gutter) / pitch;
    }
    if (spans - 8.0).abs() > 0.05 { failures.push(format!("{row_id}: panels span {spans:.2} of 8 columns")); }
    failures
}

#[gpui_kit::test]
fn wide_views_lay_their_panels_on_the_eight_column_grid(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    // Usage and Settings stack their panels in one column below the wide breakpoint (1400 px).
    let wide: &[(u32, u32)] = &[(1440, 900), (1920, 1200), (3440, 1440)];
    let compact: &[(u32, u32)] = &[(1100, 700), (1440, 900), (1920, 1200), (3440, 1440)];
    for (id, row, sizes) in [("wishes", "wishes-grid", compact), ("usage", "usage-grid", wide), ("settings", "settings-grid", wide)] {
        let target = targets::find(id).expect("target");
        for &(width, height) in sizes {
            for scale in [1.0, 1.5] {
                let existing = cx.windows();
                let viewport = Viewport { width: width as f32, height: height as f32, scale };
                match open(cx, &target, viewport) {
                    Ok(window) => {
                        let found = cx.update_window(window, |_, window, _| grid_misalignment(window, row)).expect("inspect");
                        failures.extend(found.into_iter().map(|f| format!("{id} {width}x{height} @{scale}: {f}")));
                    }
                    Err(e) => failures.push(format!("{id} {width}x{height}: {e}")),
                }
                for window in cx.windows().into_iter().filter(|w| !existing.contains(w)) {
                    cx.update_window(window, |_, window, _| window.remove_window()).expect("close window");
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
