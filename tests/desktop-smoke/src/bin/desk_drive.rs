#![allow(dead_code, unused_imports)]
#[path = "../../tests/isolation_support/keys.rs"]
mod keys;
#[path = "../../tests/isolation_support/drive.rs"]
mod drive;
#[cfg(windows)]
#[path = "../../tests/isolation_support/mod.rs"]
mod isolation_support;
#[cfg(windows)]
#[path = "../../tests/release_support/mod.rs"]
mod release_support;
#[cfg(windows)]
#[path = "../../tests/png_support/mod.rs"]
mod png_support;

use drive::{Command, Invocation};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.split_first() {
        Some((flag, rest)) if flag == "--verify-context" => verify(rest),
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
    match &mut invocation.command {
        Command::InspectScreenshot(Some(path)) if path.as_path() == std::path::Path::new("@artifact") => {
            *path = root.join("chronos.png");
        }
        Command::HealthRelaunch { args } if args.is_empty() => {
            *args = vec!["--target".into(), feature];
        }
        Command::HealthRelaunch { .. } | Command::InspectScreenshot(_) | Command::InspectPrototype { .. } => {
            return Err("verification launch and screenshot paths are fixed by the run context".into());
        }
        _ => {}
    }
    let mut output = execute(invocation)?;
    if wait {
        output.push_str(&execute(Invocation {
            session: Some(session),
            exe: None,
            command: Command::PerfWaitReady { timeout_secs: 30 },
        })?);
    }
    Ok(output)
}

fn execute(invocation: Invocation) -> Result<String, String> {
    match invocation.command {
        Command::Groups => Ok(drive::groups_text()),
        Command::Help => Ok(drive::usage_text()),
        _ => driver::run(invocation),
    }
}

#[cfg(not(windows))]
mod driver {
    use super::Invocation;

    pub fn run(_: Invocation) -> Result<String, String> {
        Err("desk-drive drives the app through Win32 posted input and runs on Windows only".into())
    }
}

#[cfg(windows)]
mod driver {
    use super::{
        drive::{self, Command, Invocation, Session},
        isolation_support as isolation, png_support, release_support,
    };
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Stdio,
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
                let log = fs::read_to_string(&session.perf_log)
                    .map_err(|e| format!("read {}: {e}", session.perf_log.display()))?;
                Ok(drive::perf_summary(&log))
            }
            Command::PerfWaitReady { timeout_secs } => wait_ready(&dir, &built()?, timeout_secs),
            Command::InspectInfo => info(&dir),
            Command::InspectScreenshot(out) => screenshot(&dir, &built()?, out),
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

    fn session_dir(explicit: Option<&Path>) -> PathBuf {
        explicit
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os("DESK_DRIVE_DIR").map(PathBuf::from))
            .unwrap_or_else(|| std::env::temp_dir().join("axiom-desk-drive"))
    }

    fn built_exe(explicit: Option<&Path>) -> Result<PathBuf, String> {
        match explicit.map(Path::to_path_buf).or_else(|| std::env::var_os("DESK_DRIVE_EXE").map(PathBuf::from)) {
            Some(path) if path.is_file() => Ok(path),
            Some(path) => Err(format!("built executable missing: {}", path.display())),
            None => release_support::release_exe("chronos"),
        }
    }

    fn place_of(session: &Session) -> Result<isolation::Place, String> {
        match session.place.as_str() {
            "secondary" => Ok(isolation::Place::Secondary),
            "offscreen" => Ok(isolation::Place::Offscreen),
            other => Err(format!("session.json has an unknown place: {other}")),
        }
    }

    fn isolation_violations(session: &Session) -> Result<(), String> {
        let mut watch = isolation::WindowWatch::start(session.pid, place_of(session)?);
        std::thread::sleep(Duration::from_millis(80));
        watch.finish()
    }

    fn guard(dir: &Path, built: &Path) -> Result<Session, String> {
        let session = Session::load(dir)?;
        if !isolation::instance_alive(session.pid, session.start) {
            return Err(format!(
                "instance pid {} is not running; read `desk-drive logs tail`, then `desk-drive health relaunch`",
                session.pid
            ));
        }
        isolation::verify_instance(session.pid, built)?;
        isolation_violations(&session)?;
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
            drive::cleanup_session(dir, &|_, _| Ok(()))?;
        }
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        for name in ["home", "perf.jsonl", "stderr.log", ".desk-drive-pids.jsonl"] {
            drive::verify_run_path(dir, name)?;
        }
        let pids = dir.join(".desk-drive-pids.jsonl");
        isolation::sweep_stale(&pids);
        let home = dir.join("home");
        let perf_log = dir.join("perf.jsonl");
        let stderr_log = dir.join("stderr.log");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).map_err(|e| format!("create {}: {e}", home.display()))?;
        let _ = fs::remove_file(&perf_log);
        let stderr = fs::File::create(&stderr_log).map_err(|e| format!("create {}: {e}", stderr_log.display()))?;
        let perf_arg = perf_log.to_str().ok_or("perf log path is not UTF-8")?;
        let mut args = vec!["--demo", "--perf-log", perf_arg];
        args.extend_from_slice(app_args);
        let (pid, place) = isolation::launch_detached(built, &home, &args, Stdio::from(stderr), &pids, |pid, start, place| {
            Session { pid, start, exe: built.to_owned(), home: home.clone(), perf_log: perf_log.clone(), stderr_log: stderr_log.clone(), place: place.name().into() }.save(dir)
        })?;
        let place = place.name();
        Ok(format!("launched pid {pid} placed {place}\nsession: {}\n", dir.display()))
    }

    fn cleanup(dir: &Path) -> Result<String, String> {
        let session = Session::load(dir)?;
        let home = session.home.clone();
        let kept = drive::cleanup_session(dir, &|pid, start| isolation::stop_instance(pid, start, &home))?;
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
            report("window isolation", isolation_violations(&session).map(|_| format!(" ({})", session.place)));
        }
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
        let mut watch = isolation::WindowWatch::start(session.pid, place_of(&session)?);
        wait_until_ready(&session, &watch, timeout_secs)?;
        watch.finish()?;
        Ok("content_ready\n".into())
    }

    fn wait_until_ready(session: &Session, watch: &isolation::WindowWatch, timeout_secs: u64) -> Result<(), String> {
        let log = session.perf_log.to_str().ok_or("perf log path is not UTF-8")?.to_owned();
        let deadline = Instant::now().checked_add(Duration::from_secs(timeout_secs))
            .ok_or("readiness deadline is outside the supported time range")?;
        png_support::wait_ready_checked(&log, deadline, || {
            watch.check()?;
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
        let session = guard(dir, built)?;
        let mut watch = isolation::WindowWatch::start(session.pid, place_of(&session)?);
        wait_until_ready(&session, &watch, 30)?;
        let path = evidence_path(dir, out)?;
        let image = png_support::capture_pid(session.pid)?;
        let bytes = image.encode()?;
        watch.finish()?;
        fs::write(&path, &bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
        Ok(format!("{} {}x{} sha256 {}\n", path.display(), image.width, image.height, png_support::hash(&bytes)))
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
        let hwnd = isolation::main_window(session.pid)?;
        post(hwnd)?;
        Ok(format!("posted {what} to pid {}\n", session.pid))
    }

    mod isolation_support_hwnd {
        pub type Hwnd = windows_sys::Win32::Foundation::HWND;
    }
}
