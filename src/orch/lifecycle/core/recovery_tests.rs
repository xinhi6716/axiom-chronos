use super::*;
use crate::orch::{self, Begin};
use std::{cell::{Cell, RefCell}, fs, path::PathBuf, process::Command};

thread_local! {
    static FAIL_RECONCILE: Cell<bool> = const { Cell::new(false) };
    static MISSING: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn before_reconcile() -> Res<()> {
    if FAIL_RECONCILE.replace(false) {
        return Err(Failure::new("reconcile_fault", "fixture journal unavailable"));
    }
    Ok(())
}

pub(super) fn settle_fault(attempt: &str) -> Res<()> {
    if MISSING.with_borrow(|id| id.as_deref() == Some(attempt)) {
        MISSING.take();
        return Err(Failure::new("attempt_not_open", "fixture has no open receipt"));
    }
    Ok(())
}

pub(crate) fn after_reservation(store: &Path) {
    if std::env::var_os("ORCH_TEST_PREOPEN_CRASH").as_deref() == Some(store.as_os_str()) {
        std::process::exit(86);
    }
}

struct Fixture {
    home: tempfile::TempDir,
    store: PathBuf,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let store = home.path().join("orchestrate/recovery");
        let repo = home.path().join("repo");
        fs::create_dir_all(store.join("reports")).unwrap();
        fs::create_dir(store.join("inbox")).unwrap();
        fs::create_dir(&repo).unwrap();
        assert!(Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
        let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
        for unit in ["a", "b"] {
            let brief = store.join(format!("{unit}.brief"));
            fs::write(&brief, format!("GOAL test\nSCOPE {unit}.txt\nVERIFY echo ok\n")).unwrap();
            units.push_str(&format!("{unit}\tm\tpending\t\t\t\t{}\n", brief.display()));
        }
        fs::write(store.join("units.tsv"), units).unwrap();
        Self { home, store, repo }
    }

    fn child(&self, mode: &str) {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "orch::hooks::recovery_tests::owner_child"])
            .env("AXIOM_HOME", self.home.path())
            .env("ORCH_TEST_RECEIPT_STORE", &self.store)
            .env("ORCH_TEST_RECEIPT_REPO", &self.repo)
            .env("ORCH_TEST_RECEIPT_MODE", mode);
        if mode == "preopen" { cmd.env("ORCH_TEST_PREOPEN_CRASH", &self.store); }
        let status = cmd.status().unwrap();
        assert_eq!(status.code(), Some(if mode == "preopen" { 86 } else { 0 }));
    }

    fn begin(&self, unit: &str) -> Res<String> {
        let (result, _) = lifecycle::begin_dispatch(&self.store, unit, "sol", &self.repo, false, true);
        match result? {
            Some(Begin::Run { attempt_id, .. }) => Ok(attempt_id),
            _ => Err(Failure::new("reused", "fixture expected a runnable lease")),
        }
    }

    fn checkpoint(&self, unit: &str) -> Value {
        serde_json::from_slice(&fs::read(self.store.join(format!("checkpoints/{unit}.json"))).unwrap()).unwrap()
    }
}

#[test]
fn owner_child() {
    let Some(store) = std::env::var_os("ORCH_TEST_RECEIPT_STORE").map(PathBuf::from) else { return };
    let repo = PathBuf::from(std::env::var_os("ORCH_TEST_RECEIPT_REPO").unwrap());
    let (result, _) = lifecycle::begin_dispatch(&store, "a", "sol", &repo, false, true);
    let Some(Begin::Run { attempt_id, .. }) = result.unwrap() else { panic!("child must own a") };
    if std::env::var("ORCH_TEST_RECEIPT_MODE").unwrap() == "worker_done" {
        lifecycle::checkpoint_worker(&store, "a", &attempt_id, Some(&json!({"status":"completed"}))).unwrap();
    }
}

#[test]
fn restart_fails_closed_before_taking_the_dead_lease() {
    let f = Fixture::new();
    f.child("worker_done");
    let claims = f.store.join("claims.tsv");
    let before = (fs::read(&claims).unwrap(), f.checkpoint("a"));
    FAIL_RECONCILE.set(true);
    let result = f.begin("a");
    assert!(result.is_err_and(|e| e.kind == "reconcile_fault"),
        "production restart must propagate receipt reconciliation failure before taking a dead lease");
    assert_eq!((fs::read(claims).unwrap(), f.checkpoint("a")), before);
    let id = f.begin("a").unwrap();
    assert_eq!(before.1["attempt_id"], id);
    assert_ne!(f.checkpoint("a")["receipt_id"], id);
    assert_eq!(lifecycle::checkpoint_worker(&f.store, "a", &id, None).unwrap(), Some(json!({"status":"completed"})));
    assert_eq!(f.begin("a").unwrap_err().kind, "already_running");
    orch::release_claim(&f.store, "a", &id).unwrap();
}

#[test]
fn restart_after_claim_before_open_dispatches_once_for_the_reserved_work() {
    let f = Fixture::new();
    f.child("preopen");
    assert!(!f.store.join("checkpoints/a.json").exists());
    assert!(!f.store.join("receipts/attempts.jsonl").exists());
    let marker = orch::read_claims(&f.store).unwrap().remove(0).attempt;
    let logical = marker.replacen("-reserve-", "-", 1);
    assert_ne!(marker, logical);
    let id = f.begin("a").unwrap();
    assert_eq!(id, logical, "a pre-open crash must recover the same reserved work before dispatch");
    assert_eq!(f.begin("a").unwrap_err().kind, "already_running");
    let finished = orch::finish_unit(&f.store, "a", &id, &f.repo, "sol", "gpt-worker", &json!({"status":"completed"})).unwrap();
    assert_eq!(finished.verify_exit, Some(0));
    let rows = orch::evidence(&f.store, "a").unwrap();
    assert_eq!(rows.iter().filter(|r| r.kind == "run").count(), 1);
    assert_eq!(rows.iter().filter(|r| r.kind == "verify").count(), 1);
}

#[test]
fn legacy_preopen_checkpoint_can_restart_without_repeating_completed_work() {
    for stage in ["claimed", "worker_done"] {
        let f = Fixture::new();
        f.child(stage);
        let cp = f.checkpoint("a");
        let logical = cp["attempt_id"].as_str().unwrap();
        let journal = f.store.join("receipts/attempts.jsonl");
        if journal.is_file() { fs::remove_file(journal).unwrap(); }
        MISSING.set(Some(logical.into()));
        let result = f.begin("a");
        if stage == "claimed" {
            assert_eq!(result.as_deref().ok(), Some(logical),
                "a legacy claim published before receipt open must recover its accounting ID before dispatch");
            let new = f.checkpoint("a");
            assert_eq!(new["receipt_id"].as_str().unwrap_or(logical), logical);
            orch::release_claim(&f.store, "a", logical).unwrap();
        } else {
            assert_eq!(result.unwrap_err().kind, "attempt_not_open");
            assert_eq!(f.checkpoint("a"), cp);
        }
    }
}
