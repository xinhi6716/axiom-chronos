use axiom::orch::{self, Begin};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture {
    root: PathBuf,
    store: PathBuf,
    repo: PathBuf,
}

#[test]
fn pid_equality_is_not_accept_membership() {
    let f = Fixture::new();
    fs::write(f.store.join("modules.md"), "## m\nPURPOSE test\nPATHS a.txt\nDEPENDS none\nCONTRACT test\nACCEPT test `echo ok`\n").unwrap();
    fs::write(f.store.join("claims.tsv"), format!("unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\na\tother-attempt\ta.txt\tthen\tm\tdemo\t{}\t\n",std::process::id())).unwrap();
    let result = orch::accept_if_ready(&f.store, "a", &f.repo).unwrap();
    assert!(matches!(result, orch::AutoAccept::Skipped { ref reason,.. } if reason == "claimed"), "a same-PID claim without matching local attempt must block ACCEPT: {result:?}");
}

#[test]
fn stale_local_finish_fences_disk_successor() {
    let f = Fixture::new();
    let id = f.begin();
    let claims = f.store.join("claims.tsv");
    let replacement = fs::read_to_string(&claims).unwrap().replace(&id, "successor");
    fs::write(&claims, &replacement).unwrap();
    let err = orch::finish_unit(&f.store, "a", &id, &f.repo, "worker", "fake", &json!({"status":"failed"})).err().unwrap();
    assert_eq!(err.kind, "conflict", "stale finish must return retryable conflict");
    assert_eq!(fs::read_to_string(claims).unwrap(),replacement);
    fs::write(f.store.join("claims.tsv"), replacement.replace("successor", &id)).unwrap();
    assert_eq!(orch::waiting_units(&f.store).unwrap()[0].next,format!("unknown {id}"), "stale local entry must have been discarded");
}

#[test]
fn resumed_attempt_cannot_adopt_missing_dirty_baseline() {
    let f = Fixture::new();
    let id = f.begin();
    assert!(f.cli(&["release", "a", "--attempt", &id]).status.success());
    let child = Command::new(std::env::current_exe().unwrap()).args(["--exact", "dead_baseline_owner"]).env("BASELINE_STORE", &f.store).env("BASELINE_REPO", &f.repo).status().unwrap();
    assert!(child.success());
    let before = fs::read(f.store.join("claims.tsv")).unwrap();
    let cp = fs::read(f.store.join("checkpoints/a.json")).unwrap();
    fs::write(f.repo.join(".git/index"), b"corrupt index").unwrap();
    let result = orch::begin_unit(&f.store, "a", "worker", &f.repo, false);
    assert!(result.is_err(), "resume must not interpret failed git status as an empty dirty baseline");
    assert_eq!(result.err().unwrap().kind, "dirty_baseline");
    assert_eq!(fs::read(f.store.join("checkpoints/a.json")).unwrap(), cp);
    assert_eq!(fs::read(f.store.join("claims.tsv")).unwrap(), before);
}

#[test]
fn claim_reentry_requires_a_dead_owner_or_a_recorded_handback() {
    let f = Fixture::new();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "dead_baseline_owner"])
        .env("BASELINE_STORE", &f.store)
        .env("BASELINE_REPO", &f.repo)
        .spawn().unwrap();
    let dead_pid = child.id();
    assert!(child.wait().unwrap().success());
    let path = f.store.join("claims.tsv");
    let original = fs::read_to_string(&path).unwrap();
    let attempt = original.lines().nth(1).unwrap().split('\t').nth(1).unwrap();
    for pid in [std::process::id().to_string(), "unknown".into()] {
        let held = original.replace(&format!("\t{dead_pid}\t"), &format!("\t{pid}\t"));
        fs::write(&path, &held).unwrap();
        let result = orch::begin_unit(&f.store, "a", "worker", &f.repo, false);
        assert!(result.err().is_some_and(|e| e.kind == "already_running"),
            "claim must remain held when PID {pid} has not been confirmed dead");
        assert_eq!(fs::read_to_string(&path).unwrap(), held);
    }
    fs::write(&path, &original).unwrap();
    let resumed = f.begin();
    assert_eq!(resumed, attempt, "re-entry must keep the checkpoint's logical attempt");
    assert!(orch::abort_unit(&f.store, "a", &resumed));
}

