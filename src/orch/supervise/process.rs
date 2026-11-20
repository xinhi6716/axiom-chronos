use super::{io, now_ms, state};
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    process::{self, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Owner {
    pub pid: u32,
    pub process_start: u64,
}

impl Owner {
    pub fn current() -> Res<Self> {
        let pid = process::id();
        Ok(Self { pid, process_start: process_start(pid).ok_or_else(|| Failure::new("process_identity", "cannot read supervisor process start"))? })
    }

    pub fn alive(&self) -> bool {
        process_start(self.pid) == Some(self.process_start)
    }
}

#[cfg(target_os = "linux")]
fn process_start(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    if matches!(fields.next()?, "Z" | "X") { return None; }
    fields.nth(18)?.parse().ok()
}

#[cfg(windows)]
fn process_start(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() { return None; }
        let blank = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut started, mut exited, mut kernel, mut user) = (blank(), blank(), blank(), blank());
        let mut code = 0;
        let ok = GetProcessTimes(handle, &mut started, &mut exited, &mut kernel, &mut user) != 0
            && GetExitCodeProcess(handle, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(handle);
        ok.then(|| (u64::from(started.dwHighDateTime) << 32) | u64::from(started.dwLowDateTime))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn process_start(_pid: u32) -> Option<u64> { None }

#[derive(Deserialize, Serialize)]
struct Record {
    #[serde(flatten)]
    owner: Owner,
    started_ms: u64,
    exe: PathBuf,
    lease_ms: u64,
}

fn record(store: &Path) -> Res<Option<Record>> {
    state::read(&store.join("supervise.json"))
}

pub(super) fn register(store: &Path, owner: &Owner) -> Res<File> {
    let lock = state::lock_file(&store.join("supervise.run.lock"))?;
    match lock.try_lock() {
        Ok(()) => (),
        Err(TryLockError::WouldBlock) => return Err(Failure::new("supervisor_running", "a supervisor already owns this store")),
        Err(TryLockError::Error(e)) => return Err(io(e)),
    }
    state::write(&store.join("supervise.json"), &Record {
        owner: owner.clone(), started_ms: now_ms(), exe: std::env::current_exe().map_err(io)?, lease_ms: super::LEASE_MS,
    })?;
    Ok(lock)
}

pub(super) fn start(store: &Path, repo: &Path) -> Res<u32> {
    let store = fs::canonicalize(store).map_err(io)?;
    let repo = fs::canonicalize(repo).map_err(io)?;
    if let Some(pid) = running(&store)? { return Ok(pid); }
    state::set_stopped(&store, false)?;
    let exe = std::env::current_exe().map_err(io)?;
    let log = fs::OpenOptions::new().create(true).append(true).open(store.join("supervise.log")).map_err(io)?;
    let mut command = base::proc::cmd(exe);
    command.arg("supervise").arg("--store").arg(&store).arg("--repo").arg(repo)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            if libc::setsid() == -1 { return Err(std::io::Error::last_os_error()); }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(io)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(pid) = running(&store)? {
            std::thread::spawn(move || { let _ = child.wait(); });
            return Ok(pid);
        }
        if child.try_wait().map_err(io)?.is_some() {
            if let Some(pid) = running(&store)? { return Ok(pid); }
            return Err(Failure::new("supervisor_start_failed", "supervisor exited before registration; see supervise.log"));
        }
        if Instant::now() >= deadline {
            std::thread::spawn(move || { let _ = child.wait(); });
            return Err(Failure::new("supervisor_start_timeout", "supervisor did not register"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn running(store: &Path) -> Res<Option<u32>> {
    let Some(saved) = record(store)? else { return Ok(None); };
    if !saved.owner.alive() { return Ok(None); }
    let lock = state::lock_file(&store.join("supervise.run.lock"))?;
    match lock.try_lock() {
        Err(TryLockError::WouldBlock) => Ok(Some(saved.owner.pid)),
        Ok(()) => Ok(None),
        Err(TryLockError::Error(e)) => Err(io(e)),
    }
}

pub(super) fn status(store: &Path) -> Res<Value> {
    let mut result = match record(store)? {
        Some(record) => serde_json::to_value(record).map_err(io)?,
        None => json!({"pid": null}),
    };
    let journal = state::load(store)?;
    result["running"] = json!(running(store)?.is_some());
    result["held"] = json!(journal.held);
    result["stopped"] = json!(journal.stopped);
    result["steps"] = json!(journal.entries);
    Ok(result)
}
