use super::{background::{clipped, detach, request_service_quit, STOP_DEADLINE}, logic::*, *};
use crate::desktop::{demo::sample_run, palette::Command};
use crate::desktop::{parse_options, state_scene, theme::Density};
use std::prelude::v1::test;
use std::time::Duration;

#[test]
fn shell_target_states_prepare_the_declared_view() {
    use crate::desktop::targets::{self, CaptureState, Opening};

    let registered: Vec<_> = targets::all().into_iter().filter(|t| t.group == "shell").collect();
    assert_eq!(registered.iter().map(|t| t.id).collect::<Vec<_>>(), ["run", "memory", "usage"]);
    for (target, (screen, panel)) in registered.iter().zip([
        (Screen::Run, "run.overview"),
        (Screen::Memory, "memory.list"),
        (Screen::Usage, "usage.summary"),
    ]) {
        assert_eq!(target.opening, Opening::Screen(screen));
        assert_eq!(target.panels, [panel]);
        assert_eq!(target.states, [CaptureState::Live, CaptureState::Empty, CaptureState::Error]);
        for &capture_state in target.states {
            let mut app = crate::desktop::demo::state();
            app.ux.page = Some(crate::desktop::ux::Page::Research);
            assert!(targets::prepare(target, capture_state, &mut app).is_ok(), "registered {} state {capture_state:?}", target.id);
            assert_eq!(app.view, screen);
            assert!(app.ux.page.is_none());
        }
    }
}

#[test]
fn first_frame_input_reaches_the_shell_and_is_reported() {
    let source = include_str!("../shell.rs");
    let skip = source.split("fn skip_launch(").nth(1).unwrap().split("fn nav_item(").next().unwrap();
    assert!(skip.find("crate::desktop::perf::interactive(cx)").unwrap() < skip.find("self.launch.playing").unwrap());
    let render = source.split("impl Render for Shell").nth(1).unwrap();
    let mouse = render.split(".capture_any_mouse_down(").nth(1).unwrap().split("}))").next().unwrap();
    let key = render.split(".capture_key_down(").nth(1).unwrap().split("}))").next().unwrap();
    assert!(mouse.contains("this.skip_launch(cx)"));
    assert!(key.contains("this.skip_launch(cx)"));
    assert!(!key.contains("stop_propagation"));
    assert!(!render.contains(".occlude()"));
}

#[test]
fn shell_targets_reject_mismatched_descriptors_without_changing_the_state() {
    use crate::desktop::targets::{self, CaptureState, Opening};

    let mut target = targets::find("memory").expect("Memory is a registered shell target");
    let mut state = crate::desktop::demo::state();
    let before = state.view;
    target.opening = Opening::Screen(Screen::Usage);
    assert!(
        targets::prepare(&target, CaptureState::Live, &mut state).is_err(),
        "the Memory target refuses an opening that points to another view"
    );
    assert_eq!(state.view, before, "an invalid shell descriptor leaves the view unchanged");
}

#[test]
fn all_mode_transitions() {
    use FocusPanel::*;
    use WindowMode::*;
    let modes = [Full, Focus(Graph), Focus(Checklist), Mini];
    for applied in modes {
        for wanted in modes {
            let mini = applied == Mini;
            let expected = Plan {
                open_mini: wanted == Mini && !mini,
                close_mini: applied == Mini && wanted != Mini,
                reopen_mini: false,
                minimize_main: wanted == Mini && !mini,
                restore_main: applied == Mini && wanted != Mini,
                force_run: applied != wanted && matches!(wanted, Focus(_)),
            };
            assert_eq!(plan(applied, wanted, false, false, mini), expected, "{applied:?} -> {wanted:?}");
        }
    }
    assert_eq!(plan(Mini, Mini, false, true, true), Plan { reopen_mini: true, ..Plan::default() });
    assert_eq!(plan(Mini, Mini, true, true, true), Plan::default());
    assert_eq!(plan(Mini, Mini, true, true, false), Plan { open_mini: true, minimize_main: true, ..Plan::default() });
}

