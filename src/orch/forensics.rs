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
    use std::collections::{BTreeMap, BTreeSet};
    use std::process::Stdio;
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Repository { pub owner: String, pub repo: String }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PrContext { pub owner: String, pub repo: String, pub number: u64 }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PullRequestFacts {
        pub context: PrContext, pub mergeable: String, pub merge_state_status: String,
        pub review_decision: Option<String>, pub head_ref_oid: Option<String>,
        pub head_ref_name: String, pub base_ref_name: String, pub state: String,
        pub merged_at: Option<String>, pub is_draft: bool,
    }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct OpenPullRequest {
        pub number: u64, pub is_cross_repository: bool, pub head_ref_name: String, pub base_ref_name: String,
    }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ReviewComment {
        pub author_login: Option<String>, pub body: String, pub path: Option<String>,
        pub line: Option<i64>, pub created_at: String,
    }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RawReviewThread { pub id: String, pub first_comment: Option<ReviewComment>, pub resolved: bool }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ReviewThread {
        pub id: String, pub first_comment: Option<ReviewComment>, pub is_bugbot: bool, pub bugbot_review_passes: usize,
    }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ReviewThreadPage { pub threads: Vec<RawReviewThread>, pub end_cursor: Option<String> }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Check {
        pub kind: String, pub name: String, pub reported_state: String,
        pub description: String, pub link: String, pub workflow: String,
    }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ChecksFastPath { Checks(Vec<Check>), Unusable { exit_code: i32, stderr: String } }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CheckRead { pub source: String, pub checks: Vec<Check> }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RollupPage { pub checks: Vec<Check>, pub end_cursor: Option<String> }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct CommitRollup { pub oid: String, pub state: Option<String> }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct QueryFailure {
        pub kind: String, pub retryable: bool, pub detail: String,
        #[serde(skip_serializing_if = "Option::is_none")] pub code: Option<i32>,
        #[serde(skip_serializing_if = "Option::is_none")] pub raw_value: Option<String>,
    }
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GitHubMergeAssessment {
        pub kind: String,
        #[serde(skip_serializing_if = "Option::is_none")] pub basis: Option<String>,
        pub merge_state_status: String, pub head_rollup_state: Option<String>,
    }
    #[derive(Debug, Clone, PartialEq)]
    pub struct PollingOptions {
        pub interval: f64, pub sweep_interval: f64, pub timeout: f64, pub max_query_errors: usize, pub allow_draft: bool,
    }
    #[derive(Debug, Clone, PartialEq)]
    pub struct CliOptions {
        pub owner: Option<String>, pub repo: Option<String>, pub pr: Option<u64>, pub mode: String,
        pub stack_prs: Vec<u64>, pub status_only: bool, pub pretty: bool, pub polling: PollingOptions,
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
    pub enum QueueWork { WholeStackSweep(Vec<PrContext>), FrontierPoll(PrContext) }
    #[derive(Debug, Clone)]
    pub struct QueueState {
        pub queue: Vec<PrContext>, pub snapshots: BTreeMap<u64, Value>, pub work: Option<QueueWork>,
        pub next_sweep_at: f64, pub frontier: Option<PrContext>, pub last_wait_key: Option<String>, pub started_at: f64,
    }
    pub struct GhGitHubReader { pub gh_cmd: String }
    impl GhGitHubReader { pub fn new(gh_cmd: impl Into<String>) -> Self { Self { gh_cmd: gh_cmd.into() } } }

    const REVIEW_THREADS_QUERY: &str = "query ReviewThreads($owner:String!,$repo:String!,$pr:Int!,$after:String){repository(owner:$owner,name:$repo){pullRequest(number:$pr){reviewThreads(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{id isResolved comments(first:10){nodes{body createdAt path line author{login}}}}}}}}";
    const PR_COMMIT_STATUS_QUERY: &str = "query PrCommitStatuses($owner:String!,$repo:String!,$pr:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$pr){commits(last:50){nodes{commit{oid statusCheckRollup{state}}}}}}}";
    const PR_CHECK_ROLLUP_QUERY: &str = "query PrCheckRollup($owner:String!,$repo:String!,$pr:Int!,$after:String){repository(owner:$owner,name:$repo){pullRequest(number:$pr){commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{__typename ... on CheckRun{name status conclusion detailsUrl} ... on StatusContext{context state targetUrl}}}}}}}}}}";
    const MERGE_STATES: &[&str] = &["BEHIND", "BLOCKED", "CLEAN", "CONFLICTING", "DIRTY", "DRAFT", "HAS_HOOKS", "UNKNOWN", "UNSTABLE"];
    const ROLLUP_STATES: &[&str] = &["ERROR", "EXPECTED", "FAILURE", "PENDING", "SUCCESS"];
    const REVIEW_DECISIONS: &[&str] = &["APPROVED", "CHANGES_REQUESTED", "REVIEW_REQUIRED"];
    const AUTOMATION_TOKENS: &[&str] = &["bugbot", "security review", "pr review automation", "review automation"];

    fn missing(path: &str, val: Option<&Value>) -> QueryFailure {
        let raw_value = val.map(|v| serde_json::to_string(v).unwrap_or_default());
        let detail = match &raw_value {
            Some(r) => format!("invalid {path}: {r}"),
            None => format!("missing {path}"),
        };
        QueryFailure { kind: "missing-key".into(), retryable: true, detail, code: None, raw_value }
    }
    fn first_line(s: &str) -> String { s.trim().lines().next().unwrap_or("").chars().take(240).collect() }
    fn obj<'a>(v: &'a Value, path: &str) -> Result<&'a serde_json::Map<String, Value>, QueryFailure> {
        v.as_object().ok_or_else(|| missing(path, Some(v)))
    }
    fn arr<'a>(v: &'a Value, path: &str) -> Result<&'a Vec<Value>, QueryFailure> {
        v.as_array().ok_or_else(|| missing(path, Some(v)))
    }
    fn at<'a>(mut v: &'a Value, keys: &[&str]) -> Result<&'a Value, QueryFailure> {
        let joined = keys.join(".");
        for k in keys {
            let m = obj(v, &joined)?;
            v = m.get(*k).ok_or_else(|| missing(&joined, None))?;
        }
        Ok(v)
    }
    fn req_str(v: &Value, path: &str) -> Result<String, QueryFailure> {
        v.as_str().map(str::to_owned).ok_or_else(|| missing(path, Some(v)))
    }
    fn opt_str(v: &Value, path: &str) -> Result<Option<String>, QueryFailure> {
        if v.is_null() { Ok(None) } else { req_str(v, path).map(Some) }
    }
    fn req_enum(v: &Value, allowed: &[&str], path: &str) -> Result<String, QueryFailure> {
        match v.as_str() {
            Some(s) if allowed.contains(&s) => Ok(s.to_owned()),
            _ => Err(missing(path, Some(v))),
        }
    }
    fn opt_enum(v: &Value, allowed: &[&str], path: &str) -> Result<Option<String>, QueryFailure> {
        if v.is_null() { Ok(None) } else { req_enum(v, allowed, path).map(Some) }
    }
    fn parse_remote(raw: &str) -> Option<Repository> {
        let s = raw.trim();
        let rest = s.strip_prefix("git@github.com:")
            .or_else(|| s.strip_prefix("ssh://git@github.com/"))
            .or_else(|| s.strip_prefix("https://github.com/"))?;
        if rest.contains(['?', '#', '@']) { return None; }
        let parts: Vec<_> = rest.trim_end_matches(".git").split('/').filter(|p| !p.is_empty()).collect();
        (parts.len() == 2).then(|| Repository { owner: parts[0].into(), repo: parts[1].into() })
    }
    fn parse_pr_url(raw: &str) -> Result<PrContext, QueryFailure> {
        let fail = || QueryFailure {
            kind: "invalid-context-url".into(), retryable: false, raw_value: Some(raw.into()),
            detail: format!("could not infer owner/repo from PR URL: {raw}"), code: None,
        };
        let rest = raw.strip_prefix("https://github.com/").ok_or_else(fail)?;
        if rest.contains(['?', '#', '@']) { return Err(fail()); }
        let parts: Vec<_> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() != 4 || parts[2] != "pull" { return Err(fail()); }
        let number = parts[3].parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(fail)?;
        Ok(PrContext { owner: parts[0].into(), repo: parts[1].into(), number })
    }
    fn run_cmd(program: &str, args: &[&str]) -> Result<(i32, String, String), QueryFailure> {
        let mut cmd = crate::base::proc::cmd(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = crate::base::proc::spawn_group(&mut cmd).map_err(|e| QueryFailure {
            kind: "command-exit".into(), retryable: true, detail: e.to_string(), code: Some(-1), raw_value: None,
        })?;
        let out = crate::base::proc::capture(child, Duration::from_secs(15)).map_err(|e| QueryFailure {
            kind: "command-exit".into(), retryable: true, detail: e.message, code: Some(-1), raw_value: None,
        })?;
        Ok((out.exit_code, String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
    }
    fn run_json(program: &str, args: &[&str]) -> Result<Value, QueryFailure> {
        let (code, stdout, stderr) = run_cmd(program, args)?;
        if code != 0 {
            let line = first_line(&stderr);
            let detail = if line.is_empty() { format!("{program} {} exited {code}", args.join(" ")) } else { line };
            return Err(QueryFailure { kind: "command-exit".into(), retryable: true, detail, code: Some(code), raw_value: None });
        }
        serde_json::from_str(&stdout).map_err(|e| QueryFailure {
            kind: "json-parse".into(), retryable: true, detail: format!("{program} {}: {e}", args.join(" ")), code: None, raw_value: None,
        })
    }
    fn gate_or(kind: &str, name: String, reported_state: String, description: String, link: String, workflow: String) -> Check {
        let kind = if name == "Code Review Gate" { "code-review-gate" } else { kind };
        Check { kind: kind.into(), name, reported_state, description, link, workflow }
    }
    pub fn parse_fast_check(value: &Value) -> Result<Check, QueryFailure> {
        let m = obj(value, "check")?;
        let name = req_str(m.get("name").ok_or_else(|| missing("name", None))?, "name")?;
        let state = req_str(m.get("state").ok_or_else(|| missing("check.state", None))?, "check.state")?.to_ascii_uppercase();
        let bucket = req_str(m.get("bucket").ok_or_else(|| missing("check.bucket", None))?, "check.bucket")?;
        let desc = m.get("description").and_then(Value::as_str).unwrap_or("").to_owned();
        let link = m.get("link").and_then(Value::as_str).or_else(|| m.get("detailsUrl").and_then(Value::as_str)).unwrap_or("").to_owned();
        let wf = m.get("workflow").and_then(Value::as_str).unwrap_or("").to_owned();
        if state == "ACTION_REQUIRED" { return Ok(gate_or("failed", name, state, desc, link, wf)); }
        if bucket == "fail" || matches!(state.as_str(), "FAILURE" | "ERROR") {
            return Ok(Check { kind: "failed".into(), name, reported_state: state, description: desc, link, workflow: wf });
        }
        if bucket == "pending" { return Ok(gate_or("pending", name, state, desc, link, wf)); }
        let kind = match bucket.as_str() { "pass" => "passed", "skipping" => "skipped", _ => "failed" };
        Ok(Check { kind: kind.into(), name, reported_state: state, description: desc, link, workflow: wf })
    }
    pub fn map_rollup_node(value: &Value) -> Result<Option<Check>, QueryFailure> {
        let m = obj(value, "rollup node")?;
        let tn = m.get("__typename").and_then(Value::as_str).unwrap_or("");
        if tn != "CheckRun" && tn != "StatusContext" { return Ok(None); }
        let name_key = if tn == "CheckRun" { "name" } else { "context" };
        let name = req_str(m.get(name_key).ok_or_else(|| missing(name_key, None))?, name_key)?;
        let desc = m.get("description").and_then(Value::as_str).unwrap_or("").to_owned();
        let link = m.get("targetUrl").and_then(Value::as_str)
            .or_else(|| m.get("link").and_then(Value::as_str))
            .or_else(|| m.get("detailsUrl").and_then(Value::as_str)).unwrap_or("").to_owned();
        let wf = m.get("workflow").and_then(Value::as_str).unwrap_or("").to_owned();
        if tn == "CheckRun" {
            let status = m.get("status").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
            let conc = m.get("conclusion").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
            if status != "COMPLETED" { return Ok(Some(gate_or("pending", name, "PENDING".into(), desc, link, wf))); }
            return Ok(Some(match conc.as_str() {
                "SUCCESS" => Check { kind: "passed".into(), name, reported_state: "SUCCESS".into(), description: desc, link, workflow: wf },
                "NEUTRAL" | "SKIPPED" => Check { kind: "skipped".into(), name, reported_state: conc, description: desc, link, workflow: wf },
                "ACTION_REQUIRED" => gate_or("failed", name, conc, desc, link, wf),
                _ => Check { kind: "failed".into(), name, reported_state: "FAILURE".into(), description: desc, link, workflow: wf },
            }));
        }
        let state = m.get("state").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
        if matches!(state.as_str(), "PENDING" | "EXPECTED") {
            return Ok(Some(gate_or("pending", name, "PENDING".into(), desc, link, wf)));
        }
        let (kind, rep) = if state == "SUCCESS" { ("passed", state) } else { ("failed", if state.is_empty() { "FAILURE".into() } else { state }) };
        Ok(Some(Check { kind: kind.into(), name, reported_state: rep, description: desc, link, workflow: wf }))
    }
    pub fn parse_pull_request(value: &Value, context: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
        let m = obj(value, "pull request")?;
        let get = |k: &str| m.get(k).ok_or_else(|| missing(&format!("pull request.{k}"), None));
        let is_draft = get("isDraft")?.as_bool().ok_or_else(|| missing("pull request.isDraft", m.get("isDraft")))?;
        let rd = get("reviewDecision")?;
        let review_decision = if rd.is_null() || rd.as_str() == Some("") { None } else { Some(req_enum(rd, REVIEW_DECISIONS, "pull request.reviewDecision")?) };
        Ok(PullRequestFacts {
            context: context.clone(),
            mergeable: req_enum(get("mergeable")?, &["MERGEABLE", "CONFLICTING", "UNKNOWN"], "pull request.mergeable")?,
            merge_state_status: req_enum(get("mergeStateStatus")?, MERGE_STATES, "pull request.mergeStateStatus")?,
            review_decision,
            head_ref_oid: opt_str(get("headRefOid")?, "pull request.headRefOid")?,
            head_ref_name: req_str(get("headRefName")?, "pull request.headRefName")?,
            base_ref_name: req_str(get("baseRefName")?, "pull request.baseRefName")?,
            state: req_enum(get("state")?, &["OPEN", "CLOSED", "MERGED"], "pull request.state")?,
            merged_at: opt_str(get("mergedAt")?, "pull request.mergedAt")?,
            is_draft,
        })
    }
    fn parse_comment(v: &Value) -> Result<ReviewComment, QueryFailure> {
        let m = obj(v, "review comment")?;
        let get = |k: &str| m.get(k).ok_or_else(|| missing(&format!("review comment.{k}"), None));
        let author = get("author")?;
        let author_login = if author.is_null() { None } else {
            let am = obj(author, "review comment.author")?;
            opt_str(am.get("login").ok_or_else(|| missing("review comment.author.login", None))?, "review comment.author.login")?
        };
        let line_v = get("line")?;
        let line = if line_v.is_null() { None } else { Some(line_v.as_i64().ok_or_else(|| missing("review comment.line", Some(line_v)))?) };
        Ok(ReviewComment {
            author_login, body: req_str(get("body")?, "review comment.body")?,
            path: opt_str(get("path")?, "review comment.path")?, line, created_at: req_str(get("createdAt")?, "review comment.createdAt")?,
        })
    }
    fn is_bugbot(c: Option<&ReviewComment>) -> bool {
        let Some(c) = c else { return false; };
        let author = c.author_login.as_deref().unwrap_or("").to_ascii_lowercase();
        let body = c.body.to_ascii_lowercase();
        author.contains("bugbot")
            || (author == "cursor" && ["bugbot", "cursor_automation_id", "agentic security review", "description start", "severity"].iter().any(|t| body.contains(t)))
    }
    fn pass_key(c: Option<&ReviewComment>) -> Option<String> {
        let body = &c?.body;
        for marker in ["RUN_ID:", "CURSOR_AUTOMATION_ID:"] {
            if let Some(pos) = body.find(marker) {
                let tail = body[pos + marker.len()..].trim_start();
                let tok: String = tail.chars().take_while(|ch| ch.is_ascii_alphanumeric() || "_.:-".contains(*ch)).collect();
                if !tok.is_empty() { return Some(tok); }
            }
        }
        None
    }
    pub fn parse_review_thread_page(value: &Value) -> Result<ReviewThreadPage, QueryFailure> {
        let rt = obj(at(value, &["data", "repository", "pullRequest", "reviewThreads"])?, "reviewThreads")?;
        let nodes = arr(rt.get("nodes").ok_or_else(|| missing("reviewThreads.nodes", None))?, "reviewThreads.nodes")?;
        let mut threads = Vec::with_capacity(nodes.len());
        for node in nodes {
            let tm = obj(node, "review thread")?;
            let resolved = tm.get("isResolved").and_then(Value::as_bool).ok_or_else(|| missing("review thread.isResolved", tm.get("isResolved")))?;
            let id = req_str(tm.get("id").ok_or_else(|| missing("review thread.id", None))?, "review thread.id")?;
            let comments = arr(at(node, &["comments", "nodes"])?, "review thread.comments.nodes")?;
            let first_comment = comments.first().map(parse_comment).transpose()?;
            threads.push(RawReviewThread { id, first_comment, resolved });
        }
        let page = obj(rt.get("pageInfo").ok_or_else(|| missing("reviewThreads.pageInfo", None))?, "reviewThreads.pageInfo")?;
        let has_next = page.get("hasNextPage").and_then(Value::as_bool).ok_or_else(|| missing("reviewThreads.pageInfo.hasNextPage", page.get("hasNextPage")))?;
        let cursor = opt_str(page.get("endCursor").ok_or_else(|| missing("reviewThreads.pageInfo.endCursor", None))?, "reviewThreads.pageInfo.endCursor")?;
        Ok(ReviewThreadPage { threads, end_cursor: if has_next { cursor.filter(|c| !c.is_empty()) } else { None } })
    }
    pub fn build_review_threads(threads: &[RawReviewThread]) -> Vec<ReviewThread> {
        let (mut keys, mut keyless) = (BTreeSet::new(), false);
        for t in threads {
            if !is_bugbot(t.first_comment.as_ref()) { continue; }
            match pass_key(t.first_comment.as_ref()) { Some(k) => { keys.insert(k); } None => keyless = true }
        }
        let passes = if !keys.is_empty() { keys.len() } else if keyless { 1 } else { 0 };
        threads.iter().filter(|t| !t.resolved).map(|t| ReviewThread {
            id: t.id.clone(), first_comment: t.first_comment.clone(),
            is_bugbot: is_bugbot(t.first_comment.as_ref()), bugbot_review_passes: passes,
        }).collect()
    }
    impl GitHubReader for GhGitHubReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> {
            let (code, out, _) = run_cmd("git", &["remote", "get-url", "origin"])?;
            Ok((code == 0).then(|| parse_remote(&out)).flatten())
        }
        fn current_pr(&mut self, pr: Option<u64>) -> Result<PrContext, QueryFailure> {
            let mut args = vec!["pr".to_owned(), "view".to_owned()];
            if let Some(n) = pr { args.push(n.to_string()); }
            args.extend(["--json".into(), "number,url".into()]);
            let refs: Vec<_> = args.iter().map(String::as_str).collect();
            let v = run_json(&self.gh_cmd, &refs)?;
            let m = obj(&v, "current PR")?;
            let parsed = parse_pr_url(&req_str(m.get("url").ok_or_else(|| missing("current PR.url", None))?, "current PR.url")?)?;
            let num = pr.or_else(|| m.get("number").and_then(Value::as_u64).filter(|n| *n > 0))
                .ok_or_else(|| missing("current PR.number", m.get("number")))?;
            Ok(PrContext { number: num, ..parsed })
        }
        fn pull_request(&mut self, c: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
            let (num, repo) = (c.number.to_string(), format!("{}/{}", c.owner, c.repo));
            let v = run_json(&self.gh_cmd, &["pr", "view", &num, "--repo", &repo, "--json", "mergeable,mergeStateStatus,reviewDecision,headRefOid,headRefName,baseRefName,state,mergedAt,isDraft"])?;
            parse_pull_request(&v, c)
        }
        fn open_pull_requests(&mut self, repo: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> {
            let slug = format!("{}/{}", repo.owner, repo.repo);
            let v = run_json(&self.gh_cmd, &["pr", "list", "--repo", &slug, "--state", "open", "--limit", "300", "--json", "number,headRefName,baseRefName,isCrossRepository"])?;
            arr(&v, "open PRs")?.iter().enumerate().map(|(i, item)| {
                let m = obj(item, &format!("open PRs[{i}]"))?;
                let get = |k: &str| m.get(k).ok_or_else(|| missing(&format!("open PRs[{i}].{k}"), None));
                let is_cross_repository = get("isCrossRepository")?.as_bool().ok_or_else(|| missing(&format!("open PRs[{i}].isCrossRepository"), m.get("isCrossRepository")))?;
                let number = get("number")?.as_u64().filter(|n| *n > 0).ok_or_else(|| missing(&format!("open PRs[{i}].number"), m.get("number")))?;
                Ok(OpenPullRequest {
                    number, is_cross_repository,
                    head_ref_name: req_str(get("headRefName")?, &format!("open PRs[{i}].headRefName"))?,
                    base_ref_name: req_str(get("baseRefName")?, &format!("open PRs[{i}].baseRefName"))?,
                })
            }).collect()
        }
        fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> {
            let (num, repo) = (c.number.to_string(), format!("{}/{}", c.owner, c.repo));
            let (code, stdout, stderr) = run_cmd(&self.gh_cmd, &["pr", "checks", &num, "--repo", &repo, "--json", "name,state,description,link,workflow,bucket"])?;
            if matches!(code, 0 | 1 | 8) && !stdout.trim().is_empty() {
                if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&stdout) {
                    if let Ok(checks) = items.iter().map(parse_fast_check).collect::<Result<Vec<_>, _>>() {
                        return Ok(ChecksFastPath::Checks(checks));
                    }
                }
            }
            Ok(ChecksFastPath::Unusable { exit_code: code, stderr })
        }
        fn check_rollup_page(&mut self, c: &PrContext, after: Option<&str>) -> Result<RollupPage, QueryFailure> {
            let (q, o, r, p) = (format!("query={PR_CHECK_ROLLUP_QUERY}"), format!("owner={}", c.owner), format!("repo={}", c.repo), format!("pr={}", c.number));
            let mut args = vec!["api", "graphql", "-f", &q, "-f", &o, "-f", &r, "-F", &p];
            let extra = after.map(|a| format!("after={a}"));
            if let Some(e) = &extra { args.extend(["-f", e]); }
            let v = run_json(&self.gh_cmd, &args)?;
            let commits = arr(at(&v, &["data", "repository", "pullRequest", "commits", "nodes"])?, "commits.nodes")?;
            let Some(last) = commits.last() else { return Ok(RollupPage { checks: vec![], end_cursor: None }); };
            let commit = at(last, &["commit"])?;
            if commit.get("statusCheckRollup").is_none_or(Value::is_null) { return Ok(RollupPage { checks: vec![], end_cursor: None }); }
            let ctxs = obj(at(commit, &["statusCheckRollup", "contexts"])?, "contexts")?;
            let mut checks = Vec::new();
            for n in arr(ctxs.get("nodes").ok_or_else(|| missing("contexts.nodes", None))?, "contexts.nodes")? {
                if let Some(ch) = map_rollup_node(n)? { checks.push(ch); }
            }
            let page = obj(ctxs.get("pageInfo").ok_or_else(|| missing("contexts.pageInfo", None))?, "contexts.pageInfo")?;
            let has_next = page.get("hasNextPage").and_then(Value::as_bool).ok_or_else(|| missing("contexts.pageInfo.hasNextPage", page.get("hasNextPage")))?;
            let cursor = opt_str(page.get("endCursor").ok_or_else(|| missing("contexts.pageInfo.endCursor", None))?, "contexts.pageInfo.endCursor")?;
            Ok(RollupPage { checks, end_cursor: if has_next { cursor.filter(|c| !c.is_empty()) } else { None } })
        }
        fn review_thread_page(&mut self, c: &PrContext, after: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> {
            let (q, o, r, p) = (format!("query={REVIEW_THREADS_QUERY}"), format!("owner={}", c.owner), format!("repo={}", c.repo), format!("pr={}", c.number));
            let mut args = vec!["api", "graphql", "-f", &q, "-f", &o, "-f", &r, "-F", &p];
            let extra = after.map(|a| format!("after={a}"));
            if let Some(e) = &extra { args.extend(["-f", e]); }
            parse_review_thread_page(&run_json(&self.gh_cmd, &args)?)
        }
        fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> {
            let (q, o, r, p) = (format!("query={PR_COMMIT_STATUS_QUERY}"), format!("owner={}", c.owner), format!("repo={}", c.repo), format!("pr={}", c.number));
            let v = run_json(&self.gh_cmd, &["api", "graphql", "-f", &q, "-f", &o, "-f", &r, "-F", &p])?;
            arr(at(&v, &["data", "repository", "pullRequest", "commits", "nodes"])?, "commits.nodes")?.iter().enumerate().map(|(i, item)| {
                let cm = obj(at(item, &["commit"])?, &format!("commits[{i}].commit"))?;
                let oid = req_str(cm.get("oid").ok_or_else(|| missing(&format!("commits[{i}].oid"), None))?, &format!("commits[{i}].oid"))?;
                let rollup = cm.get("statusCheckRollup").ok_or_else(|| missing(&format!("commits[{i}].statusCheckRollup"), None))?;
                let state = if rollup.is_null() { None } else { opt_enum(at(rollup, &["state"])?, ROLLUP_STATES, &format!("commits[{i}].statusCheckRollup.state"))? };
                Ok(CommitRollup { oid, state })
            }).collect()
        }
    }
    pub fn resolve_checks(reader: &mut dyn GitHubReader, c: &PrContext) -> Result<CheckRead, QueryFailure> {
        let fast = reader.checks_fast_path(c)?;
        if let ChecksFastPath::Checks(checks) = &fast {
            if !checks.is_empty() { return Ok(CheckRead { source: "gh-pr-checks".into(), checks: checks.clone() }); }
        }
        let (mut checks, mut after) = (Vec::new(), None::<String>);
        loop {
            let page = reader.check_rollup_page(c, after.as_deref())?;
            checks.extend(page.checks);
            after = page.end_cursor;
            if after.is_none() { break; }
        }
        if !checks.is_empty() { return Ok(CheckRead { source: "graphql-rollup".into(), checks }); }
        let suffix = match fast {
            ChecksFastPath::Unusable { exit_code, stderr } => {
                let line = first_line(&stderr);
                if line.is_empty() { format!("fast path exit={exit_code}; GraphQL rollup was empty") }
                else { format!("fast path exit={exit_code}; GraphQL rollup was empty; {line}") }
            }
            ChecksFastPath::Checks(_) => "fast path and GraphQL rollup were empty".into(),
        };
        Err(QueryFailure { kind: "checks-unavailable".into(), retryable: true, detail: format!("could not read PR checks: {suffix}"), code: None, raw_value: None })
    }
    pub fn resolve_review_threads(reader: &mut dyn GitHubReader, c: &PrContext) -> Result<Vec<ReviewThread>, QueryFailure> {
        let (mut all, mut after) = (Vec::new(), None::<String>);
        loop {
            let page = reader.review_thread_page(c, after.as_deref())?;
            all.extend(page.threads);
            after = page.end_cursor;
            if after.is_none() { break; }
        }
        Ok(build_review_threads(&all))
    }
    pub fn resolve_context(reader: &mut dyn GitHubReader, owner: Option<&str>, repo: Option<&str>, pr: Option<u64>) -> Result<PrContext, QueryFailure> {
        if let (Some(o), Some(r), Some(n)) = (owner, repo, pr) {
            return Ok(PrContext { owner: o.into(), repo: r.into(), number: n });
        }
        if let Some(n) = pr {
            if let Some(origin) = reader.origin_repo()? {
                return Ok(PrContext { owner: owner.unwrap_or(&origin.owner).into(), repo: repo.unwrap_or(&origin.repo).into(), number: n });
            }
        }
        let inf = reader.current_pr(pr)?;
        Ok(PrContext { owner: owner.unwrap_or(&inf.owner).into(), repo: repo.unwrap_or(&inf.repo).into(), number: pr.unwrap_or(inf.number) })
    }
    pub fn order_stack(context: &PrContext, open: &[OpenPullRequest]) -> Vec<PrContext> {
        let by_num: BTreeMap<u64, &OpenPullRequest> = open.iter().map(|p| (p.number, p)).collect();
        let by_head: BTreeMap<&str, &OpenPullRequest> = open.iter().filter(|p| !p.is_cross_repository).map(|p| (p.head_ref_name.as_str(), p)).collect();
        let mut children: BTreeMap<&str, Vec<&OpenPullRequest>> = BTreeMap::new();
        for p in open { children.entry(p.base_ref_name.as_str()).or_default().push(p); }
        for v in children.values_mut() { v.sort_by_key(|p| p.number); }
        let Some(&start) = by_num.get(&context.number) else { return vec![context.clone()]; };
        let (mut down, mut seen, mut cur) = (Vec::new(), BTreeSet::from([start.number]), start);
        while let Some(&parent) = by_head.get(cur.base_ref_name.as_str()) {
            if !seen.insert(parent.number) { break; }
            down.push(parent);
            cur = parent;
        }
        let mut up = Vec::new();
        fn visit<'a>(p: &'a OpenPullRequest, ch: &BTreeMap<&str, Vec<&'a OpenPullRequest>>, seen: &mut BTreeSet<u64>, up: &mut Vec<&'a OpenPullRequest>) {
            if p.is_cross_repository { return; }
            if let Some(list) = ch.get(p.head_ref_name.as_str()) {
                for &child in list {
                    if seen.insert(child.number) { up.push(child); visit(child, ch, seen, up); }
                }
            }
        }
        visit(start, &children, &mut seen, &mut up);
        down.reverse();
        down.into_iter().chain(std::iter::once(start)).chain(up)
            .map(|p| PrContext { number: p.number, ..context.clone() }).collect()
    }
    pub fn discover_stack(reader: &mut dyn GitHubReader, context: &PrContext) -> Result<Vec<PrContext>, QueryFailure> {
        Ok(order_stack(context, &reader.open_pull_requests(&Repository { owner: context.owner.clone(), repo: context.repo.clone() })?))
    }
    pub fn assess_github_merge(merge_state_status: &str, head_rollup_state: Option<&str>) -> GitHubMergeAssessment {
        if merge_state_status == "BLOCKED" {
            if matches!(head_rollup_state, Some("ERROR" | "FAILURE")) {
                return GitHubMergeAssessment { kind: "refused".into(), basis: None, merge_state_status: merge_state_status.into(), head_rollup_state: head_rollup_state.map(str::to_owned) };
            }
            return GitHubMergeAssessment { kind: "allowed".into(), basis: Some("rollup".into()), merge_state_status: merge_state_status.into(), head_rollup_state: head_rollup_state.map(str::to_owned) };
        }
        GitHubMergeAssessment { kind: "allowed".into(), basis: Some("merge-state".into()), merge_state_status: merge_state_status.into(), head_rollup_state: head_rollup_state.map(str::to_owned) }
    }
    pub fn read_snapshot(reader: &mut dyn GitHubReader, context: &PrContext, include_pending_history: bool, _allow_draft: bool) -> Result<Value, QueryFailure> {
        let facts = reader.pull_request(context)?;
        if facts.state == "MERGED" || facts.merged_at.is_some() { return Ok(json!({"kind":"merged","context":context,"facts":facts})); }
        if facts.state == "CLOSED" { return Ok(json!({"kind":"closed","context":context,"facts":facts})); }
        let threads = resolve_review_threads(reader, context)?;
        let checks = resolve_checks(reader, context)?;
        let failed: Vec<_> = checks.checks.iter().filter(|c| c.kind == "failed").cloned().collect();
        let pending: Vec<_> = checks.checks.iter().filter(|c| c.kind == "pending").cloned().collect();
        let ci = if failed.is_empty() && !pending.is_empty() && !include_pending_history {
            json!({"kind":"ci-pending","source":checks.source,"all":checks.checks,"failed":[],"pending":pending,"hadPreviousPassingCi":false})
        } else {
            let commits = reader.commit_rollups(context)?;
            let head_state = facts.head_ref_oid.as_deref().and_then(|oid| commits.iter().find(|c| c.oid == oid).and_then(|c| c.state.as_deref()));
            let had_prev = commits.iter().any(|c| facts.head_ref_oid.as_deref() != Some(c.oid.as_str()) && c.state.as_deref() == Some("SUCCESS"));
            let gh = assess_github_merge(&facts.merge_state_status, head_state);
            if !failed.is_empty() {
                json!({"kind":"ci-failing","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":failed,"pending":pending,"github":gh})
            } else if gh.kind == "refused" {
                json!({"kind":"ci-github-rejected","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":[],"pending":pending,"github":gh})
            } else if !pending.is_empty() {
                json!({"kind":"ci-pending","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":[],"pending":pending})
            } else {
                json!({"kind":"ci-clean","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":[],"pending":[],"github":gh})
            }
        };
        let auto_running = checks.checks.iter().any(|c| c.kind == "pending" && AUTOMATION_TOKENS.iter().any(|t| c.name.to_ascii_lowercase().contains(t)));
        Ok(json!({"kind":"open","context":context,"facts":facts,"threads":threads,"ci":ci,"reviewAutomationRunning":auto_running}))
    }
    fn conflict_blocker(row: &Value) -> Option<Value> {
        (row["kind"] == "open" && (row["facts"]["mergeable"] == "CONFLICTING" || matches!(row["facts"]["mergeStateStatus"].as_str(), Some("DIRTY" | "CONFLICTING"))))
            .then(|| json!({"kind":"merge-conflicts","pr":row["context"],"facts":row["facts"]}))
    }
    fn thread_blocker(row: &Value) -> Option<Value> {
        (row["kind"] == "open" && row["threads"].as_array().is_some_and(|a| !a.is_empty()))
            .then(|| json!({"kind":"review-threads","pr":row["context"],"threads":row["threads"]}))
    }
    fn ci_blocker(row: &Value) -> Option<Value> {
        (row["kind"] == "open" && matches!(row["ci"]["kind"].as_str(), Some("ci-failing" | "ci-github-rejected")))
            .then(|| json!({"kind":"failing-checks","pr":row["context"],"ci":row["ci"]}))
    }
    fn gate_reason(row: &Value, allow_draft: bool) -> Option<&'static str> {
        if row["kind"] == "merged" { return None; }
        if row["kind"] == "closed" { return Some("closed-without-merge"); }
        if row["facts"]["isDraft"] == true && !allow_draft { return Some("draft-pr"); }
        (row["facts"]["reviewDecision"] == "CHANGES_REQUESTED").then_some("changes-requested")
    }
    fn gate_blocker(row: &Value, allow_draft: bool) -> Option<Value> {
        let reason = gate_reason(row, allow_draft)?;
        if reason == "draft-pr" && row["kind"] == "open" && row["ci"]["kind"] == "ci-pending" { return None; }
        Some(json!({"kind":"merge-gate","pr":row["context"],"reason":reason}))
    }
    fn ready_contrib(row: &Value, allow_draft: bool) -> Option<Value> {
        if row["kind"] == "merged" { return Some(json!({"kind":"merged-pr","context":row["context"],"mergedAt":row["facts"]["mergedAt"]})); }
        if row["kind"] != "open" || row["ci"]["kind"] != "ci-clean" || row["threads"].as_array().is_none_or(|a| !a.is_empty())
            || conflict_blocker(row).is_some() || gate_reason(row, allow_draft).is_some() { return None; }
        let draft = if row["facts"]["isDraft"] == true { "draft-allowed" } else { "not-draft" };
        Some(json!({"kind":"ready-pr","context":row["context"],"proof":{"mergeability":"clear","threads":[],"ci":row["ci"],"gate":{"state":"OPEN","reviewDecision":row["facts"]["reviewDecision"],"draft":draft}}}))
    }
    pub fn classify_pr(row: &Value, allow_draft: bool) -> Value {
        for b in [conflict_blocker(row), thread_blocker(row), ci_blocker(row), gate_blocker(row, allow_draft)] {
            if let Some(blocker) = b { return json!({"kind":"blocker","blocker":blocker}); }
        }
        if row["kind"] == "open" && row["ci"]["kind"] == "ci-pending" {
            return json!({"kind":"waiting","frontier":row["context"],"pending":row["ci"]["pending"]});
        }
        let pr = ready_contrib(row, allow_draft).unwrap_or_else(|| json!({"kind":"unknown"}));
        let kind = if pr["kind"] == "merged-pr" { "merged" } else { "ready" };
        json!({"kind":kind,"pr":pr})
    }
    pub fn select_tier_major_stack_decision(rows: &[Value], allow_draft: bool) -> Value {
        for tier in [conflict_blocker, thread_blocker, ci_blocker] {
            for r in rows { if let Some(b) = tier(r) { return json!({"kind":"blocker","blocker":b}); } }
        }
        for r in rows { if let Some(b) = gate_blocker(r, allow_draft) { return json!({"kind":"blocker","blocker":b}); } }
        for r in rows {
            if r["kind"] == "open" && r["ci"]["kind"] == "ci-pending" {
                return json!({"kind":"waiting","frontier":r["context"],"pending":r["ci"]["pending"]});
            }
        }
        let prs: Vec<_> = rows.iter().filter_map(|r| ready_contrib(r, allow_draft)).collect();
        json!({"kind":"clear","prs":prs})
    }
    pub fn query_backoff_seconds(interval: f64, failures: usize) -> f64 {
        (interval.max(60.0) * 2.0_f64.powi(failures.saturating_sub(1) as i32)).min(300.0)
    }
    pub fn create_queue_state(queue: Vec<PrContext>, now: f64) -> QueueState {
        QueueState { work: Some(QueueWork::WholeStackSweep(queue.clone())), queue, snapshots: BTreeMap::new(), next_sweep_at: now, frontier: None, last_wait_key: None, started_at: now }
    }
    fn ordered_rows(s: &QueueState) -> Vec<Value> { s.queue.iter().filter_map(|c| s.snapshots.get(&c.number).cloned()).collect() }
    fn active_rows(s: &QueueState) -> Vec<Value> { ordered_rows(s).into_iter().filter(|r| r["kind"] != "merged").collect() }
    pub fn plan_queue(mut state: QueueState, now: f64) -> QueueState {
        if state.work.is_some() { return state; }
        if state.snapshots.is_empty() || now >= state.next_sweep_at {
            let rem: Vec<_> = state.queue.iter().filter(|c| state.snapshots.get(&c.number).is_none_or(|r| r["kind"] != "merged")).cloned().collect();
            if !rem.is_empty() { state.work = Some(QueueWork::WholeStackSweep(rem)); return state; }
        }
        if let Some(row) = active_rows(&state).first() {
            if let Ok(front) = serde_json::from_value::<PrContext>(row["context"].clone()) {
                state.work = Some(QueueWork::FrontierPoll(front));
            }
        }
        state
    }
    pub fn apply_queue_snapshot(mut state: QueueState, snapshot: Value, now: f64, opts: &PollingOptions) -> Result<(QueueState, Option<Vec<Value>>), String> {
        let work = state.work.take().ok_or_else(|| "queue has no read in flight".to_owned())?;
        let num = snapshot["context"]["number"].as_u64().ok_or_else(|| "missing snapshot pr number".to_owned())?;
        state.snapshots.insert(num, snapshot);
        match work {
            QueueWork::FrontierPoll(_) => Ok((state, None)),
            QueueWork::WholeStackSweep(rem) => {
                if rem.first().map(|c| c.number) != Some(num) { return Err("snapshot does not match sweep head".into()); }
                if rem.len() > 1 {
                    state.work = Some(QueueWork::WholeStackSweep(rem[1..].to_vec()));
                    return Ok((state, None));
                }
                let rows = ordered_rows(&state);
                if rows.len() != state.queue.len() { return Err("sweep completed without every snapshot".into()); }
                state.next_sweep_at = now + opts.sweep_interval;
                Ok((state, Some(rows)))
            }
        }
    }
    fn deadline_passed(started: f64, opts: &PollingOptions, now: f64) -> bool { opts.timeout > 0.0 && now - started >= opts.timeout }
    pub fn evaluate_queue(state: &QueueState, now: f64, opts: &PollingOptions) -> Value {
        let active = active_rows(state);
        if active.is_empty() {
            let merged: Vec<_> = ordered_rows(state).into_iter().filter(|r| r["kind"] == "merged")
                .map(|r| json!({"kind":"merged-pr","context":r["context"],"mergedAt":r["facts"]["mergedAt"]})).collect();
            return json!({"kind":"complete","merged":merged});
        }
        let decision = select_tier_major_stack_decision(&active, opts.allow_draft);
        if decision["kind"] == "blocker" { return json!({"kind":"blocker","blocker":decision["blocker"]}); }
        let frontier = &active[0]["context"];
        let fnum = frontier["number"].as_u64().unwrap_or(0);
        if let Some(prev) = &state.frontier {
            if prev.number != fnum {
                return json!({"kind":"advance","merged":prev,"frontier":frontier,"remaining":active.len()});
            }
        }
        if deadline_passed(state.started_at, opts, now) {
            return json!({"kind":"timeout","frontier":frontier,"unmergedCount":active.len()});
        }
        let pending = (active[0]["kind"] == "open" && active[0]["ci"]["kind"] == "ci-pending").then(|| active[0]["ci"]["pending"].clone());
        let (reason, key) = match pending {
            Some(p) => {
                let len = p.as_array().map_or(0, Vec::len);
                (json!({"kind":"pending-checks","pending":p}), format!("pending:{fnum}:{len}"))
            }
            None => (json!({"kind":"merge-queue","unmergedCount":active.len()}), format!("queue:{fnum}:{}", active.len())),
        };
        let emit = state.last_wait_key.as_deref() != Some(key.as_str());
        json!({"kind":"waiting","frontier":frontier,"reason":reason,"emit":emit,"lastWaitKey":key})
    }
    pub(crate) fn stamp(clock: &dyn WatchClock, seq: &mut u64, mode: &str, mut body: Value) -> Value {
        *seq += 1;
        if let Some(m) = body.as_object_mut() {
            m.insert("schemaVersion".into(), json!(1));
            m.insert("sequence".into(), json!(*seq));
            m.insert("observedAt".into(), json!(clock.observed_at()));
            m.insert("mode".into(), json!(mode));
        }
        body
    }
    pub(crate) fn status_query_verdict(clock: &dyn WatchClock, seq: &mut u64, mode: &str, failures: usize, failure: &QueryFailure) -> Value {
        stamp(clock, seq, mode, json!({"kind":"BLOCKER","terminal":true,"exitCode":7,"blocker":{"kind":"status-query","failures":failures,"failure":failure}}))
    }
    fn blocker_verdict(clock: &dyn WatchClock, seq: &mut u64, mode: &str, blocker: Value) -> Value {
        let exit = match blocker["kind"].as_str() { Some("merge-conflicts") => 2, Some("review-threads") => 3, Some("failing-checks") => 4, _ => 6 };
        stamp(clock, seq, mode, json!({"kind":"BLOCKER","terminal":true,"exitCode":exit,"blocker":blocker}))
    }
    fn capped_sleep(clock: &mut dyn WatchClock, started: f64, opts: &PollingOptions, secs: f64) -> Result<(), String> {
        let d = if opts.timeout > 0.0 { secs.min((opts.timeout - (clock.now() - started)).max(0.0)) } else { secs };
        clock.sleep(d)
    }
    pub fn run_simple(reader: &mut dyn GitHubReader, clock: &mut dyn WatchClock, emit: &mut dyn FnMut(Value), contexts: &[PrContext], mode: &str, status_only: bool, opts: &PollingOptions) -> Result<Value, String> {
        let (started, mut seq, mut failures) = (clock.now(), 0_u64, 0_usize);
        loop {
            let step = (|| -> Result<Vec<Value>, QueryFailure> {
                contexts.iter().map(|c| read_snapshot(reader, c, true, opts.allow_draft)).collect()
            })();
            let rows = match step {
                Ok(r) => { failures = 0; r }
                Err(f) => {
                    failures += 1;
                    if !f.retryable || failures >= opts.max_query_errors { return Ok(status_query_verdict(clock, &mut seq, mode, failures, &f)); }
                    let retry = query_backoff_seconds(opts.interval, failures);
                    emit(stamp(clock, &mut seq, mode, json!({"kind":"RETRY","terminal":false,"failure":f,"consecutiveFailures":failures,"retryInSeconds":retry})));
                    if deadline_passed(started, opts, clock.now()) {
                        return Ok(stamp(clock, &mut seq, mode, json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"status-unavailable","failure":f}})));
                    }
                    capped_sleep(clock, started, opts, retry)?;
                    continue;
                }
            };
            if status_only { return Ok(stamp(clock, &mut seq, mode, json!({"kind":"STATUS","terminal":true,"exitCode":0,"reason":"status-only","rows":rows}))); }
            if mode == "stack" { emit(stamp(clock, &mut seq, mode, json!({"kind":"STATUS","terminal":false,"reason":"poll","rows":rows}))); }
            let dec = if mode == "single" { classify_pr(&rows[0], opts.allow_draft) } else { select_tier_major_stack_decision(&rows, opts.allow_draft) };
            match dec["kind"].as_str() {
                Some("blocker") => return Ok(blocker_verdict(clock, &mut seq, mode, dec["blocker"].clone())),
                Some("ready" | "merged") => return Ok(stamp(clock, &mut seq, mode, json!({"kind":"READY","terminal":true,"exitCode":0,"scope":{"kind":"single","pr":dec["pr"]}}))),
                Some("clear") => return Ok(stamp(clock, &mut seq, mode, json!({"kind":"READY","terminal":true,"exitCode":0,"scope":{"kind":"stack","prs":dec["prs"]}}))),
                _ => {
                    emit(stamp(clock, &mut seq, mode, json!({"kind":"WAITING","terminal":false,"frontier":dec["frontier"],"reason":{"kind":"pending-checks","pending":dec["pending"]}})));
                    if deadline_passed(started, opts, clock.now()) {
                        return Ok(stamp(clock, &mut seq, mode, json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"pending-checks","pending":dec["pending"]}})));
                    }
                    capped_sleep(clock, started, opts, opts.interval)?;
                }
            }
        }
    }
    pub fn run_queued(reader: &mut dyn GitHubReader, clock: &mut dyn WatchClock, emit: &mut dyn FnMut(Value), contexts: &[PrContext], opts: &PollingOptions) -> Result<Value, String> {
        let (started, mut seq, mut failures) = (clock.now(), 0_u64, 0_usize);
        let mut state = create_queue_state(contexts.to_vec(), started);
        emit(stamp(clock, &mut seq, "queued-stack", json!({"kind":"QUEUE","terminal":false,"queue":contexts})));
        loop {
            state = plan_queue(state, clock.now());
            let Some(work) = state.work.clone() else {
                let ev = evaluate_queue(&state, clock.now(), opts);
                return Ok(stamp(clock, &mut seq, "queued-stack", json!({"kind":"COMPLETE","terminal":true,"exitCode":0,"queue":state.queue,"merged":ev["merged"]})));
            };
            let target = match &work { QueueWork::WholeStackSweep(r) => &r[0], QueueWork::FrontierPoll(f) => f };
            let snap = match read_snapshot(reader, target, false, opts.allow_draft) {
                Ok(s) => { failures = 0; s }
                Err(f) => {
                    failures += 1;
                    if !f.retryable || failures >= opts.max_query_errors { return Ok(status_query_verdict(clock, &mut seq, "queued-stack", failures, &f)); }
                    let retry = query_backoff_seconds(opts.interval, failures);
                    emit(stamp(clock, &mut seq, "queued-stack", json!({"kind":"RETRY","terminal":false,"failure":f,"consecutiveFailures":failures,"retryInSeconds":retry})));
                    if deadline_passed(started, opts, clock.now()) {
                        return Ok(stamp(clock, &mut seq, "queued-stack", json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"status-unavailable","failure":f}})));
                    }
                    capped_sleep(clock, started, opts, retry)?;
                    continue;
                }
            };
            let (next, completed) = apply_queue_snapshot(state, snap, clock.now(), opts)?;
            state = next;
            if let Some(rows) = completed {
                emit(stamp(clock, &mut seq, "queued-stack", json!({"kind":"STATUS","terminal":false,"reason":"whole-stack-sweep","rows":rows})));
            }
            if state.work.is_some() { continue; }
            let ev = evaluate_queue(&state, clock.now(), opts);
            match ev["kind"].as_str() {
                Some("complete") => return Ok(stamp(clock, &mut seq, "queued-stack", json!({"kind":"COMPLETE","terminal":true,"exitCode":0,"queue":state.queue,"merged":ev["merged"]}))),
                Some("blocker") => return Ok(blocker_verdict(clock, &mut seq, "queued-stack", ev["blocker"].clone())),
                Some("advance") => {
                    state.frontier = serde_json::from_value(ev["frontier"].clone()).ok();
                    state.last_wait_key = None;
                    emit(stamp(clock, &mut seq, "queued-stack", json!({"kind":"ADVANCE","terminal":false,"merged":ev["merged"],"frontier":ev["frontier"],"remaining":ev["remaining"]})));
                }
                Some("timeout") => return Ok(stamp(clock, &mut seq, "queued-stack", json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"queued-stack","frontier":ev["frontier"],"unmergedCount":ev["unmergedCount"]}}))),
                _ => {
                    state.frontier = serde_json::from_value(ev["frontier"].clone()).ok();
                    state.last_wait_key = ev["lastWaitKey"].as_str().map(str::to_owned);
                    if ev["emit"] == true {
                        emit(stamp(clock, &mut seq, "queued-stack", json!({"kind":"WAITING","terminal":false,"frontier":ev["frontier"],"reason":ev["reason"]})));
                    }
                    capped_sleep(clock, started, opts, opts.interval)?;
                }
            }
        }
    }
}
