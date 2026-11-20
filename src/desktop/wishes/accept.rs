//! AUDIT WALK
//! Hover tween painting and reduced-motion transitions require a GPUI window.
//! Shift-F10 menu anchoring on the selected row requires a GPUI window.
//! Immediate focus-ring painting requires a GPUI window.
//! Scroll-offset restoration and refresh stability require a GPUI window.
//! Verify filter and search event wiring cancels restore only for changes, including
//! same-filter early return, Escape clearing, and dropping an unavailable saved selection.
use super::super::demo::sample_run;
use super::logic::*;
use super::*;
use std::prelude::v1::test;

#[test]
fn session_resolution_survives_reorder_and_removal_and_resume_rechecks() {
    let mut a = sample_run();
    a.session = "a".into();
    a.status = RunStatus::Blocked;
    let mut b = sample_run();
    b.session = "b".into();
    let target = MenuTarget::Run("a".into());
    assert_eq!(
        resolve(&[b.clone(), a.clone()], &target, MenuAction::OpenRun),
        Some(RowEffect::Open(1))
    );
    assert_eq!(resolve(&[b], &target, MenuAction::OpenRun), None);
    assert_eq!(
        resolve(&[a.clone()], &target, MenuAction::Resume),
        Some(RowEffect::Resume(0))
    );
    for status in [RunStatus::Waiting, RunStatus::Interrupted] {
        a.status = status;
        assert_eq!(resolve(&[a.clone()], &target, MenuAction::Resume), Some(RowEffect::Resume(0)));
    }
    for status in [RunStatus::Active, RunStatus::Done] {
        a.status = status;
        assert_eq!(resolve(&[a.clone()], &target, MenuAction::Resume), None);
    }
    a.cwd = None;
    assert_eq!(resolve(&[a.clone()], &target, MenuAction::OpenFolder), None);
    let path = std::path::PathBuf::from("work/project");
    a.cwd = Some(path.clone());
    assert_eq!(resolve(&[a.clone()], &target, MenuAction::OpenFolder), Some(RowEffect::Folder(path)));
    assert_eq!(resolve(&[a], &target, MenuAction::CopySessionId), Some(RowEffect::Copy("a".into())));
}

#[test]
fn selection_keeps_visible_session_or_falls_back_in_group_order() {
    let mut a = sample_run();
    a.session = "a".into();
    let mut b = sample_run();
    b.session = "b".into();
    let runs = [a, b];
    let groups = vec![RunGroup { status: runs[1].status, runs: vec![1, 0] }];
    assert_eq!(logic::selected_index(&groups, &runs, Some(&"a".into())), Some(0));
    assert_eq!(logic::selected_index(&groups, &runs, Some(&"missing".into())), Some(1));
    assert_eq!(logic::selected_index(&groups, &runs, None), Some(1));
    assert_eq!(logic::selected_index(&[], &runs, Some(&"a".into())), None);
}

#[test]
fn restore_cancels_only_for_actual_filter_or_search_changes() {
    assert!(cancels_restore(Filter::All, Filter::Running, "x", "x"));
    assert!(cancels_restore(Filter::All, Filter::All, "x", "y"));
    assert!(cancels_restore(Filter::All, Filter::All, "x", ""));
    assert!(!cancels_restore(Filter::All, Filter::All, "x", "x"));
    assert!(!cancels_restore(Filter::All, Filter::All, "", ""));
}

#[test]
fn row_meta_uses_only_folder_or_dash() {
    let mut run = sample_run();
    run.project = "project".into();
    run.cwd = Some("work/project".into());
    let with_folder = row_meta(&run);
    let folder = run.cwd.as_ref().unwrap().display().to_string();
    run.cwd = None;
    let without_folder = row_meta(&run);
    assert_eq!((with_folder, without_folder), (folder, "—".to_string()));
}
#[test]
fn memory_encoding_is_bounded_and_unambiguous() {
    let encoded = encode(Filter::NeedsYou, "a|b");
    assert_eq!(decode(Some(&encoded)), (Filter::NeedsYou, "a|b".into()));
    assert_eq!(decode(Some("bogus|x")), (Filter::All, "x".into()));
    assert_eq!(decode(None), (Filter::All, String::new()));
    assert_eq!(decode(Some("nonsense")), (Filter::All, String::new()));
    assert_eq!(
        decode(Some(&format!("all|{}", "a".repeat(130)))).1.len(),
        120
    );
    assert_eq!(
        decode(Some(&encode(Filter::Running, &"願".repeat(130))))
            .1
            .chars()
            .count(),
        120
    );
    assert_eq!(scroll(f32::INFINITY), 0.0);
    assert_eq!(scroll(f32::NAN), 0.0);
    assert_eq!(scroll(-1.0), 0.0);
    assert_eq!(scroll(12.0), 12.0);
}
#[test]
fn restore_only_once_after_data_and_can_be_cancelled() {
    let mut gate = Restore::default();
    for p in [
        PanelState::Loading,
        PanelState::Failed("x".into()),
        PanelState::Empty,
    ] {
        assert!(!gate.take(&p));
    }
    assert!(gate.take(&PanelState::Stale("x".into())));
    assert!(!gate.take(&PanelState::Ready));
    let mut gate = Restore::default();
    gate.cancel();
    assert!(!gate.take(&PanelState::Ready));
}
#[test]
fn all_feed_states_map_distinctly() {
    for (panel, expected) in [
        (PanelState::Loading, ScreenState::Loading),
        (PanelState::Empty, ScreenState::Empty),
        (PanelState::Ready, ScreenState::Ready),
        (PanelState::Failed("x".into()), ScreenState::Failed),
        (PanelState::Stale("x".into()), ScreenState::Stale),
    ] {
        assert_eq!(screen_state(&panel), expected);
    }
}
#[test]
fn glow_levels_keep_focus_immediate_and_reduce_motion_snaps() {
    assert_eq!(levels(true, false, true, 0.4, 0.2, false), (0.4, 0.2, true));
    assert_eq!(
        levels(false, true, true, 0.4, 0.2, false),
        (0.4, 0.2, false)
    );
    assert_eq!(levels(true, false, true, 0.4, 0.2, true), (0.0, 1.0, true));
    assert_eq!(
        levels(false, true, false, 0.4, 0.2, true),
        (1.0, 0.0, false)
    );
}
#[test] fn animation_frame_source_scan_and_negative_control() {
    let has_animation_frame = |source: &str| {
        let normalized = source.replace("\r\n", "\n");
        let code = normalized.split("#[cfg(test)]\nmod tests").next().unwrap();
        code.lines().filter(|line| !line.trim_start().starts_with("//"))
            .any(|line| line.contains("request_animation_frame"))
    };
    assert!(has_animation_frame("window.request_animation_frame();"));
    assert!(!has_animation_frame("// request_animation_frame\r\n#[cfg(test)]\r\nmod tests { window.request_animation_frame(); }"));
    assert!(!has_animation_frame(include_str!("../wishes.rs")));
}