#[test]
fn commands_and_keys_choose_modes() {
    use FocusPanel::*;
    use WindowMode::*;
    for (command, current, expected) in [
        (Command::Focus(Graph), Full, Some(Focus(Graph))),
        (Command::Focus(Graph), Focus(Graph), Some(Full)),
        (Command::Focus(Checklist), Focus(Graph), Some(Focus(Checklist))),
        (Command::FullWindow, Mini, Some(Full)),
        (Command::Mini, Full, Some(Mini)),
        (Command::Mini, Mini, Some(Full)),
        (Command::ToggleDensity, Full, None),
        (Command::ToggleOnTop, Full, None),
        (Command::Undo, Full, None),
        (Command::NewWish, Full, None),
        (Command::Open(Screen::Run), Full, None),
        (Command::ToggleTheme, Full, None),
        (Command::ToggleLanguage, Full, None),
        (Command::Stop, Full, None),
        (Command::Resume, Full, None),
        (Command::Shortcuts, Full, None),
    ] { assert_eq!(mode_after(&command, current, Graph), expected); }
    assert_eq!(after_key_focus(Full, Checklist), Focus(Checklist));
    assert_eq!(after_key_focus(Mini, Graph), Focus(Graph));
    assert_eq!(after_key_focus(Focus(Graph), Checklist), Full);
    assert_eq!(after_key_mini(Mini), Full);
    assert_eq!(after_key_mini(Focus(Checklist)), Mini);
}

#[test]
fn undo_and_recording() {
    let memory = MemoryPrior { body: "body".into(), summary: "summary".into(), corrected: None, confirmed: 1.0 };
    assert_eq!(undo_step(Some(Undoable::Memory { id: 7, prior: memory.clone() })), UndoStep::Memory { id: 7, prior: memory });
    let prior = SettingPrior::Mode(WindowMode::Full);
    assert_eq!(undo_step(Some(Undoable::Setting(prior))), UndoStep::Setting(prior));
    assert_eq!(undo_step(None), UndoStep::Nothing);
    for (before, after) in [
        (SettingPrior::Mode(WindowMode::Full), SettingPrior::Mode(WindowMode::Mini)),
        (SettingPrior::Density(Density::Comfortable), SettingPrior::Density(Density::Dense)),
        (SettingPrior::MiniOnTop(false), SettingPrior::MiniOnTop(true)),
    ] {
        assert!(!should_record(&before, &before));
        assert!(should_record(&before, &after));
    }
}

#[test]
fn startup_options_and_windows() {
    for (arg, mode) in [("full", WindowMode::Full), ("focus-graph", WindowMode::Focus(FocusPanel::Graph)), ("focus-checklist", WindowMode::Focus(FocusPanel::Checklist)), ("mini", WindowMode::Mini)] {
        let options = parse_options(&["--mode".into(), arg.into(), "--scene".into(), "quota-low".into()]).unwrap();
        assert_eq!(options.mode, Some(mode));
        assert_eq!(options.scene.as_deref(), Some("quota-low"));
        for ephemeral in [false, true] {
            assert_eq!(startup_windows(ephemeral, mode), if ephemeral && mode == WindowMode::Mini { Startup::MiniOnly } else { Startup::MainOnly });
        }
    }
    for args in [vec!["--mode".into()], vec!["--mode".into(), "bad".into()]] {
        assert_eq!(parse_options(&args).unwrap_err(), "--mode takes full, focus-graph, focus-checklist or mini");
    }
    assert!(start_mini_only(true, WindowMode::Mini, false));
    assert!(!start_mini_only(true, WindowMode::Mini, true));
}

#[test]
fn startup_density_and_state_scene() {
    for (arg, density) in [("dense", Density::Dense), ("comfortable", Density::Comfortable)] {
        let options = parse_options(&["--density".into(), arg.into()]).unwrap();
        assert_eq!(options.density, Some(density));
    }
    assert_eq!(parse_options(&[]).unwrap().density, None);
    for args in [vec!["--density".into()], vec!["--density".into(), "bad".into()]] {
        assert_eq!(parse_options(&args).unwrap_err(), "--density takes comfortable or dense");
    }
    let scene = ["--scene".into(), "quota-low".into()];
    assert_eq!(state_scene(&parse_options(&scene).unwrap()), None);
    let demo_scene = ["--demo".into(), "--scene".into(), "quota-low".into()];
    assert_eq!(state_scene(&parse_options(&demo_scene).unwrap()).as_deref(), Some("quota-low"));
}