#[test]
fn dead_baseline_owner() {
    if let (Some(store), Some(repo)) = (std::env::var_os("BASELINE_STORE"),std::env::var_os("BASELINE_REPO")) {
        assert!(matches!(orch::begin_unit(Path::new(&store),"a","worker",Path::new(&repo),false),Ok(Begin::Run {..})));
    }
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "orch-claims-{}-{}",
            std::process::id(),
            axiom::base::unique()
        ));
        let store = root.join("orchestrate/demo");
        let repo = root.join("repo");
        fs::create_dir_all(store.join("reports")).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::create_dir_all(&repo).unwrap();
        assert!(Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap()
            .success());
        let brief = store.join("a.brief");
        fs::write(
            &brief,
            "GOAL test\nSCOPE a.txt\nVERIFY echo evidence && exit 7\n",
        )
        .unwrap();
        fs::write(
            store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t{}\n",
                brief.display()
            ),
        )
        .unwrap();
        Self { root, store, repo }
    }
    fn add_overlapping_unit(&self) {
        let brief = self.store.join("b.brief");
        fs::write(&brief, "GOAL test\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
        use std::io::Write;
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .open(self.store.join("units.tsv"))
                .unwrap(),
            "b\tm\tpending\t\t\t\t{}",
            brief.display()
        )
        .unwrap();
    }
    fn begin(&self) -> String {
        let begun = orch::begin_unit(&self.store, "a", "worker", &self.repo, false);
        assert!(
            begun.is_ok(),
            "claims fixture requires a readable Git baseline: {:?}",
            begun.as_ref().err()
        );
        match begun.unwrap() {
            Begin::Run { attempt_id, .. } => attempt_id,
            Begin::Reused => panic!("unexpected reuse"),
        }
    }
    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_axiom"))
            .env("AXIOM_HOME", &self.root).env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
            .env_remove("ORCH_STORE")
            .arg("orch")
            .arg("--store")
            .arg(&self.store)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn persisted_claim_is_unknown_in_another_process_and_release_checks_id() {
    let f = Fixture::new();
    f.add_overlapping_unit();
    let id = f.begin();
    let claims = fs::read_to_string(f.store.join("claims.tsv")).unwrap();
    let mut lines = claims.lines();
    assert_eq!(
        lines.next(),
        Some("unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers")
    );
    let fields: Vec<_> = lines.next().unwrap().split('\t').collect();
    assert_eq!(&fields[..3], &["a", &id, "a.txt"]);
    assert!(!fields[3].is_empty());
    assert_eq!(
        &fields[4..7],
        &["m", "demo", &std::process::id().to_string()]
    );
    assert!(lines.next().is_none());
    for unit in ["a", "b"] {
        assert_eq!(
            orch::begin_unit(&f.store, unit, "worker", &f.repo, false)
                .err()
                .unwrap()
                .kind,
            if unit == "a" {
                "already_running"
            } else {
                "busy"
            }
        );
    }
    assert!(!orch::ready_units(&f.store)
        .unwrap()
        .contains(&"b".to_string()));
    assert!(orch::waiting_units(&f.store)
        .unwrap()
        .iter()
        .any(|w| w.unit == "b"));
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fresh_process_claim", "--nocapture"])
        .env("CLAIM_TEST_STORE", &f.store)
        .env("CLAIM_TEST_REPO", &f.repo)
        .env("CLAIM_TEST_ID", &id)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    let output = f.cli(&["--json", "ready"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["ready"], json!([]));
    assert_eq!(value["waiting"][0]["next"], format!("unknown {id}"));
    assert!(!f
        .cli(&["release", "a", "--attempt", "wrong"])
        .status
        .success());
    assert!(f.cli(&["release", "a", "--attempt", &id]).status.success());
    assert_eq!(orch::ready_units(&f.store).unwrap(), vec!["a"]);
}

#[test]
fn vanished_claim_blocks_overlap_and_stale_attempt_cannot_release_newer() {
    let f = Fixture::new();
    f.add_overlapping_unit();
    let attempt = "1-vanished";
    let claims = f.store.join("claims.tsv");
    let original =
        format!("unit\tattempt\tscope\tstarted\r\na\t{attempt}\ta.txt\t2026-01-01T00:00:00Z\r\n");
    fs::write(&claims, &original).unwrap();
    let err = orch::begin_unit(&f.store, "a", "worker", &f.repo, false)
        .err()
        .unwrap();
    assert_eq!(err.kind, "outcome_unknown");
    assert!(err.message.contains(attempt));
    let overlap = orch::begin_unit(&f.store, "b", "worker", &f.repo, false)
        .err()
        .expect("the vanished claim must block a unit with overlapping scope");
    assert_eq!(overlap.kind, "busy");
    assert!(orch::ready_units(&f.store).unwrap().is_empty());

    let err = orch::release_claim(&f.store, "a", attempt)
        .expect_err("release must reject a claim without an open receipt");
    assert_eq!(err.kind, "attempt_not_open");
    assert_eq!(
        fs::read(&claims).unwrap(),
        original.as_bytes(),
        "release without a receipt must preserve every byte of the claim"
    );

    let receipt = orch::attempts::AttemptOpen {
        unit: Some("a".into()),
        attempt_id: attempt.into(),
        stage: "claimed".into(),
        role: "worker".into(),
        model: "unknown".into(),
        effort: "unknown".into(),
        reason: "unknown".into(),
        claimed_ms: 1_767_225_600_000,
    };
    orch::attempts::open(&f.store, &receipt).unwrap();
    let release = f.cli(&["release", "a", "--attempt", attempt]);
    assert!(
        release.status.success(),
        "release must succeed on retry with the matching receipt: {}",
        String::from_utf8_lossy(&release.stderr)
    );
    let newer = f.begin();
    assert!(!orch::abort_unit(&f.store, "a", attempt));
    assert!(orch::finish_unit(
        &f.store,
        "a",
        attempt,
        &f.repo,
        "worker",
        "model",
        &json!({"status":"completed"})
    )
    .is_err());
    assert!(orch::waiting_units(&f.store)
        .unwrap()
        .iter()
        .any(|w| w.unit == "a" && w.next == "running"));
    assert!(orch::abort_unit(&f.store, "a", &newer));
}

#[test]
fn independent_claims_record_each_other_as_peers() {
    let f = Fixture::new();
    let brief = f.store.join("b.brief");
    fs::write(&brief, "GOAL test\nSCOPE b.txt\nVERIFY echo ok\n").unwrap();
    use std::io::Write;
    writeln!(
        fs::OpenOptions::new()
            .append(true)
            .open(f.store.join("units.tsv"))
            .unwrap(),
        "b\tm\tpending\t\t\t\t{}",
        brief.display()
    )
    .unwrap();
    let a = f.begin();
    let Begin::Run { attempt_id: b, .. } =
        orch::begin_unit(&f.store, "b", "worker", &f.repo, false).unwrap()
    else {
        panic!()
    };
    let claims = fs::read_to_string(f.store.join("claims.tsv")).unwrap();
    let rows: Vec<Vec<&str>> = claims
        .lines()
        .skip(1)
        .map(|line| line.split('\t').collect())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][7], b);
    assert_eq!(rows[1][7], a);
    let owner = orch::unit_owner(&f.store, "a").unwrap().unwrap();
    assert_eq!(
        (&owner.wish, &owner.module, &owner.unit, &owner.attempt),
        (&"demo".into(), &"m".into(), &"a".into(), &a)
    );
    assert!(orch::abort_unit(&f.store, "a", &a));
    assert!(orch::abort_unit(&f.store, "b", &b));
}

