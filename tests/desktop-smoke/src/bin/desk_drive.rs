#![allow(dead_code, unused_imports)]
#[path = "../../tests/isolation_support/keys.rs"]
mod keys;
#[path = "../../tests/isolation_support/drive.rs"]
mod drive;
#[cfg(windows)]
#[path = "../../tests/isolation_support/mod.rs"]
mod isolation_support;
#[path = "../../tests/release_support/mod.rs"]
mod release_support;
#[path = "../../tests/png_support/mod.rs"]
mod png_support;
#[cfg(windows)]
#[path = "../../tests/isolation_support/supervisor.rs"]
mod supervisor;
#[cfg(windows)]
#[path = "../../tests/isolation_support/session_watch.rs"]
mod session_watch;

use drive::{Command, Invocation};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.split_first() {
        Some((flag, rest)) if flag == "--verify-context" => verify(rest),
        #[cfg(windows)]
        Some((flag, rest)) if flag == "--supervise" => supervisor::run(rest),
        _ => drive::parse(&args).and_then(execute),
    };
    match outcome {
        Ok(text) => print!("{text}"),
        Err(error) => {
            eprintln!("{}", error.trim_end());
            std::process::exit(2);
        }
    }
}

fn verify(args: &[String]) -> Result<String, String> {
    let path = std::env::var_os("AXIOM_VERIFY_OUT").ok_or("missing AXIOM_VERIFY_OUT")?;
    let root = std::path::Path::new(&path);
    if !root.is_absolute() {
        return Err("AXIOM_VERIFY_OUT must be an absolute run directory".into());
    }
    let root = root.canonicalize().map_err(|error| format!("AXIOM_VERIFY_OUT: {error}"))?;
    if !root.is_dir() {
        return Err("AXIOM_VERIFY_OUT must be a run directory".into());
    }
    let feature = std::env::var("AXIOM_VERIFY_FEATURE").map_err(|_| "missing AXIOM_VERIFY_FEATURE")?;
    axiom::base::require_slug("verification feature", &feature).map_err(|e| e.to_string())?;
    let args: Vec<String> = args.iter().map(|arg| match arg.as_str() {
        "@feature" => feature.clone(),
        _ => arg.clone(),
    }).collect();
    let mut invocation = drive::parse(&args)?;
    if invocation.session.is_some() || invocation.exe.is_some() {
        return Err("verification uses the run directory and the configured Chronos build".into());
    }
    let session = root.join("desk-drive");
    match std::fs::symlink_metadata(&session) {
        Ok(metadata) if metadata.is_dir() && session.canonicalize().map_err(|e| e.to_string())? == session => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err("verification session escapes the run directory".into());
        }
        Err(error) => return Err(format!("read verification session: {error}")),
    }
    invocation.session = Some(session.clone());
    let wait = matches!(invocation.command, Command::HealthRelaunch { .. } | Command::NavigateOpen { .. });
    let runs_build = !matches!(invocation.command, Command::HealthCleanup | Command::LogsTail(_) | Command::PerfRecord
        | Command::InspectInfo | Command::InspectTargets | Command::Groups | Command::Help);
    let built = if runs_build { Some(candidate_build()?) } else { None };
    invocation.exe = built.clone();
    match &mut invocation.command {
        Command::InspectScreenshot(Some(path)) if path.as_path() == std::path::Path::new("@artifact") => {
            drive::verify_run_path(&root, "chronos.png")?;
            *path = root.join("chronos.png");
        }
        Command::InspectJourney(path) if path.as_path() == std::path::Path::new("@artifact") => {
            *path = root.join("chronos.png");
        }
        Command::HealthRelaunch { args } if args.is_empty() => {
            *args = vec!["--target".into(), feature];
        }
        Command::HealthRelaunch { .. } | Command::InspectScreenshot(_) | Command::InspectJourney(_)
        | Command::InspectPrototype { .. } => {
            return Err("verification launch and screenshot paths are fixed by the run context".into());
        }
        _ => {}
    }
    let mut output = if matches!(invocation.command, Command::InspectJourney(_)) {
        driver::run(invocation)?
    } else {
        execute(invocation)?
    };
    if wait {
        output.push_str(&execute(Invocation {
            session: Some(session),
            exe: built,
            command: Command::PerfWaitReady { timeout_secs: 30 },
        })?);
    }
    Ok(output)
}

