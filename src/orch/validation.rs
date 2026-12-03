use crate::{
    base::{self, proc::ShellRun, Failure, Res},
    storage::{self, Class, Lease, Ledger, Owner},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[path = "evidence/blast.rs"]
pub(crate) mod blast;
#[path = "evidence/full.rs"]
mod full;
#[path = "evidence/gates.rs"]
pub(crate) mod gates;
#[path = "evidence/toolchain_id.rs"]
mod toolchain_id;
pub use blast::caller_verify_targets;
pub(crate) use full::require_integration_suite;
pub use full::{
    done_gate, fulltest, fulltest_command_budget, fulltest_with_linux_runner, integration_gate, FullTestRecord,
    CI_FULL_PROVENANCE, LINUX_RUNNER,
};

pub(crate) const VALIDATION_COMMAND_TIMEOUT: Duration = Duration::from_secs(1800);
pub use gates::{
    break_is_tolerated, check_legacy_symbols, check_module_red, check_parity,
    check_perf_ceiling_claim, classify_babysit_blockers, classify_failure, record_ci_observation,
    record_module_red, record_parity_baseline, record_requirement, requirements,
    run_regression_lane, BabysitPlan,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationKey {
    pub tree: String,
    pub command: String,
    pub toolchain: String,
    pub contract_rev: String,
    pub platform: String,
}
pub fn lookup(store: &Path, k: &ValidationKey) -> Res<Option<Value>> {
    let key = serde_json::to_value(k).map_err(invalid)?;
    let Some(row) = load_rows(&store.join("evidence/accept.jsonl"))?
        .into_iter()
        .rfind(|row| row["v"] == 1 && row["key"] == key)
    else {
        return Ok(None);
    };
    if row["result"] != "pass" || row["exit"] != 0 {
        return Ok(None);
    }
    let Some(hash) = row["log_sha256"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return Err(invalid("ACCEPT pass has no valid log digest"));
    };
    let log = fs::read_to_string(store.join("evidence/accept-logs").join(hash)).map_err(io)?;
    if digest(log.as_bytes()) != hash {
        return Err(invalid("ACCEPT log digest changed"));
    }
    Ok(Some(
        json!({"exit_code": 0, "output": log, "timed_out": false}),
    ))
}
pub fn lanes() -> usize {
    2
}
const BUILD_LANES_DIR: &str = "build-lanes";

pub fn lane_target(lane: usize) -> Res<PathBuf> {
    Ok(build_lane_home(lane)?.join(BUILD_LANES_DIR).join(lane.to_string()))
}

fn build_lane_home(lane: usize) -> Res<PathBuf> {
    match base::configured_data_home()? {
        Some(home) => Ok(home),
        None => {
            let home = base::axiom_home()?;
            eprintln!("build lane {lane}: AXIOM_DATA_HOME and CLAUDE_PLUGIN_DATA are unset or empty; using config home for build-lanes");
            Ok(home)
        }
    }
}

pub(super) struct BuildLaneLease {
    _ledger: Lease,
    _slot: File,
}

/// Waits for the slot lock of the numbered lane `target` that `lease_build_lane` takes, for
/// a build there that is not an evidence run (the merge queue's check).
pub(super) fn hold_lane_slot(store: &Path, target: &Path) -> Res<File> {
    storage::lane::wait_for_build_lock(Some(store), &target.with_extension("lock"), false)
}

pub(super) fn lease_build_lane(
    store: &Path,
    repo: &Path,
    module: &str,
    env: &mut Vec<(String, String)>,
) -> Res<Option<(usize, BuildLaneLease)>> {
    if !repo.join("Cargo.toml").try_exists().map_err(io)? {
        return Ok(None);
    }
    let count = lanes();
    let preferred = usize::from(Sha256::digest(module.as_bytes())[0]) % count;
    let home = std::path::absolute(build_lane_home(preferred)?).map_err(io)?;
    let home = storage::ledger::normalize(&home);
    let pool = home.join(BUILD_LANES_DIR);
    fs::create_dir_all(&pool).map_err(io)?;
    let ledger = Ledger::open(&home)?;
    let owner = Owner {
        project: storage::SYSTEM_PROJECT.into(),
        wish: None,
    };
    let meta = json!({"lane": true});
    let mut slots = Vec::with_capacity(count);
    for offset in 0..count {
        let number = (preferred + offset) % count;
        let target = pool.join(number.to_string());
        let normalized = storage::ledger::normalize(&target);
        let same_path = if cfg!(windows) {
            normalized.as_os_str().eq_ignore_ascii_case(target.as_os_str())
        } else {
            normalized == target
        };
        if !same_path {
            return Err(invalid(format!(
                "build lane resolves to another path: {}",
                target.display()
            )));
        }
        if target.try_exists().map_err(io)? && ledger.get(&target)?.is_none() {
            fs::create_dir_all(&target).map_err(io)?;
            ledger.register(&target, Class::BuildCache, &owner, meta.clone())?;
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(target.with_extension("lock"))
            .map_err(io)?;
        slots.push((number, target, lock));
    }
    let chosen = storage::lane::wait_for_slot(Some(store), &pool, || {
        for (index, (_, _, lock)) in slots.iter().enumerate() {
            match lock.try_lock() {
                Ok(()) => return Ok(index),
                Err(TryLockError::WouldBlock) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(TryLockError::WouldBlock)
    })?;
    let (number, target, slot) = slots.swap_remove(chosen);
    let lease = ledger.lease(&target)?;
    fs::create_dir_all(&target).map_err(io)?;
    ledger.register(&target, Class::BuildCache, &owner, meta)?;
    env.push(("CARGO_TARGET_DIR".into(), target.to_string_lossy().into_owned()));
    Ok(Some((number, BuildLaneLease { _ledger: lease, _slot: slot })))
}

pub fn run_once(
    store: &Path,
    k: &ValidationKey,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    run_once_checked(store, k, &|_| Ok(true), run)
}

struct Flight {
    path: PathBuf,
    owner: String,
}

impl Flight {
    fn reserve(path: PathBuf) -> Res<Self> {
        fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
        let start = Instant::now();
        loop {
            let guard = acquire(&path.with_extension("lock"))?;
            let holder = match fs::read_to_string(&path) {
                Ok(s) => Some(s),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(io(e)),
            };
            if holder.as_deref().is_none_or(|s| {
                s.split(':')
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_some_and(|pid| !base::proc::pid_alive(pid))
            }) {
                let owner = format!("{}:{}:{}", std::process::id(), now_ms(), base::unique());
                base::atomic_write(&path, owner.as_bytes()).map_err(io)?;
                return Ok(Self { path, owner });
            }
            drop(guard);
            if start.elapsed() >= Duration::from_secs(3660) {
                return Err(Failure::new(
                    "lock_timeout",
                    format!(
                        "{}: holder {holder:?}, waited {} ms",
                        path.display(),
                        start.elapsed().as_millis()
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        if let Ok(_guard) = acquire(&self.path.with_extension("lock")) {
            if fs::read_to_string(&self.path).is_ok_and(|v| v == self.owner) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

pub fn run_once_checked(
    store: &Path,
    k: &ValidationKey,
    still_valid: &dyn Fn(&ValidationKey) -> Res<bool>,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    run_once_with_reuse(store, k, still_valid, &|_| Ok(true), run)
}

pub(super) fn run_once_with_reuse(
    store: &Path,
    k: &ValidationKey,
    still_valid: &dyn Fn(&ValidationKey) -> Res<bool>,
    reuse: &dyn Fn(&Value) -> Res<bool>,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    let validate = || {
        if still_valid(k)? {
            Ok(())
        } else {
            Err(Failure::new(
                "validation_key_stale",
                "The ACCEPT key changed; recompute it",
            ))
        }
    };
    let lock_path = store
        .join("evidence/reservations")
        .join(digest(&serde_json::to_vec(k).map_err(invalid)?));
    let _flight = Flight::reserve(lock_path)?;
    let publish = store.join("evidence/accept.publish");
    if lookup(store, k)?.is_some() {
        let _commit = Flight::reserve(publish.clone())?;
        if let Some(result) = lookup(store, k)? {
            validate()?;
            if reuse(&result)? {
                return Ok(result);
            }
        }
    }
    let mut retried = false;
    let mut original_failure = None;
    loop {
        validate()?;
        let started = now_ms();
        let value = run()?;
        let exit = value["exit_code"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| invalid("ACCEPT result is missing an exit code"))?;
        let log = value["output"]
            .as_str()
            .ok_or_else(|| invalid("ACCEPT result is missing output"))?;
        let timeout = value["timed_out"]
            .as_bool()
            .ok_or_else(|| invalid("ACCEPT result is missing timeout status"))?;
        let hash = digest(log.as_bytes());
        let failed = exit != 0 || timeout;
        let cause = gates::infra_signature(log, timeout)
            .filter(|_| failed)
            .map(|signature| (exit, signature));
        let infra = value["class"] == "infra" || cause.is_some();
        let repeated = cause.is_some() && cause == original_failure;
        let class = if infra && !repeated {
            Some("infra")
        } else if infra || failed {
            Some("real")
        } else {
            None
        };
        let result = if class == Some("infra") {
            "infra"
        } else if exit == 0 && !infra {
            "pass"
        } else {
            "fail"
        };
        let log_dir = store.join("evidence/accept-logs");
        fs::create_dir_all(&log_dir).map_err(io)?;
        let log_path = log_dir.join(&hash);
        if !log_path.is_file() {
            base::atomic_write(&log_path, log.as_bytes()).map_err(io)?;
        }
        let _commit = Flight::reserve(publish.clone())?;
        validate()?;
        append_owned(
            &store.join("evidence/accept.jsonl"),
            &json!({
                "v": 1, "key": k, "result": result, "exit": exit, "started_ms": started,
                "ended_ms": now_ms(), "lane": value["lane"], "log_sha256": hash,
                "class": class
            }),
        )?;
        if !infra || retried {
            return Ok(value);
        }
        original_failure = cause;
        retried = true;
    }
}
pub fn key_for(store: &Path, module: &str, repo: &Path) -> Res<ValidationKey> {
    key_with(store, module, repo, None)
}

/// The key as it is now, taking the toolchain from `known` instead of asking rustc and cargo again.
pub(crate) fn key_with_toolchain(store: &Path, module: &str, repo: &Path, known: &str) -> Res<ValidationKey> {
    key_with(store, module, repo, Some(known))
}

fn key_with(store: &Path, module: &str, repo: &Path, known: Option<&str>) -> Res<ValidationKey> {
    let m = module_spec(store, module)?;
    if store.join("units.tsv").try_exists().map_err(io)? {
        for unit in super::read_units(store)?
            .iter()
            .filter(|u| u.track == module && u.superseded_by().is_none())
        {
            gates::check_unit_ceiling(store, repo, &unit.id)?;
        }
    }
    let (tree, toolchain) = match known {
        Some(known) => (tree_for(repo, &m.paths)?, known.to_owned()),
        None => match toolchain_id::lookup(store, repo)? {
            toolchain_id::Lookup::Known(known) => (tree_for(repo, &m.paths)?, known),
            toolchain_id::Lookup::Unknown(miss) => {
                #[cfg(test)]
                toolchain_reads::add();
                let (tree, read) = std::thread::scope(|scope| {
                    let toolchain = scope.spawn(|| toolchain(repo));
                    let tree = tree_for(repo, &m.paths);
                    let toolchain = toolchain.join().map_err(|_| invalid("could not identify the toolchain: worker panicked"));
                    Ok::<_, Failure>((tree?, toolchain??))
                })?;
                (tree, miss.record(store, read)?)
            }
        },
    };
    Ok(ValidationKey {
        tree,
        command: m.accept_command,
        toolchain,
        contract_rev: digest(m.contract.as_bytes()),
        platform: std::env::consts::OS.to_string(),
    })
}

pub(crate) fn module_spec(store: &Path, module: &str) -> Res<super::Module> {
    let map = crate::base::read_view::read_to_string(store.join("modules.md")).map_err(io)?;
    super::parse_map(&map)
        .map_err(invalid)?
        .modules
        .into_iter()
        .find(|m| m.id == module)
        .ok_or_else(|| Failure::new("not_found", format!("module {module} not found")))
}

pub(crate) fn tree_for(repo: &Path, paths: &[String]) -> Res<String> {
    let tree = super::snapshot(repo, paths);
    if tree.is_empty() {
        Err(invalid("could not snapshot candidate tree"))
    } else {
        Ok(tree)
    }
}

#[cfg(test)]
pub(crate) mod toolchain_reads {
    use std::cell::Cell;
    thread_local! {
        static READS: Cell<usize> = const { Cell::new(0) };
    }
    pub(crate) fn add() {
        READS.with(|reads| reads.set(reads.get() + 1));
    }
    /// Toolchain identifications (rustc -V and cargo -V) this thread's keys made since the last call.
    pub(crate) fn take() -> usize {
        READS.with(|reads| reads.replace(0))
    }
}

fn toolchain(repo: &Path) -> Res<String> {
    let version = |program| -> Res<String> {
        let output = base::proc::cmd(program)
            .current_dir(repo)
            .arg("-V")
            .output()
            .map_err(io)?;
        if !output.status.success() || output.stdout.is_empty() {
            return Err(invalid(format!("could not identify {program} toolchain")));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    let (rustc, cargo) = std::thread::scope(|scope| {
        let cargo = scope.spawn(|| version("cargo"));
        let rustc = version("rustc");
        let cargo = cargo.join().map_err(|_| invalid("could not identify cargo toolchain: worker panicked"));
        (rustc, cargo)
    });
    Ok(format!("{}; {}", rustc?, cargo??))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn io(error: std::io::Error) -> Failure {
    Failure::new("io", error.to_string())
}
fn invalid(error: impl std::fmt::Display) -> Failure {
    Failure::new("invalid_validation", error.to_string())
}

fn acquire(path: &Path) -> Res<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io)?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io)?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(error)) => return Err(io(error)),
            Err(TryLockError::WouldBlock) if started.elapsed() >= Duration::from_secs(30) => {
                return Err(Failure::new(
                    "lock_timeout",
                    format!("waiting for {}", path.display()),
                ))
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
}

fn load_rows(path: &Path) -> Res<Vec<Value>> {
    match fs::read_to_string(path) {
        Ok(text) => text
            .lines()
            .filter(|s| !s.trim().is_empty())
            .map(|s| serde_json::from_str(s).map_err(invalid))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io(e)),
    }
}

pub(crate) fn append_row(path: &Path, row: &Value) -> Res<()> {
    let _lock = acquire(&path.with_extension("lock"))?;
    append_owned(path, row)
}

fn append_owned(path: &Path, row: &Value) -> Res<()> {
    let mut text = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(io(e)),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&row.to_string());
    text.push('\n');
    base::atomic_write(path, text.as_bytes()).map_err(io)
}

pub(crate) fn check_build_env(_repo: &Path, _env: &[(String, String)]) -> Res<()> {
    #[cfg(windows)]
    {
        let path_for = |name: &str| {
            _env.iter()
                .rfind(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| OsString::from(value))
                .or_else(|| std::env::var_os(name))
                .map(|path| _repo.join(path))
        };
        let target = path_for("CARGO_TARGET_DIR")
            .or_else(|| path_for("CARGO_BUILD_TARGET_DIR"))
            .unwrap_or_else(|| _repo.join("target"));
        check_build_space(&target)?;
        if let Some(build) = path_for("CARGO_BUILD_BUILD_DIR").filter(|path| *path != target) {
            check_build_space(&build)?;
        }
    }
    Ok(())
}

pub(crate) fn check_build_space(_target: &Path) -> Res<()> {
    #[cfg(windows)]
    check_build_space_with(_target, &*storage::preflight::os_probe())?;
    Ok(())
}

#[cfg(windows)]
fn check_build_space_with(target: &Path, probe: &dyn storage::preflight::Probe) -> Res<()> {
    const GIB: u64 = 1024 * 1024 * 1024;
    const REQUIRED_GIB: u64 = 100;
    let path = target.display();
    let query_error = |e: Failure| {
        Failure::new(
            &e.kind,
            format!("cannot check disk space for build path {path}: {}", e.message),
        )
    };
    let volume = probe.volume(target).map_err(query_error)?;
    let free = probe.free_bytes(target).map_err(query_error)?;
    if free < REQUIRED_GIB * GIB {
        return Err(Failure::new(
            "disk_space",
            format!(
                "build path {path} on volume {volume} has {:.1} GiB available ({free} bytes), {REQUIRED_GIB} GiB required",
                free as f64 / GIB as f64,
            ),
        ));
    }
    Ok(())
}

#[cfg(all(test, windows))]
#[path = "evidence/build_space_tests.rs"]
mod build_space_tests;

fn runtime_paths(home: &Path, explicit: Option<OsString>) -> Vec<PathBuf> {
    let dir = base::laya_dir(home);
    let router = fs::read(dir.join("router.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| {
            value["runtime_lib"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        });
    let name = match std::env::consts::OS {
        "windows" => "onnxruntime.dll",
        "macos" => "libonnxruntime.dylib",
        _ => "libonnxruntime.so",
    };
    explicit
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .chain(router)
        .chain(std::iter::once(dir.join("runtime").join(name)))
        .collect()
}

pub(crate) fn isolated_env(dir: &Path, repo: &Path) -> Res<(Vec<(String, String)>, Value)> {
    scratch_environment(
        dir,
        repo,
        &base::axiom_home()?,
        std::env::var_os("AXIOM_LAYA_ORT_LIB"),
    )
}

pub fn scratch_environment(
    dir: &Path,
    repo: &Path,
    parent_home: &Path,
    explicit: Option<OsString>,
) -> Res<(Vec<(String, String)>, Value)> {
    let mut env = base::proc::scratch_env(dir).map_err(io)?;
    let dir = std::path::absolute(dir).map_err(io)?;
    env.push(("AXIOM_HOME".into(), dir.to_string_lossy().into_owned()));
    let paths = runtime_paths(parent_home, explicit);
    let runtime = paths
        .iter()
        .map(|path| {
            if path.is_absolute() {
                path.clone()
            } else {
                repo.join(path)
            }
        })
        .find(|path| path.is_file());
    env.push((
        "AXIOM_LAYA_ORT_LIB".into(),
        runtime
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ));
    let receipt = match runtime {
        Some(path) => json!({"ort_runtime": "resolved", "path": path}),
        None => json!({"ort_runtime": "missing", "paths_tried": paths}),
    };
    Ok((env, receipt))
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableCommand {
    pub text: String,
    pub steps: Vec<Vec<String>>,
}
pub fn parse_portable(text: &str) -> Res<PortableCommand> {
    let syntax = || invalid("expected words and double-quoted words joined by &&");
    let mut chars = text.chars().peekable();
    let mut steps = vec![Vec::new()];
    let mut quoted = false;
    let mut word = String::new();
    let mut started = false;
    let finish_word = |step: &mut Vec<String>, word: &mut String, started: &mut bool| {
        if *started {
            step.push(std::mem::take(word));
            *started = false;
        }
    };
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ' ' | '\t' if !quoted => {
                finish_word(steps.last_mut().unwrap(), &mut word, &mut started)
            }
            '&' if !quoted && chars.next_if_eq(&'&').is_some() => {
                let step = steps.last_mut().unwrap();
                finish_word(step, &mut word, &mut started);
                if step.is_empty() {
                    return Err(syntax());
                }
                steps.push(Vec::new());
            }
            '$' | '%' | '!' | '`' | '\'' | '\\' | '|' | '<' | '>' | ';' | '&' | '^' | '(' | ')'
            | '*' | '?' | '[' | ']' | '~' | '#'
                if !quoted || matches!(ch, '$' | '%' | '!' | '`' | '\\') =>
            {
                return Err(syntax())
            }
            c if c.is_control() => return Err(syntax()),
            _ => {
                word.push(ch);
                started = true;
            }
        }
    }
    finish_word(steps.last_mut().unwrap(), &mut word, &mut started);
    if quoted
        || steps.iter().any(|step| {
            step.first()
                .is_none_or(|p| p.is_empty() || p.contains('=') || p.eq_ignore_ascii_case("cd"))
        })
    {
        return Err(syntax());
    }
    Ok(PortableCommand {
        text: text.to_string(),
        steps,
    })
}
pub fn run_portable(
    cmd: &PortableCommand,
    cwd: &Path,
    timeout: Duration,
    env: &[(String, String)],
) -> Res<ShellRun> {
    run_portable_text(&cmd.text, cwd, timeout, env)
}

fn posix_shell() -> PathBuf {
    #[cfg(windows)]
    if let Some(path) = std::env::var_os("PATH") {
        for bin in std::env::split_paths(&path).filter(|dir| dir.join("git.exe").is_file()) {
            for root in bin.ancestors().skip(1).take(2) {
                let shell = root.join("usr/bin/sh.exe");
                if shell.is_file() {
                    return shell;
                }
            }
        }
    }
    PathBuf::from("sh")
}

pub(crate) fn run_portable_text(
    text: &str,
    cwd: &Path,
    timeout: Duration,
    env: &[(String, String)],
) -> Res<ShellRun> {
    use std::process::Stdio;
    let command = parse_portable(text)?;
    let script = command
        .steps
        .iter()
        .map(|step| {
            step.iter()
                .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(" && ");
    let mut shell = base::proc::cmd(posix_shell());
    shell
        .args(["-c", &script])
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = base::proc::spawn_group(&mut shell).map_err(|e| {
        Failure::new(
            "process",
            format!("could not start the portable sh runner: {e}"),
        )
    })?;
    let run = base::proc::capture(child, timeout)?;
    let mut bytes = run.stdout;
    bytes.extend(run.stderr);
    let mut output = String::from_utf8_lossy(&bytes).replace('\0', "");
    if run.holders_ended {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(base::proc::HOLDERS_ENDED_NOTE);
        output.push('\n');
    }
    Ok(ShellRun {
        exit_code: run.exit_code,
        output,
        timed_out: run.timed_out,
    })
}

pub fn runtime_lookup_paths(home: &Path, explicit: Option<OsString>) -> Vec<PathBuf> {
    runtime_paths(home, explicit)
}

pub fn verify_reuse_accept(
    store: &Path,
    module: &str,
    repo: &Path,
    command: &str,
) -> Res<Option<Value>> {
    verify_reuse_for_tree(store, module, repo, command, None)
}

pub(crate) fn verify_reuse_for_tree(
    store: &Path,
    module: &str,
    repo: &Path,
    command: &str,
    unit_tree: Option<&str>,
) -> Res<Option<Value>> {
    let key = key_for(store, module, repo)?;
    if key.command.trim() != command.trim() || unit_tree.is_some_and(|tree| tree != key.tree) {
        return Ok(None);
    }
    let pass = lookup(store, &key)?;
    if pass.is_some() && key_for(store, module, repo)? != key {
        return Err(Failure::new(
            "validation_key_stale",
            "ACCEPT key changed during VERIFY",
        ));
    }
    Ok(pass)
}

pub type LinuxRunner = fn(&Path, &str, Duration) -> Res<ShellRun>;
