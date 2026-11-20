use crate::{
    base::{events, Failure, Res},
    orch::watch::FALLBACK_MS,
};
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default)]
struct Options {
    store: Option<PathBuf>,
    follow: bool,
    since: Option<u64>,
}

fn parse(args: &[String]) -> Res<Options> {
    let mut opts = Options::default();
    let mut plain = false;
    let mut words = args.iter().map(String::as_str);
    let invalid = |message: String| Failure::new("invalid_argument", message);
    while let Some(flag) = words.next() {
        match flag {
            "--plain" if !plain => plain = true,
            "--follow" if !opts.follow => opts.follow = true,
            "--store" if opts.store.is_none() => {
                let value = words
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| invalid("--store requires a path".into()))?;
                opts.store = Some(PathBuf::from(value));
            }
            "--since" if opts.since.is_none() => {
                opts.since = Some(
                    words
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| invalid("--since requires an event sequence".into()))?,
                );
            }
            _ => {
                return Err(invalid(format!(
                    "unknown or repeated status option: {flag}"
                )))
            }
        }
    }
    if opts.store.is_none() {
        opts.store = std::env::var_os("ORCH_STORE")
            .filter(|s| !s.is_empty())
            .map(Into::into);
    }
    Ok(opts)
}

fn read_status(path: &Path) -> Res<Value> {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v["version"] == 1 && v["summary"].is_string())
        .ok_or_else(|| Failure::new("status_unavailable", "status not available"))
}

pub fn command(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("watch-pr") {
        return crate::orch::watch::pr::run_cli(&args[1..]);
    }
    if args == ["--help"] {
        println!("Usage: axiom status [--plain] [--follow] [--since <seq>] [--store <path>]");
        println!("       axiom status watch-pr [options]  (see watch-pr --help)");
        return 0;
    }
    let result = parse(args).and_then(run);
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            if e.kind == "invalid_argument" {
                2
            } else {
                1
            }
        }
    }
}

fn run(opts: Options) -> Res<()> {
    let store = opts
        .store
        .ok_or_else(|| Failure::new("invalid_argument", "--store or ORCH_STORE is required"))?;
    let path = store.join("status.json");
    let mut watcher = opts.follow.then(|| FileWake::new(&store)).flatten();
    let mut previous = None;
    let mut cursor = opts.since;
    loop {
        match read_status(&path) {
            Ok(mut current) => {
                let seq = current["seq"].as_u64().unwrap_or_default();
                if let Some(object) = current.as_object_mut() {
                    for key in [
                        "generated_ms",
                        "seq",
                        "latest_activity_at",
                        "latest_receipt_ms",
                    ] {
                        object.remove(key);
                    }
                }
                let advanced = cursor.is_some_and(|since| seq > since);
                if advanced || previous.as_ref() != Some(&current) {
                    let summary = current["summary"].as_str().unwrap_or_default();
                    let delta = cursor
                        .map(|since| changes(&store, since, seq))
                        .transpose()?;
                    match emit(&format!(
                        "{}{summary}",
                        delta.as_deref().unwrap_or_default()
                    )) {
                        Ok(()) => {}
                        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
                        Err(err) => return Err(Failure::new("io", err.to_string())),
                    }
                    previous = Some(current);
                    cursor = cursor.map(|since| since.max(seq));
                }
            }
            Err(err) if previous.is_none() || !opts.follow => return Err(err),
            Err(_) => {}
        }
        if !opts.follow {
            return Ok(());
        }
        if let Some(source) = watcher.as_mut() {
            if !source.wait() {
                watcher = None;
            }
        } else {
            std::thread::sleep(Duration::from_millis(FALLBACK_MS));
        }
    }
}

fn plain_field(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn changes(store: &Path, since: u64, through: u64) -> Res<String> {
    use std::fmt::Write as _;

    let mut delta = String::new();
    let mut found = false;
    for e in events::read_events(store, since)?
        .into_iter()
        .filter(|e| e.seq <= through)
    {
        if !found {
            let _ = writeln!(delta, "Store changes since event {since}:");
            found = true;
        }
        let subject = e.unit.as_deref().or(e.module.as_deref()).map(plain_field);
        let (label, detail) = match e.kind.as_str() {
            "unit_state" => ("Unit state".to_owned(), e.data["state"].as_str()),
            "person_request" | "approval" | "adjudication" => (
                "Owner decision".to_owned(),
                e.data["what_changes"].as_str().or(e.data["id"].as_str()),
            ),
            "check" => ("Check".to_owned(), e.data["status"].as_str()),
            kind => (
                plain_field(&kind.replace('_', " ")),
                e.data["reason"].as_str(),
            ),
        };
        let _ = write!(delta, "#{} ", e.seq);
        if let Some(subject) = subject {
            let _ = write!(delta, "{subject}: ");
        }
        let _ = write!(delta, "{label}");
        if let Some(detail) = detail {
            let _ = write!(delta, ": {}", plain_field(detail));
        }
        delta.push('\n');
    }
    if !found {
        let _ = writeln!(delta, "No new store events since event {since}.");
    }
    Ok(delta)
}

fn emit(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

#[cfg(windows)]
struct FileWake(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl FileWake {
    fn new(dir: &Path) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Storage::FileSystem::{
                FindFirstChangeNotificationW, FILE_NOTIFY_CHANGE_FILE_NAME,
                FILE_NOTIFY_CHANGE_LAST_WRITE,
            },
        };
        let dir = fs::canonicalize(dir).ok()?;
        let wide: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
        let handle = unsafe {
            FindFirstChangeNotificationW(
                wide.as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        };
        (handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }

    fn wait(&mut self) -> bool {
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            Storage::FileSystem::FindNextChangeNotification,
            System::Threading::WaitForSingleObject,
        };
        match unsafe { WaitForSingleObject(self.0, FALLBACK_MS as u32) } {
            WAIT_OBJECT_0 => unsafe { FindNextChangeNotification(self.0) != 0 },
            WAIT_TIMEOUT => true,
            _ => false,
        }
    }
}

#[cfg(windows)]
impl Drop for FileWake {
    fn drop(&mut self) {
        if self.0 != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            unsafe { windows_sys::Win32::Storage::FileSystem::FindCloseChangeNotification(self.0) };
        }
    }
}

#[cfg(target_os = "linux")]
struct FileWake(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
impl FileWake {
    fn new(dir: &Path) -> Option<Self> {
        use std::os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        };
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if fd < 0 {
            return None;
        }
        let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
        let watch = unsafe {
            libc::inotify_add_watch(
                fd.as_raw_fd(),
                path.as_ptr(),
                libc::IN_MOVED_TO
                    | libc::IN_CLOSE_WRITE
                    | libc::IN_DELETE_SELF
                    | libc::IN_MOVE_SELF,
            )
        };
        (watch >= 0).then_some(Self(fd))
    }

    fn wait(&mut self) -> bool {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let result = unsafe { libc::poll(&mut fd, 1, FALLBACK_MS as i32) };
        if result == 0 {
            return true;
        }
        if result < 0 {
            return io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
        }
        if fd.revents & libc::POLLIN == 0 {
            return false;
        }
        let mut buf = [0_u8; 4096];
        let len = unsafe { libc::read(fd.fd, buf.as_mut_ptr().cast(), buf.len()) };
        len >= 0 || io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
struct FileWake;

#[cfg(not(any(windows, target_os = "linux")))]
impl FileWake {
    fn new(_: &Path) -> Option<Self> {
        None
    }
    fn wait(&mut self) -> bool {
        false
    }
}
