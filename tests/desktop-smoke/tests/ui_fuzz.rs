#[path = "isolation_support/keys.rs"]
mod keys;

#[cfg(windows)]
#[path = "isolation_support/drive.rs"]
mod drive;

#[cfg(windows)]
#[path = "isolation_support/mod.rs"]
mod isolation_support;
#[cfg(windows)]
use isolation_support as isolation;
#[cfg(windows)]
#[path = "isolation_support/session_watch.rs"]
mod session_watch;
#[cfg(windows)]
#[path = "isolation_support/supervisor.rs"]
mod supervisor;
#[cfg(windows)]
#[path = "release_support/mod.rs"]
mod release_support;

const EVENTS_PER_VIEW: usize = 500;
const SEED_VAR: &str = "AXIOM_UI_FUZZ_SEED";
const KEYS: [&str; 20] = [
    "Enter", "Escape", "Tab", "Backspace", "Space", "Delete", "Home", "End", "PageUp", "PageDown",
    "Left", "Up", "Right", "Down", "a", "x", "1", "F1", "F5", "F10",
];
const CLOSE_DIALOG: &str = "dialog.close";

const PINNED: [Input; 3] = [Input::Click { x: 358, y: 617 }, Input::Click { x: 879, y: 271 }, Input::Wheel(-360)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Input {
    Click { x: i32, y: i32 },
    Wheel(i16),
    Key(&'static str),
}

fn views() -> Vec<&'static str> {
    axiom::desktop::targets::all()
        .into_iter()
        .filter(|target| !target.states.is_empty())
        .map(|target| target.id)
        .collect()
}

struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, bound: u32) -> u32 {
        (self.next() % u64::from(bound.max(1))) as u32
    }
}

fn view_seed(seed: u64, view: &str) -> u64 {
    view.bytes().fold(0xCBF2_9CE4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)) ^ seed
}

fn view_storm(seed: u64, view: &str, width: u32, height: u32) -> Vec<Input> {
    view_storm_avoiding(seed, view, width, height, |_| false)
}

fn view_storm_avoiding(
    seed: u64, view: &str, width: u32, height: u32, mut closes: impl FnMut(Input) -> bool,
) -> Vec<Input> {
    let mut rng = SplitMix(view_seed(seed, view));
    std::iter::from_fn(|| Some(match rng.below(10) {
        0..=4 => Input::Click { x: rng.below(width) as i32, y: rng.below(height) as i32 },
        5 | 6 => {
            let notches = rng.below(3) as i16 + 1;
            Input::Wheel(if rng.below(2) == 0 { notches * 120 } else { notches * -120 })
        }
        _ => Input::Key(KEYS[rng.below(KEYS.len() as u32) as usize]),
    }))
        .filter(|event| !closes(*event))
        .take(EVENTS_PER_VIEW)
        .collect()
}

