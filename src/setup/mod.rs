use crate::base::{self, proc, Failure, Res};
use crate::storage::preflight::{self, Kind, Reservation};
use crate::storage::Owner;
use crate::verify_harness::{self, resolved_path};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs, io,
    path::{Component, Path, PathBuf},
    process::{Child, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

pub const MANIFEST: &str = ".axiom/setup.json";

mod verification;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Step {
    pub id: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub timeout_s: u64,
    pub plan_independent: bool,
    pub cache_dirs: Vec<String>,
    pub builtin: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StepStatus {
    pub id: String,
    pub state: String,
    pub pid: Option<u32>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub exit_code: Option<i32>,
    pub scratch: PathBuf,
    pub reason: Option<String>,
}

fn failure(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
fn invalid(e: impl std::fmt::Display) -> Failure {
    Failure::new("invalid_argument", e.to_string())
}

fn storage_context(store: &Path) -> Res<(PathBuf, Owner)> {
    let name = base::wish_of_store(store);
    let wish = base::is_wish_id(&name).then_some(name);
    let project = if wish.is_some() {
        store.parent().unwrap_or(store)
    } else {
        store
    };
    let home = match project
        .parent()
        .filter(|path| path.file_name().is_some_and(|name| name == "orchestrate"))
        .and_then(Path::parent)
    {
        Some(home) => home.to_path_buf(),
        None => base::axiom_home()?,
    };
    Ok((
        home,
        Owner {
            project: base::wish_of_store(project),
            wish,
        },
    ))
}

fn scratch_dir(store: &Path, id: &str) -> PathBuf {
    store.join("scratch").join("setup").join(id)
}

fn reserve_step(
    store: &Path,
    repo: &Path,
    home: &Path,
    owner: &Owner,
    kind: Kind,
    state: &mut StepStatus,
) -> Res<Option<Reservation>> {
    let policy = crate::storage::Policy::load(home)?;
    let need = preflight::need(&policy, kind, None, Some(repo), Some(&state.id))?;
    let probe = preflight::os_probe();
    match preflight::reserve(home, probe.as_ref(), &policy, repo, kind, need, std::process::id(), &state.id)? {
        Ok(reservation) => Ok(Some(reservation)),
        Err(check) => {
            state.state = "paused".into();
            state.reason = Some(format!("disk_space: {}", check.line()));
            write_state(store, state)?;
            crate::storage::ensure_dir(home, &store.join("reports"), crate::storage::Class::Evidence, owner)?;
            preflight::notify_paused(
                store,
                preflight::EVENT_PREFLIGHT_PAUSED,
                &check,
                serde_json::json!({"step": state.id}),
            )?;
            Ok(None)
        }
    }
}

/// Builtins determined without parsing project configuration.
pub fn builtin_steps(repo: &Path) -> Vec<Step> {
    let mut steps = vec![builtin_step("index", &["git", "ls-files", "-z"])];
    if repo.join("Cargo.toml").exists() {
        steps.push(builtin_step("cargo-fetch", &["cargo", "fetch", "--locked"]));
    }
    steps
}

fn builtin_step(id: &str, argv: &[&str]) -> Step {
    Step {
        id: id.into(),
        argv: argv.iter().map(|arg| (*arg).into()).collect(),
        cwd: ".".into(),
        timeout_s: default_timeout(),
        plan_independent: true,
        cache_dirs: vec![],
        builtin: true,
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: u64,
    steps: Vec<serde_json::Value>,
}
#[derive(Deserialize)]
struct RawStep {
    id: String,
    argv: Vec<String>,
    #[serde(default = "default_cwd")]
    cwd: String,
    #[serde(default = "default_timeout")]
    timeout_s: u64,
    #[serde(default)]
    plan_independent: bool,
    #[serde(default)]
    cache_dirs: Vec<String>,
}
fn default_cwd() -> String {
    ".".into()
}
pub(crate) fn default_timeout() -> u64 {
    600
}
fn relative(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

pub fn load_steps(repo: &Path) -> Res<(Vec<Step>, Vec<String>)> {
    load_steps_for(repo, verify_harness::setup_available(repo)?)
}

fn load_steps_for(repo: &Path, include_verification: bool) -> Res<(Vec<Step>, Vec<String>)> {
    let mut steps = builtin_steps(repo);
    if include_verification {
        steps.push(builtin_step(verification::ID, &[]));
    }
    let bytes = match fs::read(repo.join(MANIFEST)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((steps, vec![])),
        Err(e) => return Err(invalid(e)),
    };
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(invalid)?;
    if manifest.version != 1 {
        return Err(invalid("unsupported setup manifest version"));
    }
    let root = fs::canonicalize(repo).map_err(invalid)?;
    let mut seen = HashSet::new();
    let mut warnings = Vec::new();
    for value in manifest.steps {
        let raw: RawStep = match serde_json::from_value(value) {
            Ok(raw) => raw,
            Err(e) => {
                warnings.push(format!("invalid step: {e}"));
                continue;
            }
        };
        let problem = if base::require_slug("id", &raw.id).is_err() {
            Some("invalid id")
        } else if raw.id == verification::ID {
            Some("reserved builtin id")
        } else if !seen.insert(raw.id.clone()) {
            Some("duplicate id")
        } else if raw.argv.is_empty() || raw.argv[0].is_empty() {
            Some("empty argv")
        } else if !relative(&raw.cwd)
            || !fs::canonicalize(repo.join(&raw.cwd))
                .is_ok_and(|p| p.is_dir() && p.starts_with(&root))
        {
            Some("invalid cwd")
        } else if !(1..=7200).contains(&raw.timeout_s) {
            Some("invalid timeout")
        } else if raw.cache_dirs.iter().any(|p| !relative(p)) {
            Some("invalid cache dir")
        } else {
            None
        };
        if let Some(problem) = problem {
            warnings.push(format!("{}: {problem}", raw.id));
            continue;
        }
        let step = Step {
            id: raw.id,
            argv: raw.argv,
            cwd: raw.cwd,
            timeout_s: raw.timeout_s,
            plan_independent: raw.plan_independent,
            cache_dirs: raw.cache_dirs,
            builtin: false,
        };
        if let Some(pos) = steps.iter().position(|s| s.id == step.id) {
            steps[pos] = step;
        } else {
            steps.push(step);
        }
    }
    Ok((steps, warnings))
}

fn state_path(store: &Path, id: &str) -> PathBuf {
    store.join("setup").join(format!("{id}.json"))
}
fn marker(store: &Path, id: &str) -> PathBuf {
    store.join("setup").join(format!("{id}.ok"))
}
fn read_state(store: &Path, id: &str) -> Res<Option<StepStatus>> {
    match fs::read(state_path(store, id)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(failure),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failure(e)),
    }
}
fn write_state(store: &Path, state: &StepStatus) -> Res<()> {
    base::atomic_write(
        &state_path(store, &state.id),
        &serde_json::to_vec(state).map_err(failure)?,
    )
    .map_err(failure)
}
fn remove_file(path: &Path) -> Res<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(failure(e)),
    }
}
fn lock_file(store: &Path, id: &str) -> Res<fs::File> {
    let path = store.join("setup").join(format!(".{id}.lck"));
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(failure)
}

fn lock(store: &Path, id: &str) -> Res<fs::File> {
    let file = lock_file(store, id)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(err) => return Err(failure(format!("setup step {id} lock: {err}"))),
        }
    }
}

