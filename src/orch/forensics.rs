use crate::base::{Failure, Res};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "../../tools/forensics/query.rs"]
pub mod query;

const SNAPSHOT_FILES: &[&str] = &[
    "units.tsv",
    "claims.tsv",
    "events.jsonl",
    "watch-events.jsonl",
    "receipts/attempts.jsonl",
    "status.json",
    "trail.jsonl",
];
static NEXT: AtomicU64 = AtomicU64::new(0);

fn io_error(err: io::Error) -> Failure {
    Failure::new("io", err.to_string())
}

pub fn capture(store: &Path) -> Res<PathBuf> {
    capture_wait(store, &Value::Null, None)
}

pub(crate) fn capture_wait(
    store: &Path,
    incident: &Value,
    process: Option<(u32, u64)>,
) -> Res<PathBuf> {
    if !store.is_dir() {
        return Err(Failure::new(
            "not_found",
            format!("store not found: {}", store.display()),
        ));
    }
    let root = store.join("forensics");
    fs::create_dir_all(&root).map_err(io_error)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = root.join(format!(
        "{stamp}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).map_err(io_error)?;
    let mut files = Vec::new();
    let mut errors = Vec::new();
    for name in SNAPSHOT_FILES {
        let src = store.join(name);
        match fs::symlink_metadata(&src) {
            Ok(meta) if meta.is_file() => {
                let dst = dir.join(name);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).map_err(io_error)?;
                }
                match fs::copy(src, dst) {
                    Ok(_) => files.push(*name),
                    Err(err) => errors.push(format!("{name}: {err}")),
                }
            }
            Ok(_) => errors.push(format!("{name}: not a regular file")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => errors.push(format!("{name}: {err}")),
        }
    }
    let stack = match process {
        Some((pid, token)) if process_start(pid) == Some(token) => stacks(&dir, pid, token),
        _ => json!({"status":"not_run","reason":"no confirmed live process owned by this attempt"}),
    };
    let manifest = json!({"version":1,"incident":incident,"files":files,"errors":errors,"stacks":stack,"snapshot":"best_effort"});
    crate::base::atomic_write(
        &dir.join("capture.json"),
        &serde_json::to_vec(&manifest)
            .map_err(|err| Failure::new("invalid_data", err.to_string()))?,
    )
    .map_err(io_error)?;
    Ok(dir)
}

pub fn summarize_stacks(stacks: &str) -> Value {
    let mut frames = BTreeMap::new();
    for line in stacks
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("thread "))
    {
        let frame = line
            .strip_prefix("[<")
            .and_then(|s| s.split_once(">]"))
            .map_or(line, |(_, frame)| frame.trim());
        let frame: String = frame.chars().take(160).collect();
        *frames.entry(frame).or_insert(0_u64) += 1;
    }
    let kinds = frames.len();
    let mut frames: Vec<_> = frames.into_iter().collect();
    frames.sort_by(|(a, ac), (b, bc)| bc.cmp(ac).then_with(|| a.cmp(b)));
    json!({"distinct_frames":kinds,"top_frames":frames.into_iter().take(10).map(|(frame, count)| json!({"frame":frame,"count":count})).collect::<Vec<_>>()})
}

#[cfg(target_os = "linux")]
pub(crate) fn process_start(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(windows)]
pub(crate) fn process_start(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let [mut created, mut exit, mut kernel, mut user] = std::array::from_fn(|_| FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    });
    let ok =
        unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) != 0 };
    unsafe { CloseHandle(handle) };
    ok.then(|| u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn process_start(_: u32) -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn stacks(dir: &Path, pid: u32, token: u64) -> Value {
    let tasks = match fs::read_dir(format!("/proc/{pid}/task")) {
        Ok(tasks) => tasks,
        Err(err) => return json!({"status":"not_run","reason":err.to_string()}),
    };
    let mut artifact = String::new();
    let mut errors = 0;
    for task in tasks {
        let Some(task) = task.ok() else {
            errors += 1;
            continue;
        };
        if process_start(pid) != Some(token) {
            return json!({"status":"not_run","reason":"process identity changed during capture"});
        }
        match fs::read_to_string(task.path().join("stack")) {
            Ok(stack) => artifact.push_str(&format!(
                "thread {}\n{stack}\n",
                task.file_name().to_string_lossy()
            )),
            Err(_) => errors += 1,
        }
    }
    if artifact.is_empty() {
        return json!({"status":"not_run","reason":"no kernel stacks readable","thread_errors":errors});
    }
    if process_start(pid) != Some(token) {
        return json!({"status":"not_run","reason":"process identity changed during capture"});
    }
    match crate::base::atomic_write(&dir.join("kernel-stacks.txt"), artifact.as_bytes()) {
        Ok(()) => {
            json!({"status":"captured","scope":"kernel only","file":"kernel-stacks.txt","thread_errors":errors,"summary":summarize_stacks(&artifact)})
        }
        Err(err) => json!({"status":"not_run","reason":err.to_string()}),
    }
}

#[cfg(not(target_os = "linux"))]
fn stacks(_: &Path, _: u32, _: u64) -> Value {
    json!({"status":"not_run","reason":"no approved platform debugger"})
}
