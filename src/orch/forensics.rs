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
pub fn find_windows_debugger() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let names = ["cdbX64.exe", "cdb.exe", "cdbARM64.exe"];
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in names {
                    let cand = dir.join(name);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let apps = PathBuf::from(local).join("Microsoft").join("WindowsApps");
            for name in names {
                let cand = apps.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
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
    match crate::base::atomic_write(&dir.join("debugger-stacks.txt"), artifact.as_bytes()) {
        Ok(()) => json!({"status":"captured","scope":"debugger non-invasive","tool":tool,"file":"debugger-stacks.txt","summary":summarize_stacks(&artifact)}),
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

pub mod watch_pr {
    use serde::{Deserialize, Serialize};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Repository {
        pub owner: String,
        pub repo: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PrContext {
        pub owner: String,
        pub repo: String,
        pub number: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PullRequestFacts {
        pub context: PrContext,
        pub mergeable: String,
        pub merge_state_status: String,
        pub review_decision: Option<String>,
        pub head_ref_oid: Option<String>,
        pub head_ref_name: String,
        pub base_ref_name: String,
        pub state: String,
        pub merged_at: Option<String>,
        pub is_draft: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct OpenPullRequest {
        pub number: u64,
        pub is_cross_repository: bool,
        pub head_ref_name: String,
        pub base_ref_name: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ReviewComment {
        pub author_login: Option<String>,
        pub body: String,
        pub path: Option<String>,
        pub line: Option<i64>,
        pub created_at: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RawReviewThread {
        pub id: String,
        pub first_comment: Option<ReviewComment>,
        pub resolved: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ReviewThread {
        pub id: String,
        pub first_comment: Option<ReviewComment>,
        pub is_bugbot: bool,
        pub bugbot_review_passes: usize,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ReviewThreadPage {
        pub threads: Vec<RawReviewThread>,
        pub end_cursor: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Check {
        pub kind: String,
        pub name: String,
        pub reported_state: String,
        pub description: String,
        pub link: String,
        pub workflow: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ChecksFastPath {
        Checks(Vec<Check>),
        Unusable { exit_code: i32, stderr: String },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CheckRead {
        pub source: String,
        pub checks: Vec<Check>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RollupPage {
        pub checks: Vec<Check>,
        pub end_cursor: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct CommitRollup {
        pub oid: String,
        pub state: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct QueryFailure {
        pub kind: String,
        pub retryable: bool,
        pub detail: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub code: Option<i32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub raw_value: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GitHubMergeAssessment {
        pub kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub basis: Option<String>,
        pub merge_state_status: String,
        pub head_rollup_state: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct PollingOptions {
        pub interval: f64,
        pub sweep_interval: f64,
        pub timeout: f64,
        pub max_query_errors: usize,
        pub allow_draft: bool,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct CliOptions {
        pub owner: Option<String>,
        pub repo: Option<String>,
        pub pr: Option<u64>,
        pub mode: String,
        pub stack_prs: Vec<u64>,
        pub status_only: bool,
        pub pretty: bool,
        pub polling: PollingOptions,
    }

    pub trait GitHubReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure>;
        fn current_pr(&mut self, pr: Option<u64>) -> Result<PrContext, QueryFailure>;
        fn pull_request(&mut self, context: &PrContext) -> Result<PullRequestFacts, QueryFailure>;
        fn open_pull_requests(&mut self, repo: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure>;
        fn checks_fast_path(&mut self, context: &PrContext) -> Result<ChecksFastPath, QueryFailure>;
        fn check_rollup_page(&mut self, context: &PrContext, after: Option<&str>) -> Result<RollupPage, QueryFailure>;
        fn review_thread_page(&mut self, context: &PrContext, after: Option<&str>) -> Result<ReviewThreadPage, QueryFailure>;
        fn commit_rollups(&mut self, context: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure>;
    }

    pub trait WatchClock {
        fn now(&self) -> f64;
        fn observed_at(&self) -> String;
        fn sleep(&mut self, seconds: f64) -> Result<(), String>;
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum QueueWork {
        WholeStackSweep(Vec<PrContext>),
        FrontierPoll(PrContext),
    }

    #[derive(Debug, Clone)]
    pub struct QueueState {
        pub queue: Vec<PrContext>,
        pub snapshots: BTreeMap<u64, Value>,
        pub work: Option<QueueWork>,
        pub next_sweep_at: f64,
        pub frontier: Option<PrContext>,
        pub last_wait_key: Option<String>,
        pub started_at: f64,
    }

    pub struct GhGitHubReader {
        pub gh_cmd: String,
    }

    impl GhGitHubReader {
        pub fn new(gh_cmd: impl Into<String>) -> Self {
            Self { gh_cmd: gh_cmd.into() }
        }
    }

    fn not_impl() -> QueryFailure {
        QueryFailure {
            kind: "not_implemented".into(),
            retryable: false,
            detail: "not implemented".into(),
            code: None,
            raw_value: None,
        }
    }

    impl GitHubReader for GhGitHubReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { Err(not_impl()) }
        fn current_pr(&mut self, _: Option<u64>) -> Result<PrContext, QueryFailure> { Err(not_impl()) }
        fn pull_request(&mut self, _: &PrContext) -> Result<PullRequestFacts, QueryFailure> { Err(not_impl()) }
        fn open_pull_requests(&mut self, _: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { Err(not_impl()) }
        fn checks_fast_path(&mut self, _: &PrContext) -> Result<ChecksFastPath, QueryFailure> { Err(not_impl()) }
        fn check_rollup_page(&mut self, _: &PrContext, _: Option<&str>) -> Result<RollupPage, QueryFailure> { Err(not_impl()) }
        fn review_thread_page(&mut self, _: &PrContext, _: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { Err(not_impl()) }
        fn commit_rollups(&mut self, _: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { Err(not_impl()) }
    }

    pub fn parse_fast_check(_: &Value) -> Result<Check, QueryFailure> { Err(not_impl()) }
    pub fn map_rollup_node(_: &Value) -> Result<Option<Check>, QueryFailure> { Err(not_impl()) }
    pub fn parse_pull_request(_: &Value, _: &PrContext) -> Result<PullRequestFacts, QueryFailure> { Err(not_impl()) }
    pub fn parse_review_thread_page(_: &Value) -> Result<ReviewThreadPage, QueryFailure> { Err(not_impl()) }
    pub fn build_review_threads(_: &[RawReviewThread]) -> Vec<ReviewThread> { Vec::new() }
    pub fn resolve_checks(_: &mut dyn GitHubReader, _: &PrContext) -> Result<CheckRead, QueryFailure> { Err(not_impl()) }
    pub fn resolve_review_threads(_: &mut dyn GitHubReader, _: &PrContext) -> Result<Vec<ReviewThread>, QueryFailure> { Err(not_impl()) }
    pub fn resolve_context(_: &mut dyn GitHubReader, _: Option<&str>, _: Option<&str>, _: Option<u64>) -> Result<PrContext, QueryFailure> { Err(not_impl()) }
    pub fn order_stack(_: &PrContext, _: &[OpenPullRequest]) -> Vec<PrContext> { Vec::new() }
    pub fn discover_stack(_: &mut dyn GitHubReader, _: &PrContext) -> Result<Vec<PrContext>, QueryFailure> { Err(not_impl()) }
    pub fn assess_github_merge(merge_state_status: &str, head_rollup_state: Option<&str>) -> GitHubMergeAssessment {
        GitHubMergeAssessment {
            kind: "not_implemented".into(),
            basis: None,
            merge_state_status: merge_state_status.into(),
            head_rollup_state: head_rollup_state.map(str::to_owned),
        }
    }
    pub fn parse_args(_: &[&str]) -> Result<CliOptions, (i32, String)> { Err((1, "not_implemented".into())) }
    pub fn render_json(_: &Value) -> String { String::new() }
    pub fn render_pretty(_: &Value) -> String { String::new() }
    pub fn read_snapshot(_: &mut dyn GitHubReader, _: &PrContext, _: bool, _: bool) -> Result<Value, QueryFailure> { Err(not_impl()) }
    pub fn classify_pr(_: &Value, _: bool) -> Value { json!({"kind": "not_implemented"}) }
    pub fn select_tier_major_stack_decision(_: &[Value], _: bool) -> Value { json!({"kind": "not_implemented"}) }
    pub fn query_backoff_seconds(_: f64, _: usize) -> f64 { 0.0 }
    pub fn create_queue_state(queue: Vec<PrContext>, now: f64) -> QueueState {
        QueueState { queue, snapshots: BTreeMap::new(), work: None, next_sweep_at: now, frontier: None, last_wait_key: None, started_at: now }
    }
    pub fn plan_queue(state: QueueState, _: f64) -> QueueState { state }
    pub fn apply_queue_snapshot(state: QueueState, _: Value, _: f64, _: &PollingOptions) -> Result<(QueueState, Option<Vec<Value>>), String> { Ok((state, None)) }
    pub fn evaluate_queue(_: &QueueState, _: f64, _: &PollingOptions) -> Value { json!({"kind": "not_implemented"}) }
    pub fn run_simple(_: &mut dyn GitHubReader, _: &mut dyn WatchClock, _: &mut dyn FnMut(Value), _: &[PrContext], _: &str, _: bool, _: &PollingOptions) -> Result<Value, String> { Ok(json!({"kind": "not_implemented"})) }
    pub fn run_queued(_: &mut dyn GitHubReader, _: &mut dyn WatchClock, _: &mut dyn FnMut(Value), _: &[PrContext], _: &PollingOptions) -> Result<Value, String> { Ok(json!({"kind": "not_implemented"})) }
    pub fn main_with(_: &[&str], _: &mut dyn GitHubReader, _: &mut dyn WatchClock) -> (i32, Vec<String>, Vec<String>) { (1, Vec::new(), vec!["not_implemented".into()]) }
    pub fn run_cli(_: &[String]) -> i32 { 1 }
}