fn storm(seed: u64, views: &[&'static str], width: u32, height: u32) -> Vec<(&'static str, Vec<Input>)> {
    views.iter().map(|view| (*view, view_storm(seed, view, width, height))).collect()
}

#[test]
fn same_seed_same_storm() {
    let views = views();
    assert!(views.len() > 10, "every openable view joins the storm: {views:?}");
    let (width, height) = (1280, 800);
    let first = storm(42, &views, width, height);
    assert_eq!(first, storm(42, &views, width, height), "the same seed must replay the same storm");
    assert_ne!(first, storm(43, &views, width, height), "a different seed must give a different storm");
    for (view, events) in &first {
        assert_eq!(events.len(), EVENTS_PER_VIEW, "{view} must receive {EVENTS_PER_VIEW} events");
        assert_eq!(events, &view_storm(42, view, width, height),
            "a printed seed and view must replay that view alone");
        assert!(events.iter().any(|e| matches!(e, Input::Click { .. }))
                && events.iter().any(|e| matches!(e, Input::Wheel(_)))
                && events.iter().any(|e| matches!(e, Input::Key(_))),
            "{view} must mix clicks, wheel events and keys");
        for event in events {
            match *event {
                Input::Click { x, y } => assert!(
                    (0..width as i32).contains(&x) && (0..height as i32).contains(&y),
                    "{view}: click {x},{y} must fall inside the {width}x{height} client area"),
                Input::Wheel(delta) => assert!(delta != 0 && delta % 120 == 0, "{view}: wheel delta {delta} must be whole notches"),
                Input::Key(name) => assert!(keys::key_code(name).is_some(), "{view}: key {name} must be postable"),
            }
        }
    }
    assert_ne!(first[0].1, first[1].1, "each view must get its own sequence");
    let opening: Vec<Input> = view_storm(1, "run", 1000, 1000).into_iter().take(PINNED.len()).collect();
    assert_eq!(opening, PINNED, "seed 1 on run must replay the same opening events in every process and build");
}

#[test]
fn close_dialog_receives_seeded_events() {
    let openable: Vec<_> = axiom::desktop::targets::all()
        .into_iter()
        .filter(|target| !target.states.is_empty())
        .map(|target| target.id)
        .collect();
    let storms = storm(42, &views(), 1280, 800);
    let exercised: Vec<_> = storms.iter().map(|(view, _)| *view).collect();
    assert_eq!(exercised, openable, "every openable view, including dialog.close, must receive a seeded storm");
}

#[cfg(windows)]
struct CloseDialog {
    cx: gpui_kit::TestAppContext,
    window: gpui_kit::AnyWindowHandle,
    scale: f32,
    dismissed: bool,
}

#[cfg(windows)]
impl CloseDialog {
    fn for_client(mut cx: gpui_kit::TestAppContext, width: u32, height: u32, scale: f32) -> Self {
        use axiom::desktop::{demo, i18n, targets::{self, CaptureState}, theme, Shell, Store};
        use gpui_kit::{px, size, AppContext as _, Bounds, Point, WindowBounds, WindowOptions};
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::apply(theme::ThemeMode::Dark, None, cx);
            i18n::set(i18n::Lang::En, cx);
            cx.set_global(Store::open(true).expect("open ephemeral desktop settings"));
            cx.set_reduce_motion(true);
        });
        let target = targets::find(CLOSE_DIALOG).expect("registered close dialog");
        let mut state = demo::state();
        targets::prepare(&target, CaptureState::Live, &mut state).expect("prepare close dialog");
        let state = cx.new(|_| state);
        let viewport = size(px(width as f32 / scale), px(height as f32 / scale));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: viewport })),
            ..Default::default()
        };
        let (window, shell) = cx.update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(state, false, window, cx))
            })
        }).expect("open headless Shell");
        cx.simulate_window_scale_factor_change(window, scale);
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_target(&target, CaptureState::Live, window, cx).expect("open close dialog");
            });
        }).expect("update headless Shell");
        cx.run_until_parked();
        let mut dialog = Self { cx, window, scale, dismissed: false };
        assert!(dialog.confirmation().is_some(), "close confirmation must be visible at startup");
        dialog
    }

    fn confirmation(&mut self) -> Option<gpui_kit::base::test_support::ElementSnapshot> {
        use gpui_kit::{test::TestWindowExt as _, AppContext as _};
        self.cx.update_window(self.window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            gpui_kit::base::test_support::find(
                window, &[], &"stop-and-close".into(),
            ).filter(|button| button.visible())
        }).expect("observe headless close confirmation")
    }

    fn point(&self, x: i32, y: i32) -> gpui_kit::Point<gpui_kit::Pixels> {
        gpui_kit::point(gpui_kit::px(x as f32 / self.scale), gpui_kit::px(y as f32 / self.scale))
    }

    fn would_close(&mut self, event: Input) -> bool {
        if self.dismissed || matches!(event, Input::Wheel(_)) {
            return false;
        }
        let Some(confirm) = self.confirmation() else {
            self.dismissed = true;
            return false;
        };
        match event {
            Input::Click { x, y } if confirm.bounds().contains(&self.point(x, y)) => true,
            Input::Key("Enter" | "Space") if confirm.focused() == Some(true) => true,
            Input::Click { x, y } => {
                gpui_kit::VisualTestContext::from_window(self.window, &self.cx)
                    .simulate_click(self.point(x, y), gpui_kit::Modifiers::default());
                false
            }
            Input::Key(name) => {
                self.cx.simulate_keystrokes(self.window, &name.to_ascii_lowercase());
                false
            }
            _ => false,
        }
    }
}