#[test]
fn verify_output_is_readable_and_failure_is_recorded() {
    let f = Fixture::new();
    let id = f.begin();
    let result = orch::finish_unit(
        &f.store,
        "a",
        &id,
        &f.repo,
        "worker",
        "model",
        &json!({"status":"completed", "final_message":"worker done"}),
    )
    .unwrap();
    assert_eq!(result.state, "failed");
    assert_eq!(result.verify_exit, Some(7));
    let path = result.verify_output.unwrap();
    assert!(fs::read_to_string(&path).unwrap().contains("evidence"));
    let report = fs::read_to_string(f.store.join("reports/a.md")).unwrap();
    assert_eq!(
        report,
        format!(
            "worker done\nBRIDGE VERIFY exit=7 output={}\n",
            path.display()
        )
    );
}

#[test]
fn fresh_process_claim() {
    let Some(store) = std::env::var_os("CLAIM_TEST_STORE") else {
        return;
    };
    let repo = std::env::var_os("CLAIM_TEST_REPO").unwrap();
    let id = std::env::var("CLAIM_TEST_ID").unwrap();
    for unit in ["a", "b"] {
        let err = orch::begin_unit(Path::new(&store), unit, "worker", Path::new(&repo), false)
            .err()
            .unwrap();
        assert_eq!(
            err.kind,
            if unit == "a" {
                "already_running"
            } else {
                "busy"
            }
        );
        assert!(err.message.contains(&id));
    }
}

