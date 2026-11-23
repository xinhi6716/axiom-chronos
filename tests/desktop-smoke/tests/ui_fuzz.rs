#[path = "isolation_support/keys.rs"]
mod keys;

#[cfg(windows)]
#[path = "isolation_support/drive.rs"]
mod drive;
#[cfg(windows)]
#[path = "release_support/mod.rs"]
mod release_support;

#[cfg(windows)]
#[path = "png_support/ready.rs"]
mod ready;

const EVENTS_PER_VIEW: usize = 500;
const SEED_VAR: &str = "AXIOM_UI_FUZZ_SEED";
const KEYS: [&str; 20] = [
    "Enter", "Escape", "Tab", "Backspace", "Space", "Delete", "Home", "End", "PageUp", "PageDown",
    "Left", "Up", "Right", "Down", "a", "x", "1", "F1", "F5", "F10",
];
const WITHOUT_STORM: [(&str, &str); 1] =
    [("dialog.close", "its confirm action ends the process by design, so a storm there cannot test survival")];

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
        .filter(|id| WITHOUT_STORM.iter().all(|(skipped, _)| skipped != id))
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
    let mut rng = SplitMix(view_seed(seed, view));
    (0..EVENTS_PER_VIEW)
        .map(|_| match rng.below(10) {
            0..=4 => Input::Click { x: rng.below(width) as i32, y: rng.below(height) as i32 },
            5 | 6 => {
                let notches = rng.below(3) as i16 + 1;
                Input::Wheel(if rng.below(2) == 0 { notches * 120 } else { notches * -120 })
            }
            _ => Input::Key(KEYS[rng.below(KEYS.len() as u32) as usize]),
        })
        .collect()
}

fn storm(seed: u64, views: &[&'static str], width: u32, height: u32) -> Vec<(&'static str, Vec<Input>)> {
    views.iter().map(|view| (*view, view_storm(seed, view, width, height))).collect()
}

#[test]
fn same_seed_same_storm() {
    let views = views();
    assert!(views.len() > 10, "every openable view joins the storm: {views:?}");
    for (skipped, reason) in WITHOUT_STORM {
        assert!(axiom::desktop::targets::find(skipped).is_some() && !reason.is_empty(),
            "an exclusion must name a registered target and why: {skipped}");
    }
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
fn wait_after_storm(log: &std::path::Path, timeout: std::time::Duration) -> Result<(), String> {
    ready::wait_ready(log.to_str().expect("UTF-8 perf log path"), std::time::Instant::now() + timeout)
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
        wait_after_storm(&log, std::time::Duration::from_millis(25)),
        Err("post-storm readiness timed out".into()),
        "a UI that emits only startup readiness must fail the post-storm check",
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
        Ok(text) => text.parse().unwrap_or_else(|_| panic!("{SEED_VAR} must be an unsigned integer, got {text:?}")),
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
#[test]
#[ignore = "launches isolated real Chronos instances and posts a seeded input storm to every view"]
fn seeded_storm_keeps_app_alive() {
    for name in ["AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD", "AXIOM_CODEX_CMD"] {
        assert!(std::env::var_os(name).is_some(), "{name} must point at a fake member; a storm may press send");
    }
    let seed = run_seed();
    eprintln!("ui_fuzz seed {seed}; replay with {SEED_VAR}={seed}");
    let exe = release_support::release_exe("chronos").expect("release executable for the tree under test");
    for view in views() {
        let app = Managed { session: std::env::temp_dir().join(format!("ui-fuzz-{view}")), exe: exe.clone(), seed };
        let _ = std::fs::remove_dir_all(&app.session);
        let launched = app.ok(view, &["health", "relaunch", "--", "--target", view]);
        assert!(launched.contains("placed secondary") || launched.contains("placed offscreen"),
            "ui_fuzz seed {seed} ({view}): the instance must never be placed on the primary display: {launched}");
        app.ok(view, &["perf", "wait-ready", "--timeout", "30"]);
        let (width, height) = client_size(&app.ok(view, &["inspect", "screenshot"]));
        for (index, input) in view_storm(seed, view, width, height).into_iter().enumerate() {
            let context = format!("{view} event {index} {input:?}");
            match input {
                Input::Click { x, y } => app.ok(&context, &["act", "click", &x.to_string(), &y.to_string()]),
                Input::Wheel(delta) => app.ok(&context, &["act", "wheel", &delta.to_string()]),
                Input::Key(name) => app.ok(&context, &["act", "key", name]),
            };
        }
        app.ok(view, &["health", "doctor"]);
        app.ok(view, &["perf", "wait-ready", "--timeout", "30"]);
        app.ok(view, &["inspect", "screenshot"]);
        let session = drive::Session::load(&app.session).expect("session after the storm");
        let log = std::fs::read_to_string(&session.stderr_log)
            .unwrap_or_else(|error| panic!("ui_fuzz seed {seed} ({view}): read {}: {error}", session.stderr_log.display()));
        let panics: Vec<&str> = log.lines().filter(|line| line.contains("panicked at")).collect();
        assert!(panics.is_empty(), "ui_fuzz seed {seed} ({view}): the storm logged a panic: {panics:?}\nreplay: {SEED_VAR}={seed}");
        app.ok(view, &["health", "cleanup"]);
    }
}
