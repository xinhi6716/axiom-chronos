use super::*;
use std::sync::Arc;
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
    pub(super) accept_in_flight: HashMap<String, AcceptHolder>,
}

pub(super) struct ClaimsLeaf {
    table: sync::Mutex<ClaimsTable>,
    holder: Mutex<Option<LeafHolder>>,
}

type Leaves = Mutex<HashMap<PathBuf, Arc<ClaimsLeaf>>>;

fn leaves() -> &'static Leaves {
    #[cfg(not(all(test, loom)))]
    {
        use std::sync::OnceLock;

        static LEAVES: OnceLock<Leaves> = OnceLock::new();
        LEAVES.get_or_init(Leaves::default)
    }
    #[cfg(all(test, loom))]
    {
        loom::lazy_static! {
            static ref LEAVES: Leaves = Leaves::default();
        }
        &LEAVES
    }
}

pub(super) fn leaf_for(store: &Path) -> Arc<ClaimsLeaf> {
    let key = std::fs::canonicalize(store).unwrap_or_else(|_| store.to_path_buf());
    leaves()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert_with(|| {
            Arc::new(ClaimsLeaf {
                table: sync::Mutex::new(ClaimsTable::default()),
                holder: Mutex::new(None),
            })
        })
        .clone()
}

pub(super) fn running_units() -> Res<Vec<String>> {
    let leaves: Vec<_> = leaves()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    let deadline = base::locks::Rank::Claims.deadline();
    let mut units = Vec::new();
    for leaf in leaves {
        units.extend(leaf.lock_within("claims", deadline)?.keys().cloned());
    }
    units.sort();
    Ok(units)
}

#[cfg(not(all(test, loom)))]
mod sync {
    use super::{ClaimsTable, Duration, Instant};
    pub(super) use std::sync::{Mutex, MutexGuard};
    use std::sync::TryLockResult;

    pub(super) fn acquire(table: &Mutex<ClaimsTable>) -> TryLockResult<MutexGuard<'_, ClaimsTable>> {
        table.try_lock()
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
    use super::{ClaimsTable, Instant};
    pub(super) use loom::sync::{Mutex, MutexGuard};
    use std::sync::{TryLockError, TryLockResult};

    pub(super) fn acquire(table: &Mutex<ClaimsTable>) -> TryLockResult<MutexGuard<'_, ClaimsTable>> {
        table.lock().map_err(TryLockError::Poisoned)
    }

    pub(super) fn retry(_deadline: Instant) -> bool {
        unreachable!("Loom parks on the leaf mutex until an acquisition can complete")
    }
}

use sync::MutexGuard;

pub(super) struct ClaimsGuard<'a, H = base::locks::Held> {
    guard: MutexGuard<'a, ClaimsTable>,
    holder: &'a Mutex<Option<LeafHolder>>,
    _held: H,
}

impl<H> Drop for ClaimsGuard<'_, H> {
    fn drop(&mut self) {
        *self.holder.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl<H> std::ops::Deref for ClaimsGuard<'_, H> {
    type Target = HashMap<String, Claim>;
    fn deref(&self) -> &Self::Target {
        &self.guard.running
    }
}

impl<H> std::ops::DerefMut for ClaimsGuard<'_, H> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard.running
    }
}

impl<H> ClaimsGuard<'_, H> {
    pub(super) fn accept_map(&mut self) -> &mut HashMap<String, AcceptHolder> {
        &mut self.guard.accept_in_flight
    }

    pub(super) fn remove_matching(&mut self, unit: &str, attempt: &str) {
        if self.get(unit).is_some_and(|claim| claim.attempt_id == attempt) {
            self.remove(unit);
        }
    }
}

impl ClaimsLeaf {
    pub(super) fn lock(&self, operation: &str) -> Res<ClaimsGuard<'_>> {
        self.lock_within(operation, base::locks::Rank::Claims.deadline())
    }

    fn lock_within(&self, operation: &str, deadline: Instant) -> Res<ClaimsGuard<'_>> {
        let held = base::locks::Held::enter(base::locks::Rank::Claims, deadline)?;
        self.lock_leaf(operation, deadline, held)
    }

    fn lock_leaf<H>(&self, operation: &str, deadline: Instant, held: H) -> Res<ClaimsGuard<'_, H>> {
        let started = Instant::now();
        let guard = loop {
            match sync::acquire(&self.table) {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            if !sync::retry(deadline) {
                let info = self.holder.lock().unwrap_or_else(|e| e.into_inner()).clone();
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
        };
        *self.holder.lock().unwrap_or_else(|e| e.into_inner()) = Some(LeafHolder {
            pid: std::process::id(),
            process_start: base::locks::process_start_id(),
            call: super::store::current_call(),
            operation: operation.to_owned(),
            started: base::now_iso(),
        });
        Ok(ClaimsGuard {
            guard,
            holder: &self.holder,
            _held: held,
        })
    }
}

pub(super) fn publish_running(
    store: &Path,
    rows: &[super::DiskClaim],
    unit: &str,
    claim: Claim,
    save: impl FnOnce(&Path, &[super::DiskClaim]) -> Res<()>,
) -> Res<()> {
    let leaf = leaf_for(store);
    let mut local = leaf.lock("claims")?;
    save(store, rows)?;
    #[cfg(all(test, loom))]
    if loom_claims::omitting_insert() {
        return Ok(());
    }
    local.insert(unit.to_owned(), claim);
    Ok(())
}

pub(super) fn remove_running(
    store: &Path,
    rows: &[super::DiskClaim],
    unit: &str,
    attempt: &str,
    save: impl FnOnce(&Path, &[super::DiskClaim]) -> Res<()>,
) -> Res<()> {
    let leaf = leaf_for(store);
    let mut local = leaf.lock("claims")?;
    save(store, rows)?;
    local.remove_matching(unit, attempt);
    Ok(())
}

#[cfg(all(test, loom))]
#[path = "claims_loom.rs"]
mod loom_claims;