fn candidate_build() -> Result<std::path::PathBuf, String> {
    if std::env::var_os("DESK_DRIVE_EXE").is_some() {
        return Err("verification runs the Chronos build of the candidate tree; unset DESK_DRIVE_EXE".into());
    }
    let tree = std::env::current_dir().and_then(|dir| dir.canonicalize())
        .map_err(|error| format!("candidate tree: {error}"))?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = axiom::base::proc::cmd(cargo)
        .current_dir(&tree)
        .args(["build", "--locked", "--release", "--features", "app", "--bin", "chronos",
            "--message-format=json-render-diagnostics", "--manifest-path"])
        .arg(tree.join("Cargo.toml"))
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("candidate build of chronos in {}: {error}", tree.display()))?;
    let failed = |reason: &str| format!("candidate build of chronos in {}: {reason}\n{}",
        tree.display(), String::from_utf8_lossy(&output.stderr).trim_end());
    if !output.status.success() {
        return Err(failed("cargo build failed"));
    }
    let built = String::from_utf8_lossy(&output.stdout).lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact" && message["target"]["name"] == "chronos"
            && message["target"]["kind"].as_array().is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin")))
        .find_map(|message| message["executable"].as_str().map(std::path::PathBuf::from));
    match built {
        Some(path) if path.is_file() => Ok(path),
        _ => Err(failed("cargo reported no chronos executable")),
    }
}

fn execute(invocation: Invocation) -> Result<String, String> {
    match invocation.command {
        Command::Groups => Ok(drive::groups_text()),
        Command::Help => Ok(drive::usage_text()),
        Command::InspectJourney(_) => Err("journey evidence requires --verify-context".into()),
        Command::InspectPrototype { ref scope, ref label, .. } => {
            let scratch = invocation.session.as_deref().ok_or("prototype capture requires --session <active scratch>")?;
            png_support::prototype::frame_scratch(scratch, scope, label).map_err(|error| error.to_string())?;
            driver::run(invocation)
        }
        _ => driver::run(invocation),
    }
}

#[cfg(not(windows))]
mod driver {
    use super::{drive::{self, Command, Session}, Invocation};

    pub fn run(invocation: Invocation) -> Result<String, String> {
        if matches!(invocation.command, Command::HealthCleanup) {
            let dir = super::session_dir(invocation.session.as_deref());
            let _lease = drive::session_lease(&dir)?;
            Session::load(&dir)?;
        }
        Err("desk-drive drives the app through Win32 posted input and runs on Windows only".into())
    }
}

fn session_dir(explicit: Option<&std::path::Path>) -> std::path::PathBuf {
    use std::path::{Path, PathBuf};
    explicit
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("DESK_DRIVE_DIR").map(PathBuf::from))
        .unwrap_or_else(|| std::env::temp_dir().join("axiom-desk-drive"))
}

#[cfg(windows)]
mod driver {
    use super::{
        drive::{self, Command, Invocation, Session},
        isolation_support as isolation, png_support, release_support, session_dir, supervisor,
    };
    use std::{
        fs,
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };

