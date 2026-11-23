use super::stats::now_unix_secs;
use crate::base::proc::{cmd, kill_pid_tree};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

static CALL_LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn python_exe() -> String {
    if let Ok(path) = std::env::var("AXIOM_TEST_PYTHON") {
        if !path.trim().is_empty() {
            return path;
        }
    }
    let candidates: &[&str] = if cfg!(windows) {
        &["python", "python3"]
    } else {
        &["python3", "python"]
    };
    for candidate in candidates {
        if cmd(candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return (*candidate).to_owned();
        }
    }
    candidates[0].to_owned()
}

pub fn resolve_command(path: &Path) -> Vec<String> {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    });
    let text = strip_verbatim_prefix(&resolved);
    if resolved
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
    {
        vec![python_exe(), text]
    } else {
        vec![text]
    }
}

pub fn strip_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        return stripped.to_owned();
    }
    raw.into_owned()
}

pub fn fake_model_command(repo_root: Option<&Path>, home: &Path) -> Result<String, String> {
    let fake = repo_root
        .map(|root| root.join("tests/fakes/fake_codex.py"))
        .ok_or_else(|| "fake model CLI requires a benchmark checkout".to_owned())?;
    let fake =
        fs::canonicalize(&fake).map_err(|e| format!("fake model CLI {}: {e}", fake.display()))?;
    if !fake.is_file() {
        return Err(format!("fake model CLI is not a file: {}", fake.display()));
    }
    let python = python_exe();
    let fake_path = strip_verbatim_prefix(&fake);
    let config = json!([python, "-I", fake_path, "--fake-version=codex-cli 0.159.3"]).to_string();
    cmd(&python)
        .args(["-IB", &fake_path, "--version"])
        .current_dir(home)
        .env_clear()
        .envs(isolated_env(home, &home.join("store"), &config))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("start fake model CLI {}: {e}", fake.display()))
        .and_then(|output| {
            if output.status.success() && output.stdout.starts_with(b"codex-cli") {
                Ok(())
            } else {
                Err(format!(
                    "fake model CLI failed its version check: {}",
                    fake.display()
                ))
            }
        })?;
    Ok(config)
}

pub fn isolated_env(
    home: &Path,
    store: &Path,
    fake_model_command: &str,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in std::env::vars() {
        let upper = k.to_ascii_uppercase();
        if upper.starts_with("AXIOM_")
            || upper.starts_with("CLAUDE_")
            || upper.starts_with("FAKE_")
            || upper.starts_with("GIT_")
            || upper == "ORCH_STORE"
            || upper == "CODEX_HOME"
            || upper == "HOME"
            || upper == "USERPROFILE"
        {
            continue;
        }
        env.insert(k, v);
    }
    let home_str = strip_verbatim_prefix(home);
    for key in [
        "AXIOM_HOME",
        "AXIOM_DATA_HOME",
        "HOME",
        "USERPROFILE",
        "CODEX_HOME",
    ] {
        env.insert(key.into(), home_str.clone());
    }
    env.insert("ORCH_STORE".into(), strip_verbatim_prefix(store));
    for key in ["AXIOM_CODEX_CMD", "AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD"] {
        env.insert(key.into(), fake_model_command.into());
    }
    env
}

