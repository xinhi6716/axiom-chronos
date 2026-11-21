use super::*;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::sync::Arc;

const STORE_RELEASE: &str = "claims leaf disagrees with claims.tsv at store release";
const FINISH: &str = "finish";
const BEGIN_A: &str = "begin-a";
const BEGIN_B: &str = "begin-b";

loom::lazy_static! {
    static ref STORE: sync::Mutex<()> = sync::Mutex::new(());
}

loom::thread_local! {
    static OMIT_INSERT: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

pub(super) fn omitting_insert() -> bool {
    OMIT_INSERT.with(std::cell::Cell::get)
}

struct StoreFiles {
    claims: File,
    directory: tempfile::TempDir,
}

impl StoreFiles {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        store::save_claims(directory.path(), &[]).unwrap();
        let claims = OpenOptions::new()
            .write(true)
            .open(directory.path().join("claims.tsv"))
            .unwrap();
        Self { claims, directory }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn publish(&self, rows: &[super::super::DiskClaim]) -> Res<()> {
        let bytes = store::encode_claims(rows);
        let mut file = &self.claims;
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(bytes.as_bytes()).unwrap();
        file.set_len(bytes.len().try_into().unwrap()).unwrap();
        Ok(())
    }

    fn with_store<T>(&self, update: impl FnOnce(Vec<super::super::DiskClaim>) -> Res<T>) -> Res<T> {
        store::run_with_store_guard(self.path(), STORE.lock().unwrap(), || {
            update(store::read_claims(self.path())?)
        })
    }
}

fn observe_release(store: &Path) {
    let disk = store::read_claims(store).unwrap();
    let expected: BTreeMap<_, _> = disk
        .iter()
        .filter(|row| super::super::reservation::committed_id(&row.attempt).is_none())
        .map(|row| (key(store, &row.unit), row.attempt.clone()))
        .collect();
    assert_eq!(
        disk.len(),
        disk.iter()
            .map(|row| &row.unit)
            .collect::<BTreeSet<_>>()
            .len(),
        "claims.tsv has one row per unit"
    );
    let now = Instant::now();
    let prefix = format!("{}|", store.display());
    let local: BTreeMap<_, _> = lock_leaf("observe_store_release", now, now, ())
        .unwrap()
        .iter()
        .filter(|(key, _)| key.starts_with(&prefix))
        .map(|(key, claim)| (key.clone(), claim.attempt_id.clone()))
        .collect();
    assert_eq!(local, expected, "{STORE_RELEASE}");
}

fn reservation(unit: &str) -> super::super::DiskClaim {
    super::super::DiskClaim {
        unit: unit.into(),
        attempt: format!("1-reserve-{unit}"),
        scope: vec![format!("{unit}.txt")],
        started: "2026-11-21T00:00:00Z".into(),
        module: String::new(),
        wish: String::new(),
        pid: std::process::id().to_string(),
        peers: Vec::new(),
    }
}

fn reserve(files: &StoreFiles, unit: &str) {
    files
        .with_store(|mut rows| {
            rows.push(reservation(unit));
            files.publish(&rows)
        })
        .unwrap();
}

fn begin(files: &StoreFiles, unit: &str) -> Res<()> {
    files.with_store(|rows| finalize(files.path(), rows, unit, |_, rows| files.publish(rows)))
}

fn finalize(
    store: &Path,
    mut rows: Vec<super::super::DiskClaim>,
    unit: &str,
    save: impl FnOnce(&Path, &[super::super::DiskClaim]) -> Res<()>,
) -> Res<()> {
    let row = rows
        .iter_mut()
        .find(|row| row.unit == unit)
        .expect("begin has a reservation");
    row.attempt =
        super::super::reservation::committed_id(&row.attempt).expect("reservation marker");
    let claim = Claim {
        dirty: BTreeSet::new(),
        attempt_id: row.attempt.clone(),
        base: "fixture-tree".into(),
    };
    publish_running(store, &rows, unit, claim, save)
}

fn finish(files: &StoreFiles) {
    files
        .with_store(|mut rows| {
            let index = rows
                .iter()
                .position(|row| row.unit == FINISH)
                .expect("finish has a live claim");
            let claim = rows.remove(index);
            remove_running(files.path(), &rows, FINISH, &claim.attempt, |_, rows| {
                files.publish(rows)
            })
        })
        .unwrap();
}

fn schedule(files: &Arc<StoreFiles>, skip_insert: bool) {
    reserve(files, FINISH);
    begin(files, FINISH).unwrap();
    reserve(files, BEGIN_A);
    reserve(files, BEGIN_B);

    let a = Arc::clone(files);
    let b = Arc::clone(files);
    let finished = Arc::clone(files);
    let begin_a = loom::thread::spawn(move || {
        OMIT_INSERT.with(|omit| omit.set(skip_insert));
        begin(&a, BEGIN_A).unwrap();
    });
    let begin_b = loom::thread::spawn(move || begin(&b, BEGIN_B).unwrap());
    let finish = loom::thread::spawn(move || finish(&finished));

    let now = Instant::now();
    let local = lock_leaf("reader", now, now, ()).unwrap();
    let observed: Vec<_> = local
        .values()
        .map(|claim| claim.attempt_id.clone())
        .collect();
    drop(local);
    let possible = [BEGIN_A, BEGIN_B, FINISH].map(|unit| format!("1-{unit}"));
    assert!(
        observed.iter().all(|id| possible.contains(id)),
        "reader copies only complete claims"
    );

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
}

fn check_t11(skip_insert: bool) -> Result<(), &'static str> {
    let files = Arc::new(StoreFiles::new());
    let result = std::panic::catch_unwind(move || {
        loom::model(move || {
            files.publish(&[]).unwrap();
            store::observe_store_releases(observe_release, || schedule(&files, skip_insert));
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
    let directory = tempfile::tempdir().unwrap();
    loom::model(move || {
        store::observe_store_releases(observe_release, || {
            let path = directory.path();
            store::with_lock(path, false, || {
                store::save_claims(path, &[reservation(BEGIN_A)])
            })
            .unwrap();
            let error = store::with_lock(path, false, || {
                finalize(path, store::read_claims(path)?, BEGIN_A, |_, _| {
                    Err(Failure::new("io", "fixture claims.tsv write error"))
                })
            })
            .unwrap_err();
            assert_eq!(error.message, "fixture claims.tsv write error");
            store::with_lock(path, false, || {
                finalize(path, store::read_claims(path)?, BEGIN_A, store::save_claims)
            })
            .expect("recover the reservation after failed publication");
        });
    });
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
