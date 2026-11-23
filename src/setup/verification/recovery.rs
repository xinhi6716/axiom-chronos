use super::{base, failure, proc, remove_file, Failure, Res, StepStatus};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io,
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

#[derive(Deserialize, Serialize)]
pub(super) struct Interrupted {
    pub repo: PathBuf,
    pub dir: PathBuf,
    pub feature: String,
    pub cleanup: Vec<String>,
    #[serde(default)]
    pub cleanup_failed: bool,
    driver: Option<DriverProcess>,
}

impl Interrupted {
    fn path(store: &Path) -> PathBuf {
        store.join("setup/.verify-harness-replay")
    }

    pub(super) fn read(store: &Path) -> Res<Option<Self>> {
        match fs::read(Self::path(store)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(failure),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(failure(err)),
        }
    }

    fn write(&self, store: &Path) -> Res<()> {
        let bytes = serde_json::to_vec(self).map_err(failure)?;
        base::atomic_write(&Self::path(store), &bytes).map_err(failure)
    }

    pub(super) fn begin(
        store: &Path,
        repo: &Path,
        dir: &Path,
        feature: &str,
        cleanup: &[String],
    ) -> Res<()> {
        Self {
            repo: repo.into(),
            dir: dir.into(),
            feature: feature.into(),
            cleanup: cleanup.into(),
            cleanup_failed: false,
            driver: None,
        }
        .write(store)
    }

    pub(super) fn record_driver(&mut self, store: &Path, child: &Child) -> Res<()> {
        self.driver = Some(DriverProcess {
            pid: child.id(),
            started: process_start(child)?,
        });
        self.write(store)
    }

    pub(super) fn mark_cleanup_failed(store: &Path) -> Res<()> {
        let mut replay = Self::read(store)?
            .ok_or_else(|| Failure::new("setup_state", "verification recovery record is missing"))?;
        replay.cleanup_failed = true;
        replay.write(store)
    }

    pub(super) fn retry_cleanup(&mut self, store: &Path, argv: Vec<String>) -> Res<()> {
        self.cleanup = argv;
        self.cleanup_failed = false;
        self.write(store)
    }

    pub(super) fn started(&self) -> bool {
        self.driver.is_some()
    }

    pub(super) fn stop(&self) -> Res<()> {
        self.driver.as_ref().map_or(Ok(()), DriverProcess::stop)
    }

    pub(super) fn clear(store: &Path) -> Res<()> {
        remove_file(&Self::path(store))
    }
}

pub(super) fn check_unrecorded_pid(
    state: Option<&StepStatus>,
    replay: Option<&Interrupted>,
) -> Res<()> {
    if let Some(pid) = state.and_then(|state| state.pid) {
        let recorded = replay
            .and_then(|run| run.driver.as_ref())
            .map(|driver| driver.pid);
        if recorded != Some(pid) && proc::pid_alive(pid) {
            return Err(Failure::new(
                "setup_state",
                format!("verification driver {pid} has no recorded process identity"),
            ));
        }
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
struct DriverProcess {
    pid: u32,
    started: Option<String>,
}

impl DriverProcess {
    fn stop_matching(&self, started: Option<String>) -> Res<()> {
        if started.is_none() || !proc::pid_alive(self.pid) {
            return Ok(());
        }
        if self.started.is_none() {
            return Err(Failure::new(
                "setup_state",
                format!("verification driver {} has no recorded process start", self.pid),
            ));
        }
        if started != self.started {
            return Ok(());
        }
        proc::kill_pid_tree(self.pid)?;
        if !proc::wait_pid_exit(self.pid, Duration::from_secs(10)) {
            return Err(Failure::new(
                "kill_failed",
                format!("pid {} did not exit", self.pid),
            ));
        }
        Ok(())
    }

    #[cfg(windows)]
    fn stop(&self) -> Res<()> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{
            Foundation::ERROR_INVALID_PARAMETER,
            System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.pid) };
        if handle.is_null() {
            let err = io::Error::last_os_error();
            return if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                Ok(())
            } else {
                Err(failure(err))
            };
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        self.stop_matching(Some(creation_time(handle.as_raw_handle())?))
    }

    #[cfg(target_os = "linux")]
    fn stop(&self) -> Res<()> {
        let started = linux_process(self.pid)?
            .filter(|(state, _)| state != "Z")
            .map(|(_, started)| started);
        self.stop_matching(started)
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn stop(&self) -> Res<()> {
        if proc::pid_alive(self.pid) {
            return Err(Failure::new("setup_state", "cannot identify verification driver"));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn creation_time(handle: std::os::windows::io::RawHandle) -> Res<String> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created, exit, kernel, user] = &mut times;
    if unsafe { GetProcessTimes(handle, created, exit, kernel, user) } == 0 {
        return Err(failure(io::Error::last_os_error()));
    }
    Ok(((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)).to_string())
}

#[cfg(windows)]
fn process_start(child: &Child) -> Res<Option<String>> {
    use std::os::windows::io::AsRawHandle;
    creation_time(child.as_raw_handle()).map(Some)
}

#[cfg(target_os = "linux")]
fn linux_process(pid: u32) -> Res<Option<(String, String)>> {
    let stat = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(failure(err)),
    };
    let malformed = || failure("invalid process identity");
    let (_, fields) = stat.rsplit_once(')').ok_or_else(malformed)?;
    let mut fields = fields.split_ascii_whitespace();
    let state = fields.next().ok_or_else(malformed)?;
    let started = fields.nth(18).ok_or_else(malformed)?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(failure)?;
    Ok(Some((state.into(), format!("{}:{started}", boot.trim()))))
}

#[cfg(target_os = "linux")]
fn process_start(child: &Child) -> Res<Option<String>> {
    let (_, started) = linux_process(child.id())?
        .ok_or_else(|| failure("verification driver disappeared before recording its identity"))?;
    Ok(Some(started))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_start(_: &Child) -> Res<Option<String>> {
    Ok(None)
}
