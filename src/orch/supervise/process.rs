use super::{io, now_ms, state};
use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    process,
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
        Ok(Self {
            pid,
            process_start: process_start(pid).ok_or_else(|| {
                Failure::new("process_identity", "cannot read supervisor process start")
            })?,
        })
    }

    pub fn alive(&self) -> bool {
        process_start(self.pid) == Some(self.process_start)
    }
}

#[cfg(target_os = "linux")]
fn process_start(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

#[cfg(windows)]
fn process_start(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, STILL_ACTIVE},
        System::Threading::{
            GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let blank = || FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut started, mut exited, mut kernel, mut user) = (blank(), blank(), blank(), blank());
        let mut code = 0;
        let ok = GetProcessTimes(handle, &mut started, &mut exited, &mut kernel, &mut user) != 0
            && GetExitCodeProcess(handle, &mut code) != 0
            && code == STILL_ACTIVE as u32;
        CloseHandle(handle);
        ok.then(|| (u64::from(started.dwHighDateTime) << 32) | u64::from(started.dwLowDateTime))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn process_start(_pid: u32) -> Option<u64> {
    None
}

#[derive(Deserialize, Serialize)]
struct Record {
    #[serde(flatten)]
    owner: Owner,
    started_ms: u64,
    exe: PathBuf,
    lease_ms: u64,
    #[serde(default = "was_running")]
    active: bool,
}

fn was_running() -> bool {
    true
}

pub(super) struct Registration {
    _lock: File,
    path: PathBuf,
    record: Record,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.record.active = false;
        let _ = state::write(&self.path, &self.record);
        let _ = self._lock.unlock();
    }
}

fn record(store: &Path) -> Res<Option<Record>> {
    state::read(&store.join("supervise.json"))
}

pub(super) fn register(store: &Path, owner: &Owner) -> Res<Registration> {
    let lock = state::lock_file(&store.join("supervise.run.lock"))?;
    match lock.try_lock() {
        Ok(()) => (),
        Err(TryLockError::WouldBlock) => {
            return Err(Failure::new(
                "supervisor_running",
                "a supervisor already owns this store",
            ))
        }
        Err(TryLockError::Error(e)) => return Err(io(e)),
    }
    let record = Record {
        owner: owner.clone(),
        started_ms: now_ms(store)?,
        exe: std::env::current_exe().map_err(io)?,
        lease_ms: super::LEASE_MS,
        active: true,
    };
    let path = store.join("supervise.json");
    state::write(&path, &record)?;
    Ok(Registration {
        _lock: lock,
        path,
        record,
    })
}

pub(super) fn start(store: &Path, repo: &Path) -> Res<u32> {
    let store = fs::canonicalize(store).map_err(io)?;
    let repo = fs::canonicalize(repo).map_err(io)?;
    if let Some(pid) = running(&store)? {
        return Ok(pid);
    }
    state::set_stopped(&store, false)?;
    let exe = std::env::current_exe().map_err(io)?;
    let child = detached(&exe, &store, &repo).map_err(io)?;
    let identity = process_start(child);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(pid) = running(&store)? {
            return Ok(pid);
        }
        if identity.is_none() || process_start(child) != identity {
            if let Some(pid) = running(&store)? {
                return Ok(pid);
            }
            return Err(Failure::new(
                "supervisor_start_failed",
                "supervisor exited before registration",
            ));
        }
        if Instant::now() >= deadline {
            return Err(Failure::new(
                "supervisor_start_timeout",
                "supervisor did not register",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn detached(exe: &Path, store: &Path, repo: &Path) -> std::io::Result<u32> {
    use std::{os::unix::process::CommandExt, process::Stdio};
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(store.join("supervise.log"))?;
    let mut cmd = crate::base::proc::cmd(exe);
    cmd.arg("supervise")
        .arg("--store")
        .arg(store)
        .arg("--repo")
        .arg(repo)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

#[cfg(windows)]
fn detached(exe: &Path, store: &Path, repo: &Path) -> std::io::Result<u32> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            CreateProcessW, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, PROCESS_INFORMATION,
            STARTUPINFOW,
        },
    };
    let application: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut line = Vec::new();
    for arg in [
        exe.as_os_str(),
        OsStr::new("supervise"),
        OsStr::new("--store"),
        store.as_os_str(),
        OsStr::new("--repo"),
        repo.as_os_str(),
    ] {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        line.push(u16::from(b'"'));
        let start = line.len();
        line.extend(arg.encode_wide());
        let trailing = line[start..]
            .iter()
            .rev()
            .take_while(|c| **c == u16::from(b'\\'))
            .count();
        line.extend(std::iter::repeat_n(u16::from(b'\\'), trailing));
        line.push(u16::from(b'"'));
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
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(child.hThread);
        CloseHandle(child.hProcess);
        Ok(child.dwProcessId)
    }
}

fn running(store: &Path) -> Res<Option<u32>> {
    let Some(saved) = record(store)? else {
        return Ok(None);
    };
    Ok((saved.active && saved.owner.alive()).then_some(saved.owner.pid))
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