#[cfg(windows)]
#[test]
fn close_dialog_skips_confirmation_and_replays() {
    let (width, height) = (1440, 900);
    let mut dialog = CloseDialog::for_client(gpui_kit::TestAppContext::single(), width, height, 1.);
    let center = dialog.confirmation().unwrap().bounds().center();
    let confirm = Input::Click { x: f32::from(center.x) as i32, y: f32::from(center.y) as i32 };
    assert!(dialog.would_close(confirm), "a click in the rendered confirmation button must be rejected");
    for _ in 0..8 {
        if dialog.confirmation().unwrap().focused() == Some(true) {
            break;
        }
        assert!(!dialog.would_close(Input::Key("Tab")), "tabbing must remain postable");
    }
    assert_eq!(dialog.confirmation().unwrap().focused(), Some(true), "Tab must reach the confirmation button");
    assert!(dialog.would_close(Input::Key("Enter")), "Enter on the focused confirmation must be rejected");
    assert!(dialog.would_close(Input::Key("Space")), "Space on the focused confirmation must be rejected");
    assert!(!dialog.would_close(Input::Key("Escape")), "a nonterminating dialog dismissal must remain postable");
    assert!(dialog.confirmation().is_none(), "Escape must dismiss the previewed dialog");
    assert!(!dialog.would_close(confirm), "the former confirmation coordinates must remain postable after dismissal");
    let replay = |seed| {
        let mut dialog = CloseDialog::for_client(gpui_kit::TestAppContext::single(), width, height, 1.);
        view_storm_avoiding(seed, CLOSE_DIALOG, width, height, |event| dialog.would_close(event))
    };
    let events = replay(42);
    assert_eq!(events.len(), EVENTS_PER_VIEW);
    assert_eq!(events, replay(42));
    assert_ne!(events, replay(43));
    assert!(events.iter().any(|event| matches!(event, Input::Click { .. })));
    assert!(events.iter().any(|event| matches!(event, Input::Wheel(_))));
    assert!(events.contains(&Input::Key("Escape")), "dialog dismissal must remain in the storm");
}

#[cfg(windows)]
fn wait_after_storm(
    log: &std::path::Path,
    timeout: std::time::Duration,
    post_probe: impl FnOnce(),
) -> Result<(), String> {
    use std::{fs, thread, time::{Duration, Instant}};
    let start = fs::metadata(log).map_err(|error| error.to_string())?.len() as usize;
    post_probe();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let bytes = fs::read(log).map_err(|error| error.to_string())?;
        if bytes.get(start..).is_some_and(|tail| {
            tail.split_inclusive(|byte| *byte == b'\n')
                .any(|line| line == b"ui_fuzz: post-storm frame ready\n" || line == b"ui_fuzz: post-storm frame ready\r\n")
        }) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now())));
    }
    Err("post-storm readiness timed out".into())
}

