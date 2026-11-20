use super::*;
use crate::orch::{self, Begin};
use std::{fs, path::PathBuf};

pub(crate) fn after_reservation(store: &Path) {
    if std::env::var_os("ORCH_TEST_PREOPEN_CRASH").as_deref() == Some(store.as_os_str()) {
        std::process::exit(86);
    }
}

pub(crate) fn crash_at_receipt(store: &Path, boundary: &str) {
    if std::env::var_os("ORCH_TEST_RECEIPT_STORE").as_deref() == Some(store.as_os_str())
        && std::env::var("ORCH_TEST_RECEIPT_MODE").as_deref() == Ok(boundary)
    {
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
        assert!(crate::base::proc::cmd("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap()
            .success());
        let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
        for unit in ["a", "b"] {
            let brief = store.join(format!("{unit}.brief"));
            fs::write(
                &brief,
                format!("GOAL test\nSCOPE {unit}.txt\nVERIFY echo ok\n"),
            )
            .unwrap();
            units.push_str(&format!("{unit}\tm\tpending\t\t\t\t{}\n", brief.display()));
        }
        fs::write(store.join("units.tsv"), units).unwrap();
        Self { home, store, repo }
    }

    fn child(&self, mode: &str) {
        let mut cmd = crate::base::proc::cmd(std::env::current_exe().unwrap());
        cmd.args(["--exact", "orch::hooks::recovery_tests::owner_child"])
            .env("AXIOM_HOME", self.home.path())
            .env("ORCH_TEST_RECEIPT_STORE", &self.store)
            .env("ORCH_TEST_RECEIPT_REPO", &self.repo)
            .env("ORCH_TEST_RECEIPT_MODE", mode);
        if mode == "preopen" {
            cmd.env("ORCH_TEST_PREOPEN_CRASH", &self.store);
        }
        let status = cmd.status().unwrap();
        let crash = matches!(mode, "preopen" | "opened" | "release_settled" | "finish_settled");
        assert_eq!(status.code(), Some(if crash { 86 } else { 0 }),
            "the real {mode} boundary must stop the owner so the parent can inspect durable state");
    }

    fn begin(&self, unit: &str) -> Res<String> {
        let (result, _) =
            lifecycle::begin_dispatch(&self.store, unit, "sol", &self.repo, false, true);
        match result? {
            Some(Begin::Run { attempt_id, .. }) => Ok(attempt_id),
            _ => Err(Failure::new("reused", "fixture expected a runnable lease")),
        }
    }

    fn checkpoint(&self, unit: &str) -> Value {
        serde_json::from_slice(
            &fs::read(self.store.join(format!("checkpoints/{unit}.json"))).unwrap(),
        )
        .unwrap()
    }

    fn journal(&self, id: &str) -> Vec<Value> {
        let path = self.store.join("receipts/attempts.jsonl");
        match fs::read_to_string(path) {
            Ok(text) => text
                .lines()
                .map(|s| serde_json::from_str::<Value>(s).unwrap())
                .filter(|r| r["attempt_id"] == id)
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => panic!("could not read the receipt journal: {e}"),
        }
    }
}

#[test]
fn owner_child() {
    let Some(store) = std::env::var_os("ORCH_TEST_RECEIPT_STORE").map(PathBuf::from) else {
        return;
    };
    let repo = PathBuf::from(std::env::var_os("ORCH_TEST_RECEIPT_REPO").unwrap());
    let (result, _) = lifecycle::begin_dispatch(&store, "a", "sol", &repo, false, true);
    let Some(Begin::Run { attempt_id, .. }) = result.unwrap() else {
        panic!("child must own a")
    };
    match std::env::var("ORCH_TEST_RECEIPT_MODE").unwrap().as_str() {
        "worker_done" => {
            lifecycle::checkpoint_worker(
                &store,
                "a",
                &attempt_id,
                Some(&json!({"status":"completed"})),
            )
            .unwrap();
        }
        "measured" => {
            let result = json!({"status":"completed", "resolved_model":"gpt-worker",
                "usage":{"inputTokens":17, "cachedInputTokens":3, "outputTokens":7}});
            lifecycle::checkpoint_worker(&store, "a", &attempt_id, Some(&result)).unwrap();
        }
        "suspended" => lifecycle::suspend_claim(&store, "a", &attempt_id).unwrap(),
        "release_settled" => orch::release_claim(&store, "a", &attempt_id).unwrap(),
        "finish_settled" => {
            orch::finish_unit(&store, "a", &attempt_id, &repo, "sol", "fake", &json!({"status":"completed"})).unwrap();
        }
        _ => {}
    }
}

#[test]
fn receipt_boundaries_precede_publication_and_cleanup() {
    for mode in ["opened", "release_settled", "finish_settled"] {
        let f = Fixture::new();
        f.child(mode);
        let claims = orch::read_claims(&f.store).unwrap();
        assert_eq!(claims.len(), 1, "the {mode} crash must leave one claim");
        let claim = &claims[0].attempt;
        if mode == "opened" {
            let id = claim.replacen("-reserve-", "-", 1);
            assert_ne!(&id, claim, "only the reservation may precede the durable open");
            assert!(!f.store.join("checkpoints/a.json").exists());
            let rows = f.journal(&id);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["kind"], "open");
            assert_eq!(f.begin("a").unwrap(), id);
            orch::release_claim(&f.store, "a", &id).unwrap();
        } else {
            let cp = f.checkpoint("a");
            assert_eq!(cp["attempt_id"], claim.as_str());
            assert!(cp["finished"].is_null() && cp["stage"] == "claimed",
                "settle must precede finished and releasing checkpoint publication");
            let rows = f.journal(claim);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1]["kind"], "settle");
            orch::release_claim(&f.store, "a", claim).unwrap();
            assert_eq!(f.journal(claim).len(), 2);
        }
    }
}