#[test]
fn chrome_for_every_mode() {
    let full = Chrome { rail: true, title_extras: true, strip: true, force_run: false };
    let focus = Chrome { rail: false, title_extras: false, strip: true, force_run: true };
    assert_eq!(chrome(WindowMode::Full), full);
    assert_eq!(chrome(WindowMode::Mini), full);
    for panel in [FocusPanel::Graph, FocusPanel::Checklist] {
        assert_eq!(chrome(WindowMode::Focus(panel)), focus);
    }
}

#[derive(Default)]
struct QuitCalls { stop: usize, quit: Vec<bool>, detach: usize }
struct QuitBackend(Rc<std::cell::RefCell<QuitCalls>>);
impl Backend for QuitBackend {
    fn start_wish(&self, _: WishRequest) -> crate::base::Res<()> { Ok(()) }
    fn interject(&self, _: &str, _: &str) -> crate::base::Res<()> { Ok(()) }
    fn stop(&self, _: &str) -> crate::base::Res<()> { self.0.borrow_mut().stop += 1; Ok(()) }
    fn resume(&self, _: &str, _: Option<&str>) -> crate::base::Res<()> { Ok(()) }
    fn delete_memory(&self, _: i64) -> crate::base::Res<()> { Ok(()) }
    fn correct_memory(&self, _: i64, _: &str) -> crate::base::Res<()> { Ok(()) }
    fn refresh(&self) -> crate::base::Res<()> { Ok(()) }
    fn recheck(&self) -> crate::base::Res<()> { Ok(()) }
    fn follow(&self, _: &str) -> crate::base::Res<()> { Ok(()) }
    fn quit_service(&self, stop: bool) -> crate::base::Res<()> { self.0.borrow_mut().quit.push(stop); Ok(()) }
    fn shutdown(&self, _: Duration) { self.0.borrow_mut().detach += 1; }
}

#[test]
fn closing_detaches_while_explicit_service_quit_stops_running() {
    let calls = Rc::new(std::cell::RefCell::new(QuitCalls::default()));
    let mut state = crate::desktop::demo::state();
    state.backend = Some(Box::new(QuitBackend(calls.clone())));
    detach(&state);
    assert_eq!(calls.borrow().detach, 1);
    assert_eq!(calls.borrow().stop, 0);
    assert!(calls.borrow().quit.is_empty());
    assert!(request_service_quit(&mut state));
    assert_eq!(calls.borrow().quit, [true]);
    assert_eq!(calls.borrow().stop, 0);
}

fn production_source() -> &'static str {
    include_str!("../shell.rs")
}

#[test]
fn backdrop_stays_behind_the_crossfade() {
    let source = production_source();
    let render = source
        .split("impl Render for Shell {")
        .nth(1)
        .expect("shell render");
    assert_eq!(render.matches("ornament::backdrop(").count(), 1);
    let backdrop = render.find("ornament::backdrop(").expect("backdrop");
    let content_end = backdrop
        + render[backdrop..].find(".child(content)").expect("content")
        + ".child(content)".len();
    let content_area = &render[backdrop..content_end];
    let backdrop = content_area.find("ornament::backdrop(").unwrap();
    assert!(backdrop < content_area.find("leaving.map(").expect("leaving screen"));
    assert!(backdrop < content_area.find(".child(content)").expect("content"));
    assert!(!content_area.contains(".bg(tokens.canvas)"));
    assert!(!content_area.contains(".bg("));

    let ornament = include_str!("../ornament.rs");
    let backdrop_fn = ornament
        .split("pub fn backdrop(")
        .nth(1)
        .expect("backdrop function")
        .split("\npub ")
        .next()
        .unwrap();
    assert!(backdrop_fn.contains(".absolute().top_0().left_0().size_full()"));
}