#[cfg(windows)]
#[test]
fn startup_ready_cannot_satisfy_post_storm_check() {
    let dir = tempfile::tempdir().expect("temporary perf log directory");
    let log = dir.path().join("perf.jsonl");
    std::fs::write(&log, concat!(
        "{\"t\":\"first_frame\",\"since_start_us\":100}\n",
        "{\"t\":\"content_ready\",\"since_start_us\":2700100}\n",
    )).expect("write only the startup readiness records");
    assert_eq!(
        wait_after_storm(&log, std::time::Duration::from_millis(25), || {}),
        Err("post-storm readiness timed out".into()),
        "a UI that emits only startup readiness must fail the post-storm check",
    );
}

#[cfg(windows)]
#[test]
fn only_the_new_probe_frame_counts() {
    use std::{fs::OpenOptions, io::Write, time::Duration};
    let dir = tempfile::tempdir().expect("temporary probe log directory");
    let log = dir.path().join("stderr.log");
    let marker = "ui_fuzz: post-storm frame ready";
    std::fs::write(&log, format!("{marker}\n")).expect("write an earlier probe reply");
    assert_eq!(
        wait_after_storm(&log, Duration::from_millis(25), || {}),
        Err("post-storm readiness timed out".into()),
        "a probe reply already in the log cannot satisfy a new probe",
    );
    assert_eq!(
        wait_after_storm(&log, Duration::from_secs(1), || {
            writeln!(OpenOptions::new().append(true).open(&log).unwrap(), "{marker}").unwrap();
        }),
        Ok(()),
        "the frame reply emitted after posting the probe must satisfy readiness",
    );
}

#[cfg(windows)]
struct Managed {
    session: std::path::PathBuf,
    exe: std::path::PathBuf,
    seed: u64,
}

#[cfg(windows)]
impl Managed {
    fn tool() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_desk-drive"))
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let session = self.session.to_str().expect("UTF-8 session path");
        let exe = self.exe.to_str().expect("UTF-8 exe path");
        let mut full = vec!["--session", session, "--exe", exe];
        full.extend_from_slice(args);
        drive::run_tool(&Self::tool(), &full).expect("run desk-drive")
    }
    fn ok(&self, context: &str, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.run(args);
        assert_eq!(code, 0, "ui_fuzz seed {} ({context}): desk-drive {args:?} failed: {stdout}{stderr}\nreplay: {SEED_VAR}={}",
            self.seed, self.seed);
        stdout
    }
}

#[cfg(windows)]
impl Drop for Managed {
    fn drop(&mut self) {
        let _ = self.run(&["health", "cleanup"]);
    }
}

#[cfg(windows)]
fn run_seed() -> u64 {
    match std::env::var(SEED_VAR) {
        Ok(text) => text.parse().unwrap_or_else(|_| panic!("{SEED_VAR} must be an unsigned integer")),
        Err(_) => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after the epoch")
            .as_nanos() as u64,
    }
}

#[cfg(windows)]
fn client_size(shot: &str) -> (u32, u32) {
    shot.split_whitespace()
        .find_map(|word| word.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
        .unwrap_or_else(|| panic!("screenshot must report its size: {shot}"))
}

#[cfg(windows)]
fn close_dialog_storm(seed: u64, session: &drive::Session) -> Vec<Input> {
    use windows_sys::Win32::{
        Foundation::RECT, UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetClientRect},
    };
    let hwnd = isolation::target_window(session.pid, session.window_role).expect("close dialog window");
    let mut client: RECT = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetClientRect(hwnd, &mut client) }, 0, "measure close dialog client rect");
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    assert!(client.right > 0 && client.bottom > 0 && dpi != 0, "close dialog must have a nonempty client and DPI");
    let (width, height) = (client.right as u32, client.bottom as u32);
    let native_text = gpui_kit::platform::current_platform(false).text_system();
    let cx = gpui_kit::TestAppContext::build_with_text_system(gpui_kit::TestDispatcher::new(0), None, native_text);
    let mut dialog = CloseDialog::for_client(cx, width, height, dpi as f32 / 96.);
    view_storm_avoiding(seed, CLOSE_DIALOG, width, height, |event| dialog.would_close(event))
}