#[test]
fn contract_virtual_list_and_bounded_snapshot_state() {
    let source = include_str!("../wishes.rs");
    assert!(source.contains("VirtualList::"), "wishes must render snapshot rows through components::VirtualList");
    assert!(source.contains("retain_read_marks"), "read marks must be bounded by loaded snapshot sessions");
}

#[test]
fn contract_wishes_fault_panel_and_actions() {
    let target = crate::desktop::targets::find("wishes").unwrap();
    assert_eq!(target.panels, ["wishes.list"], "the wishes fault matrix must exercise the list panel");
    assert_eq!(target.actions, ["action:wishes.make-wish", "action:wishes.mark-all-read"],
        "the wishes matrix must exercise both registered actions");
}

#[test]
fn contract_session_view_stays_in_its_group() {
    let detail = include_str!("../detail.rs");
    assert!(detail.contains("pub(crate) mod sessions;"), "sessions must remain addressable through their own module");
    assert!(!detail.contains("pub use sessions::SessionPage"), "detail must not re-export a different view group");
    assert!(include_str!("../targets/sessions_settings.rs").contains("detail::sessions::SessionPage::new"), "session builder must use the sessions module path");
}

#[test]
fn contract_control_exposes_overlay_openers() {
    use crate::desktop::control::{open_control_dialog, open_interjection_dialog};
    let _: [fn(&Entity<AppState>, &mut Window, &mut App); 2] =
        [open_control_dialog, open_interjection_dialog];
    let source = include_str!("../control.rs");
    for name in ["open_control_dialog", "open_interjection_dialog"] {
        assert!(source.contains(&format!("pub(crate) fn {name}(")), "R5 overlay opener must exist: {name}");
    }
}

#[test]
fn wishes_target_prepares_supported_states_and_rejects_the_rest() {
    use crate::desktop::{demo, model::{panel_state, PanelState, Screen}, targets::{self, CaptureState, Opening, Unregistered}};
    let wishes = targets::find("wishes").expect("wishes target must be registered");
    for state in [CaptureState::Live, CaptureState::Empty, CaptureState::Error] {
        let mut app = demo::state();
        app.view = Screen::Run;
        let live_runs = app.runs.len();
        assert!(targets::prepare(&wishes, state, &mut app).is_ok(), "wishes must prepare {state:?}");
        assert_eq!(app.view, Screen::Wishes, "{state:?} must select the wishes screen");
        let panel = panel_state(&app.feeds.runs, app.runs.is_empty());
        match state {
            CaptureState::Live => assert_eq!(app.runs.len(), live_runs, "live capture must retain the snapshot"),
            CaptureState::Empty => assert_eq!(panel, PanelState::Empty, "empty capture must prepare an empty list"),
            CaptureState::Error => assert!(matches!(panel, PanelState::Failed(_)), "error capture must prepare a failed list"),
            CaptureState::Action => unreachable!(),
        }
    }
    let mut foreign = wishes.clone();
    foreign.id = "wishes.unknown";
    let mut wrong_screen = wishes.clone();
    wrong_screen.opening = Opening::Screen(Screen::Memory);
    for (target, state) in [(&wishes, CaptureState::Action), (&foreign, CaptureState::Live), (&wrong_screen, CaptureState::Empty)] {
        let mut app = demo::state();
        app.view = Screen::Run;
        let before = app.runs.len();
        assert_eq!(targets::prepare(target, state, &mut app), Err(Unregistered { target: target.id.into(), state }),
            "prepare must refuse an unregistered wishes target/state before changing its snapshot: {:?} {state:?}", target.opening);
        assert_eq!((app.view, app.runs.len()), (Screen::Run, before), "refused capture must preserve the current screen and rows");
    }
    assert_eq!(wishes.opening, Opening::Screen(Screen::Wishes));
}

#[test]
fn contract_demo_literals_are_neutral() {
    let source = include_str!("../wishes.rs");
    for name in [concat!("ml_", "hfo2"), concat!("ML_", "HfO2"), concat!("OPEN_", "DESIGN"), concat!("chronos", "-r5")] {
        assert!(!source.contains(name), "wishes demo literals must be neutral: {name}");
    }
    let drive = regex::Regex::new(r"(?i)\b[a-z]:[/\\]").unwrap();
    assert!(!drive.is_match(source), "wishes source must contain no local drive paths");
}
