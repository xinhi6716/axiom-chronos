use super::{stage, command_with_model, user_message, Config, Renderer};
use crate::engine::budgets::{self, Role};
use crate::{
    base::{self, Failure, Res},
    codegraph, council, engine, goal, hook, orch, provenance, setup,
    storage::{self, preflight, retention, Class, Owner, Policy},
};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

mod drive;
#[cfg(test)]
mod tests;
pub use drive::drive;
pub(super) use drive::pause_for_low_disk;
use drive::session_store;

static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static SIGNAL_LOCK: Mutex<()> = Mutex::new(());

#[doc(hidden)]
pub fn trigger_interrupt() {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
extern "C" fn interrupt(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}
#[cfg(windows)]
unsafe extern "system" fn interrupt(kind: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT {
        INTERRUPTED.store(true, Ordering::SeqCst);
        1
    } else {
        0
    }
}
struct Signals {
    #[cfg(unix)]
    old_int: libc::sigaction,
    #[cfg(unix)]
    old_term: libc::sigaction,
}
impl Signals {
    fn install() -> Self {
        INTERRUPTED.store(false, Ordering::SeqCst);
        #[cfg(unix)]
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = interrupt as usize;
            libc::sigemptyset(&mut action.sa_mask);
            let mut old_int = std::mem::zeroed();
            let mut old_term = std::mem::zeroed();
            libc::sigaction(libc::SIGINT, &action, &mut old_int);
            libc::sigaction(libc::SIGTERM, &action, &mut old_term);
            Self { old_int, old_term }
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(interrupt), 1);
            Self {}
        }
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::sigaction(libc::SIGINT, &self.old_int, std::ptr::null_mut());
            libc::sigaction(libc::SIGTERM, &self.old_term, std::ptr::null_mut());
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(interrupt), 0);
        }
    }
}
/// Runs `body` with Ctrl-C raising the stop flag it is given.
pub(super) fn until_interrupted<T>(body: impl FnOnce(&AtomicBool) -> T) -> T {
    let _lock = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _signals = Signals::install();
    body(&INTERRUPTED)
}
fn failure(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}

pub const CONTINUE_TAG: &str = "<chronos-continue/>";
pub const MAX_TURNS_EXIT: i32 = 3;
/// Long `codex_run` calls outlast the five-minute prompt cache; the one-hour
/// TTL keeps the dispatcher's prefix warm across them (Claude Code 2.1.242+).
pub const CACHE_TTL_ENV: [(&str, &str); 2] = [
    ("CLAUDE_CODE_PROMPT_CACHE_TTL", "1h"),
    ("CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL", "1h"),
];
pub const LIMIT_MARGIN_SECS: i64 = 120;
const LIMIT_JUST_PASSED_SECS: i64 = 15 * 60;

pub struct Clock {
    pub now: Box<dyn Fn() -> i64 + Send + Sync>,
    pub sleep: Box<dyn Fn(Duration) + Send + Sync>,
}
impl Clock {
    pub fn system() -> Self {
        Self {
            now: Box::new(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0)
            }),
            sleep: Box::new(std::thread::sleep),
        }
    }
}

pub fn limit_reset(message: &str, now: i64, offset_secs: i32) -> Option<i64> {
    static RESET: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RESET.get_or_init(|| {
        regex::Regex::new(r"(?i)\blimit\b.*\bresets\s+(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?")
            .unwrap()
    });
    let c = re.captures(message)?;
    let mut hour: i64 = c[1].parse().ok()?;
    let minute: i64 = c.get(2).map_or(Some(0), |m| m.as_str().parse().ok())?;
    match c.get(3).map(|m| m.as_str().to_ascii_lowercase()) {
        Some(half) => {
            if hour < 1 || hour > 12 {
                return None;
            }
            hour %= 12;
            if half == "pm" {
                hour += 12;
            }
        }
        None if hour > 23 => return None,
        None => {}
    }
    if minute > 59 {
        return None;
    }
    let local = now + i64::from(offset_secs);
    let mut target = local.div_euclid(86400) * 86400 + hour * 3600 + minute * 60;
    if target + LIMIT_JUST_PASSED_SECS < local {
        target += 86400;
    }
    Some(target - i64::from(offset_secs))
}
fn clock_time(unix_secs: i64, offset_secs: i32) -> String {
    let time = (unix_secs + i64::from(offset_secs)).rem_euclid(86400);
    format!("{:02}:{:02}", time / 3600, time / 60 % 60)
}

