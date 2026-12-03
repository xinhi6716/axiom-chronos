use super::{Failure, Res};

pub(crate) trait ManagedChild: Send {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    fn stop(&mut self);
}

pub(crate) struct ManagedLaunch {
    pub(crate) child: Box<dyn ManagedChild>,
    pub(crate) stdin: Box<dyn std::io::Write + Send>,
    pub(crate) stdout: Box<dyn std::io::Read + Send>,
    pub(crate) stderr: Box<dyn std::io::Read + Send>,
    pub(crate) cwd: std::path::PathBuf,
    pub(crate) native_read_scope: bool,
    pub(crate) fixture_log: Option<FixtureLog>,
}

pub(crate) struct FixtureLog {
    pub(crate) path: std::path::PathBuf,
    pub(crate) pid: u32,
}

impl FixtureLog {
    pub(crate) fn record(&self, line: &str) -> bool {
        use std::io::Write;
        let Some(data) = line.strip_prefix("AXIOM_FAKE_TRANSCRIPT ") else { return false };
        let Ok(mut record) = serde_json::from_str::<serde_json::Value>(data) else { return false };
        if let Some(pid) = record.get_mut("pid") {
            *pid = self.pid.into();
        }
        let line = format!("{record}\n");
        let result = (|| -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new().create(true).read(true).append(true).open(&self.path)?;
            file.lock()?;
            file.write_all(line.as_bytes())
        })();
        if let Err(err) = result {
            eprintln!("Could not record fixture transcript: {err}");
        }
        true
    }
}

#[derive(Clone)]
pub(crate) struct ReadScope {
    pub(crate) home: std::path::PathBuf,
    pub(crate) cwd: std::path::PathBuf,
    pub(crate) tree: std::collections::BTreeMap<String, String>,
    pub(crate) files: Vec<std::path::PathBuf>,
}