#[cfg(windows)]
fn post_storm_event(
    dir: &std::path::Path, session: &drive::Session, event: Input,
) -> Result<axiom::desktop::targets::place::WindowRole, String> {
    supervisor::check(dir, session)?;
    if !isolation::instance_alive(session.pid, session.start) {
        return Err(format!("application pid {} exited", session.pid));
    }
    let (window, role) = isolation::storm_window(session.pid, session.window_role)?;
    match event {
        Input::Click { x, y } => isolation::input::post_click(window, (x, y)),
        Input::Wheel(delta) => isolation::input::post_wheel(window, delta),
        Input::Key(key) => isolation::input::post_key(
            window, keys::key_code(key).ok_or_else(|| format!("unknown storm key {key}"))?,
        ),
    }?;
    supervisor::check(dir, session)?;
    Ok(role)
}

#[cfg(windows)]
fn follow_storm_window(dir: &std::path::Path, session: &mut drive::Session) -> Result<(), String> {
    supervisor::check(dir, session)?;
    let (_, role) = isolation::storm_window(session.pid, session.window_role)?;
    if role != session.window_role {
        session.window_role = role;
        session.save(dir)?;
    }
    Ok(())
}

fn check_panic_log(log: &str, seed: u64, view: &str) -> Result<(), String> {
    let panics: Vec<&str> = log.lines().filter(|line| line.contains("panicked at")).collect();
    if panics.is_empty() {
        Ok(())
    } else {
        Err(format!("ui_fuzz seed {seed} ({view}): the storm logged a panic: {panics:?}\nreplay: {SEED_VAR}={seed}"))
    }
}

#[test]
fn panic_log_refuses_storm_and_names_replay_seed() {
    let log = "ui_fuzz: post-storm frame ready\nthread 'main' panicked at src/test.rs:1:2:\nfixture panic\n";
    let error = check_panic_log(log, 42, "run").expect_err("a panic must fail the storm");
    assert!(error.contains("seed 42 (run)") && error.contains("AXIOM_UI_FUZZ_SEED=42"), "{error}");
    assert!(check_panic_log("ui_fuzz: post-storm frame ready\n", 42, "run").is_ok());
}