    pub fn run(invocation: Invocation) -> Result<String, String> {
        if let Command::InspectPrototype { scope, label, artifact } = &invocation.command {
            let scratch = invocation.session.as_deref().ok_or("prototype capture requires --session <active scratch>")?;
            let switcher = invocation.exe.as_deref().ok_or("prototype capture requires --exe <switcher>")?;
            let receipt = png_support::prototype::launch_variant(scratch, scope, label, artifact, switcher)
                .map_err(|error| error.to_string())?;
            return Ok(serde_json::json!({
                "scratch": receipt.scratch,
                "scope": receipt.scope,
                "label": receipt.label,
                "artifact": receipt.artifact,
                "sha256": receipt.sha256,
            }).to_string() + "\n");
        }
        let dir = session_dir(invocation.session.as_deref());
        if matches!(invocation.command, Command::InspectTargets) {
            return Ok(targets());
        }
        if matches!(invocation.command, Command::HealthRelaunch { .. } | Command::NavigateOpen { .. }) {
            fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
        let _lease = drive::session_lease(&dir)?;
        let explicit = invocation.exe;
        let built = || built_exe(explicit.as_deref());
        match invocation.command {
            Command::HealthRelaunch { args } => {
                let app_args: Vec<&str> = args.iter().map(String::as_str).collect();
                relaunch(&dir, &built()?, &app_args)
            }
            Command::HealthCleanup => cleanup(&dir),
            Command::HealthDoctor => doctor(&dir, &built()?),
            Command::LogsTail(lines) => drive::tail(&Session::load(&dir)?.stderr_log, lines),
            Command::PerfRecord => {
                let session = Session::load(&dir)?;
                supervisor::check(&dir, &session)?;
                let log = fs::read_to_string(&session.perf_log)
                    .map_err(|e| format!("read {}: {e}", session.perf_log.display()))?;
                Ok(drive::perf_summary(&log))
            }
            Command::PerfWaitReady { timeout_secs } => wait_ready(&dir, &built()?, timeout_secs),
            Command::InspectInfo => info(&dir),
            Command::InspectScreenshot(out) => screenshot(&dir, &built()?, out),
            Command::InspectJourney(out) => {
                let built = built()?;
                drive::record_journey(&out, || observe(&dir, &built))
            }
            Command::NavigateOpen { target, state } => navigate(&dir, &built()?, &target, state.as_deref()),
            Command::ActClick { x, y } => act(&dir, &built()?, |hwnd| isolation::input::post_click(hwnd, (x, y)), "click"),
            Command::ActWheel(delta) => act(&dir, &built()?, |hwnd| isolation::input::post_wheel(hwnd, delta), "wheel"),
            Command::ActKey(code) => act(&dir, &built()?, |hwnd| isolation::input::post_key(hwnd, code), "key"),
            Command::ActType(text) => act(&dir, &built()?, |hwnd| isolation::input::post_text(hwnd, &text), "type"),
            Command::Groups | Command::Help | Command::InspectTargets | Command::InspectPrototype { .. } => {
                unreachable!("answered before driving the app")
            }
        }
    }

    fn built_exe(explicit: Option<&Path>) -> Result<PathBuf, String> {
        match explicit.map(Path::to_path_buf).or_else(|| std::env::var_os("DESK_DRIVE_EXE").map(PathBuf::from)) {
            Some(path) if path.is_file() => Ok(path),
            Some(path) => Err(format!("built executable missing: {}", path.display())),
            None => release_support::release_exe("chronos"),
        }
    }

    fn guard(dir: &Path, built: &Path) -> Result<Session, String> {
        let session = Session::load(dir)?;
        supervisor::check(dir, &session)?;
        if !isolation::instance_alive(session.pid, session.start) {
            return Err(format!(
                "instance pid {} is not running; read `desk-drive logs tail`, then `desk-drive health relaunch`",
                session.pid
            ));
        }
        isolation::verify_instance(session.pid, built)?;
        Ok(session)
    }

    fn targets() -> String {
        axiom::desktop::targets::all().iter().map(|target| format!("{}\n", target.id)).collect()
    }

    fn relaunch(dir: &Path, built: &Path, app_args: &[&str]) -> Result<String, String> {
        if let Some(existing) = Session::load_optional(dir)? {
            if isolation::instance_alive(existing.pid, existing.start) {
                return Err(format!(
                    "pid {} is already the managed instance; run `desk-drive health cleanup` first",
                    existing.pid
                ));
            }
            cleanup(dir)?;
        }
        supervisor::start(dir, built, app_args)
    }

    fn cleanup(dir: &Path) -> Result<String, String> {
        let session = Session::load(dir)?;
        drive::verify_run_path(dir, "evidence")?;
        let verdict = supervisor::stop(dir, &session)?;
        let kept = drive::cleanup_session(dir, &|_, _| Ok(()))?;
        verdict?;
        let mut text = String::from("stopped the managed instance; evidence kept:\n");
        for path in kept {
            text.push_str(&format!("  {}\n", path.display()));
        }
        Ok(text)
    }

    fn doctor(dir: &Path, built: &Path) -> Result<String, String> {
        let session = Session::load(dir)?;
        let mut lines = Vec::new();
        let mut failed = false;
        let mut report = |label: &str, result: Result<String, String>| match result {
            Ok(detail) => lines.push(format!("ok: {label}{detail}")),
            Err(error) => {
                failed = true;
                lines.push(format!("FAIL: {label}: {error}"));
            }
        };
        let alive = isolation::instance_alive(session.pid, session.start);
        report(
            "process",
            if alive { Ok(format!(" pid {}", session.pid)) } else { Err(format!("pid {} is not running", session.pid)) },
        );
        if alive {
            report("build identity", isolation::verify_instance(session.pid, built).map(|_| String::new()));
        }
        report("window isolation", supervisor::check(dir, &session).map(|_| format!(" ({})", session.place)));
        let summary = fs::read_to_string(&session.perf_log).map(|log| drive::perf_summary(&log));
        report("perf log", summary.map(|text| format!(" {}", text.replace('\n', "; "))).map_err(|e| e.to_string()));
        let text = lines.join("\n") + "\n";
        if failed {
            Err(text)
        } else {
            Ok(text)
        }
    }

    fn info(dir: &Path) -> Result<String, String> {
        let session = Session::load(dir)?;
        let alive = isolation::instance_alive(session.pid, session.start);
        let image = isolation::image(session.pid);
        let id = |path: &Path| axiom::engine::binary_id(path).unwrap_or_else(|| "unreadable".into());
        Ok(format!(
            "pid: {}\nalive: {alive}\nplace: {}\nrunning image: {}\nrunning binary_id: {}\nsession exe: {}\nsession exe binary_id: {}\nhome: {}\n",
            session.pid,
            session.place,
            image.as_ref().map_or("unreadable".into(), |p| p.display().to_string()),
            image.as_deref().map_or("unreadable".into(), id),
            session.exe.display(),
            id(&session.exe),
            session.home.display()
        ))
    }

    fn wait_ready(dir: &Path, built: &Path, timeout_secs: u64) -> Result<String, String> {
        let session = guard(dir, built)?;
        wait_until_ready(dir, &session, timeout_secs)?;
        Ok("content_ready\n".into())
    }

    fn wait_until_ready(dir: &Path, session: &Session, timeout_secs: u64) -> Result<(), String> {
        let log = session.perf_log.to_str().ok_or("perf log path is not UTF-8")?.to_owned();
        let deadline = Instant::now().checked_add(Duration::from_secs(timeout_secs))
            .ok_or("readiness deadline is outside the supported time range")?;
        png_support::wait_ready_checked(&log, deadline, || {
            supervisor::check(dir, session)?;
            if isolation::instance_alive(session.pid, session.start) {
                Ok(())
            } else {
                Err(format!("application pid {} exited before content_ready", session.pid))
            }
        })
    }

    fn evidence_path(dir: &Path, out: Option<PathBuf>) -> Result<PathBuf, String> {
        if let Some(path) = out {
            return Ok(path);
        }
        let evidence = dir.join("evidence");
        fs::create_dir_all(&evidence).map_err(|e| format!("create {}: {e}", evidence.display()))?;
        let count = fs::read_dir(&evidence).map_err(|e| e.to_string())?.count();
        Ok(evidence.join(format!("shot-{count:03}.png")))
    }

    fn screenshot(dir: &Path, built: &Path, out: Option<PathBuf>) -> Result<String, String> {
        let (width, height, bytes) = observe(dir, built)?;
        let path = evidence_path(dir, out)?;
        fs::write(&path, &bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
        Ok(format!("{} {width}x{height} sha256 {}\n", path.display(), png_support::hash(&bytes)))
    }

    fn observe(dir: &Path, built: &Path) -> Result<(u32, u32, Vec<u8>), String> {
        let session = guard(dir, built)?;
        wait_until_ready(dir, &session, 30)?;
        let image = png_support::capture_pid(session.pid, session.window_role)?;
        let bytes = image.encode()?;
        supervisor::check(dir, &session)?;
        Ok((image.width, image.height, bytes))
    }

    fn navigate(dir: &Path, built: &Path, target: &str, state: Option<&str>) -> Result<String, String> {
        if axiom::desktop::targets::find(target).is_none() {
            return Err(format!("unknown target: {target}; see `desk-drive inspect targets`"));
        }
        if let Some(state) = state {
            if axiom::desktop::targets::CaptureState::from_key(state).is_none() {
                return Err(format!("unknown state: {state}"));
            }
        }
        if Session::load_optional(dir)?.is_some() {
            cleanup(dir)?;
        }
        let mut args = vec!["--target", target];
        if let Some(state) = state {
            args.extend(["--state", state]);
        }
        relaunch(dir, built, &args)
    }

    fn act(
        dir: &Path,
        built: &Path,
        post: impl FnOnce(isolation_support_hwnd::Hwnd) -> Result<(), String>,
        what: &str,
    ) -> Result<String, String> {
        let session = guard(dir, built)?;
        let hwnd = isolation::target_window(session.pid, session.window_role)?;
        post(hwnd)?;
        Ok(format!("posted {what} to pid {}\n", session.pid))
    }

    mod isolation_support_hwnd {
        pub type Hwnd = windows_sys::Win32::Foundation::HWND;
    }
}
