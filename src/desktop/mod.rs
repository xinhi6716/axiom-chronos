//! The Chronos desktop app. Screens draw `model::AppState`; `live` fills it from disk and the session host.
// --- research workspace (phase 9) ---
pub mod layout;
pub mod components;
pub mod viz;
pub mod data;
pub mod targets;
pub mod perf;
pub mod research;
// --- end research workspace (phase 9) ---
mod composer;
mod control;
mod concurrency;
mod detail;
pub mod demo;
mod doctor;
mod evolve;
#[cfg(test)]
mod glyph_test;
pub mod i18n;
mod launch;
mod live;
mod memory;
mod mesh;
mod mini;
pub mod model;
mod motion;
mod ornament;
mod palette;
// p8: begin stub
pub mod paper;
// p8: end stub
pub mod plain_text;
mod quota;
mod run_view;
pub mod settings;
mod shell;
mod superswitch;
mod todo;
pub mod theme;
// ux: begin module
pub mod ux;
// ux: end
mod usage;
mod wishes;

use crate::desktop::theme::ThemeMode;
use gpui_kit::*;
use model::Screen;
/// Exported so a headless test can install the same global `run` does, with `Store::open(true)`.
pub use settings::Store;
#[doc(hidden)]
pub use mini::{observe_next_placement_for_test as observe_next_mini_placement_for_test, PlacementCompletion as MiniPlacementCompletion};
pub use shell::Shell;
pub use motion::{writes::span as write_span, Drawn, ASSEMBLY_MAX, ASSEMBLY_MIN};
pub use live::connect_service;
use std::time::Duration;

/// How the app starts. Demo options exist so every screen can be seen and captured without a live wish.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub target: Option<String>,
    pub capture_state: targets::CaptureState,
    pub perf_log: Option<std::path::PathBuf>,
    pub demo: bool,
    pub confirm_quit: bool,
    pub view: Option<Screen>,
    pub light: bool,
    pub english: bool,
    /// Demo data with no runs, to see the empty states.
    pub empty: bool,
    pub scene: Option<String>,
    pub mode: Option<settings::WindowMode>,
    pub density: Option<theme::Density>,
    /// Open off-screen without taking focus, for capturing screenshots while someone uses the machine.
    pub offscreen: bool,
    pub place: Option<targets::place::Place>,
    pub quit_after: Option<u64>,
    #[cfg(windows)]
    ui_fuzz_probe: bool,
    /// Opening window size, to capture a screen at a chosen size.
    pub size: Option<Size<Pixels>>,
}

fn parse_size(text: &str) -> Option<Size<Pixels>> {
    let (width, height) = text.split_once('x')?;
    Some(size(px(width.parse().ok()?), px(height.parse().ok()?)))
}

fn initial_state(options: &Options) -> crate::base::Res<model::AppState> {
    let mut state = demo::state();
    if !options.demo || options.empty {
        state.codex_slots = None;
        state.codex_models.clear();
        state.live_models.clear();
        state.runs.clear();
        state.current = None;
        state.memory.clear();
        state.checks.clear();
        // ux: begin initial state
        state.ux = if options.demo {
            ux::UxState::default()
        } else {
            let home = crate::base::axiom_home()?;
            ux::UxState {
                seams: ux::real::wiring::production(&home, &crate::codex::slots::home()?),
                // --- research workspace (phase 9) ---
                research: research::ResearchSeams::production(&home),
                // --- end research workspace (phase 9) ---
                ..Default::default()
            }
        };
        // ux: end
    }
    if !options.demo {
        state.quota = Default::default();
        // The live feeds set these on their first update; until then nothing reads as loaded (AM-2026-12-01-236).
        for kind in [model::FeedKind::Runs, model::FeedKind::Memory, model::FeedKind::Checks, model::FeedKind::Usage, model::FeedKind::Quota] {
            state.feeds.get_mut(kind).loaded = false;
        }
    }
    state.feeds.quit_requested = options.confirm_quit;
    Ok(state)
}