impl ReadScope {
    pub(crate) fn new(home: &std::path::Path, cwd: &std::path::Path) -> Self {
        Self { home: home.into(), cwd: cwd.into(), tree: Default::default(), files: Vec::new() }
    }
}
use std::{
    cell::Cell,
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
/// The one place a child process is created; applies CREATE_NO_WINDOW when this process has no console.
pub fn cmd(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    if no_window(has_console()) {
        use std::os::windows::process::CommandExt;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
fn has_console() -> bool {
    !unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() }.is_null()
}
#[cfg_attr(not(windows), allow(dead_code))]
fn no_window(has_console: bool) -> bool {
    !has_console
}
pub fn checked_cmd(program: impl AsRef<std::ffi::OsStr>) -> Res<Command> {
    super::locks::child_allowed()?;
    Ok(cmd(program))
}
pub fn command(argv: &[String]) -> Command {
    let mut c = cmd(argv.first().map(String::as_str).unwrap_or(""));
    c.args(argv.iter().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c
}
pub fn spawn_group(command: &mut Command) -> std::io::Result<Child> {
    super::locks::child_allowed().map_err(std::io::Error::other)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    if no_window(has_console()) {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn()
}

#[cfg(unix)]
pub(crate) fn spawn_detached(
    exe: &Path,
    args: &[&std::ffi::OsStr],
    stderr: &Path,
) -> std::io::Result<u32> {
    use std::os::unix::process::CommandExt;
    let mut command = checked_cmd(exe).map_err(std::io::Error::other)?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(stderr)?;
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

#[cfg(windows)]
pub(crate) fn spawn_detached(
    exe: &Path,
    args: &[&std::ffi::OsStr],
    _stderr: &Path,
) -> std::io::Result<u32> {
    use std::{io, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            CreateProcessW, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, PROCESS_INFORMATION,
            STARTUPINFOW,
        },
    };
    super::locks::child_allowed().map_err(io::Error::other)?;
    let application: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut line = Vec::new();
    let slash = u16::from(b'\\');
    let quote = u16::from(b'"');
    for arg in std::iter::once(exe.as_os_str()).chain(args.iter().copied()) {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        line.push(quote);
        let mut trailing = 0;
        for code in arg.encode_wide() {
            if code == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "nul in process argument"));
            }
            if code == quote {
                line.extend(std::iter::repeat_n(slash, trailing + 1));
            }
            line.push(code);
            trailing = if code == slash { trailing + 1 } else { 0 };
        }
        line.extend(std::iter::repeat_n(slash, trailing));
        line.push(quote);
    }
    line.push(0);
    unsafe {
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut child: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            ptr::null(),
            ptr::null(),
            &startup,
            &mut child,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(child.hThread);
        CloseHandle(child.hProcess);
        Ok(child.dwProcessId)
    }
}

pub fn kill_pid_tree(pid: u32) -> Res<()> {
    #[cfg(unix)]
    if unsafe { libc::kill(-(pid as i32), libc::SIGKILL) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(Failure::new(
                "kill_failed",
                format!("pid {pid}: {error} (errno {:?})", error.raw_os_error()),
            ));
        }
    }
    #[cfg(windows)]
    {
        let result = cmd("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .output();
        match result {
            Ok(output) if !output.status.success() && pid_alive(pid) => {
                return Err(taskkill_failure(
                    pid,
                    output.status.code(),
                    &output.stdout,
                    &output.stderr,
                ));
            }
            Err(error) if pid_alive(pid) => {
                return Err(Failure::new(
                    "kill_failed",
                    format!("pid {pid}: taskkill failed to start: {error}"),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}
pub fn wait_pid_exit(pid: u32, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if !pid_alive(pid) {
            return true;
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}
pub fn terminate_tree(child: &mut Child) -> Result<(), Failure> {
    let pid = child.id();
    match child.try_wait() {
        Ok(Some(_)) => return Ok(()),
        Ok(None) => {}
        Err(e) => return Err(Failure::new("kill_failed", format!("pid {pid}: {e}"))),
    }
    #[cfg(unix)]
    {
        if unsafe { libc::kill(-(pid as i32), libc::SIGKILL) } != 0 {
            let error = std::io::Error::last_os_error();
            if matches!(child.try_wait(), Ok(Some(_))) || !pid_alive(pid) {
                return Ok(());
            }
            return Err(Failure::new(
                "kill_failed",
                format!("pid {pid}: {error} (errno {:?})", error.raw_os_error()),
            ));
        }
    }
    #[cfg(windows)]
    {
        let result = cmd("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .output();
        match result {
            Ok(output) if !output.status.success() && pid_alive(pid) => {
                return Err(taskkill_failure(
                    pid,
                    output.status.code(),
                    &output.stdout,
                    &output.stderr,
                ));
            }
            Err(error) if pid_alive(pid) => {
                return Err(Failure::new(
                    "kill_failed",
                    format!("pid {pid}: taskkill failed to start: {error}"),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}
#[cfg(windows)]
fn taskkill_failure(pid: u32, code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> Failure {
    let mut output = stdout.to_vec();
    output.extend_from_slice(stderr);
    Failure::new(
        "kill_failed",
        format!(
            "pid {pid}: taskkill exit code {code:?}: {}",
            String::from_utf8_lossy(&output).trim()
        ),
    )
}
pub fn kill_tree(child: &mut Child) {
    if let Err(error) = terminate_tree(child) {
        eprintln!("axiom: {}", error.message);
    }
    let _ = child.kill();
    reap(child);
}
fn reap(child: &mut Child) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if !matches!(child.try_wait(), Ok(None)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        let r = unsafe { libc::kill(pid as i32, 0) };
        r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE},
            System::Threading::{
                GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return std::io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32);
        }
        let mut code = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok == 0 || code == STILL_ACTIVE as u32
    }
}
pub struct ShellRun {
    pub exit_code: i32,
    pub output: String,
    pub timed_out: bool,
}
pub fn run_shell(cmd: &str, cwd: &Path, timeout: Duration) -> Res<ShellRun> {
    run_shell_env(cmd, cwd, timeout, &[])
}
pub fn scratch_env(dir: &Path) -> std::io::Result<Vec<(String, String)>> {
    let dir = std::path::absolute(dir)?;
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp)?;
    let tmp = tmp.to_string_lossy().into_owned();
    let prefix = std::env::var("PYTEST_ADDOPTS")
        .ok()
        .map(|value| format!("{value} "))
        .unwrap_or_default();
    Ok(vec![
        ("TMP".into(), tmp.clone()),
        ("TEMP".into(), tmp.clone()),
        ("TMPDIR".into(), tmp),
        (
            "PYTEST_ADDOPTS".into(),
            format!("{prefix}--basetemp={}", dir.join("pytest").display()),
        ),
    ])
}
pub fn run_shell_env(
    cmd: &str,
    cwd: &Path,
    timeout: Duration,
    env: &[(String, String)],
) -> Res<ShellRun> {
    super::locks::child_allowed()?;
    #[cfg(unix)]
    let args = vec!["sh".into(), "-c".into(), cmd.into()];
    #[cfg(windows)]
    let args = vec!["cmd".into(), "/D".into(), "/S".into(), "/C".into()];
    let mut shell = command(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        shell.raw_arg(format!("\"{cmd}\""));
    }
    let child = shell
        .current_dir(cwd)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Failure::new("process", e.to_string()))?;
    let run = capture(child, timeout)?;
    let mut bytes = run.stdout;
    bytes.extend(run.stderr);
    let mut output = String::from_utf8_lossy(&bytes).replace('\0', "");
    if run.holders_ended {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(HOLDERS_ENDED_NOTE);
        output.push('\n');
    }
    Ok(ShellRun {
        exit_code: run.exit_code,
        output,
        timed_out: run.timed_out,
    })
}
/// The most of each stream `capture` keeps: its tail, where results and failures are printed.
pub const OUTPUT_CAP: usize = 8 << 20;
pub const HOLDER_GRACE: Duration = Duration::from_secs(10);
pub const HOLDERS_ENDED_NOTE: &str = "axiom: the command exited, but background processes it started still held its output after 10s and were ended";
/// How long the streams may take to close once everything holding them has been killed.
const DRAIN_GRACE: Duration = Duration::from_secs(5);
pub struct Captured {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub holders_ended: bool,
}

/// Reads one stream to its end on its own thread, keeping at most the last `OUTPUT_CAP` bytes.
struct Drain {
    kept: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<Instant>,
    ended: Cell<Option<Instant>>,
}
impl Drain {
    fn start(mut stream: impl Read + Send + 'static) -> Self {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let shared = Arc::clone(&kept);
        std::thread::spawn(move || {
            let mut chunk = vec![0; 64 << 10];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut kept = shared.lock().unwrap_or_else(|e| e.into_inner());
                        kept.extend_from_slice(&chunk[..n]);
                        if kept.len() > 2 * OUTPUT_CAP {
                            let excess = kept.len() - OUTPUT_CAP;
                            kept.drain(..excess);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = tx.send(Instant::now());
        });
        Self {
            kept,
            done,
            ended: Cell::new(None),
        }
    }
    /// True once the stream has ended.
    fn ended_by(&self, deadline: Instant) -> bool {
        let ended = self.ended.get().or_else(|| {
            let wait = deadline.saturating_duration_since(Instant::now());
            match self.done.recv_timeout(wait) {
                Ok(at) => Some(at),
                Err(mpsc::RecvTimeoutError::Disconnected) => Some(Instant::now()),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
            }
        });
        self.ended.set(ended);
        ended.is_some_and(|at| at <= deadline)
    }
    fn take(self) -> Vec<u8> {
        let mut kept = std::mem::take(&mut *self.kept.lock().unwrap_or_else(|e| e.into_inner()));
        if kept.len() > OUTPUT_CAP {
            kept.drain(..kept.len() - OUTPUT_CAP);
        }
        kept
    }
}

/// Everything a child started, including what outlives it: its process group on Unix (`command`
/// makes one), a job object on Windows. A process started in the moment before the child joins
/// its job, or one that leaves its group or job, is out of reach.
struct Group {
    #[cfg(windows)]
    job: Option<Job>,
}
impl Group {
    fn of(_child: &Child) -> Self {
        Self {
            #[cfg(windows)]
            job: Job::holding(_child),
        }
    }
    fn kill(&self, child: &mut Child) {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        #[cfg(windows)]
        if self.job.as_ref().is_some_and(Job::terminate) {
            reap(child);
            return;
        }
        kill_tree(child);
    }
}
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn holding(child: &Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return None;
        }
        let job = Self(handle);
        (unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle()) } != 0).then_some(job)
    }
    fn terminate(&self) -> bool {
        unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1) != 0 }
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Runs `child`, which `command` built with piped stdout and stderr, to its end or `timeout`.
/// The deadline covers the streams too. After the child exits, holders get at most
/// `HOLDER_GRACE` to close them before the group is killed.
pub fn capture(mut child: Child, timeout: Duration) -> Res<Captured> {
    let deadline = Instant::now() + timeout;
    let group = Group::of(&child);
    let out = Drain::start(child.stdout.take().unwrap());
    let err = Drain::start(child.stderr.take().unwrap());
    let exited = loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                let exited_at = Instant::now();
                break (exited_at < deadline).then_some((s.code().unwrap_or(-1), exited_at));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => break None,
            Err(e) => {
                group.kill(&mut child);
                return Err(Failure::new("process", e.to_string()));
            }
        }
    };
    let stream_deadline = exited.map(|(_, at)| at + HOLDER_GRACE).unwrap_or(deadline);
    let finished = exited.is_some()
        && out.ended_by(stream_deadline.min(deadline))
        && err.ended_by(stream_deadline.min(deadline));
    let holders_ended = exited.is_some() && !finished && stream_deadline <= deadline;
    if !finished {
        group.kill(&mut child);
        let grace = Instant::now() + DRAIN_GRACE;
        // Only a holder out of the group's reach can keep a drain thread past this.
        let _ = out.ended_by(grace) && err.ended_by(grace);
    }
    Ok(Captured {
        exit_code: if finished || holders_ended {
            exited.unwrap().0
        } else {
            -1
        },
        stdout: out.take(),
        stderr: err.take(),
        timed_out: !finished && !holders_ended,
        holders_ended,
    })
}

#[cfg(test)]
mod tests {
    use super::{cmd, kill_pid_tree, pid_alive, spawn_group, wait_pid_exit};
    use std::{
        process::{Child, Stdio},
        time::Duration,
    };

    fn sleeping_child() -> Child {
        #[cfg(unix)]
        let mut command = cmd("sh");
        #[cfg(unix)]
        command.args(["-c", "sleep 30"]);
        #[cfg(windows)]
        let mut command = cmd("cmd");
        #[cfg(windows)]
        command.args(["/C", "ping -n 30 127.0.0.1"]);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        spawn_group(&mut command).unwrap()
    }

    fn kill_or_reap(child: &mut Child) {
        if let Err(error) = kill_pid_tree(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("kill_pid_tree failed: {error:?}");
        }
    }

    #[test]
    fn pid_alive_checks_process_ids() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(u32::MAX));
        #[cfg(unix)]
        assert!(!pid_alive(0));
    }

    #[test]
    fn kills_spawned_process_group() {
        let mut child = sleeping_child();
        let pid = child.id();
        assert!(pid_alive(pid));
        kill_or_reap(&mut child);
        // Unix reports an exited child as alive until it has been reaped.
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        assert!(wait_pid_exit(pid, Duration::from_secs(10)));
        reaper.join().unwrap();
    }

    #[test]
    fn wait_times_out_for_running_process() {
        let mut child = sleeping_child();
        let pid = child.id();
        assert!(pid_alive(pid));
        let exited = wait_pid_exit(pid, Duration::from_millis(300));
        kill_or_reap(&mut child);
        child.wait().unwrap();
        assert!(!exited);
    }

    #[test]
    fn killing_reaped_pid_succeeds() {
        let mut child = sleeping_child();
        let pid = child.id();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(kill_pid_tree(pid).is_ok());
    }

    #[test]
    fn window_is_hidden_only_without_a_console() {
        assert!(super::no_window(false));
        assert!(!super::no_window(true));
    }
    #[test]
    fn no_bare_command_new_outside_the_helper() {
        fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, bad);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("base/proc.rs") {
                    if std::fs::read_to_string(&p)
                        .unwrap()
                        .contains("Command::new(")
                    {
                        bad.push(p.display().to_string());
                    }
                }
            }
        }
        let mut bad = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut bad,
        );
        assert!(
            bad.is_empty(),
            "use base::proc::cmd instead of Command::new in: {bad:?}"
        );
    }
    #[cfg(windows)]
    #[test]
    fn taskkill_failure_includes_details() {
        let error = super::taskkill_failure(123, Some(7), b"stdout", b"stderr");
        assert_eq!(error.kind, "kill_failed");
        for detail in ["123", "7", "stdout", "stderr"] {
            assert!(error.message.contains(detail), "{}", error.message);
        }
    }
}
