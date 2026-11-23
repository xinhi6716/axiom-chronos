use super::*;
use std::time::Instant;

#[derive(Clone)]
pub(super) struct Claim {
    pub(super) dirty: BTreeSet<String>,
    pub(super) attempt_id: String,
    pub(super) base: String,
}

#[derive(Clone)]
pub(super) struct AcceptHolder {
    pub(super) token: String,
    pub(super) unit: String,
    pub(super) pid: u32,
    pub(super) process_start: String,
    pub(super) call: String,
    pub(super) started: String,
}

impl AcceptHolder {
    pub(super) fn me(unit: &str) -> Self {
        Self {
            token: base::unique(),
            unit: unit.to_owned(),
            pid: std::process::id(),
            process_start: base::locks::process_start_id(),
            call: super::store::current_call(),
            started: base::now_iso(),
        }
    }
    pub(super) fn summary(&self) -> String {
        format!(
            "unit={} pid={} process_start={} call={} started={}",
            self.unit, self.pid, self.process_start, self.call, self.started
        )
    }
}

#[derive(Clone)]
struct LeafHolder {
    pid: u32,
    process_start: String,
    call: String,
    operation: String,
    started: String,
}

#[derive(Default)]
pub(super) struct ClaimsTable {
    pub(super) running: HashMap<String, Claim>,
    pub(super) accept_in_flight: HashMap<(PathBuf, String), AcceptHolder>,
}

#[cfg(not(all(test, loom)))]
mod sync {
    use super::{ClaimsTable, Duration, Instant, LeafHolder, Mutex, OnceLock};
    pub(super) use std::sync::MutexGuard;
    use std::sync::TryLockResult;

    static TABLE: OnceLock<Mutex<ClaimsTable>> = OnceLock::new();
    static HOLDER: OnceLock<Mutex<Option<LeafHolder>>> = OnceLock::new();

    pub(super) fn acquire() -> TryLockResult<MutexGuard<'static, ClaimsTable>> {
        TABLE
            .get_or_init(|| Mutex::new(ClaimsTable::default()))
            .try_lock()
    }

    pub(super) fn holder_meta() -> &'static Mutex<Option<LeafHolder>> {
        HOLDER.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn retry(deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(Duration::from_millis(5)));
        true
    }
}

#[cfg(all(test, loom))]
mod sync {
    use super::{ClaimsTable, Instant, LeafHolder};
    pub(super) use loom::sync::{Mutex, MutexGuard};
    use std::sync::{TryLockError, TryLockResult};

    loom::lazy_static! {
        static ref TABLE: Mutex<ClaimsTable> = Mutex::new(ClaimsTable::default());
        static ref HOLDER: std::sync::Mutex<Option<LeafHolder>> = std::sync::Mutex::new(None);
    }

    pub(super) fn acquire() -> TryLockResult<MutexGuard<'static, ClaimsTable>> {
        TABLE.lock().map_err(TryLockError::Poisoned)
    }

    pub(super) fn holder_meta() -> &'static std::sync::Mutex<Option<LeafHolder>> {
        &HOLDER
    }

    pub(super) fn retry(_deadline: Instant) -> bool {
        unreachable!("Loom parks on the leaf mutex until an acquisition can complete")
    }
}

use sync::{holder_meta, MutexGuard};

pub(super) struct ClaimsGuard<H = base::locks::Held> {
    guard: MutexGuard<'static, ClaimsTable>,
    _held: H,
}

impl<H> Drop for ClaimsGuard<H> {
    fn drop(&mut self) {
        *holder_meta().lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl<H> std::ops::Deref for ClaimsGuard<H> {
    type Target = HashMap<String, Claim>;
    fn deref(&self) -> &Self::Target {
        &self.guard.running
    }
}

impl<H> std::ops::DerefMut for ClaimsGuard<H> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard.running
    }
}

impl<H> ClaimsGuard<H> {
    pub(super) fn accept_map(&mut self) -> &mut HashMap<(PathBuf, String), AcceptHolder> {
        &mut self.guard.accept_in_flight
    }

    pub(super) fn remove_matching(&mut self, store: &Path, unit: &str, attempt: &str) {
        let key = key(store, unit);
        if self.get(&key).is_some_and(|claim| claim.attempt_id == attempt) {
            self.remove(&key);
        }
    }
}

pub(super) fn lock_claims() -> Res<ClaimsGuard> {
    lock_claims_op("claims")
}

pub(super) fn lock_claims_op(operation: &str) -> Res<ClaimsGuard> {
    let started = Instant::now();
    let rank = base::locks::Rank::Claims;
    let deadline = rank.deadline();
    let held = base::locks::Held::enter(rank, deadline)?;
    lock_leaf(operation, started, deadline, held)
}

fn lock_leaf<H>(
    operation: &str,
    started: Instant,
    deadline: Instant,
    held: H,
) -> Res<ClaimsGuard<H>> {
    loop {
        match sync::acquire() {
            Ok(guard) => {
                *holder_meta().lock().unwrap_or_else(|e| e.into_inner()) = Some(LeafHolder {
                    pid: std::process::id(),
                    process_start: base::locks::process_start_id(),
                    call: super::store::current_call(),
                    operation: operation.to_owned(),
                    started: base::now_iso(),
                });
                return Ok(ClaimsGuard { guard, _held: held });
            }
            Err(std::sync::TryLockError::Poisoned(e)) => {
                *holder_meta().lock().unwrap_or_else(|e| e.into_inner()) = Some(LeafHolder {
                    pid: std::process::id(),
                    process_start: base::locks::process_start_id(),
                    call: super::store::current_call(),
                    operation: operation.to_owned(),
                    started: base::now_iso(),
                });
                return Ok(ClaimsGuard {
                    guard: e.into_inner(),
                    _held: held,
                });
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                if !sync::retry(deadline) {
                    let info = holder_meta()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let detail = match info {
                        Some(h) => format!(
                            "holder: pid={} process_start={} call={} operation={} started={}",
                            h.pid, h.process_start, h.call, h.operation, h.started
                        ),
                        None => format!(
                            "holder unknown: pid={} process_start=unknown call=unknown started=unknown",
                            std::process::id()
                        ),
                    };
                    return Err(Failure::new(
                        "lock_timeout",
                        format!(
                            "lock=claims operation={operation} waited_ms={} {detail}",
                            started.elapsed().as_millis()
                        ),
                    ));
                }
            }
        }
    }
}

pub(super) fn key(store: &Path, unit: &str) -> String {
    format!("{}|{unit}", store.display())
}

pub(super) fn publish_running(
    store: &Path,
    rows: &[super::DiskClaim],
    unit: &str,
    claim: Claim,
    save: impl FnOnce(&Path, &[super::DiskClaim]) -> Res<()>,
) -> Res<()> {
    let mut local = lock_claims()?;
    save(store, rows)?;
    #[cfg(all(test, loom))]
    if loom_claims::omitting_insert() {
        return Ok(());
    }
    local.insert(key(store, unit), claim);
    Ok(())
}

pub(super) fn remove_running(
    store: &Path,
    rows: &[super::DiskClaim],
    unit: &str,
    attempt: &str,
    save: impl FnOnce(&Path, &[super::DiskClaim]) -> Res<()>,
) -> Res<()> {
    let mut local = lock_claims()?;
    save(store, rows)?;
    local.remove_matching(store, unit, attempt);
    Ok(())
}

#[cfg(all(test, loom))]
#[path = "claims_loom.rs"]
mod loom_claims;