#[test]
fn verify_output_preserves_capture_and_bounds_tail() {
    let f = Fixture::new();
    let expected = "01234567\r\n".repeat(2100);
    fs::write(f.repo.join("long-output.txt"), &expected).unwrap();
    #[cfg(windows)]
    let command = "type long-output.txt";
    #[cfg(not(windows))]
    let command = "cat long-output.txt";
    fs::write(
        f.store.join("a.brief"),
        format!("GOAL test\nSCOPE a.txt\nVERIFY {command}\n"),
    )
    .unwrap();
    let id = f.begin();
    let result = orch::finish_unit(
        &f.store,
        "a",
        &id,
        &f.repo,
        "worker",
        "model",
        &json!({"status":"completed"}),
    )
    .unwrap();
    assert_eq!(result.verify_exit, Some(0));
    assert_eq!(
        fs::read_to_string(result.verify_output.unwrap()).unwrap(),
        expected
    );
    assert_eq!(result.verify_tail, expected[19000..]);
}

#[test]
fn verify_not_run_reasons() {
    for report in [
        json!({"status":"failed"}),
        json!({"status":"completed", "file_changes":[{"path":"outside.txt"}]}),
    ] {
        let f = Fixture::new();
        let id = f.begin();
        let result =
            orch::finish_unit(&f.store, "a", &id, &f.repo, "worker", "model", &report).unwrap();
        assert_eq!(result.verify_exit, None);
        let reason = if report["status"] == "failed" {
            "worker did not complete"
        } else {
            "changes outside scope"
        };
        assert_eq!(
            fs::read_to_string(f.store.join("reports/a.md")).unwrap(),
            format!("BRIDGE VERIFY not run: {reason}\n")
        );
    }
}

#[test]
fn verify_spawn_error_is_reported() {
    let f = Fixture::new();
    fs::write(
        f.store.join("a.brief"),
        "GOAL test\nSCOPE a.txt\nVERIFY echo \0bad\n",
    )
    .unwrap();
    let id = f.begin();
    let result = orch::finish_unit(
        &f.store,
        "a",
        &id,
        &f.repo,
        "worker",
        "model",
        &json!({"status":"completed"}),
    )
    .unwrap();
    assert_eq!(result.verify_exit, None);
    let report = fs::read_to_string(f.store.join("reports/a.md")).unwrap();
    assert!(report.starts_with("BRIDGE VERIFY not run: "));
    assert!(report.trim_end().len() > "BRIDGE VERIFY not run: ".len());
}

#[test]
fn legacy_stores_and_handoff_fields() {
    for name in ["old", "old-crlf"] {
        let store = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/orch/stores")
            .join(name);
        assert!(!orch::read_units(&store).unwrap().is_empty());
        assert!(!store.join("claims.tsv").exists());
    }
    let f = Fixture::new();
    assert!(!f.store.join("claims.tsv").exists());
    assert_eq!(orch::ready_units(&f.store).unwrap(), vec!["a"]);
    assert!(orch::waiting_units(&f.store).unwrap().is_empty());
    assert!(!f.store.join("claims.tsv").exists());
    let dispatch = include_str!("../engine/DISPATCH.md");
    let block = dispatch
        .split("## HANDOFF")
        .nth(1)
        .unwrap()
        .split("```")
        .nth(1)
        .unwrap();
    let mut lines = block.lines().filter(|line| !line.trim().is_empty());
    assert_eq!(lines.next(), Some("HANDOFF"));
    let fields: Vec<_> = lines
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(fields, ["RESULT", "PATHS", "COMMANDS", "OPEN", "EVIDENCE"]);
    let dispatcher = include_str!("../engine/agents/dispatcher.md");
    assert!(dispatcher.contains("A downstream brief's CONTEXT carries only the HANDOFF blocks of the units its module DEPENDS on for upstream unit results."));
}