#[cfg(windows)]
struct DeadlineJob(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl DeadlineJob {
    fn spawn(command: &mut Command) -> std::io::Result<(Child, Self)> {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        use windows_sys::Win32::System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
                SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            },
            Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED},
        };
        #[link(name = "ntdll")]
        extern "system" {
            fn NtResumeProcess(process: windows_sys::Win32::Foundation::HANDLE) -> i32;
        }
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        let process = child.as_raw_handle();
        let result = if unsafe { AssignProcessToJobObject(job.0, process) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            let status = unsafe { NtResumeProcess(process) };
            if status < 0 {
                Err(std::io::Error::other(format!(
                    "NtResumeProcess: {status:#x}"
                )))
            } else {
                Ok(())
            }
        };
        if let Err(error) = result {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, job))
    }

    fn terminate(&self) -> std::io::Result<()> {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        if unsafe { TerminateJobObject(self.0, 1) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for DeadlineJob {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
struct DeadlineJob;

fn spawn_call(
    command: &mut Command,
    deadline: Option<Instant>,
) -> std::io::Result<(Child, Option<DeadlineJob>)> {
    #[cfg(windows)]
    if deadline.is_some() {
        return DeadlineJob::spawn(command).map(|(child, job)| (child, Some(job)));
    }
    #[cfg(not(windows))]
    let _ = deadline;
    command.spawn().map(|child| (child, None))
}

fn terminate_call(child: &mut Child, job: Option<&DeadlineJob>) -> Result<(), String> {
    #[cfg(windows)]
    if let Some(job) = job {
        return job.terminate().map_err(|e| e.to_string());
    }
    #[cfg(not(windows))]
    let _ = job;
    kill_pid_tree(child.id()).map_err(|e| e.to_string())
}

pub struct CallRow {
    pub elapsed_ms: f64,
    pub status: String,
    pub exit_code: i32,
    pub stdout: String,
}

pub fn execute(
    argv: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    calls_log: &Path,
    errors: &Mutex<Vec<Value>>,
    label: &str,
    input_text: Option<&str>,
    deadline: Option<Instant>,
) -> CallRow {
    let started_at = now_unix_secs();
    let started = Instant::now();
    let mut pid: Option<u32> = None;
    let mut code: i32 = -1;
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut status = "error".to_owned();

    if argv.is_empty() {
        stderr = "empty command".into();
    } else if deadline.is_some_and(|dl| Instant::now() >= dl) {
        status = "timeout".into();
        stderr = "repeat deadline expired before command start".into();
    } else {
        let mut command = cmd(&argv[0]);
        command
            .args(&argv[1..])
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter())
            .stdin(if input_text.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        match spawn_call(&mut command, deadline) {
            Ok((mut child, job)) => {
                pid = Some(child.id());
                let out_pipe = child.stdout.take();
                let err_pipe = child.stderr.take();
                let in_pipe = child.stdin.take();
                let input_owned = input_text.map(str::to_owned);

                let out_handle = std::thread::Builder::new().spawn(move || {
                    let mut buf = Vec::new();
                    let result = out_pipe.map(|mut r| r.read_to_end(&mut buf)).transpose();
                    (String::from_utf8_lossy(&buf).into_owned(), result)
                });
                let err_handle = std::thread::Builder::new().spawn(move || {
                    let mut buf = Vec::new();
                    let result = err_pipe.map(|mut r| r.read_to_end(&mut buf)).transpose();
                    (String::from_utf8_lossy(&buf).into_owned(), result)
                });
                let in_handle = std::thread::Builder::new().spawn(move || {
                    in_pipe
                        .zip(input_owned)
                        .map(|(mut w, text)| w.write_all(text.as_bytes()).and_then(|()| w.flush()))
                        .transpose()
                });

                let pipes_finished =
                    || pipe_done(&out_handle) && pipe_done(&err_handle) && pipe_done(&in_handle);
                let spawn_error = out_handle
                    .as_ref()
                    .err()
                    .or_else(|| err_handle.as_ref().err())
                    .or_else(|| in_handle.as_ref().err());
                if let Some(e) = spawn_error {
                    stderr = format!("start pipe handler: {e}");
                } else if let Some(dl) = deadline {
                    loop {
                        let now = Instant::now();
                        if now >= dl {
                            status = "timeout".into();
                            break;
                        }
                        match child.try_wait() {
                            Ok(Some(exit)) if pipes_finished() => {
                                code = exit.code().unwrap_or(-1);
                                break;
                            }
                            Ok(_) => {
                                let rem = dl.saturating_duration_since(now);
                                std::thread::sleep(rem.min(Duration::from_millis(5)));
                            }
                            Err(e) => {
                                stderr = format!("wait failed: {e}");
                                break;
                            }
                        }
                    }
                } else {
                    match child.wait() {
                        Ok(exit) => code = exit.code().unwrap_or(-1),
                        Err(e) => stderr = format!("wait failed: {e}"),
                    }
                }

                let terminating = status == "timeout" || !stderr.is_empty();
                if terminating {
                    if let Err(e) = terminate_call(&mut child, job.as_ref()) {
                        stderr.push_str(&format!("terminate process tree: {e}"));
                        let _ = child.kill();
                    }
                    drop(job);
                    if let Err(e) = child.wait() {
                        stderr.push_str(&format!("reap process: {e}"));
                    }
                    let cleanup_started = Instant::now();
                    while !pipes_finished() && cleanup_started.elapsed() < Duration::from_secs(5) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                let (captured_out, out_result) =
                    join_pipe(out_handle, terminating).unwrap_or_else(|e| (String::new(), Err(e)));
                let (captured_err, err_result) =
                    join_pipe(err_handle, terminating).unwrap_or_else(|e| (String::new(), Err(e)));
                let in_result = join_pipe(in_handle, terminating).and_then(|result| result);
                stdout = captured_out;
                for (stream, result) in [
                    ("stdout", out_result.map(|_| ())),
                    ("stderr", err_result.map(|_| ())),
                    ("stdin", in_result.map(|_| ())),
                ] {
                    if let Err(e) = result {
                        if status != "timeout" || stream != "stdin" {
                            code = -1;
                            stderr.push_str(&format!("{stream}: {e}\n"));
                        }
                    }
                }
                if stderr.is_empty() {
                    stderr = captured_err;
                } else if !captured_err.is_empty() {
                    stderr.push('\n');
                    stderr.push_str(&captured_err);
                }
            }
            Err(e) => {
                stderr = e.to_string();
            }
        }
    }

    if code == 0 && status != "timeout" {
        status = "completed".into();
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let row = json!({
        "command": label,
        "argv": argv,
        "started_at": started_at,
        "elapsed_ms": elapsed_ms,
        "pid": pid,
        "status": status,
        "exit_code": code,
        "stdout": stdout,
        "stderr": stderr,
    });
    let logged = (|| -> std::io::Result<()> {
        let _guard = CALL_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = calls_log.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(calls_log)?;
        writeln!(file, "{row}")
    })();
    if let Err(e) = logged {
        errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(json!({
                "command": label,
                "error": format!("write {}: {e}", calls_log.display()),
            }));
    }
    if code != 0 || status == "timeout" {
        errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(row.clone());
    }
    CallRow {
        elapsed_ms,
        status,
        exit_code: code,
        stdout,
    }
}

fn pipe_done<T>(handle: &std::io::Result<std::thread::JoinHandle<T>>) -> bool {
    handle
        .as_ref()
        .map_or(true, std::thread::JoinHandle::is_finished)
}

fn join_pipe<T>(
    handle: std::io::Result<std::thread::JoinHandle<T>>,
    terminating: bool,
) -> std::io::Result<T> {
    let handle = handle?;
    if terminating && !handle.is_finished() {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::IO::CancelSynchronousIo;
            unsafe { CancelSynchronousIo(handle.as_raw_handle()) };
        }
        return Err(std::io::Error::other(
            "pipe remained open after process tree cleanup",
        ));
    }
    handle
        .join()
        .map_err(|_| std::io::Error::other("pipe handler panicked"))
}

pub fn default_repo_root() -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            if ancestor.join("tools/bench/limits.json").is_file() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            if ancestor.join("tools/bench/limits.json").is_file() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    None
}