pub fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--target" => { i += 1; let id = args.get(i).ok_or("--target takes an id")?; if targets::find(id).is_none() { return Err(format!("unknown target: {id}")); } options.target = Some(id.clone()); },
            "--state" => { i += 1; let value = args.get(i).ok_or("--state takes a value")?; options.capture_state = targets::CaptureState::from_key(value).ok_or_else(|| format!("unknown state: {value}"))?; },
            "--perf-log" => { i += 1; options.perf_log = Some(args.get(i).ok_or("--perf-log takes a path")?.into()); },
            "--demo" => options.demo = true,
            #[cfg(windows)]
            "--ui-fuzz-probe" => options.ui_fuzz_probe = true,
            "--confirm-quit" => options.confirm_quit = true,
            "--light" => options.light = true,
            "--english" => options.english = true,
            "--empty" => options.empty = true,
            "--scene" => {
                i += 1;
                options.scene = Some(args.get(i).ok_or("--scene takes a name")?.clone());
            }
            "--mode" => {
                i += 1;
                options.mode = Some(match args.get(i).map(String::as_str) {
                    Some("full") => settings::WindowMode::Full,
                    Some("focus-graph") => settings::WindowMode::Focus(settings::FocusPanel::Graph),
                    Some("focus-checklist") => settings::WindowMode::Focus(settings::FocusPanel::Checklist),
                    Some("mini") => settings::WindowMode::Mini,
                    _ => return Err("--mode takes full, focus-graph, focus-checklist or mini".into()),
                });
            }
            "--density" => {
                i += 1;
                options.density = Some(match args.get(i).map(String::as_str) {
                    Some("comfortable") => theme::Density::Comfortable,
                    Some("dense") => theme::Density::Dense,
                    _ => return Err("--density takes comfortable or dense".into()),
                });
            }
            "--offscreen" => options.offscreen = true,
            "--place" => {
                i += 1;
                let value = args.get(i).ok_or("--place takes secondary or offscreen")?;
                options.place = Some(targets::place::Place::from_key(value).ok_or_else(|| format!("unknown place: {value}"))?);
            }
            "--size" => {
                i += 1;
                options.size = Some(
                    args.get(i)
                        .and_then(|s| parse_size(s))
                        .ok_or("--size takes WIDTHxHEIGHT")?,
                );
            }
            "--view" => {
                i += 1;
                options.view = Some(match args.get(i).map(String::as_str) {
                    Some("run") => Screen::Run,
                    Some("wishes") => Screen::Wishes,
                    Some("memory") => Screen::Memory,
                    Some("usage") => Screen::Usage,
                    Some("settings") => Screen::Doctor,
                    other => return Err(format!("unknown view: {}", other.unwrap_or(""))),
                });
            }
            "--quit-after" => {
                i += 1;
                options.quit_after = Some(
                    args.get(i)
                        .and_then(|s| s.parse().ok())
                        .ok_or("--quit-after takes seconds")?,
                );
            }
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }
    Ok(options)
}

pub fn state_scene(options: &Options) -> Option<String> {
    if options.demo { options.scene.clone() } else { None }
}
fn skips_intro(options: &Options) -> bool { options.offscreen }

// `mini::open_mini_at` owns creation outside this module. Preserve its content and
// the required gpui-kit overlay host while inserting the instrumentation root.
fn instrument_mini(handle: AnyWindowHandle, cx: &mut App) -> gpui_kit::Result<()> {
    handle.update(cx, |_, window, cx| {
        let view = gpui_kit::base::Root::read(window, cx).view().clone();
        let instrumented = cx.new(|_| perf::Root::new(view));
        window.replace_root(cx, |window, cx| gpui_kit::base::Root::new(instrumented, window, cx));
    })
}

#[cfg(windows)]
fn install_ui_fuzz_probe(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        if event.keystroke.key == "f12" && !event.keystroke.modifiers.modified() {
            cx.stop_propagation();
            window.on_next_frame(|window, _| {
                window.refresh();
                window.on_next_frame(|_, _| eprintln!("ui_fuzz: post-storm frame ready"));
            });
        }
    }).detach();
}

