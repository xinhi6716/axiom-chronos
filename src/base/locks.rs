use super::{Failure, Res};
use std::{
    cell::{Cell, RefCell},
    fs::{self, File, OpenOptions, TryLockError},
    io::Write,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank { InterjectionOutbox, Interjection, Store, Goal, Events, Runs, Routing, Claims, Clock }

thread_local! {
    static HELD: RefCell<Vec<(Rank, Instant)>> = const { RefCell::new(Vec::new()) };
    static TICK: Cell<Duration> = const { Cell::new(Duration::from_secs(1)) };
    static NEXT_STORE_RANK: Cell<Rank> = const { Cell::new(Rank::Store) };
}

impl Rank {
    pub fn cap(self) -> Duration {
        TICK.get() * match self {
            Self::InterjectionOutbox | Self::Interjection | Self::Store | Self::Goal => 30,
            Self::Events | Self::Clock => 10, Self::Runs | Self::Routing => 5, Self::Claims => 1,
        }
    }
    pub fn deadline(self) -> Instant {
        let own = Instant::now() + self.cap();
        HELD.with_borrow(|stack| stack.last().map_or(own, |(_, outer)| own.min(*outer)))
    }

    pub(crate) fn for_store_lock<T>(self, acquire: impl FnOnce() -> Res<T>) -> Res<T> {
        struct Restore(Rank);
        impl Drop for Restore { fn drop(&mut self) { NEXT_STORE_RANK.set(self.0); } }
        let _restore = Restore(NEXT_STORE_RANK.replace(self));
        acquire()
    }
}

pub fn current_tick() -> Duration {
    TICK.get()
}

pub fn process_start_id() -> String {
    process_start()
}

pub fn with_test_tick<T>(tick: Duration, run: impl FnOnce() -> T) -> T {
    struct Restore(Duration);
    impl Drop for Restore { fn drop(&mut self) { TICK.set(self.0); } }
    let _restore = Restore(TICK.replace(tick.min(Duration::from_secs(1))));
    run()
}

pub struct Held { rank: Rank, _local: PhantomData<Rc<()>> }
impl Held {
    pub fn enter(rank: Rank, deadline: Instant) -> Res<Self> {
        let rank = if rank == Rank::Store { NEXT_STORE_RANK.replace(Rank::Store) } else { rank };
        HELD.with_borrow_mut(|stack| {
            if let Some((prior, _)) = stack.iter().find(|(r,_)| *r >= rank) {
                let error = Failure::new("lock_order", format!("cannot acquire {rank:?} under {prior:?}"));
                if cfg!(any(test, debug_assertions)) { panic!("{error}"); }
                return Err(error);
            }
            stack.push((rank, deadline));
            Ok(Self { rank, _local: PhantomData })
        })
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        HELD.with_borrow_mut(|stack| stack.retain(|(r,_)| *r != self.rank));
    }
}
pub fn child_allowed() -> Res<()> {
    HELD.with_borrow(|stack| match stack.last() {
        Some((r,_)) => Err(Failure::new("child_under_lock", format!("child requested while holding {r:?}"))),
        None => Ok(()),
    })
}

pub struct FileGuard {
    holder: PathBuf,
    file: File,
    _held: Held,
    timing: Option<EventTiming>,
}
impl Drop for FileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.holder);
        // Windows can defer releasing a byte-range lock when a handle closes.
        let _ = self.file.unlock();
        if let Some(timing) = &self.timing {
            timing.write(timing.acquired.elapsed());
        }
    }
}

struct EventTiming {
    trace: PathBuf,
    lock: PathBuf,
    operation: String,
    wait: Duration,
    acquired: Instant,
}

impl EventTiming {
    fn write(&self, hold: Duration) {
        let line = format!("{}\t{}\t{}\t{}\t{}\n",
            std::process::id(), self.operation, self.wait.as_micros(), hold.as_micros(),
            self.lock.display());
        let result = OpenOptions::new().create(true).append(true).open(&self.trace)
            .and_then(|mut file| file.write_all(line.as_bytes()));
        if let Err(error) = result {
            eprintln!("event lock trace: {error}");
        }
    }
}

pub fn file(path: &Path, rank: Rank, operation: &str, until: Instant) -> Res<FileGuard> {
    let deadline = rank.deadline().min(until);
    acquire_file(path, rank, operation, deadline, deadline)
}