pub fn log_stamp(unix_secs: i64, offset_secs: i32) -> String {
    let secs = unix_secs.saturating_add(i64::from(offset_secs));
    let days = secs.div_euclid(86400);
    let time = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}
#[cfg(unix)]
pub fn local_offset_secs(unix_secs: i64) -> i32 {
    let t = unix_secs as libc::time_t;
    let mut result = std::mem::MaybeUninit::<libc::tm>::uninit();
    unsafe {
        if libc::localtime_r(&t, result.as_mut_ptr()).is_null() {
            0
        } else {
            (*result.as_ptr()).tm_gmtoff as i32
        }
    }
}
#[cfg(windows)]
pub fn local_offset_secs(unix_secs: i64) -> i32 {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        },
    };
    let Some(ticks) = unix_secs
        .checked_add(11644473600)
        .and_then(|v| v.checked_mul(10000000))
        .and_then(|v| u64::try_from(v).ok())
    else {
        return 0;
    };
    unsafe {
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        let mut local_file: FILETIME = std::mem::zeroed();
        if FileTimeToSystemTime(&file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
            || SystemTimeToFileTime(&local, &mut local_file) == 0
        {
            return 0;
        }
        let local_ticks =
            (u64::from(local_file.dwHighDateTime) << 32) | u64::from(local_file.dwLowDateTime);
        ((i128::from(local_ticks) - i128::from(ticks)) / 10000000) as i32
    }
}

pub fn wish_text(words: &str, creative: bool, no_architect: bool) -> String {
    if creative {
        format!(
            "[creative]{}",
            if words.is_empty() {
                String::new()
            } else {
                format!(" {words}")
            }
        )
    } else if no_architect {
        format!("[no-architect] {words}")
    } else {
        words.to_owned()
    }
}

fn continue_prompt(config: &Config, session: &str) -> Res<String> {
    let goal = goal::reopen(&config.home, session)?;
    Ok(format!(
        "{CONTINUE_TAG} {}",
        hook::stop_reason_in(&config.home, session, &goal)
    ))
}

/// The first prompt and project directory of a resumable goal: the user's `message` when
/// given, otherwise the continuation prompt.
pub fn resume_target(
    config: &Config,
    session: &str,
    message: Option<&str>,
) -> Res<(String, PathBuf)> {
    let goal = goal::load(&config.home, session)?
        .ok_or_else(|| Failure::new("not_found", format!("no goal for session {session}")))?;
    if goal.status == "done" {
        return Err(Failure::new(
            "invalid_argument",
            format!("goal {session} is already done"),
        ));
    }
    let cwd = goal
        .cwd
        .as_deref()
        .map(Path::new)
        .filter(|p| p.is_dir())
        .ok_or_else(|| {
            Failure::new(
                "invalid_argument",
                format!("goal {session} has no project directory"),
            )
        })?
        .to_path_buf();
    goal::resume_disk_space(&config.home, session, &*preflight::os_probe())?;
    let prompt = match message {
        Some(text) => {
            goal::reopen(&config.home, session)?;
            text.to_owned()
        }
        None => continue_prompt(config, session)?,
    };
    Ok((prompt, cwd))
}

pub fn resume(
    config: &Config,
    session: &str,
    max_turns: Option<u32>,
    message: Option<&str>,
    input: Box<dyn BufRead + Send>,
    out: &mut dyn Write,
) -> Res<i32> {
    resume_keeping(config, session, max_turns, message, input, None, out)
}