pub fn run(options: Options) -> i32 {
    let started = std::time::Instant::now();
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let run_failed = failed.clone();
    // Read before the event loop starts, so no frame ever waits on the disk.
    let ephemeral = options.demo || options.offscreen;
    let prepared: crate::base::Res<_> = (|| {
        let initial = initial_state(&options)?;
        let store = settings::Store::open(ephemeral)?;
        let home = if options.demo { None } else { Some(crate::base::axiom_home()?) };
        let cache = home.as_ref().filter(|_| !ephemeral).map(|home| home.join("desktop/plain-text.json"));
        Ok((initial, store, home, cache))
    })();
    let (mut initial, mut store, home, cache) = match prepared {
        Ok(prepared) => prepared,
        Err(e) => {
            eprintln!("axiom: {e}");
            return 1;
        }
    };
    if ephemeral {
        store.settings.theme = if options.light { settings::ThemeChoice::Light } else { settings::ThemeChoice::Dark };
        if options.english {
            store.settings.language = settings::LanguageChoice::English;
        }
    }
    if let Some(mode) = options.mode { store.settings.mode = mode; }
    if options.target.is_some() { store.settings.mode = settings::WindowMode::Full; }
    if let Some(density) = options.density { store.settings.density = density; }
    let prefs = store.settings.clone();
    #[cfg(windows)]
    let _activation_guard = if options.offscreen || options.place.is_some() {
        match targets::place::ActivationGuard::install() {
            Ok(guard) => Some(guard),
            Err(error) => {
                eprintln!("cannot protect isolated window activation: {error}");
                return 1;
            }
        }
    } else {
        None
    };
    gpui_kit::application().with_assets(ornament::Assets).run(move |cx| {
        if options.offscreen { targets::place::install(targets::place::Place::Offscreen, cx); }
        else if let Some(place) = options.place { targets::place::install(place, cx); }
        gpui_kit::init(cx);
        #[cfg(windows)]
        if options.demo && options.ui_fuzz_probe && targets::place::installed(cx).is_some() {
            install_ui_fuzz_probe(cx);
        }
        if let Some(path) = options.perf_log.clone() { perf::install(path, started, cx); }
        let mode: ThemeMode = if options.light { ThemeMode::Light } else { prefs.theme.resolve(cx.window_appearance()).into() };
        theme::apply(mode, None, cx);
        i18n::set(if options.english { i18n::Lang::En } else { prefs.language.resolve() }, cx);
        cx.set_global(store);
        theme::set_density(prefs.density, cx);
        let source = match cache {
            Some(cache) => plain_text::Source::Claude { cache },
            None => plain_text::Source::Fake(std::sync::Arc::new(plain_text::DemoRunner)),
        };
        plain_text::install(cx, prefs.plain_words, source);
        cx.set_global(crate::desktop::mesh::TitleSource(std::rc::Rc::new(|cx, title| {
            let p = crate::desktop::plain_text::plain(cx, title);
            (p.shown, p.original)
        })));
        // The quit hook captures the system motion setting before the stored override is applied.
        settings::Store::save_on_quit(cx);
        if let Some(on) = prefs.reduce_motion {
            cx.set_reduce_motion(on);
        }
        initial.scene = state_scene(&options);
        initial.reduce_motion = cx.reduce_motion();
        if options.demo {
            demo::localize(&mut initial, *cx.global::<i18n::Lang>());
            if let Some(scene) = options.scene.as_deref() {
                demo::apply_data_scene(&mut initial, scene);
            }
        }
        initial.view = options.view.unwrap_or(prefs.last_screen);
        let capture = options.target.as_deref().and_then(targets::find);
        let stable_capture = options.demo && options.scene.as_deref() == Some("capture") && capture.is_some();
        let witness: Option<fn(&App) -> bool> = match capture.as_ref().filter(|_| stable_capture).map(|t| &t.opening) {
            Some(targets::Opening::ResearchTab(_)) => Some(research::adapter::capture_content_ready),
            Some(targets::Opening::PaperStep("preview")) => Some(paper::capture_content_ready),
            _ => None,
        };
        let state = cx.new(|_| initial);
        if let Some(home) = home {
            live::connect(state.clone(), home, cx);
        }
        let default_size = options.size.unwrap_or_else(|| size(px(layout::DEFAULT_WINDOW.0), px(layout::DEFAULT_WINDOW.1)));
        let min_size = size(px(layout::MIN_WINDOW.0), px(layout::MIN_WINDOW.1));
        let bounds = if options.offscreen {
            WindowBounds::Windowed(Bounds { origin: targets::place::offscreen_origin(), size: default_size })
        } else if let Some(bounds) = targets::place::bounds(default_size, cx) {
            WindowBounds::Windowed(bounds)
        } else {
            settings::opening_bounds(&prefs, default_size, min_size, cx)
        };
        let mut window = WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(min_size),
            titlebar: Some(component::TitleBar::title_bar_options()),
            focus: !options.offscreen && targets::place::focus(cx),
            ..Default::default()
        };
        #[cfg(windows)]
        let placement = targets::place::installed(cx);
        #[cfg(windows)]
        let placement_name = if options.offscreen { "offscreen" } else { options.place.map_or("unknown", |place| place.key()) };
        #[cfg(windows)]
        if let Some(chosen) = &placement {
            let inputs = targets::place::window_inputs(chosen, default_size);
            window.window_bounds = Some(WindowBounds::Windowed(inputs.bounds));
            window.show = inputs.show;
            window.focus = inputs.focus;
            if let Some(id) = inputs.display_id {
                window.display_id = cx.displays().iter().find(|display| targets::place::display_id(display.as_ref()) == id).map(|display| display.id());
                if window.display_id.is_none() {
                    eprintln!("placement {placement_name} failed: display {id} is no longer available");
                    run_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    cx.quit();
                    return;
                }
            }
        }
        let may_flash = !options.offscreen;
        // The launch starts with the window; a scene that holds it freezes the motion clock there.
        let start = std::time::Instant::now();
        let scene = options.scene.as_deref();
        if stable_capture {
            motion::freeze(start, cx);
        } else if let Some(ms) = launch::held_ms(scene) {
            motion::freeze(start + Duration::from_millis(ms), cx);
        }
        let opening = if launch::plays(skips_intro(&options), scene, cx.reduce_motion()) {
            launch::Launch::start(start)
        } else {
            launch::Launch::none()
        };
        if shell::start_mini_only(ephemeral, prefs.mode, options.confirm_quit) {
                let placement_failed = run_failed.clone();
                let on_failure = move |_, error, cx: &mut gpui_kit::App| {
                    eprintln!("{error}");
                    placement_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    cx.quit();
                };
                match mini::open_mini_at(state.clone(), prefs.mini_on_top, options.offscreen, on_failure, cx) {
                    Ok(handle) => if let Err(error) = instrument_mini(handle, cx) {
                        eprintln!("{error}");
                        run_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        cx.quit();
                    },
                    Err(error) => {
                        eprintln!("{error}");
                        run_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        cx.quit();
                    }
                }
        } else {
                #[cfg(windows)]
                let selected_display_id = window.display_id;
                #[cfg(windows)]
                let previous_windows = if placement.is_some() {
                    match targets::place::process_windows() {
                        Ok(windows) => windows,
                        Err(error) => {
                            eprintln!("placement {placement_name} failed: {error}");
                            run_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                            cx.quit();
                            return;
                        }
                    }
                } else { Vec::new() };
                let mut shell = None;
                let (handle, _) = gpui_kit::open_window(window, cx, |window, cx| {
                    let view = cx.new(|cx| shell::Shell::new(state.clone(), may_flash, window, cx).with_launch(opening));
                    shell = Some(view.clone());
                    cx.new(|_| perf::Root::new(view.into()).with_witness(witness))
                }).expect("could not open the main window");
                #[cfg(windows)]
                if let Some(chosen) = placement {
                    let scale = handle.update(cx, |_, window, _| window.scale_factor()).unwrap_or(1.);
                    let displays = targets::place::display_infos(cx);
                    let run_failed = run_failed.clone();
                    let capture_state = options.capture_state;
                    let quit_after = options.quit_after;
                    cx.spawn(async move |cx| {
                        // SetWindowPos can synchronously invoke gpui callbacks, so
                        // do not hold an App borrow while using the native HWND.
                        let result = targets::place::verify_and_show(
                            &chosen, selected_display_id, default_size, &displays, scale, &previous_windows,
                            targets::place::WindowRole::Main,
                        );
                        let _ = cx.update(|cx| {
                            if let Err(error) = result {
                                eprintln!("placement {placement_name} failed: {error}");
                                run_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                                cx.quit();
                                return;
                            }
                            if let Some(t) = &capture {
                                apply_launch_target(handle, state.clone(), shell.clone().unwrap(), t.clone(), capture_state, run_failed.clone(), cx);
                            }
                            if let Some(seconds) = quit_after {
                                cx.spawn(async move |cx| {
                                    cx.background_executor().timer(Duration::from_secs(seconds)).await;
                                    let _ = cx.update(|cx| cx.quit());
                                }).detach();
                            }
                        });
                    }).detach();
                    return;
                }
                if let Some(t) = &capture {
                    apply_launch_target(handle, state.clone(), shell.clone().unwrap(), t.clone(), options.capture_state, run_failed.clone(), cx);
                }
        }
        if let Some(seconds) = options.quit_after {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(seconds)).await;
                let _ = cx.update(|cx| cx.quit());
            }).detach();
        }
    });
    if failed.load(std::sync::atomic::Ordering::Relaxed) { 1 } else { 0 }
}