pub(crate) fn try_file(path: &Path, rank: Rank, operation: &str) -> Res<FileGuard> {
    acquire_file(path, rank, operation, Instant::now(), rank.deadline())
}

fn acquire_file(
    path: &Path, rank: Rank, operation: &str, wait_until: Instant, held_until: Instant,
) -> Res<FileGuard> {
    let started = Instant::now();
    let held = Held::enter(rank, held_until)?;
    let io = |e: std::io::Error| Failure::new("io", format!("{}: {e}", path.display()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io)?;
    }
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(io)?;
    let holder = path.with_extension("holder");
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::Error(e)) => return Err(io(e)),
            Err(TryLockError::WouldBlock) => {
                let left = wait_until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    let record = fs::read_to_string(&holder).unwrap_or_default();
                    let pid = record.lines().find_map(|l| l.strip_prefix("pid=").and_then(|s| s.parse().ok()));
                    let known = pid.is_some_and(super::proc::pid_alive) && record.lines().any(|l| l.starts_with("process_start="));
                    let label = if known { "holder" } else { "holder unknown" };
                    let summary = record.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
                    let summary = if summary.is_empty() { "pid=unknown process_start=unknown call=unknown started=unknown".into() } else { summary };
                    return Err(Failure::new("lock_timeout", format!("lock={} operation={operation} waited_ms={} {label}: {summary}", path.display(), started.elapsed().as_millis())));
                }
                std::thread::sleep(left.min(Duration::from_millis(5)));
            }
        }
    }
    let acquired = Instant::now();
    let record = format!("pid={}\nprocess_start={}\ncall={:?}\noperation={operation}\nstarted={}\n",std::process::id(), process_start(), std::thread::current().id(), super::now_iso());
    let timing = (rank == Rank::Events).then(|| std::env::var_os("AXIOM_EVENT_LOCK_TRACE")).flatten()
        .map(|trace| EventTiming {
            trace: trace.into(), lock: path.into(), operation: operation.into(),
            wait: acquired - started, acquired,
        });
    let guard = FileGuard { holder, file, _held: held, timing };
    super::atomic_write(&guard.holder, record.as_bytes()).map_err(io)?;
    Ok(guard)
}

pub fn lock_runs(store: &Path, operation: &str) -> Res<FileGuard> {
    lock_runs_within(store, operation, Rank::Runs.deadline())
}

pub fn lock_runs_within(store: &Path, operation: &str, until: Instant) -> Res<FileGuard> {
    file(&store.join("receipts").join("runs.lock"), Rank::Runs, operation, until)
}

pub fn lock_routing(store: &Path, operation: &str) -> Res<FileGuard> {
    lock_routing_within(store, operation, Rank::Routing.deadline())
}

pub fn lock_routing_within(store: &Path, operation: &str, until: Instant) -> Res<FileGuard> {
    file(&store.join("receipts").join("routing.lock"), Rank::Routing, operation, until)
}

#[cfg(test)]
mod tests {
    use super::{lock_runs, OpenOptions, TryLockError};

    #[test]
    fn dropping_guard_unlocks_before_the_handle_closes() {
        let store = tempfile::tempdir().unwrap();
        let guard = lock_runs(store.path(), "release").unwrap();
        let duplicate = guard.file.try_clone().unwrap();
        let contender = OpenOptions::new().read(true).write(true)
            .open(store.path().join("receipts/runs.lock")).unwrap();
        assert!(matches!(contender.try_lock(), Err(TryLockError::WouldBlock)));
        drop(guard);
        assert!(contender.try_lock().is_ok(), "dropping the receipt guard must release the lock while the file handle remains open");
        drop(duplicate);
    }
}

fn process_start() -> String {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{Foundation::FILETIME, System::Threading::{GetCurrentProcess, GetProcessTimes}};
        let mut times = [FILETIME { dwLowDateTime:0, dwHighDateTime:0 }; 4];
        if GetProcessTimes(GetCurrentProcess(), &mut times[0], &mut times[1], &mut times[2], &mut times[3]) != 0 {
            return (((times[0].dwHighDateTime as u64) << 32) | times[0].dwLowDateTime as u64).to_string();
        }
    }
    #[cfg(target_os="linux")]
    if let Ok(stat) = fs::read_to_string("/proc/self/stat") {
        if let Some(start) = stat.rsplit_once(')').and_then(|(_,fields)| fields.split_whitespace().nth(19)) { return start.to_string(); }
    }
    "unknown".into()
}
