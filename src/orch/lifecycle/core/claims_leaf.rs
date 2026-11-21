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

static TABLE: OnceLock<Mutex<ClaimsTable>> = OnceLock::new();
static HOLDER: OnceLock<Mutex<Option<LeafHolder>>> = OnceLock::new();

fn table() -> &'static Mutex<ClaimsTable> {
    TABLE.get_or_init(|| Mutex::new(ClaimsTable::default()))
}

fn holder_meta() -> &'static Mutex<Option<LeafHolder>> {
    HOLDER.get_or_init(|| Mutex::new(None))
}

pub(super) struct ClaimsGuard {
    guard: std::sync::MutexGuard<'static, ClaimsTable>,
    _held: base::locks::Held,
}

impl Drop for ClaimsGuard {
    fn drop(&mut self) {
        *holder_meta().lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl std::ops::Deref for ClaimsGuard {
    type Target = HashMap<String, Claim>;
    fn deref(&self) -> &Self::Target {
        &self.guard.running
    }
}

impl std::ops::DerefMut for ClaimsGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard.running
    }
}

impl ClaimsGuard {
    pub(super) fn accept_map(&mut self) -> &mut HashMap<(PathBuf, String), AcceptHolder> {
        &mut self.guard.accept_in_flight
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
    loop {
        match table().try_lock() {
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
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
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
                std::thread::sleep(left.min(Duration::from_millis(5)));
            }
        }
    }
}

pub(super) fn key(store: &Path, unit: &str) -> String {
    format!("{}|{unit}", store.display())
}

#[cfg(all(test, loom))]
mod loom_claims {
    const STORE_RELEASE: &str = "claims leaf disagrees with claims.tsv at store release";

    fn check_t11(_skip_insert: bool) -> Result<(), &'static str> {
        Err("not_implemented")
    }

    #[test]
    fn loom_real_claims_leaf_t11() {
        assert_eq!(check_t11(false), Ok(()), "T11 must preserve both begin inserts and agree at every store release");
    }

    #[test]
    fn loom_real_claims_leaf_t11_rejects_a_lost_insert() {
        assert_eq!(check_t11(true), Err(STORE_RELEASE), "T11 must detect the omitted insert at the store release");
    }
}
