use super::{drive::{self, Session}, isolation_support as isolation, session_watch};
use axiom::desktop::targets::place::WindowRole;
use std::{
    fs, io, os::windows::{io::OwnedHandle, process::CommandExt},
    path::Path, process::Stdio, thread, time::{Duration, Instant},
};

const MONITOR_LEASE: &str = ".desk-drive-monitor.lock";
const STARTED: &str = "monitor.json";
const START_FAILED: &str = "launch-error";
const VIOLATION: &str = "isolation-error";
const DONE: &str = "monitor-done";

pub fn start(dir: &Path, built: &Path, app_args: &[&str]) -> Result<String, String> {
    drop(drive::named_lease(dir, MONITOR_LEASE)?);
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let built = built.canonicalize().map_err(|e| e.to_string())?;
    let launch_dir = drive::fresh_launch_dir(&dir)?;
    let supervisor = std::env::current_exe().map_err(|e| e.to_string())?;
    private_cli_streams().map_err(|error| format!("detach window supervisor streams: {error}"))?;
    let mut worker = axiom::base::proc::cmd(supervisor)
        .arg("--supervise").arg(&dir).arg(launch_dir.path()).arg(&built).args(app_args)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .creation_flags(windows_sys::Win32::System::Threading::DETACHED_PROCESS)
        .spawn().map_err(|error| format!("launch window supervisor: {error}"))?;
    let root = launch_dir.keep();
    let ready = || -> Result<Option<Session>, String> {
        if let Some(error) = session_watch::read_optional(&root.join(START_FAILED))? {
            return Err(error);
        }
        Ok(Session::load_optional(&dir)?.filter(|session| session.perf_log == root.join("perf.jsonl")))
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(session) = ready()? {
            return Ok(format!("launched pid {} placed {}\nsession: {}\n",
                session.pid, session.place, dir.display()));
        }
        if worker.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err(ready().err().unwrap_or_else(|| "window supervisor exited before launch".into()));
        }
        if Instant::now() >= deadline {
            worker.kill().and_then(|_| worker.wait().map(|_| ()))
                .map_err(|error| format!("stop timed-out window supervisor: {error}"))?;
            return Err("window supervisor launch timed out".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn private_cli_streams() -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        let handle = unsafe { GetStdHandle(stream) };
        if !handle.is_null() && handle != INVALID_HANDLE_VALUE &&
            unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<String, String> {
    let [dir, root, built, app_args @ ..] = args else {
        return Err("window supervisor has no launch context".into());
    };
    let (dir, root, built) = (Path::new(dir), Path::new(root), Path::new(built));
    if root.parent() != Some(dir) || !root.file_name().is_some_and(|name| name.to_string_lossy().starts_with("launch-")) {
        return Err("window supervisor has an invalid launch directory".into());
    }
    let result = supervise(dir, root, built, app_args);
    match result {
        Ok(()) => Ok(String::new()),
        Err(error) => Err(session_watch::persist_error(&root.join(START_FAILED), error)),
    }
}

fn supervise(dir: &Path, root: &Path, built: &Path, app_args: &[String]) -> Result<(), String> {
    let _lease = drive::named_lease(dir, MONITOR_LEASE)?;
    if Session::load_optional(dir)?.is_some() {
        return Err("window supervisor refuses to replace an existing session".into());
    }
    for name in ["home", ".desk-drive-pids.jsonl"] {
        drive::verify_run_path(dir, name)?;
    }
    let pids = dir.join(".desk-drive-pids.jsonl");
    isolation::sweep_stale(&pids);
    let home = dir.join("home");
    match fs::remove_dir_all(&home) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("reset session home: {error}")),
    }
    fs::create_dir(&home).map_err(|error| format!("create session home: {error}"))?;
    let perf_log = root.join("perf.jsonl");
    let stderr_log = root.join("stderr.log");
    let stderr = fs::File::create_new(&stderr_log).map_err(|e| format!("create stderr log: {e}"))?;
    let perf_arg = perf_log.to_str().ok_or("perf log path is not UTF-8")?.to_owned();
    let mut args = vec!["--demo"];
    args.extend(app_args.iter().map(String::as_str));
    args.extend(["--perf-log", &perf_arg]);
    let monitor_pid = std::process::id();
    let monitor_start = isolation::creation_time(monitor_pid).ok_or("cannot identify window supervisor")?;
    let job = own_job().map_err(|error| format!("protect supervised application: {error}"))?;
    let result = watch_instance(dir, root, built, &home, &pids, &args, stderr, perf_log, stderr_log, monitor_pid, monitor_start);
    if let Err(error) = &result {
        let _ = axiom::base::atomic_write(&root.join(START_FAILED), error.as_bytes());
    }
    drop(job);
    result
}

fn watch_instance(
    dir: &Path, root: &Path, built: &Path, home: &Path, pids: &Path, args: &[&str],
    stderr: fs::File, perf_log: std::path::PathBuf, stderr_log: std::path::PathBuf,
    monitor_pid: u32, monitor_start: u64,
) -> Result<(), String> {
    let options = axiom::desktop::parse_options(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())?;
    let (mut launched, start, mut watch) = isolation::launch_watched(built, home, args, Stdio::from(stderr), pids)?;
    let monitor = serde_json::json!({ "pid": monitor_pid, "start": monitor_start });
    let session = Session {
        pid: launched.child.id(), start, exe: built.to_owned(), home: home.to_owned(),
        perf_log, stderr_log, place: launched.place.name().into(),
        window_role: WindowRole::for_target(options.target.as_deref()),
    };
    if let Err(error) = axiom::base::atomic_write(&root.join(STARTED), monitor.to_string().as_bytes())
        .map_err(|e| e.to_string()).and_then(|_| session.save(dir))
    {
        drop(launched);
        let _ = watch.finish();
        return Err(error);
    }
    let violation = root.join(VIOLATION);
    let observed = session_watch::observe_until_exit(&violation, || watch.check(), || {
        launched.child.try_wait().map(|status| status.is_some()).map_err(|e| format!("poll application exit: {e}"))
    });
    drop(launched);
    let finished = watch.finish().map_err(|error| session_watch::persist_error(&violation, error));
    let outcome = observed.and(finished);
    let verdict = serde_json::json!({ "error": outcome.err() });
    axiom::base::atomic_write(&root.join(DONE), verdict.to_string().as_bytes()).map_err(|e| format!("persist completed window watch: {e}"))
}

fn own_job() -> io::Result<OwnedHandle> {
    use std::{mem::size_of, os::windows::io::{AsRawHandle, FromRawHandle}, ptr::null};
    use windows_sys::Win32::System::{
        JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE},
        Threading::GetCurrentProcess,
    };
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) == 0
        || AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) == 0
    } {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

fn monitor_identity(root: &Path) -> Result<(u32, u64), String> {
    let text = session_watch::read_optional(&root.join(STARTED))?.ok_or("window supervisor record is missing")?;
    let record: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("read window supervisor: {e}"))?;
    let pid = record["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()).filter(|&pid| pid != 0)
        .ok_or("window supervisor record has no valid pid")?;
    let start = record["start"].as_u64().ok_or("window supervisor record has no start time")?;
    Ok((pid, start))
}

pub fn check(dir: &Path, session: &Session) -> Result<(), String> {
    let root = session.launch_dir(dir)?.ok_or("session has no continuous window supervisor")?;
    if let Some(error) = session_watch::read_optional(&root.join(VIOLATION))? {
        return Err(format!("window isolation: {error}"));
    }
    let (pid, start) = monitor_identity(&root)?;
    if session_watch::read_optional(&root.join(DONE))?.is_some() || !isolation::instance_alive(pid, start) {
        return Err("window supervisor is no longer monitoring the session".into());
    }
    Ok(())
}

pub fn stop(dir: &Path, session: &Session) -> Result<Result<(), String>, String> {
    let Some(root) = session.launch_dir(dir)? else {
        isolation::stop_instance(session.pid, session.start, &session.home)?;
        return Ok(Ok(()));
    };
    isolation::stop_process(session.pid, session.start)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let monitor = monitor_identity(&root);
    loop {
        let still_running = monitor.as_ref().is_ok_and(|&(pid, start)| isolation::instance_alive(pid, start));
        if !still_running {
            break;
        }
        if Instant::now() >= deadline {
            return Err("window supervisor did not finish after application exit".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let Some(text) = session_watch::read_optional(&root.join(DONE))? else {
        isolation::stop_instance(session.pid, session.start, &session.home)?;
        return Ok(Err("window supervisor exited without a final isolation verdict".into()));
    };
    if let Some(error) = session_watch::read_optional(&root.join(VIOLATION))? {
        return Ok(Err(format!("window isolation: {error}")));
    }
    let verdict: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("read final window verdict: {e}"))?;
    let result = match verdict.get("error") {
        Some(serde_json::Value::Null) => Ok(()),
        Some(serde_json::Value::String(error)) => Err(format!("window isolation: {error}")),
        _ => Err("invalid final window isolation verdict".into()),
    };
    Ok(result)
}