#[test]
fn underline_visibility_follows_lit_threshold() {
    assert!(!shows_underline(0.0));
    assert!(!shows_underline(0.01));
    assert!(shows_underline(0.02));
    assert!(shows_underline(1.0));
}

#[test]
fn orbit_underline_uses_visibility_rule() {
    let source = production_source();
    let rail_item = source
        .split("    fn nav_item(")
        .nth(1)
        .expect("rail item")
        .split("    fn new_wish_button(")
        .next()
        .unwrap();
    let underline = regex::Regex::new(
        r"\.when\(shows_underline\(lit\),\s*\|this\|\s*\{?[^{}]*ornament::orbit_underline\(",
    )
    .unwrap();
    assert!(underline.is_match(rail_item));
    assert!(!rail_item.contains(".when(lit > 0.01, |this| this.child(div().absolute()"));
}

#[test]
fn wish_and_keep_working_buttons_use_gold_leaf() {
    for (id, source, end) in [
        ("new-wish", production_source(), "let Some((name, detail))"),
        ("keep-working", include_str!("background.rs"), "fn stop_and_close("),
    ] {
        let marker = format!("Button::new(\"{id}\")");
        assert_eq!(source.matches(&marker).count(), 1);
        let position = source.find(&marker).unwrap();
        let start = source[..position].rfind('\n').unwrap() + 1;
        let builder = source[start..].split(end).next().unwrap();
        assert!(builder.contains("gold_leaf("), "{id} must use gold_leaf");
        assert!(!builder.contains(".primary()"), "{id} must not use primary");
    }
}

fn run_with(session: &'static str, status: RunStatus) -> Run {
    let mut run = sample_run();
    run.session = session.into();
    run.status = status;
    run
}

#[test]
fn hosted_running_sessions_are_the_stop_targets() {
    use std::{cell::RefCell, rc::Rc};

    struct Stops(Rc<RefCell<Vec<String>>>);
    impl Backend for Stops {
        fn start_wish(&self, _: WishRequest) -> crate::base::Res<()> {
            Ok(())
        }
        fn interject(&self, _: &str, _: &str) -> crate::base::Res<()> {
            Ok(())
        }
        fn stop(&self, session: &str) -> crate::base::Res<()> {
            self.0.borrow_mut().push(session.into());
            Ok(())
        }
        fn resume(&self, _: &str, _: Option<&str>) -> crate::base::Res<()> {
            Ok(())
        }
        fn delete_memory(&self, _: i64) -> crate::base::Res<()> {
            Ok(())
        }
        fn correct_memory(&self, _: i64, _: &str) -> crate::base::Res<()> {
            Ok(())
        }
        fn refresh(&self) -> crate::base::Res<()> {
            Ok(())
        }
        fn recheck(&self) -> crate::base::Res<()> {
            Ok(())
        }
        fn follow(&self, _: &str) -> crate::base::Res<()> {
            Ok(())
        }
    }

    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut state = crate::desktop::demo::state();
    state.backend = Some(Box::new(Stops(calls.clone())));
    state.runs = vec![
        run_with("first", RunStatus::Active),
        run_with("second", RunStatus::Active),
        run_with("external", RunStatus::Active),
        run_with("finished", RunStatus::Done),
    ];
    for run in &mut state.runs {
        run.hosted = true;
    }
    state.runs[2].hosted = false;
    let targets: Vec<_> = running_here(&state.runs)
        .iter()
        .map(|run| run.session.clone())
        .collect();
    for session in &targets {
        state.stop(session);
    }
    assert_eq!(*calls.borrow(), ["first", "second"]);
    state.runs[0].status = RunStatus::Done;
    assert_eq!(running_here(&state.runs).len(), 1);
    state.runs[1].status = RunStatus::Done;
    assert!(running_here(&state.runs).is_empty());
    assert_eq!(STOP_DEADLINE, Duration::from_secs(10));
}

fn check(name: &'static str, status: CheckStatus) -> Check {
    Check {
        name: name.into(),
        status,
        detail: "detail".into(),
    }
}