/// How long a live Paper launch target waits at most for the runs feed's first load.
const LAUNCH_RUNS_WAIT_SECS: u64 = 15;
/// How often a waiting live Paper launch target checks whether the runs feed has loaded.
const LAUNCH_RUNS_CHECK_MS: u64 = 50;

/// Applies a launch `--target` to the main window, and fails the run when the target cannot open. A live Paper
/// target first waits, at most 15 s, for the runs feed's first load (targets::waits_for_runs). Capture scenes have
/// their data before the window opens, and they and every other target open at once.
pub fn apply_launch_target(
    handle: gpui_kit::AnyWindowHandle,
    state: gpui_kit::Entity<model::AppState>,
    shell: gpui_kit::Entity<Shell>,
    t: targets::Target,
    s: targets::CaptureState,
    failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cx: &mut gpui_kit::App,
) {
    if !targets::waits_for_runs(&t, s, state.read(cx)) {
        return open_launch_target(handle, &state, &shell, &t, s, &failed, cx);
    }
    cx.spawn(async move |cx| {
        let deadline = std::time::Instant::now() + Duration::from_secs(LAUNCH_RUNS_WAIT_SECS);
        loop {
            cx.background_executor().timer(Duration::from_millis(LAUNCH_RUNS_CHECK_MS)).await;
            let waiting = cx.update(|cx| targets::waits_for_runs(&t, s, state.read(cx)));
            if !waiting || std::time::Instant::now() >= deadline {
                break;
            }
        }
        let _ = cx.update(|cx| open_launch_target(handle, &state, &shell, &t, s, &failed, cx));
    }).detach();
}