pub(super) fn resume_keeping(
    config: &Config,
    session: &str,
    max_turns: Option<u32>,
    message: Option<&str>,
    input: Box<dyn BufRead + Send>,
    hand_back: Option<HandBack>,
    out: &mut dyn Write,
) -> Res<i32> {
    let _lock = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _signals = Signals::install();
    let goal = goal::load(&config.home, session)?
        .ok_or_else(|| Failure::new("not_found", format!("no goal for session {session}")))?;
    if goal.status == "done" {
        return Err(Failure::new(
            "invalid_argument",
            format!("goal {session} is already done"),
        ));
    }
    let cwd = goal
        .cwd
        .as_deref()
        .map(Path::new)
        .filter(|p| p.is_dir())
        .ok_or_else(|| {
            Failure::new(
                "invalid_argument",
                format!("goal {session} has no project directory"),
            )
        })?;
    let launch = Launch {
        need_bytes: goal.need_bytes,
        ..Launch::default()
    };
    let mut announced = false;
    if !wait_for_start(config, cwd, Some(session), &launch, out, &mut announced)? {
        return Ok(75);
    }
    let (prompt, cwd) = resume_target(config, session, message)?;
    run_observed_locked(
        config,
        "wish",
        &prompt,
        &cwd,
        max_turns,
        input,
        hand_back,
        out,
        Some(session),
        &mut |_| {},
        &launch,
        &mut announced,
    )
}

pub(super) fn run_observed(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    input: Box<dyn BufRead + Send>,
    hand_back: Option<HandBack>,
    out: &mut dyn Write,
    resume: Option<&str>,
    observe: &mut dyn FnMut(&serde_json::Value),
    launch: &Launch,
) -> Res<i32> {
    let _lock = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _signals = Signals::install();
    run_observed_locked(
        config, skill, text, project, max_turns, input, hand_back, out, resume, observe, launch,
        &mut false,
    )
}

fn run_observed_locked(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    input: Box<dyn BufRead + Send>,
    hand_back: Option<HandBack>,
    out: &mut dyn Write,
    resume: Option<&str>,
    observe: &mut dyn FnMut(&serde_json::Value),
    launch: &Launch,
    announced: &mut bool,
) -> Res<i32> {
    let spawned = loop {
        if skill == "wish" && !wait_for_start(config, project, resume, launch, out, announced)? {
            return Ok(75);
        }
        if let Some(id) = resume {
            if goal::load(&config.home, id)?.is_some_and(|g| g.status == "blocked" && g.reason.is_none()) {
                goal::reopen(&config.home, id)?;
            }
        }
        match spawn_with(config, skill, text, project, max_turns, resume, launch) {
            Err(e) if skill == "wish" && e.kind == preflight::REASON => {
                if !*announced {
                    writeln!(out, "{}", e.message).map_err(failure)?;
                    out.flush().map_err(failure)?;
                    *announced = true;
                }
                continue;
            }
            result => break result?,
        }
    };
    forward_input_keeping(Arc::clone(&spawned.writer), input, hand_back);
    drive(spawned, config, out, &INTERRUPTED, observe)
}

fn start_check(
    config: &Config,
    project: &Path,
    launch: &Launch,
) -> Res<(preflight::Need, Option<preflight::Check>)> {
    let policy = Policy::load(&config.home)?;
    let need = preflight::need(
        &policy,
        preflight::Kind::Wish,
        launch.need_bytes,
        Some(project),
        None,
    )?;
    let check = preflight::guard(
        &config.home,
        &*preflight::os_probe(),
        &policy,
        &[project, &config.home],
        preflight::Kind::Wish,
        need,
    )?;
    Ok((need, check))
}