fn alert(session: &'static str, kind: AlertKind) -> RunAlert {
    RunAlert {
        session: session.into(),
        kind,
    }
}

#[test]
fn nothing_is_announced_for_runs_already_in_their_state_at_launch() {
    let mut seen = HashMap::new();
    let runs = [
        run_with("a", RunStatus::Blocked),
        run_with("b", RunStatus::Done),
        run_with("c", RunStatus::Waiting),
    ];
    assert_eq!(run_alerts(&mut seen, &runs), vec![]);
}

#[test]
fn a_run_is_announced_when_it_blocks_waits_or_finishes() {
    let cases = [
        (RunStatus::Blocked, AlertKind::Blocked),
        (RunStatus::Waiting, AlertKind::Waiting),
        (RunStatus::Done, AlertKind::Finished),
    ];
    for (status, kind) in cases {
        let mut seen = HashMap::new();
        run_alerts(&mut seen, &[run_with("a", RunStatus::Active)]);
        assert_eq!(
            run_alerts(&mut seen, &[run_with("a", status)]),
            vec![alert("a", kind)]
        );
    }
}

#[test]
fn the_same_state_is_never_announced_twice() {
    let mut seen = HashMap::new();
    run_alerts(&mut seen, &[run_with("a", RunStatus::Active)]);
    assert_eq!(
        run_alerts(&mut seen, &[run_with("a", RunStatus::Blocked)]).len(),
        1
    );
    for _ in 0..3 {
        assert_eq!(
            run_alerts(&mut seen, &[run_with("a", RunStatus::Blocked)]),
            vec![]
        );
    }
}

#[test]
fn returning_to_work_is_silent_and_blocking_again_is_news() {
    let mut seen = HashMap::new();
    run_alerts(&mut seen, &[run_with("a", RunStatus::Blocked)]);
    assert_eq!(
        run_alerts(&mut seen, &[run_with("a", RunStatus::Active)]),
        vec![]
    );
    assert_eq!(
        run_alerts(&mut seen, &[run_with("a", RunStatus::Blocked)]),
        vec![alert("a", AlertKind::Blocked)]
    );
}

#[test]
fn moving_between_states_that_matter_is_announced_for_the_new_one() {
    let mut seen = HashMap::new();
    run_alerts(&mut seen, &[run_with("a", RunStatus::Waiting)]);
    assert_eq!(
        run_alerts(&mut seen, &[run_with("a", RunStatus::Done)]),
        vec![alert("a", AlertKind::Finished)]
    );
}

#[test]
fn a_new_run_is_a_baseline_while_others_still_change() {
    let mut seen = HashMap::new();
    run_alerts(&mut seen, &[run_with("a", RunStatus::Active)]);
    let runs = [
        run_with("a", RunStatus::Done),
        run_with("b", RunStatus::Blocked),
    ];
    assert_eq!(
        run_alerts(&mut seen, &runs),
        vec![alert("a", AlertKind::Finished)]
    );
}

#[test]
fn a_run_that_left_the_list_is_remembered_when_it_returns() {
    let mut seen = HashMap::new();
    run_alerts(&mut seen, &[run_with("a", RunStatus::Blocked)]);
    run_alerts(&mut seen, &[]);
    assert_eq!(
        run_alerts(&mut seen, &[run_with("a", RunStatus::Blocked)]),
        vec![]
    );
}

#[test]
fn the_badge_counts_runs_waiting_on_the_user() {
    assert!(needs_user(&run_with("a", RunStatus::Blocked)));
    assert!(needs_user(&run_with("a", RunStatus::Waiting)));
    assert!(!needs_user(&run_with("a", RunStatus::Active)));
    assert!(!needs_user(&run_with("a", RunStatus::Done)));
    let mut asking = run_with("a", RunStatus::Active);
    asking.needs = vec![Need {
        kind: NeedKind::Interjection,
        title: "?".into(),
        note: "?".into(),
    }];
    assert!(needs_user(&asking));
    let mut finished = asking;
    finished.status = RunStatus::Done;
    assert!(!needs_user(&finished));
}

