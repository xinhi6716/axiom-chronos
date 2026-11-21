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
        static ref HOLDER: Mutex<Option<LeafHolder>> = Mutex::new(None);
    }

    pub(super) fn acquire() -> TryLockResult<MutexGuard<'static, ClaimsTable>> {
        TABLE.lock().map_err(TryLockError::Poisoned)
    }

    pub(super) fn holder_meta() -> &'static Mutex<Option<LeafHolder>> {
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

#[cfg(all(test, loom))]
mod loom_claims {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs::{File, OpenOptions};
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::Arc;

    const STORE_RELEASE: &str = "claims leaf disagrees with claims.tsv at store release";
    const FINISH: &str = "finish";
    const BEGIN_A: &str = "begin-a";
    const BEGIN_B: &str = "begin-b";
    const UNITS: [&str; 3] = [FINISH, BEGIN_A, BEGIN_B];

    loom::lazy_static! {
        static ref STORE: sync::Mutex<()> = sync::Mutex::new(());
    }

    fn row(unit: &str) -> super::super::DiskClaim {
        super::super::DiskClaim {
            unit: unit.into(),
            attempt: format!("{unit}-attempt"),
            scope: vec![format!("{unit}.txt")],
            started: "2026-11-21T00:00:00Z".into(),
            module: String::new(),
            wish: String::new(),
            pid: std::process::id().to_string(),
            peers: Vec::new(),
        }
    }

    struct StoreFiles {
        claims: File,
        directory: tempfile::TempDir,
        snapshots: [Vec<u8>; 8],
    }

    impl StoreFiles {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("claims.tsv");
            let snapshots = std::array::from_fn(|mask| {
                let rows: Vec<_> = UNITS
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| mask & (1 << bit) != 0)
                    .map(|(_, unit)| row(unit))
                    .collect();
                store::save_claims(directory.path(), &rows).unwrap();
                std::fs::read(&path).unwrap()
            });
            let claims = OpenOptions::new().write(true).open(path).unwrap();
            Self {
                directory,
                claims,
                snapshots,
            }
        }

        fn path(&self) -> &Path {
            self.directory.path()
        }

        fn publish(&self, rows: &[super::super::DiskClaim]) {
            let mask: usize = rows.iter().fold(0, |mask, row| {
                let bit = UNITS.iter().position(|unit| *unit == row.unit).unwrap();
                mask | (1 << bit)
            });
            assert_eq!(rows.len(), mask.count_ones() as usize);
            let bytes = &self.snapshots[mask];
            let mut file = &self.claims;
            file.seek(SeekFrom::Start(0)).unwrap();
            file.write_all(bytes).unwrap();
            file.set_len(bytes.len().try_into().unwrap()).unwrap();
        }
    }

    fn insert(leaf: &mut ClaimsGuard, store: &Path, row: &super::super::DiskClaim) {
        let claim = Claim {
            dirty: BTreeSet::new(),
            attempt_id: row.attempt.clone(),
            base: "fixture-tree".into(),
        };
        assert!(leaf.insert(key(store, &row.unit), claim).is_none());
    }

    fn with_store(
        files: &StoreFiles,
        update_rows: impl FnOnce(&mut Vec<super::super::DiskClaim>),
        update_leaf: impl FnOnce(&mut ClaimsGuard),
    ) {
        let _store = STORE.lock().unwrap();
        let store = files.path();
        let mut rows = store::read_claims(store).unwrap();
        update_rows(&mut rows);
        files.publish(&rows);
        let disk = store::read_claims(store).unwrap();
        let expected: BTreeMap<_, _> = disk
            .iter()
            .map(|r| (key(store, &r.unit), r.attempt.clone()))
            .collect();
        assert_eq!(
            disk.len(),
            expected.len(),
            "claims.tsv has one row per unit"
        );
        let mut leaf = lock_claims().unwrap();
        update_leaf(&mut leaf);
        let local: BTreeMap<_, _> = leaf
            .iter()
            .map(|(key, claim)| (key.clone(), claim.attempt_id.clone()))
            .collect();
        assert_eq!(local, expected, "{STORE_RELEASE}");
    }

    fn begin(files: &StoreFiles, unit: &str, skip_insert: bool) {
        let claim = row(unit);
        with_store(
            files,
            |rows| rows.push(claim.clone()),
            |leaf| {
                if !skip_insert {
                    insert(leaf, files.path(), &claim);
                }
            },
        );
    }

    fn check_t11(skip_insert: bool) -> Result<(), &'static str> {
        let files = Arc::new(StoreFiles::new());
        let result = std::panic::catch_unwind(move || {
            loom::model(move || {
                let finishing = row(FINISH);
                with_store(
                    &files,
                    |rows| {
                        rows.clear();
                        rows.push(finishing.clone());
                    },
                    |leaf| insert(leaf, files.path(), &finishing),
                );
                let a = Arc::clone(&files);
                let b = Arc::clone(&files);
                let finished = Arc::clone(&files);
                let begin_a = loom::thread::spawn(move || begin(&a, BEGIN_A, skip_insert));
                let begin_b = loom::thread::spawn(move || begin(&b, BEGIN_B, false));
                let finish = loom::thread::spawn(move || {
                    let attempt = row(FINISH).attempt;
                    with_store(
                        &finished,
                        |rows| {
                            let index = rows
                                .iter()
                                .position(|row| row.unit == FINISH && row.attempt == attempt)
                                .expect("finish finds its matching persisted claim");
                            rows.remove(index);
                        },
                        |leaf| {
                            let local = leaf.remove(&key(finished.path(), FINISH));
                            assert_eq!(
                                local.map(|claim| claim.attempt_id),
                                Some(attempt.clone()),
                                "finish removes its matching local claim"
                            );
                        },
                    );
                });
                {
                    let now = Instant::now();
                    let local = lock_leaf("reader", now, now, ()).unwrap();
                    let observed: Vec<_> = local
                        .values()
                        .map(|claim| claim.attempt_id.clone())
                        .collect();
                    drop(local);
                    let possible = [
                        row(BEGIN_A).attempt,
                        row(BEGIN_B).attempt,
                        row(FINISH).attempt,
                    ];
                    assert!(
                        observed.iter().all(|id| possible.contains(id)),
                        "reader copies only complete claims"
                    );
                }
                begin_a.join().unwrap();
                begin_b.join().unwrap();
                finish.join().unwrap();
                let mut units: Vec<_> = store::read_claims(files.path())
                    .unwrap()
                    .into_iter()
                    .map(|row| row.unit)
                    .collect();
                units.sort();
                assert_eq!(
                    units,
                    [BEGIN_A, BEGIN_B],
                    "both begin claims survive the finish"
                );
            })
        });
        match result {
            Ok(()) => Ok(()),
            Err(panic)
                if panic
                    .downcast_ref::<String>()
                    .is_some_and(|message| message.contains(STORE_RELEASE)) =>
            {
                Err(STORE_RELEASE)
            }
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    #[test]
    fn loom_real_claims_leaf_t11() {
        assert_eq!(
            check_t11(false),
            Ok(()),
            "T11 must preserve both begin inserts and agree at every store release"
        );
    }

    #[test]
    fn loom_real_claims_leaf_t11_rejects_a_lost_insert() {
        assert_eq!(
            check_t11(true),
            Err(STORE_RELEASE),
            "T11 must detect the omitted insert at the store release"
        );
    }
}