fn open_launch_target(
    handle: gpui_kit::AnyWindowHandle,
    state: &gpui_kit::Entity<model::AppState>,
    shell: &gpui_kit::Entity<Shell>,
    t: &targets::Target,
    s: targets::CaptureState,
    failed: &std::sync::atomic::AtomicBool,
    cx: &mut gpui_kit::App,
) {
    handle.update(cx, |_, window, cx| {
        let prepared = state.update(cx, |state, cx| { let result = targets::prepare(&t, s, state); cx.notify(); result });
        let result = prepared.and_then(|()| shell.update(cx, |shell, cx| shell.apply_target(&t, s, window, cx)));
        if let Err(error) = result {
            eprintln!("unregistered target: {} ({})", error.target, error.state.key());
            failed.store(true, std::sync::atomic::Ordering::Relaxed);
            cx.quit();
        }
    }).expect("could not update the main window");
}

#[cfg(test)]
mod strip_startup_tests {
    use super::*;
    use std::prelude::v1::test;

    fn title_source_follows_plain_text(source: &str) -> bool {
        let install = source.find("plain_text::install(cx, prefs.plain_words, source);");
        let title_source = source.find("cx.set_global(crate::desktop::mesh::TitleSource(");
        matches!((install, title_source), (Some(a), Some(b)) if a < b)
    }

