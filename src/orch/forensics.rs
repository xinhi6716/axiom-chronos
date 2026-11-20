use crate::base::{Failure, Res};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[path = "../../tools/forensics/query.rs"]
pub mod query;
#[path = "../../tools/forensics/forge_command.rs"]
pub(crate) mod forge_command;
pub use query::summarize_stacks;

const SNAPSHOT_FILES: &[&str] = &[
    "units.tsv",
    "claims.tsv",
    "events.jsonl",
    "watch-events.jsonl",
    "receipts/attempts.jsonl",
    "status.json",
    "trail.jsonl",
    "ci-watch.jsonl",
    "ci-evidence.jsonl",
    "eta-revisions.jsonl",
];
static NEXT: AtomicU64 = AtomicU64::new(0);

fn io_error(err: io::Error) -> Failure {
    Failure::new("io", err.to_string())
}

pub(super) fn json_lines(path: &Path) -> Res<Vec<Value>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(err) => return Err(io_error(err)),
    };
    bytes
        .split_inclusive(|b| *b == b'\n')
        .filter(|line| line.ends_with(b"\n") && !line.iter().all(u8::is_ascii_whitespace))
        .map(|line| {
            serde_json::from_slice(line)
                .map_err(|err| Failure::new("invalid_data", format!("{}: {err}", path.display())))
        })
        .collect()
}

pub(super) fn append(path: &Path, row: &Value) -> Res<()> {
    let mut bytes =
        serde_json::to_vec(row).map_err(|err| Failure::new("invalid_data", err.to_string()))?;
    bytes.push(b'\n');
    let mut f = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .map_err(io_error)?;
    let mut end = f.seek(SeekFrom::End(0)).map_err(io_error)?;
    while end > 0 {
        let mut byte = [0u8; 1];
        f.seek(SeekFrom::Start(end - 1)).map_err(io_error)?;
        f.read_exact(&mut byte).map_err(io_error)?;
        if byte[0] == b'\n' {
            break;
        }
        end -= 1;
    }
    if f.metadata().map_err(io_error)?.len() != end {
        f.set_len(end).map_err(io_error)?;
    }
    f.seek(SeekFrom::Start(end)).map_err(io_error)?;
    f.write_all(&bytes).map_err(io_error)
}

pub(super) fn ci_class(conclusion: &str) -> &'static str {
    match conclusion {
        "startup_failure" | "runner_failure" => "infrastructure",
        "failure" | "timed_out" => "test_or_unknown_failure",
        "success" => "passed",
        _ => "inconclusive",
    }
}

pub(super) fn record_ci(store: &Path, events: &[crate::base::events::Event]) -> Res<()> {
    let path = store.join("ci-evidence.jsonl");
    let mut records = json_lines(&path)?;
    for e in events.iter().filter(|e| e.kind == "ci_result") {
        let data = &e.data;
        let (Some(id), Some(tree), Some(conclusion)) = (
            data["run_id"].as_u64(),
            data["tree"].as_str(),
            data["conclusion"].as_str(),
        ) else {
            continue;
        };
        let attempt = data["run_attempt"].as_u64().unwrap_or(1);
        if id == 0
            || attempt == 0
            || tree.is_empty()
            || conclusion.is_empty()
            || records
                .iter()
                .any(|r| r["run_id"] == id && r["tree"] == tree && r["run_attempt"] == attempt)
        {
            continue;
        }
        let class = ci_class(conclusion);
        let retrigger = class == "infrastructure"
            && attempt == 1
            && !records
                .iter()
                .any(|r| r["tree"] == tree && r["retrigger"] == true);
        let row = json!({"run_id":id,"tree":tree,"run_attempt":attempt,"conclusion":conclusion,"job_log":data.get("job_log"),"command":"fulltest --external","provenance":"ci","class":class,"retrigger":retrigger});
        append(&path, &row)?;
        records.push(row);
    }
    Ok(())
}

pub fn capture(store: &Path) -> Res<PathBuf> {
    capture_with_debugger(store, &Value::Null, None, None)
}

#[doc(hidden)]
pub fn capture_with_debugger(
    store: &Path,
    incident: &Value,
    process: Option<(u32, u64)>,
    debugger: Option<&Path>,
) -> Res<PathBuf> {
    capture_inner(store, incident, process, debugger)
}