pub fn start(store: &Path, repo: &Path) -> Res<Vec<StepStatus>> {
    start_with_clock(store, repo, Arc::new(Instant::now))
}

/// Runs the builtin verifier and requires its retained PASS proof for this repository.
pub fn prove(store: &Path, repo: &Path) -> Res<StepStatus> {
    let (store, repo) = setup_paths(store, repo)?;
    verification::start(&store, &repo, default_timeout(), &Instant::now, true)
}

pub(crate) fn start_or_prove(store: &Path, repo: &Path, proof_only: bool) -> Res<serde_json::Value> {
    Ok(if proof_only {
        serde_json::to_value(prove(store, repo)?).expect("setup proof serializes")
    } else {
        serde_json::to_value(start(store, repo)?).expect("setup statuses serialize")
    })
}
fn setup_paths(store: &Path, repo: &Path) -> Res<(PathBuf, PathBuf)> {
    let repo = fs::canonicalize(repo).map_err(failure)?;
    let store = resolved_path(store)?;
    if store.starts_with(&repo) {
        return Err(invalid("setup store must be outside the repository"));
    }
    fs::create_dir_all(store.join("setup")).map_err(failure)?;
    Ok((store, repo))
}

#[doc(hidden)]
pub fn start_with_clock(
    store: &Path,
    repo: &Path,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
) -> Res<Vec<StepStatus>> {
    let discovery = verify_harness::setup_available(repo);
    let (mut steps, _) = load_steps_for(repo, !matches!(discovery, Ok(false)))?;
    if !steps.iter().any(|step| step.id == verification::ID) {
        steps.push(builtin_step(verification::ID, &[]));
    }
    let (store, repo) = setup_paths(store, repo)?;
    let mut result = Vec::new();
    for step in steps {
        if step.builtin && step.id == verification::ID {
            result.push(verification::start(
                &store,
                &repo,
                step.timeout_s,
                clock.as_ref(),
                false,
            )?);
            continue;
        }
        let _guard = lock(&store, &step.id)?;
        if let Some(state) = read_state(&store, &step.id)? {
            if state.state != "paused"
                || !state
                    .reason
                    .as_deref()
                    .is_some_and(|r| r.starts_with("disk_space: "))
            {
                result.push(state);
                continue;
            }
        }
        let scratch = scratch_dir(&store, &step.id);
        let mut state = StepStatus {
            id: step.id.clone(),
            state: "skipped".into(),
            pid: None,
            started_at: None,
            ended_at: None,
            exit_code: None,
            scratch: scratch.clone(),
            reason: Some("not plan_independent".into()),
        };
        if !step.plan_independent {
            write_state(&store, &state)?;
            result.push(state);
            continue;
        }
        let (home, owner) = storage_context(&store)?;
        let kind = if step.id == "cargo-fetch" || !step.cache_dirs.is_empty() {
            Kind::CacheBuild
        } else {
            Kind::SetupStep
        };
        let Some(reservation) = reserve_step(&store, &repo, &home, &owner, kind, &mut state)? else {
            result.push(state);
            continue;
        };
        for cache in &step.cache_dirs {
            let cache_path = resolved_path(&repo.join(cache))?;
            if !cache_path.starts_with(&repo) {
                return Err(invalid("cache dir resolves outside the repository"));
            }
            crate::storage::register_quiet(
                &home,
                &cache_path,
                crate::storage::Class::BuildCache,
                &owner,
                serde_json::json!({"worktree": repo}),
            );
        }
        crate::storage::ensure_dir(&home, &scratch, crate::storage::Class::Scratch, &owner)?;
        let lease = crate::storage::Ledger::open(&home)?.lease(&scratch)?;
        let mut env = proc::scratch_env(&scratch).map_err(failure)?;
        let build_env = crate::storage::worktree::worker_env(&home, &repo, &owner)?;
        let build = build_env.first().map(|(_, target)| {
            let target = Path::new(target);
            let lease = crate::storage::Ledger::open(&home)?.lease(target)?;
            let hold = crate::storage::lane::hold_worker_target(&store, &repo, target)?;
            Ok::<_, crate::base::Failure>((hold, lease))
        }).transpose()?;
        env.extend(build_env);
        let mut command = proc::cmd(&step.argv[0]);
        command
            .args(&step.argv[1..])
            .current_dir(repo.join(&step.cwd))
            .envs(env)
            .env("AXIOM_SETUP_OUT", &scratch)
            .stdin(Stdio::null());
        let index = step.builtin && step.id == "index";
        let index_file = if index {
            Some(fs::File::create(scratch.join("files.txt")).map_err(failure)?)
        } else {
            None
        };
        if index {
            command.stdout(Stdio::piped()).stderr(Stdio::null());
        } else {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
        let started = clock();
        let mut child = match proc::spawn_group(&mut command) {
            Ok(child) => child,
            Err(e) => {
                state.state = "failed".into();
                state.started_at = Some(base::now_iso());
                state.ended_at = Some(base::now_iso());
                state.reason = Some(e.to_string());
                write_state(&store, &state)?;
                result.push(state);
                continue;
            }
        };
        state.state = "running".into();
        state.pid = Some(child.id());
        state.started_at = Some(base::now_iso());
        state.reason = None;
        if let Err(e) = write_state(&store, &state) {
            if proc::terminate_tree(&mut child).is_ok() || child.kill().is_ok() {
                let _ = child.wait();
            }
            return Err(e);
        }
        let worker_store = store.clone();
        let worker_state = state.clone();
        let worker_clock = Arc::clone(&clock);
        thread::spawn(move || {
            supervise(
                worker_store,
                worker_state,
                child,
                step.timeout_s,
                index_file,
                lease,
                build,
                reservation,
                worker_clock,
                started,
            )
        });
        result.push(state);
    }
    Ok(result)
}

fn supervise(
    store: PathBuf,
    state: StepStatus,
    mut child: Child,
    timeout: u64,
    index_file: Option<fs::File>,
    lease: crate::storage::Lease,
    build: Option<(crate::storage::lane::Hold, crate::storage::Lease)>,
    reservation: crate::storage::preflight::Reservation,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    started: Instant,
) {
    let drain = if let Some(mut file) = index_file {
        let mut out = child.stdout.take().unwrap();
        Some(thread::spawn(move || -> io::Result<()> {
            io::copy(&mut out, &mut file)?;
            Ok(())
        }))
    } else {
        None
    };
    let timeout = Duration::from_secs(timeout);
    let (exit, timed_out, error, can_drain) = loop {
        match child.try_wait() {
            Ok(Some(exit)) => break (Some(exit), false, None, true),
            Ok(None) if clock().saturating_duration_since(started) < timeout => {
                thread::sleep(Duration::from_millis(10))
            }
            Ok(None) => {
                let error = proc::terminate_tree(&mut child)
                    .err()
                    .map(|e| e.to_string());
                if error.is_some() && child.kill().is_err() {
                    break (None, true, error, false);
                }
                break (child.wait().ok(), true, error, true);
            }
            Err(e) => {
                let killed = proc::terminate_tree(&mut child).is_ok() || child.kill().is_ok();
                if killed {
                    let _ = child.wait();
                }
                break (None, false, Some(e.to_string()), killed);
            }
        }
    };
    let output_error = drain
        .filter(|_| can_drain)
        .and_then(|d| d.join().ok())
        .and_then(Result::err)
        .map(|e| e.to_string());
    drop(lease);
    drop(build);
    drop(reservation);
    if let Ok(_guard) = lock(&store, &state.id) {
        if let Ok(Some(mut current)) = read_state(&store, &state.id) {
            if current.state != "running" || current.pid != state.pid {
                return;
            }
            current.ended_at = Some(base::now_iso());
            current.exit_code = exit.and_then(|s| s.code());
            current.reason = error.or(output_error);
            current.state = if current.reason.is_some() {
                "failed"
            } else if timed_out {
                "timeout"
            } else if exit.is_some_and(|s| s.success()) {
                "succeeded"
            } else {
                "failed"
            }
            .into();
            if current.state == "succeeded" {
                if let Err(e) = base::atomic_write(&marker(&store, &state.id), b"") {
                    current.state = "failed".into();
                    current.reason = Some(e.to_string());
                }
            } else {
                let _ = remove_file(&marker(&store, &state.id));
            }
            let _ = write_state(&store, &current);
        }
    }
}

pub fn status(store: &Path) -> Res<Vec<StepStatus>> {
    let entries = match fs::read_dir(store.join("setup")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(failure(e)),
    };
    let mut states = Vec::new();
    for entry in entries {
        let path = entry.map_err(failure)?.path();
        if path.extension().is_some_and(|e| e == "json") {
            let mut state: StepStatus =
                serde_json::from_slice(&fs::read(path).map_err(failure)?).map_err(failure)?;
            if state.state == "running" && state.pid.is_some_and(|pid| !proc::pid_alive(pid)) {
                state.state = "failed".into();
                state.reason = Some("supervisor lost".into());
            }
            states.push(state);
        }
    }
    states.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(states)
}

pub fn cancel(store: &Path, ids: Option<&[String]>, reason: &str) -> Res<Vec<StepStatus>> {
    let all = status(store)?;
    for item in all {
        if ids.is_some_and(|ids| !ids.contains(&item.id)) {
            continue;
        }
        let _guard = lock(store, &item.id)?;
        let Some(mut state) = read_state(store, &item.id)? else {
            continue;
        };
        if state.state != "running" {
            continue;
        }
        let verification = state.id == verification::ID
            && state.scratch == resolved_path(store)?.join("verify");
        // Publish cancellation before the process is killed so its supervisor cannot record success.
        state.state = "cancelled".into();
        state.reason = Some(reason.into());
        state.ended_at = Some(base::now_iso());
        write_state(store, &state)?;
        let live_pid = state.pid.filter(|&pid| !verification && proc::pid_alive(pid));
        let stopped = if verification {
            verification::stop_driver(store, &state)
        } else {
            live_pid.map_or(Ok(()), proc::kill_pid_tree)
        };
        if let Err(error) = stopped {
            state.state = "running".into();
            state.reason = None;
            state.ended_at = None;
            write_state(store, &state)?;
            return Err(error);
        }
        drop(_guard);
        if let Some(pid) = live_pid {
            if !proc::wait_pid_exit(pid, Duration::from_secs(10)) {
                return Err(Failure::new(
                    "kill_failed",
                    format!("pid {pid} did not exit"),
                ));
            }
        }
        remove_file(&marker(store, &state.id))?;
        if verification {
            continue;
        }
        let (home, owner) = storage_context(store)?;
        let expected = scratch_dir(store, &state.id);
        if crate::storage::ledger::normalize(&state.scratch)
            != crate::storage::ledger::normalize(&expected)
        {
            return Err(invalid("setup scratch path does not match the step"));
        }
        if state.scratch.is_dir()
            && crate::storage::Ledger::open(&home)?
                .get(&state.scratch)?
                .map_or(true, |entry| {
                    entry.state == crate::storage::EntryState::Deleted
                })
        {
            crate::storage::Ledger::open(&home)?.register(
                &state.scratch,
                crate::storage::Class::Scratch,
                &owner,
                serde_json::json!({}),
            )?;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut cancellation_recorded = false;
        loop {
            if !cancellation_recorded {
                let cancelled = crate::storage::retention::remove_scratch(
                    &home,
                    &state.scratch,
                    &owner,
                    "cancelled",
                    true,
                );
                if cancelled.outcome != "cancelled" {
                    return Err(Failure::new("storage", cancelled.outcome));
                }
                cancellation_recorded = true;
            }
            let outcome = crate::storage::retention::remove_scratch(
                &home,
                &state.scratch,
                &owner,
                "cancelled",
                false,
            );
            if outcome.outcome == "done"
                || (outcome.outcome == "skipped: entry is not present" && !state.scratch.exists())
            {
                break;
            }
            if outcome.outcome == "skipped: in use" && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            } else {
                return Err(Failure::new("storage", outcome.outcome));
            }
        }
    }
    status(store)
}
pub fn keep(store: &Path, ids: &[String]) -> Res<Vec<StepStatus>> {
    let others: Vec<String> = status(store)?
        .into_iter()
        .filter(|s| !ids.contains(&s.id))
        .map(|s| s.id)
        .collect();
    cancel(store, Some(&others), "left out by plan")
}
pub fn cancel_all(store: &Path, reason: &str) -> Res<()> {
    cancel(store, None, reason).map(|_| ())
}