#[test]
fn only_a_failed_check_blocks_new_wishes() {
    assert!(blocking_check(&[]).is_none());
    assert!(blocking_check(&[
        check("codegraph", CheckStatus::Warn),
        check("claude", CheckStatus::Ok)
    ])
    .is_none());
    let checks = [
        check("claude", CheckStatus::Ok),
        check("codex", CheckStatus::Fail),
        check("state", CheckStatus::Fail),
    ];
    assert_eq!(
        blocking_check(&checks).map(|c| c.name.as_ref()),
        Some("codex")
    );
}

#[test]
fn closing_asks_only_about_wishes_started_here_that_are_still_working() {
    let mut here = run_with("here", RunStatus::Active);
    here.hosted = true;
    let mut terminal = run_with("terminal", RunStatus::Active);
    terminal.hosted = false;
    let mut paused = run_with("paused", RunStatus::Blocked);
    paused.hosted = true;
    let mut waiting = run_with("waiting", RunStatus::Waiting);
    waiting.hosted = true;
    let runs = [terminal, paused, waiting, here];
    let running: Vec<_> = running_here(&runs)
        .iter()
        .map(|run| run.session.to_string())
        .collect();
    assert_eq!(running, vec!["here"]);
    assert!(running_here(&runs[..3]).is_empty());
}

#[test]
fn a_finished_run_counts_as_verified_only_when_every_unit_is_and_the_full_test_passed() {
    let mut run = run_with("a", RunStatus::Done);
    assert!(!run.verified_end());
    for unit in &mut run.units {
        unit.state = UnitState::Verified;
    }
    assert!(!run.verified_end(), "the full test has not passed yet");
    assert_eq!(run.status_label(), "Ended, needs attention");
    run.stages
        .iter_mut()
        .filter(|stage| stage.name == "Full test")
        .for_each(|stage| stage.phase = Phase::Done);
    assert!(run.verified_end());
    assert_eq!(run.status_label(), "Done");
    run.units.clear();
    assert!(!run.verified_end());
}

#[test]
fn a_held_scene_names_its_transition_and_moment() {
    assert_eq!(held_scene("switch-at-120"), Some(("switch", 120)));
    assert_eq!(
        held_scene("palette-close-at-60"),
        Some(("palette-close", 60))
    );
    assert_eq!(held_scene("launch-at-0"), Some(("launch", 0)));
    assert_eq!(held_scene("switch-at-"), None);
    assert_eq!(held_scene("palette"), None);
}

#[test]
fn the_rail_lists_every_screen_once() {
    for (i, screen) in SCREENS.into_iter().enumerate() {
        assert_eq!(slot(screen), i);
    }
}

#[test]
fn long_text_is_clipped_on_a_character_boundary() {
    assert_eq!(clipped("short", 10), "short");
    assert_eq!(clipped("全面盤點電阻式記憶體", 4), "全面盤點…");
}

#[test]
fn every_translation_key_used_here_exists() {
    let used = regex::Regex::new(r#"tr\(cx, T, "((?:[^"\\]|\\.)*)"\)"#).unwrap();
    for (source, table) in [
        (production_source(), super::T),
        (include_str!("logic.rs"), logic::T),
        (include_str!("background.rs"), background::T),
    ] {
        for capture in used.captures_iter(source) {
            let key = capture[1].replace("\\\"", "\"");
            assert!(table.iter().any(|(en, _)| *en == key), "missing translation: {key}");
        }
    }
    let labels = regex::Regex::new(r#"Emblem::\w+,\s*"(\w+)""#).unwrap();
    for capture in labels.captures_iter(production_source()) {
        let key = &capture[1];
        assert!(super::T.iter().chain(super::super::i18n::COMMON.iter()).any(|(en, _)| *en == key), "missing translation: {key}");
    }
}

#[test]
fn every_nav_call_site_has_an_emblem() {
    let source = production_source();
    let labels = regex::Regex::new(
        r#"\(\s*"nav-[\w-]+",\s*Emblem::\w+,\s*"(\w+)""#,
    )
    .unwrap();
    assert_eq!(labels.captures_iter(source).count(), RAIL_SLOTS);
}