#[doc(hidden)]
#[cfg(windows)]
pub fn find_windows_debugger_in(dir: &Path) -> Option<PathBuf> {
    ["cdbX64.exe", "cdb.exe", "cdbARM64.exe"]
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

#[doc(hidden)]
pub fn find_windows_debugger() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(path_var) = std::env::var_os("PATH") {
            if let Some(cdb) =
                std::env::split_paths(&path_var).find_map(|dir| find_windows_debugger_in(&dir))
            {
                return Some(cdb);
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let apps = PathBuf::from(local).join("Microsoft").join("WindowsApps");
            if let Some(cdb) = find_windows_debugger_in(&apps) {
                return Some(cdb);
            }
        }
        for root in [
            r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe",
            r"C:\Program Files\Windows Kits\10\Debuggers\x64\cdb.exe",
        ] {
            let cand = PathBuf::from(root);
            if cand.is_file() {
                return Some(cand);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[doc(hidden)]
pub fn process_start_token(pid: u32) -> Option<u64> {
    process_start(pid)
}

pub(crate) fn capture_wait(
    store: &Path,
    incident: &Value,
    process: Option<(u32, u64)>,
) -> Res<PathBuf> {
    capture_inner(store, incident, process, None)
}

fn capture_inner(
    store: &Path,
    incident: &Value,
    process: Option<(u32, u64)>,
    debugger: Option<&Path>,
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
        Some((pid, token)) if process_start(pid) == Some(token) => match debugger {
            Some(dbg) => capture_debugger_stacks(&dir, pid, token, dbg),
            None => stacks(&dir, pid, token),
        },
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

fn capture_debugger_stacks(dir: &Path, pid: u32, token: u64, debugger: &Path) -> Value {
    use std::process::Stdio;
    let tool = debugger
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("WinDbg (cdb.exe)");
    if process_start(pid) != Some(token) {
        return json!({"status":"not_run","tool":tool,"reason":"process identity changed before attach"});
    }
    let mut cmd = crate::base::proc::cmd(debugger);
    cmd.arg("-y")
        .arg(dir)
        .args(["-pv", "-p", &pid.to_string(), "-c", "~*k 32; q"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = match crate::base::proc::spawn_group(&mut cmd) {
        Ok(child) => child,
        Err(err) => return json!({"status":"not_run","tool":tool,"reason":err.to_string()}),
    };
    let captured = match crate::base::proc::capture(child, Duration::from_secs(15)) {
        Ok(c) => c,
        Err(err) => return json!({"status":"not_run","tool":tool,"reason":err.message}),
    };
    if process_start(pid) != Some(token) {
        return json!({"status":"not_run","tool":tool,"reason":"process identity changed during capture"});
    }
    if captured.exit_code != 0 || captured.holders_ended {
        return json!({"status":"not_run","tool":tool,"reason":format!("debugger exited {}", captured.exit_code)});
    }
    let artifact = String::from_utf8_lossy(&captured.stdout);
    let summary = query::debugger_summary(&artifact);
    match crate::base::atomic_write(&dir.join("debugger-stacks.txt"), artifact.as_bytes()) {
        Ok(()) if summary["distinct_frames"] == 0 => json!({"status":"not_run","tool":tool,"file":"debugger-stacks.txt","reason":"debugger produced no stack frames"}),
        Ok(()) => json!({"status":"captured","scope":"debugger non-invasive","tool":tool,"file":"debugger-stacks.txt","summary":summary}),
        Err(err) => json!({"status":"not_run","tool":tool,"reason":err.to_string()}),
    }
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
fn stacks(dir: &Path, pid: u32, token: u64) -> Value {
    if let Some(dbg) = find_windows_debugger() {
        return capture_debugger_stacks(dir, pid, token, &dbg);
    }
    json!({"status":"not_run","tool":if cfg!(windows) { "WinDbg (cdbX64.exe / cdb.exe)" } else { "platform debugger" },"reason":"no approved platform debugger"})
}

#[path = "../../tools/forensics/watch_pr/mod.rs"]
pub mod watch_pr;