fn record_start_pause(config: &Config, session: Option<&str>, check: &preflight::Check) -> Res<()> {
    if let Some(id) = session {
        goal::record_need(&config.home, id, check.need.bytes)?;
        let _ = goal::disk_pause(&config.home, id, &check.owner_line())?;
        if let Some(goal) = goal::load(&config.home, id)? {
            if let Ok(store) = orch::store_for_goal(&config.home, &goal) {
                if store.is_dir() {
                    preflight::notify_paused(
                        &store,
                        preflight::EVENT_PREFLIGHT_PAUSED,
                        check,
                        json!({"session": id}),
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn wait_for_start(
    config: &Config,
    project: &Path,
    session: Option<&str>,
    launch: &Launch,
    out: &mut dyn Write,
    announced: &mut bool,
) -> Res<bool> {
    let mut recorded = false;
    let poll = std::env::var("AXIOM_DISK_POLL_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(30000);
    loop {
        if INTERRUPTED.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let (_, check) = start_check(config, project, launch)?;
        match check {
            None => {
                if let Some(id) = session {
                    match goal::resume_disk_space(&config.home, id, &*preflight::os_probe()) {
                        Err(e) if e.kind == preflight::REASON => continue,
                        result => result?,
                    }
                }
                return Ok(true);
            }
            Some(check) => {
                if !recorded {
                    if !*announced {
                        writeln!(out, "{}", check.owner_line()).map_err(failure)?;
                        out.flush().map_err(failure)?;
                        *announced = true;
                    }
                    record_start_pause(config, session, &check)?;
                    recorded = true;
                }
                let mut remaining = poll;
                while remaining > 0 && !INTERRUPTED.load(Ordering::SeqCst) {
                    let slice = remaining.min(250);
                    (config.clock.sleep)(Duration::from_millis(slice));
                    remaining -= slice;
                }
            }
        }
    }
}

pub type Writer = Arc<Mutex<Option<BudgetStdin>>>;

pub struct BudgetStdin {
    stdin: ChildStdin,
    home: PathBuf,
    session: Arc<Mutex<Option<String>>>,
}

/// Where a run's forwarder returns a line it read but could not deliver because the run is over.
pub type HandBack = Box<dyn FnOnce(String) + Send>;

/// A write failed because the reading process is closing or gone: Unix EPIPE, Windows
/// ERROR_BROKEN_PIPE (109) or ERROR_NO_DATA (232, "The pipe is being closed").
fn pipe_closed(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::BrokenPipe
        || (cfg!(windows) && matches!(e.raw_os_error(), Some(109) | Some(232)))
}

pub fn send(stdin: &mut BudgetStdin, text: &str) -> std::io::Result<()> {
    if let Some(store) = session_store(&stdin.home, &stdin.session) {
        budgets::check(&store, Role::Core, "session")
            .map_err(|e| std::io::Error::other(format!("{}: {}", e.kind, e.message)))?;
    }
    stdin
        .stdin
        .write_all(user_message(text).as_bytes())
        .and_then(|_| stdin.stdin.flush())
}

/// A running claude with its first message sent; `drive` takes it from here.
pub struct Spawned {
    child: Child,
    tree: ProcessTree,
    pub writer: Writer,
    lines: mpsc::Receiver<Vec<u8>>,
    log: File,
    pub log_path: PathBuf,
    pub provenance: provenance::Provenance,
    live_model: String,
    resumed: bool,
    pending_switch: Option<stage::TurnRecord>,
    skill: String,
    project: PathBuf,
    max_turns: Option<u32>,
    advanced_research: bool,
    codex_max_parallel: u64,
    session: Arc<Mutex<Option<String>>>,
    start_need: Option<u64>,
}

impl Spawned {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

/// What a launch opts in to. The default is a launch exactly as it has always been.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    /// Advanced research: the council of Astra, Fable 5.2 and Argon. Costs real money.
    pub advanced_research: bool,
    pub council_budgets: Option<council::Budgets>,
    pub codex_max_parallel: Option<u64>,
    pub need_bytes: Option<u64>,
    pub model: Option<String>,
}

pub fn spawn(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    resume: Option<&str>,
) -> Res<Spawned> {
    spawn_with(
        config,
        skill,
        text,
        project,
        max_turns,
        resume,
        &Launch::default(),
    )
}

pub fn spawn_with(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    resume: Option<&str>,
    launch: &Launch,
) -> Res<Spawned> {
    spawn_internal(
        config, skill, text, project, max_turns, resume, launch, true,
    )
}

fn spawn_internal(
    config: &Config,
    skill: &str,
    text: &str,
    project: &Path,
    max_turns: Option<u32>,
    resume: Option<&str>,
    launch: &Launch,
    preflight_start: bool,
) -> Res<Spawned> {
    base::require_slug("skill", skill)?;
    let session = Arc::new(Mutex::new(resume.map(str::to_owned)));
    if let Some(store) = session_store(&config.home, &session) {
        budgets::check(&store, Role::Core, "session")?;
    }
    let start_need = if preflight_start && skill == "wish" {
        let (need, check) = start_check(config, project, launch)?;
        if let Some(check) = check {
            record_start_pause(config, resume, &check)?;
            return Err(Failure::new(preflight::REASON, check.owner_line()));
        }
        Some(need.bytes)
    } else {
        None
    };
    if let (Some(id), Some(need)) = (resume, start_need) { goal::record_need(&config.home, id, need)?; }
    let codex_max_parallel = match launch.codex_max_parallel {
        Some(n) => crate::codex::slots::parse(Some(n.to_string())).map_err(Failure::from)?,
        None => crate::codex::slots::from_env()?,
    };
    let advanced_research = launch.advanced_research
        || resume.is_some_and(|id| council::switch_remembered(&config.home, id));
    let budgets = if advanced_research {
        Some(match launch.council_budgets {
            Some(b) => b.validate()?,
            None => council::Budgets::from_env()?,
        })
    } else {
        None
    };
    let plugin = engine::plugin_dir(&config.home).map_err(failure)?;
    let live_model = match &launch.model {
        Some(model) => model.clone(),
        None => stage::model_for(&config.home, resume.unwrap_or(""),
            resume.map_or(stage::Stage::Planning, |id| stage::current(&config.home, id)))?,
    };
    let mut argv = command_with_model(config, &plugin, max_turns, codegraph::enabled(project), &live_model)?;
    if advanced_research {
        if let Some(tools) = argv
            .iter()
            .position(|a| a == "--allowedTools")
            .map(|i| i + 1)
        {
            argv[tools] = format!("{},{}", argv[tools], council::TOOL);
        }
        argv.extend([
            "--append-system-prompt".into(),
            council::SYSTEM_PROMPT.into(),
        ]);
    }
    if let Some(id) = resume {
        argv.extend(["--resume".into(), id.into()]);
    }
    let logs = config.home.join("logs");
    let system_owner = Owner {
        project: storage::SYSTEM_PROJECT.into(),
        wish: None,
    };
    storage::ensure_dir(&config.home, &logs, Class::Logs, &system_owner)?;
    let owner = resume
        .and_then(|id| goal::load(&config.home, id).ok().flatten())
        .map(|g| Owner {
            project: g.project.unwrap_or_else(|| storage::SYSTEM_PROJECT.into()),
            wish: g.wish_id,
        })
        .unwrap_or(system_owner);
    if storage::worktree::is_linked_worktree(project).unwrap_or(false) {
        let _ = storage::worktree::register(&config.home, project, &owner);
    }
    let now = (config.clock.now)();
    let stamp = log_stamp(now, local_offset_secs(now));
    let (log_path, mut log) = (0u64..)
        .find_map(|n| {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            let path = logs.join(format!("{stamp}-{skill}{suffix}.jsonl"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => Some(Ok((path, file))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(failure(e))),
            }
        })
        .unwrap()?;
    let provenance = provenance::of_session(
        config.claude.as_deref().unwrap_or(&[]),
        &config.bin,
        &plugin,
        project,
    );
    log.write_all(provenance.log_line().as_bytes())
        .map_err(failure)?;
    let mut child = base::proc::command(&argv);
    child
        .current_dir(project)
        .env("AXIOM_DATA_HOME", &config.home)
        .env(crate::codex::slots::ENV, codex_max_parallel.to_string())
        .env("AXIOM_HEADLESS", "1")
        .env("AXIOM_BIN", &config.bin)
        .envs(CACHE_TTL_ENV)
        .env(provenance::ENV, provenance.to_value().to_string())
        .env_remove("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS")
        .env_remove("AXIOM_PYTHON")
        .env_remove(council::ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if advanced_research {
        child.env(council::ENV, "1");
        if let Some(budgets) = budgets {
            child.envs(budgets.env());
            eprintln!("axiom: {}", budgets.notice());
        }
    }
    if let Some(need) = start_need {
        child.env("AXIOM_WISH_START_NEED_BYTES", need.to_string());
    } else {
        child.env_remove("AXIOM_WISH_START_NEED_BYTES");
    }
    let mut child = child
        .spawn()
        .map_err(|e| Failure::new("process", e.to_string()))?;
    let tree = ProcessTree::of(&child);
    let mut stdin = BudgetStdin {
        stdin: child.stdin.take().unwrap(),
        home: config.home.clone(),
        session: Arc::clone(&session),
    };
    if let Err(e) = stdin
        .stdin
        .write_all(
            user_message(&if resume.is_some() {
                text.to_owned()
            } else if text.is_empty() {
                format!("/chronos:{skill}")
            } else {
                format!("/chronos:{skill} {text}")
            })
            .as_bytes(),
        )
        .and_then(|_| stdin.stdin.flush())
    {
        tree.kill(&mut child);
        return Err(failure(e));
    }
    let stdout = child.stdout.take().unwrap();
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut bytes = Vec::new();
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(bytes).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    Ok(Spawned {
        child,
        tree,
        writer: Arc::new(Mutex::new(Some(stdin))),
        lines,
        log,
        log_path,
        provenance,
        live_model,
        resumed: resume.is_some(),
        pending_switch: None,
        skill: skill.to_owned(),
        project: project.to_path_buf(),
        max_turns,
        advanced_research,
        codex_max_parallel,
        session,
        start_need,
    })
}

/// Forwards each non-blank line of `input` to claude as a user message until EOF. While the
/// writer is empty because claude is waiting out a usage limit, the line waits for the resumed
/// process; the thread ends once `drive` has let go of the writer.
pub fn forward_input(writer: Writer, input: Box<dyn BufRead + Send>) {
    forward_input_keeping(writer, input, None);
}

pub(super) fn forward_input_keeping(
    writer: Writer,
    mut input: Box<dyn BufRead + Send>,
    hand_back: Option<HandBack>,
) {
    std::thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            match input.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.trim().is_empty() {
                continue;
            }
            loop {
                let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
                match guard.as_mut() {
                    Some(stdin) => {
                        if let Err(e) = send(stdin, line) {
                            if e.to_string().starts_with("budget_exceeded:") {
                                eprintln!("{e}");
                            }
                            return;
                        }
                        break;
                    }
                    None if Arc::strong_count(&writer) == 1 => {
                        if let Some(hand_back) = hand_back {
                            hand_back(line.to_owned());
                        }
                        return;
                    }
                    None => {
                        drop(guard);
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
        }
    });
}

struct ModelSwitch {
    session: String,
    prompt: String,
    want: String,
    failed: stage::TurnRecord,
}
fn record_turn(config: &Config, session: &str, stage: stage::Stage, model: &str, via: &stage::Via, control_error: Option<String>) -> Res<()> {
    stage::log_turn(&config.home, session, &stage::TurnRecord {
        turn: stage::read_turns(&config.home, session)?.len() as u64 + 1,
        stage: stage.as_str().into(), model: model.into(),
        via: match via { stage::Via::Initial => stage::Via::Initial, stage::Via::Control => stage::Via::Control, stage::Via::Resume => stage::Via::Resume },
        ok: true, control_error,
    })
}
pub fn await_control_response(rx: &mpsc::Receiver<Vec<u8>>, request_id: &str, timeout: Duration, stop: &AtomicBool) -> Result<(), String> {
    await_control_response_logged(rx, request_id, timeout, stop, |_| Ok(()))
}
fn await_control_response_logged(rx: &mpsc::Receiver<Vec<u8>>, request_id: &str, timeout: Duration, stop: &AtomicBool, mut line: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let start = std::time::Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) { return Err("stopped".into()); }
        let remaining = timeout.checked_sub(start.elapsed()).ok_or_else(|| "timeout".to_owned())?;
        match rx.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(bytes) => {
                line(&bytes)?;
                if let Ok(event) = serde_json::from_slice::<Value>(&bytes) {
                    if let Some(result) = stage::parse_control_response(&event, request_id) { return result; }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("closed".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

// Keep descendants reachable even where Windows denies taskkill's process enumeration.
struct ProcessTree {
    #[cfg(windows)]
    job: Option<usize>,
}
impl ProcessTree {
    fn of(_child: &Child) -> Self {
        #[cfg(windows)]
        let job = unsafe {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::{Foundation::CloseHandle, System::JobObjects::{CreateJobObjectW, AssignProcessToJobObject}};
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() { None }
            else if AssignProcessToJobObject(handle, _child.as_raw_handle()) != 0 { Some(handle as usize) }
            else { CloseHandle(handle); None }
        };
        Self { #[cfg(windows)] job }
    }
    fn kill(&self, child: &mut Child) {
        #[cfg(windows)]
        if self.job.is_some_and(|job| unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(job as _, 1) != 0 }) {
            let _ = child.wait();
            return;
        }
        base::proc::kill_tree(child);
    }
}
#[cfg(windows)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        if let Some(job) = self.job { unsafe { windows_sys::Win32::Foundation::CloseHandle(job as _); } }
    }
}
