use super::*;
use std::cell::RefCell;

#[test]
fn legacy_retry_starts_at_the_first_backoff_step() {
    let old: Retry = serde_json::from_value(json!({"inputs":"same","deadline_ms":120_000})).unwrap();
    let later = Retry::after_failure("same".into(), old.deadline_ms, Some(&old));
    assert_eq!(later.deadline_ms - old.deadline_ms, 240_000);
}

#[test]
fn unchanged_inputs_back_off_builds_and_keep_the_stall_alert() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let store = root.path().join("orchestrate/demo/wish");
    fs::create_dir(&repo).unwrap();
    fs::create_dir_all(&store).unwrap();
    let git = |args: &[&str]| git(&repo, args).unwrap();
    git(&["init", "-qb", "main"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["config", "commit.gpgsign", "false"]);
    git(&["commit", "--allow-empty", "-m", "base"]);
    let integration = "refs/heads/integration/wish";
    git(&["branch", "integration/wish"]);
    git(&["switch", "-qc", "candidate"]);
    fs::write(repo.join("change"), "candidate").unwrap();
    git(&["add", "change"]);
    git(&["commit", "-qm", "candidate"]);
    let tip = git(&["rev-parse", "HEAD"]);
    git(&["switch", "-q", "main"]);
    let map = "## m\nPURPOSE test\nPATHS change\nDEPENDS none\nCONTRACT fixture\nACCEPT check `true`\n";
    let map_path = store.join("modules.md");
    fs::write(&map_path, map).unwrap();
    fs::write(store.join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tverified\tcandidate\t\t{tip}\t\n",
    )).unwrap();
    enqueue(&store, &repo, "m", "candidate", &[tip]).unwrap();

    let builds = RefCell::new(Vec::new());
    let space = Space { free: &|_| Ok(1), floor: 0 };
    let poll = |minute: i64| {
        let result = merge_in_space(
            &store,
            &repo,
            &|_, _| {
                builds.borrow_mut().push(minute);
                Ok(())
            },
            Some(&|_, _, _| Err(Failure::new("integration_gate", "missing full test"))),
            &space,
            true,
            || minute * 60_000,
        );
        assert!(matches!(result, Ok(None))
            || matches!(&result, Err(error) if error.kind == "integration_gate"), "{result:?}");
    };
    for minute in 0..=60 {
        poll(minute);
    }
    assert_eq!(*builds.borrow(), [0, 2, 6, 14, 30, 60],
        "unchanged inputs must back off builds for an hour and retry at the cap");

    let events = base::events::read_events(&store, 0).unwrap();
    let waits: Vec<_> = events.iter().filter(|e| e.data["site"] == "merge_queue").collect();
    assert_eq!(waits.len(), 1, "retries must keep a single open merge_queue wait");
    assert_eq!(waits[0].kind, "wait_started");
    let at = u64::try_from(waits[0].ts_ms).unwrap() + 91_000;
    let actions = crate::orch::watch::tick_at(&store, at, |_| Some(true)).unwrap();
    assert!(actions.iter().any(|row| row["kind"] == "alert" && row["what"] == "merge_queue"),
        "the deferred merge_queue wait must still alert");

    fs::write(&map_path, format!("{map}\n")).unwrap();
    for minute in 61..=63 {
        poll(minute);
    }
    git(&["commit", "--allow-empty", "-m", "new integration head"]);
    git(&["update-ref", integration, "HEAD"]);
    for minute in 64..=66 {
        poll(minute);
    }
    assert_eq!(*builds.borrow(), [0, 2, 6, 14, 30, 60, 61, 63, 64, 66],
        "input and integration changes must retry immediately and reset the delay");
}
