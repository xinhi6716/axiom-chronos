use super::*;
use std::cell::Cell;

thread_local! {
    static EXPIRE_AFTER_ISSUE: Cell<Option<u64>> = const { Cell::new(None) };
}

pub(in crate::orch::supervise) fn after_issue(store: &Path) {
    if let Some(expiry) = EXPIRE_AFTER_ISSUE.with(Cell::take) {
        let lock = lock_file(&store.join("supervise-state.lock")).unwrap();
        lock.try_lock().expect("clock publication must leave the supervisor journal unlocked");
        drop(lock);
        base::clock::issue(store, i64::try_from(expiry).unwrap()).unwrap();
    }
}

#[test]
fn checkpoint_and_maintenance_recheck_expiry_after_unlocked_clock_publication() {
    for checkpointing in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        let owner = Owner::current().unwrap();
        let lease = claim(store, "u0", &owner, now_ms(store).unwrap()).unwrap().unwrap();
        EXPIRE_AFTER_ISSUE.with(|expiry| expiry.set(Some(lease.expires_ms)));
        if checkpointing {
            let result = checkpoint(store, "u0", &lease, Stage::Claimed, |entry| {
                entry.stage = Stage::PrepareWriter;
            });
            assert!(matches!(result, Err(e) if e.kind == "conflict"));
            assert_eq!(load(store).unwrap().entries["u0"].stage, Stage::Claimed);
        } else {
            maintain(store, &owner, true).unwrap();
            assert_eq!(load(store).unwrap().entries["u0"].stage, Stage::Released);
        }
    }
}
