use super::*;
use std::cell::RefCell;

thread_local! {
    static DURING_NORMALIZE: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
}

pub(super) fn during_normalize() {
    DURING_NORMALIZE.with_borrow(|hook| {
        if let Some(hook) = hook {
            hook();
        }
    });
}

#[test]
fn ledger_registration_resolves_paths_without_blocking_peer_writers() {
    let home = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(home.path()).unwrap();
    let peer = Ledger::open(home.path()).unwrap();
    peer.conn.busy_timeout(Duration::ZERO).unwrap();
    let owner = Owner { project: "test".into(), wish: None };

    DURING_NORMALIZE.with_borrow_mut(|hook| {
        *hook = Some(Box::new(move || {
            // Pause path resolution until an independent writer can acquire and release SQLite.
            let transaction = peer.conn.execute_batch("BEGIN IMMEDIATE; ROLLBACK");
            assert!(transaction.is_ok(), "path resolution held the SQLite writer lock: {transaction:?}");
        }));
    });
    let worktree = home.path().join("writer");
    ledger.take_over(&worktree, Class::Worktree, &owner, serde_json::json!({})).unwrap();
    let cache = home.path().join("target");
    ledger.register(&cache, Class::BuildCache, &owner, serde_json::json!({})).unwrap();
    let lease = ledger.register_scratch_and_lease(&home.path().join("scratch"), &owner).unwrap();
    drop(lease);
    DURING_NORMALIZE.with_borrow_mut(|hook| { hook.take(); });
}