#[cfg(windows)]
#[test]
#[ignore = "launches isolated real Chronos instances and posts a seeded input storm to every view"]
fn seeded_storm_keeps_app_alive() {
    use std::time::Instant;
    for name in ["AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD", "AXIOM_CODEX_CMD"] {
        assert!(std::env::var_os(name).is_some(), "{name} must point at a fake member; a storm may press send");
    }
    let seed = run_seed();
    eprintln!("ui_fuzz seed {seed}; replay with {SEED_VAR}={seed}");
    let requested = std::env::var_os("DESK_DRIVE_EXE");
    let exe = release_support::evidence_exe(
        &release_support::repo(),
        requested.as_deref().map(std::path::Path::new),
        release_support::candidate_build,
    ).expect("release executable for the tree under test");
    let _build_lease = release_support::lease_executable(&exe).expect("fixed release build");
    for view in views() {
        let session = tempfile::Builder::new().prefix(&format!("ui-fuzz-{view}-"))
            .tempdir().expect("create isolated storm session").keep();
        let app = Managed { session, exe: exe.clone(), seed };
        eprintln!("ui_fuzz seed {seed} ({view}) session {}", app.session.display());
        let started = Instant::now();
        let mut launch = vec!["health", "relaunch", "--", "--target", view, "--ui-fuzz-probe"];
        if view == CLOSE_DIALOG {
            launch.push("--english");
        }
        let launched = app.ok(view, &launch);
        assert!(launched.contains("placed secondary") || launched.contains("placed offscreen"),
            "ui_fuzz seed {seed} ({view}): the instance must never be placed on the primary display: {launched}");
        app.ok(view, &["perf", "wait-ready", "--timeout", "30"]);
        let (width, height) = client_size(&app.ok(view, &["inspect", "screenshot"]));
        let mut session = drive::Session::load(&app.session).expect("session before the storm");
        isolation::verify_instance(session.pid, &exe).unwrap_or_else(|error| {
            panic!("ui_fuzz seed {seed} ({view}): {error}\nreplay: {SEED_VAR}={seed}")
        });
        let events = if view == CLOSE_DIALOG {
            close_dialog_storm(seed, &session)
        } else {
            view_storm(seed, view, width, height)
        };
        let posting = Instant::now();
        let mut last_role = session.window_role;
        for (index, input) in events.into_iter().enumerate() {
            let role = post_storm_event(&app.session, &session, input).unwrap_or_else(|error| {
                panic!("ui_fuzz seed {seed} ({view} event {index} {input:?}): {error}\nreplay: {SEED_VAR}={seed}")
            });
            if role != last_role {
                eprintln!("ui_fuzz seed {seed} ({view} event {index}): follow {} window", role.key());
                last_role = role;
            }
        }
        let post_time = posting.elapsed();
        app.ok(view, &["health", "doctor"]);
        follow_storm_window(&app.session, &mut session)
            .unwrap_or_else(|error| panic!("ui_fuzz seed {seed} ({view} before readiness): {error}"));
        wait_after_storm(&session.stderr_log, std::time::Duration::from_secs(30), || {
            app.ok(view, &["act", "key", "F12"]);
        }).unwrap_or_else(|error| panic!("ui_fuzz seed {seed} ({view}): {error}\nreplay: {SEED_VAR}={seed}"));
        follow_storm_window(&app.session, &mut session)
            .unwrap_or_else(|error| panic!("ui_fuzz seed {seed} ({view} before screenshot): {error}"));
        app.ok(view, &["inspect", "screenshot"]);
        let log = std::fs::read_to_string(&session.stderr_log)
            .unwrap_or_else(|error| panic!("ui_fuzz seed {seed} ({view}): read {}: {error}", session.stderr_log.display()));
        check_panic_log(&log, seed, view).unwrap_or_else(|error| panic!("{error}"));
        app.ok(view, &["health", "cleanup"]);
        eprintln!("ui_fuzz seed {seed} ({view}): {EVENTS_PER_VIEW} events posted in {:.3} s, total {:.3} s",
            post_time.as_secs_f64(), started.elapsed().as_secs_f64());
    }
}

#[gpui_kit::test]
fn isolated_composer_cannot_open_a_native_picker(cx: &mut gpui_kit::TestAppContext) {
    use axiom::desktop::{demo, i18n, targets, theme, Shell, Store};
    use gpui_kit::{px, size, AppContext as _, Bounds, WindowBounds, WindowOptions};
    use gpui_kit::test::TestWindowExt as _;

    for isolated in [false, true] {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::apply(theme::ThemeMode::Dark, None, cx);
            i18n::set(i18n::Lang::En, cx);
            cx.set_global(Store::open(true).expect("open ephemeral desktop settings"));
            cx.set_reduce_motion(true);
            if isolated {
                targets::place::install(targets::place::Place::Offscreen, cx);
            }
        });
        let target = targets::find("dialog.composer").unwrap();
        let mut state = demo::state();
        targets::prepare(&target, targets::CaptureState::Live, &mut state).unwrap();
        let state = cx.new(|_| state);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(1424.), px(892.)),
            })),
            ..Default::default()
        };
        let (window, shell) = cx.update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(state, false, window, cx))
            })
        }).unwrap();
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_target(&target, targets::CaptureState::Live, window, cx).unwrap();
            });
        }).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
            window.click("composer-choose", cx);
        }).unwrap();
        cx.run_until_parked();
        assert_eq!(cx.did_prompt_for_paths(), !isolated, "isolated composer must not request native UI");
        if !isolated {
            cx.simulate_path_prompt_response(|_| None);
        }
        cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    }
}