#[test]
fn restart_fails_closed_before_taking_the_dead_lease() {
    let f = Fixture::new();
    f.child("worker_done");
    let claims = f.store.join("claims.tsv");
    let before = (fs::read(&claims).unwrap(), f.checkpoint("a"));
    let journal = f.store.join("receipts/attempts.jsonl");
    let original = fs::read(&journal).unwrap();
    fs::write(&journal, b"broken complete line\n").unwrap();
    let result = f.begin("a");
    assert!(result.is_err_and(|e| e.kind == "invalid_attempt_receipt"),
        "production restart must propagate receipt reconciliation failure before taking a dead lease");
    assert_eq!((fs::read(claims).unwrap(), f.checkpoint("a")), before);
    fs::write(journal, original).unwrap();
    let id = f.begin("a").unwrap();
    assert_eq!(before.1["attempt_id"], id);
    assert_ne!(f.checkpoint("a")["receipt_id"], id);
    assert_eq!(
        lifecycle::checkpoint_worker(&f.store, "a", &id, None).unwrap(),
        Some(json!({"status":"completed"}))
    );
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
    assert_eq!(
        id, logical,
        "a pre-open crash must recover the same reserved work before dispatch"
    );
    let cp = f.checkpoint("a");
    let period = cp["receipt_id"].as_str().unwrap_or(&id);
    let open = f.journal(period);
    assert!(
        open.len() == 1 && open[0]["kind"] == "open" && open[0]["pid"] == std::process::id(),
        "recovered receipt must be durable for the dispatching owner before the worker starts"
    );
    assert_eq!(f.begin("a").unwrap_err().kind, "already_running");
    let finished = orch::finish_unit(
        &f.store,
        "a",
        &id,
        &f.repo,
        "sol",
        "gpt-worker",
        &json!({"status":"completed"}),
    )
    .unwrap();
    assert_eq!(finished.verify_exit, Some(0));
    let rows = orch::evidence(&f.store, "a").unwrap();
    assert_eq!(rows.iter().filter(|r| r.kind == "run").count(), 1);
    assert_eq!(rows.iter().filter(|r| r.kind == "verify").count(), 1);
    let rows = f.journal(period);
    assert!(
        rows.len() == 2 && rows[1]["end"] == "completed",
        "finish and cleanup must publish one terminal receipt"
    );
}