    #[test]
    fn title_source_is_installed_after_plain_text() {
        let source = include_str!("mod.rs");
        let run = source.split("pub fn run(options: Options) -> i32 {").nth(1).unwrap()
            .split("#[cfg(test)]").next().unwrap();
        assert!(title_source_follows_plain_text(run));
        let reordered = "cx.set_global(crate::desktop::mesh::TitleSource(\nplain_text::install(cx, prefs.plain_words, source);";
        assert!(!title_source_follows_plain_text(reordered));
    }
    #[test]
    fn placement_arguments_keep_intro_unless_legacy_offscreen() {
        for (value, expected) in [("secondary", targets::place::Place::Secondary), ("offscreen", targets::place::Place::Offscreen)] {
            let options = parse_options(&["--place".into(), value.into()]).unwrap();
            assert_eq!(options.place, Some(expected));
            assert!(!options.offscreen);
            assert!(launch::plays(skips_intro(&options), None, false));
        }
        assert_eq!(parse_options(&["--place".into()]).unwrap_err(), "--place takes secondary or offscreen");
        assert_eq!(parse_options(&["--place".into(), "nowhere".into()]).unwrap_err(), "unknown place: nowhere");
        let options = parse_options(&["--offscreen".into()]).unwrap();
        assert!(!launch::plays(skips_intro(&options), None, false));
    }
    // AM-2026-12-01-236: a real start copied demo::state()'s loaded flags, so the wish list read as loaded and
    // empty before its first live update. A live Paper launch target then failed as unregistered (F3 rehearsal
    // baeed8bd run.uOYfm0y7), and the window could show "no wishes" before the real list arrived.
    #[test]
    fn real_start_has_no_feed_loaded_before_its_first_live_update() {
        use model::FeedKind;
        let kinds = [FeedKind::Runs, FeedKind::Memory, FeedKind::Checks, FeedKind::Usage, FeedKind::Quota];
        let real = initial_state(&Options::default()).unwrap();
        for kind in kinds {
            assert!(!real.feeds.get(kind).loaded, "{kind:?} must wait for its first live update");
        }
        let demo = initial_state(&Options { demo: true, ..Default::default() }).unwrap();
        let empty = initial_state(&Options { demo: true, empty: true, ..Default::default() }).unwrap();
        for kind in kinds {
            assert!(demo.feeds.get(kind).loaded && empty.feeds.get(kind).loaded, "{kind:?}: demo data is loaded at once");
        }
    }
    #[test]
    fn real_and_empty_starts_have_no_demo_running_counts() {
        let real=initial_state(&Options::default()).unwrap();
        assert_eq!(real.quota,crate::usage::quota::Quotas::default());
        assert!(real.codex_slots.is_none() && real.codex_models.is_empty() && real.live_models.is_empty());
        let empty=initial_state(&Options {demo:true,empty:true,..Default::default()}).unwrap();
        assert!(empty.codex_slots.is_none() && empty.codex_models.is_empty() && empty.live_models.is_empty());
        let demo=initial_state(&Options {demo:true,..Default::default()}).unwrap();
        assert_eq!(demo.codex_slots,Some(15)); assert!(!demo.live_models.is_empty());
    }

    #[test]
    fn startup_uses_real_seams_only_outside_demo() {
        let real = initial_state(&Options::default()).unwrap();
        assert!(real.ux.seams.dual_core.is_some());
        assert!(real.ux.seams.sessions.is_some());
        let demo = initial_state(&Options { demo: true, ..Default::default() }).unwrap();
        assert!(demo.ux.seams.dual_core.is_some());
        assert!(demo.ux.seams.sessions.is_some());
        let empty = initial_state(&Options { demo: true, empty: true, ..Default::default() }).unwrap();
        assert!(empty.ux.seams.dual_core.is_none());
        assert!(empty.ux.seams.sessions.is_none());
    }

    #[test]
    fn confirm_quit_option_requests_startup_dialog() {
        for (args, expected) in [(vec![], false), (vec!["--confirm-quit".into()], true)] {
            let options = parse_options(&args).unwrap();
            assert_eq!(options.confirm_quit, expected);
            assert_eq!(initial_state(&options).unwrap().feeds.quit_requested, expected);
        }
    }
}