#[test]
fn pb41_committed_claim_closes_reservation_and_resume_allocates_fresh_accounting_id() {
    let f = Fixture::new();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&f.repo).status().unwrap().success());
    let cp_path = f.store.join("checkpoints/a.json");
    let crash = || {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "dead_baseline_owner"])
            .env("BASELINE_STORE", &f.store)
            .env("BASELINE_REPO", &f.repo)
            .status().unwrap();
        assert!(status.success(), "child must acquire or resume the claim");
        serde_json::from_slice::<serde_json::Value>(&fs::read(&cp_path).unwrap()).unwrap()
    };
    let original = crash();
    let logical = original["attempt_id"].as_str().unwrap();
    assert!(!logical.contains("-reserve-"), "committed attempt_id must replace the pre-dispatch reservation marker: {logical}");
    let first = crash();
    let second = crash();
    assert_eq!(first["attempt_id"], logical, "first resume must retain the logical attempt");
    assert_eq!(second["attempt_id"], logical, "second resume must retain the logical attempt");
    let account = first["receipt_id"].as_str();
    let next = second["receipt_id"].as_str();
    assert!(account.is_some_and(|id| id != logical), "crash resume must open a distinct accounting receipt");
    assert!(next.is_some_and(|id| id != logical && Some(id) != account), "every ownership period needs its own accounting receipt");
    assert!(f.cli(&["release", "a", "--attempt", logical]).status.success());
}

#[test]
fn d1_unverified_release_waits_for_events_before_mutating() {
    let f = Fixture::new();
    let id = f.begin();
    let claims = f.store.join("claims.tsv");
    let cp = f.store.join("checkpoints/a.json");
    let before = (fs::read(&claims).unwrap(), fs::read(&cp).unwrap());
    let holder = fs::File::create(f.store.join("events.lock")).unwrap();
    holder.lock().unwrap();
    let result = axiom::base::locks::with_test_tick(std::time::Duration::from_millis(10), || {
        orch::release_claim(&f.store, "a", &id)
    });
    assert!(result.is_err_and(|e| e.kind == "lock_timeout"), "unverified release must obtain events.lock before removing a claim");
    assert_eq!((fs::read(&claims).unwrap(), fs::read(&cp).unwrap()), before);
    drop(holder);
    orch::release_claim(&f.store, "a", &id).unwrap();
}

#[test]
fn failed_peer_finish_does_not_wait_for_an_unrelated_event() {
    let f = Fixture::new();
    let units = f.store.join("units.tsv");
    fs::write(&units, fs::read_to_string(&units).unwrap().replace("\tpending\t", "\tfailed\t")).unwrap();
    let id = f.begin();
    let holder = fs::File::create(f.store.join("events.lock")).unwrap();
    holder.lock().unwrap();
    let result = axiom::base::locks::with_test_tick(std::time::Duration::from_millis(10), || {
        orch::finish_unit(&f.store, "a", &id, &f.repo, "sol", "fake", &json!({"status":"failed"}))
    });
    assert!(result.is_ok_and(|f| f.state == "failed"), "an already-failed peer must finish while another unit waits to publish its event");
    assert!(!fs::read_to_string(f.store.join("claims.tsv")).unwrap().contains(&id));
}

#[test]
fn d1_reconcile_completes_intent_even_if_claim_still_exists() {
    let f = Fixture::new();
    let id = f.begin();
    let cp_path = f.store.join("checkpoints/a.json");
    let mut cp: serde_json::Value = serde_json::from_slice(&fs::read(&cp_path).unwrap()).unwrap();
    cp["stage"] = json!("releasing");
    cp["release_end"] = json!("interrupted");
    fs::write(&cp_path, serde_json::to_vec(&cp).unwrap()).unwrap();
    assert_eq!(orch::reconcile_releases(&f.store).unwrap(), 1, "release intent must replay on either side of the claims.tsv write");
    assert!(!cp_path.exists());
    assert!(!fs::read_to_string(f.store.join("claims.tsv")).unwrap().contains(&id));
    assert_eq!(orch::reconcile_releases(&f.store).unwrap(), 0);
}