#[test]
fn restart_reconciles_dead_periods_while_preserving_live_owners() {
    let f = Fixture::new();
    let live = f.begin("b").unwrap();
    f.child("claimed");
    let first = f.checkpoint("a")["attempt_id"].as_str().unwrap().to_owned();
    assert_eq!(f.begin("b").unwrap_err().kind, "already_running");
    let rows = f.journal(&first);
    assert!(
        rows.len() == 2 && rows[1]["end"] == "crashed",
        "restarting a different unit must settle the dead owner exactly once"
    );
    f.child("worker_done");
    let cp = f.checkpoint("a");
    let second = cp["receipt_id"].as_str().unwrap();
    assert_ne!(second, first);
    assert_eq!(cp["attempt_id"], first);
    assert_eq!(f.begin("b").unwrap_err().kind, "already_running");
    assert_eq!(f.begin("b").unwrap_err().kind, "already_running");
    let rows = f.journal(second);
    assert!(
        rows.len() == 2 && rows[1]["end"] == "crashed",
        "the second accounting period must settle once"
    );
    assert_eq!(f.journal(&first).len(), 2);
    let live_rows = f.journal(&live);
    assert!(
        live_rows.len() == 1 && live_rows[0]["kind"] == "open",
        "restart must preserve the matching live owner"
    );
    assert_eq!(f.begin("a").unwrap(), first);
    assert_eq!(
        lifecycle::checkpoint_worker(&f.store, "a", &first, None).unwrap(),
        Some(json!({"status":"completed"}))
    );
    orch::release_claim(&f.store, "a", &first).unwrap();
    orch::release_claim(&f.store, "b", &live).unwrap();
}

#[test]
fn suspended_second_owner_stays_open_until_explicit_takeover() {
    let f = Fixture::new();
    f.child("claimed");
    f.child("suspended");
    let cp = f.checkpoint("a");
    let period = cp["receipt_id"].as_str().unwrap();
    let other = f.begin("b").unwrap();
    assert_eq!(
        f.journal(period).len(),
        1,
        "restart must keep the suspended accounting period open"
    );
    let logical = f.begin("a").unwrap();
    let rows = f.journal(period);
    assert!(rows.len() == 2 && rows[1]["end"] == "interrupted");
    assert_eq!(logical, cp["attempt_id"]);
    orch::release_claim(&f.store, "a", &logical).unwrap();
    orch::release_claim(&f.store, "b", &other).unwrap();
}

#[test]
fn cached_worker_usage_is_charged_only_to_the_period_that_ran_it() {
    let f = Fixture::new();
    f.child("claimed");
    f.child("measured");
    let worked = f.checkpoint("a")["receipt_id"].as_str().unwrap().to_owned();
    let logical = f.begin("a").unwrap();
    let verify = f.checkpoint("a")["receipt_id"].as_str().unwrap().to_owned();
    let settled = &f.journal(&worked)[1];
    assert_eq!(
        settled["usage"]["output"], 7,
        "a resumed worker's measured usage must settle on its own receipt"
    );
    assert_eq!(settled["usage"]["input_cached"], 3);
    assert_eq!(settled["usage"]["input_uncached"], 14);
    let cached = lifecycle::checkpoint_worker(&f.store, "a", &logical, None)
        .unwrap()
        .unwrap();
    lifecycle::checkpoint_worker(&f.store, "a", &logical, Some(&cached)).unwrap();
    orch::finish_unit(
        &f.store,
        "a",
        &logical,
        &f.repo,
        "sol",
        "gpt-worker",
        &cached,
    )
    .unwrap();
    assert!(
        f.journal(&verify)[1]["usage"].is_null(),
        "replaying the saved result must not bill a second worker"
    );
}

#[test]
fn legacy_preopen_checkpoint_can_restart_without_repeating_completed_work() {
    for stage in ["claimed", "worker_done"] {
        let f = Fixture::new();
        f.child(stage);
        let cp = f.checkpoint("a");
        let logical = cp["attempt_id"].as_str().unwrap();
        let journal = f.store.join("receipts/attempts.jsonl");
        fs::remove_file(journal).unwrap();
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
