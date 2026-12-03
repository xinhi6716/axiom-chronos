use super::*;

static LOCKS: OnceLock<Mutex<HashMap<PathBuf, &'static Gate>>> = OnceLock::new();
pub(super) const LOCK_WAIT: Duration = Duration::from_secs(30);
/// The longest call name a lock file records.
const CALL_CHARS: usize = 160;
thread_local! {
    static CALL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}
/// Names the call this thread runs until dropped; a store lock taken meanwhile records it.
pub struct CallScope {
    previous: Option<String>,
}
impl Drop for CallScope {
    fn drop(&mut self) {
        CALL.with(|c| *c.borrow_mut() = self.previous.take());
    }
}
pub fn call_scope(call: &str) -> CallScope {
    let previous = CALL.with(|c| c.replace(Some(one_line(call))));
    CallScope { previous }
}
fn one_line(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(CALL_CHARS)
        .collect()
}
/// The call named by `call_scope`, else this process's command line.
pub(crate) fn current_call() -> String {
    CALL.with(|c| c.borrow().clone()).unwrap_or_else(|| {
        // args_os: `std::env::args` panics on an argument that is not Unicode.
        let mut args = std::env::args_os();
        let program = args.next().map(|p| {
            Path::new(&p)
                .file_stem()
                .unwrap_or(&p)
                .to_string_lossy()
                .into_owned()
        });
        let line = program
            .into_iter()
            .chain(args.map(|a| a.to_string_lossy().into_owned()))
            .collect::<Vec<_>>()
            .join(" ");
        one_line(&line)
    })
}
/// Who holds a store lock: line one of the lock file is the pid, then `call <name>`,
/// `started <time>`, and `process_start <id>`. Legacy lock files may record only a pid.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Holder {
    pid: String,
    call: String,
    started: String,
    process_start: String,
}
impl Holder {
    fn me() -> Holder {
        Holder {
            pid: std::process::id().to_string(),
            call: current_call(),
            started: base::now_iso(),
            process_start: base::locks::process_start_id(),
        }
    }
    fn parse(text: &str) -> Holder {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let mut holder = Holder {
            pid: lines.next().unwrap_or("unknown").to_string(),
            call: String::new(),
            started: String::new(),
            process_start: String::new(),
        };
        for line in lines {
            if let Some(call) = line.strip_prefix("call ") {
                holder.call = call.trim().to_string();
            } else if let Some(started) = line.strip_prefix("started ") {
                holder.started = started.trim().to_string();
            } else if let Some(ps) = line.strip_prefix("process_start ") {
                holder.process_start = ps.trim().to_string();
            }
        }
        holder
    }
    fn record(&self) -> String {
        format!(
            "{}\ncall {}\nstarted {}\nprocess_start {}\n",
            self.pid, self.call, self.started, self.process_start
        )
    }
    fn known(&self) -> bool {
        !dead(&self.pid) && !self.process_start.is_empty()
    }
    fn timeout_detail(&self, path: &Path, operation: &str, started: Instant, suffix: &str) -> String {
        let ps = if self.process_start.is_empty() { "unknown" } else { &self.process_start };
        let st = if self.started.is_empty() { "unknown" } else { &self.started };
        let label = if self.known() { "" } else { " holder unknown" };
        let base = format!(
            "store lock held by {self}{label} [lock={} process_start={ps} operation={operation} started={st} waited_ms={}]",
            path.display(),
            started.elapsed().as_millis()
        );
        if suffix.is_empty() { base } else { format!("{base} {suffix}") }
    }
    /// The call and start time, or empty for a lock file that records only a pid.
    fn about(&self) -> String {
        match (self.call.is_empty(), self.started.is_empty()) {
            (false, false) => format!("{}, since {}", self.call, self.started),
            (false, true) => self.call.clone(),
            (true, false) => format!("since {}", self.started),
            (true, true) => String::new(),
        }
    }
}
impl std::fmt::Display for Holder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.about() {
            about if about.is_empty() => write!(f, "pid {}", self.pid),
            about => write!(f, "pid {} ({about})", self.pid),
        }
    }
}
/// Lets one thread of this process at a time take a store's lock file, and names that thread.
#[derive(Default)]
struct Gate {
    holder: Mutex<Option<(Holder, std::thread::ThreadId)>>,
    free: std::sync::Condvar,
}
struct GateGuard(&'static Gate);
impl Drop for GateGuard {
    fn drop(&mut self) {
        *self.0.holder.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.0.free.notify_one();
    }
}
/// Waits for the other threads of this process until `deadline`, like a wait on another process.
/// A thread that already holds the lock is refused at once, as it would wait for itself.
fn enter(
    gate: &'static Gate,
    me: &Holder,
    path: &Path,
    operation: &str,
    started: Instant,
    deadline: Instant,
) -> Res<GateGuard> {
    let thread = std::thread::current().id();
    let mut holder = gate.holder.lock().unwrap_or_else(|e| e.into_inner());
    while let Some((other, owner)) = holder.as_ref() {
        if *owner == thread {
            return Err(fail(format!(
                "store lock held by {other} in this same thread, which cannot wait for itself"
            )));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(locked_out(other.timeout_detail(
                path,
                operation,
                started,
                "in another thread of this process",
            )));
        }
        holder = gate
            .free
            .wait_timeout(holder, deadline - now)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    *holder = Some((me.clone(), thread));
    Ok(GateGuard(gate))
}
struct LockFile {
    path: PathBuf,
    record: String,
}
impl Drop for LockFile {
    fn drop(&mut self) {
        if std::fs::read_to_string(&self.path).is_ok_and(|s| s == self.record) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
/// Holds the lock of a store until dropped; the file goes before the next thread may enter.
pub struct StoreLock {
    _file: LockFile,
    _threads: GateGuard,
    _held: base::locks::Held,
}
/// True when `holder` is a pid and no process runs under it.
pub(super) fn dead(holder: &str) -> bool {
    holder
        .parse::<u32>()
        .ok()
        .filter(|p| *p > 0 && p.to_string() == holder)
        .is_some_and(|p| p > i32::MAX as u32 || !base::proc::pid_alive(p))
}
/// A claimant writes its pid right after creating its marker; an empty marker older than this was abandoned.
pub(super) const EMPTY_MARKER_GRACE: Duration = Duration::from_secs(5);
/// Dead reclaimers in a row after which a waiter gives up rather than claim yet another level.
const MAX_RECLAIM_LEVELS: usize = 8;
/// The claimant of a reclaim marker that will never finish: it died, left the marker empty, or is
/// this process, whose threads take the store's lock one at a time.
pub(super) fn abandoned(marker: &Path) -> Option<String> {
    let claimant = std::fs::read_to_string(marker).ok()?;
    let claimant = claimant.trim();
    if claimant.is_empty() {
        let age = std::fs::metadata(marker)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        return (age > EMPTY_MARKER_GRACE).then(|| "unknown".to_string());
    }
    (dead(claimant) || claimant == std::process::id().to_string()).then(|| claimant.to_string())
}
/// Only the process that creates the marker may delete a dead holder's lock, so two that
/// saw the same dead holder cannot delete the fresh lock one of them has just taken. A marker
/// whose claimant died is passed over by claiming one named after that claimant, which is just
/// as exclusive, so a crash mid-reclaim never keeps the lock from being reclaimed.
/// `raw` is the lock file as read when its holder, `pid`, was found dead.
pub(super) fn clear_dead_lock(path: &Path, pid: &str, raw: &str, force: bool) -> bool {
    let mut name = format!("lock.{pid}.stale");
    let mut markers = Vec::new();
    loop {
        let marker = path.with_extension(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
        {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                markers.push(marker);
                break;
            }
            Err(_) if force => {
                markers.push(marker);
                break;
            }
            Err(_) => {
                let Some(claimant) =
                    abandoned(&marker).filter(|_| markers.len() < MAX_RECLAIM_LEVELS)
                else {
                    return false;
                };
                markers.push(marker);
                name = format!("{name}.{claimant}.stale");
            }
        }
    }
    let cleared =
        std::fs::read_to_string(path).is_ok_and(|s| s == raw) && std::fs::remove_file(path).is_ok();
    for marker in &markers {
        let _ = std::fs::remove_file(marker);
    }
    cleared
}
/// Older FULL TEST runners left a PID marker in the store root.
pub(in crate::orch) fn reclaim_full_lock(store: &Path) -> Res<()> {
    let path = store.join("full.lock");
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(Failure::new("io", format!("{}: {error}", path.display()))),
    };
    let first = raw.lines().next().unwrap_or("").trim();
    let pid = first.strip_prefix("pid=").unwrap_or(first);
    if dead(pid) && (clear_dead_lock(&path, pid, &raw, false) || !path.exists()) {
        return Ok(());
    }
    Err(locked_out(format!("{}: FULL TEST holder is active or unknown", path.display())))
}

/// The kind of the error a wait for the store lock ends with at its deadline.
pub const LOCK_TIMEOUT: &str = "lock_timeout";
fn locked_out(message: String) -> Failure {
    Failure::new(LOCK_TIMEOUT, message)
}
/// One wait with one deadline: the other threads of this process first, then the lock file
/// with what is left of the time.
pub(super) fn acquire(store: &Path, force: bool, note: &mut String, wait: Duration) -> Res<StoreLock> {
    acquire_until(store, force, note, Instant::now() + wait, false)
}
fn acquire_until(
    store: &Path,
    force: bool,
    note: &mut String,
    until: Instant,
    immediate: bool,
) -> Res<StoreLock> {
    let started = Instant::now();
    let rank = base::locks::Rank::Store;
    let inherited_deadline = rank.deadline();
    let wait_until = inherited_deadline.min(until);
    let held = base::locks::Held::enter(
        rank,
        if immediate { inherited_deadline } else { wait_until },
    )?;
    let key = std::fs::canonicalize(store).unwrap_or_else(|_| store.to_path_buf());
    let gate: &'static Gate = *LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert_with(|| Box::leak(Box::new(Gate::default())));
    let me = Holder::me();
    let path = store.join(".orch.lock");
    let op = if me.call.is_empty() { "store_lock" } else { me.call.as_str() };
    let threads = enter(gate, &me, &path, op, started, wait_until)?;
    let record = me.record();
    let create = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(record.as_bytes())
    };
    let mut pause = 1;
    loop {
        match create() {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            // Windows answers access denied while the previous lock file is still being deleted.
            Err(e)
                if cfg!(windows)
                    && e.kind() == std::io::ErrorKind::PermissionDenied
                    && Instant::now() < wait_until => {}
            Err(e) => return Err(io(e)),
        }
        let raw = std::fs::read_to_string(&path).unwrap_or_default();
        let holder = Holder::parse(&raw);
        let dead = dead(&holder.pid);
        if dead && clear_dead_lock(&path, &holder.pid, &raw, force) {
            let left = match holder.about() {
                about if about.is_empty() => String::new(),
                about => format!(" left by {about}"),
            };
            note.push_str(&format!(
                "replacing stale store lock (pid {} is dead){left}\n",
                holder.pid
            ));
            continue;
        }
        if !dead && force && std::fs::remove_file(&path).is_ok() {
            note.push_str(&format!("stealing store lock held by {holder}\n"));
            continue;
        }
        if holder.pid == me.pid {
            return Err(locked_out(holder.timeout_detail(&path, op, started, "")));
        }
        if Instant::now() >= wait_until {
            return Err(locked_out(holder.timeout_detail(&path, op, started, "")));
        }
        std::thread::sleep(Duration::from_millis(pause));
        pause = (pause * 2).min(50);
    }
    Ok(StoreLock {
        _file: LockFile { path, record },
        _threads: threads,
        _held: held,
    })
}
pub(super) fn locked<T>(store: &Path, force: bool, note: &mut String, f: impl FnOnce() -> Res<T>) -> Res<T> {
    run_with_store_guard(store, acquire(store, force, note, LOCK_WAIT)?, f)
}
pub fn with_lock<T>(store: &Path, force: bool, f: impl FnOnce() -> Res<T>) -> Res<T> {
    locked(store, force, &mut String::new(), f)
}
pub(crate) fn with_lock_until<T>(store: &Path, deadline: Instant, f: impl FnOnce() -> Res<T>) -> Res<T> {
    run_with_store_guard(store, acquire_until(store, false, &mut String::new(), deadline, false)?, f)
}

pub(crate) fn try_with_lock<T>(store: &Path, f: impl FnOnce() -> Res<T>) -> Res<T> {
    run_with_store_guard(store, acquire_until(store, false, &mut String::new(), Instant::now(), true)?, f)
}

pub(crate) fn run_with_store_guard<T, G>(_store: &Path, _guard: G, f: impl FnOnce() -> Res<T>) -> Res<T> {
    let result = f();
    #[cfg(all(test, loom))]
    RELEASE_OBSERVER.with(|observer| {
        if let Some(observe) = observer.get() {
            observe(_store);
        }
    });
    result
}

#[cfg(all(test, loom))]
std::thread_local! {
    static RELEASE_OBSERVER: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(test, loom))]
pub(crate) fn observe_store_releases(observe: fn(&Path), run: impl FnOnce()) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            RELEASE_OBSERVER.with(|observer| observer.set(None));
        }
    }
    assert!(RELEASE_OBSERVER.with(|observer| observer.replace(Some(observe))).is_none());
    let _reset = Reset;
    run();
}
pub fn lock_store(store: &Path) -> Res<StoreLock> {
    acquire(store, false, &mut String::new(), LOCK_WAIT)
}
