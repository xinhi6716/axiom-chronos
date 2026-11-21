use axiom::orch::*;
#[path = "../../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;
use std::{fs, path::Path, process::Command};

fn temp() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "orch-evidence-{}-{}",
        std::process::id(),
        axiom::base::unique()
    ));
    fs::create_dir_all(&p).unwrap();
    p
}
fn git_repo(p: &Path) {
    for args in [
        vec!["init", "-q"],
        vec!["add", "--", "file.txt"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(p)
            .status()
            .unwrap()
            .success());
    }
}
fn row(kind: &str, command: &str, code: i32, commit: &str, ts: &str) -> Evidence {
    Evidence {
        kind: kind.into(),
        command: command.into(),
        exit_code: code,
        commit: commit.into(),
        ts: ts.into(),
    }
}
fn setup(p: &Path) {
    fs::create_dir_all(p.join("reports")).unwrap();
    fs::write(
        p.join("brief.txt"),
        "GOAL x\nSCOPE file.txt\nVERIFY echo ok\n",
    )
    .unwrap();
    fs::write(
        p.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t{}\n",
            p.join("brief.txt").display()
        ),
    )
    .unwrap();
    fs::write(p.join("modules.md"), "## m\nPURPOSE x\nPATHS file.txt\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\nFULL TEST `echo ok`\n").unwrap();
}
#[test]
fn state_table() {
    let p = temp();
    fs::write(p.join("file.txt"), "one").unwrap();
    git_repo(&p);
    let commit = snapshot(&p, &["file.txt".into()]);
    let run = row("run", "gpt-worker", 0, "", "1");
    let verify = row("verify", "test", 0, &commit, "2");
    let review = row("review", "claude-review", 0, &commit, "3");
    assert_eq!(derive_state(&[], false), "pending");
    assert_eq!(derive_state(&[row("run", "x", 1, "", "")], false), "failed");
    assert_eq!(
        derive_state(&[run.clone(), row("scope", "", 1, "", "")], false),
        "failed"
    );
    assert_eq!(
        derive_state(&[run.clone(), row("verify", "", 1, "", "")], false),
        "failed"
    );
    assert_eq!(derive_state(&[run.clone(), verify.clone()], true), "built");
    assert_eq!(
        derive_state(
            &[run.clone(), verify.clone(), row("accept", "", 1, "", "")],
            true
        ),
        "accept-failed"
    );
    assert_eq!(
        derive_state(&[run.clone(), verify.clone(), review.clone()], false),
        "verified"
    );
    assert_eq!(
        derive_state(
            &[
                run.clone(),
                verify.clone(),
                row("review", "gpt-review", 0, &commit, "")
            ],
            false
        ),
        "built"
    );
    assert_eq!(
        derive_state(
            &[
                run.clone(),
                verify.clone(),
                row("review", "claude-review", 1, &commit, ""),
                review.clone()
            ],
            false
        ),
        "review-failed"
    );
    assert_eq!(
        derive_state(
            &[
                run,
                verify,
                row("review", "claude-review", 1, "old", ""),
                review
            ],
            false
        ),
        "verified"
    );
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn snapshot_tracks_worktree() {
    let p = temp();
    assert!(snapshot(&p, &["file.txt".into()]).is_empty());
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&p)
        .status()
        .unwrap()
        .success());
    fs::write(p.join("file.txt"), "one").unwrap();
    let a = snapshot(&p, &["file.txt".into()]);
    assert!(!a.is_empty());
    assert_eq!(a, snapshot(&p, &["file.txt".into()]));
    fs::write(p.join("file.txt"), "two").unwrap();
    assert_ne!(a, snapshot(&p, &["file.txt".into()]));
    fs::remove_dir_all(p).unwrap();
}
#[test]
fn records_and_gates() {
    proof_fixture::compose();
    let home = tempfile::tempdir().unwrap();
    let (p, repo) = proof_fixture::goal_repo(home.path());
    proof_fixture::baseline(&repo);
    setup(&p);
    append_evidence(&p, "u", &row("run", "gpt-worker", 0, "", "2000-01-01")).unwrap();
    let tree = snapshot(&repo, &["file.txt".into()]);
    append_evidence(&p, "u", &row("verify", "test", 0, &tree, "2000-01-02")).unwrap();
    proof_fixture::proof_for_verify(&p, "u", &proof_fixture::git_head(&repo));
    assert_eq!(
        record_review(&p, &["u".into()], "gpt-review", true, &repo)
            .unwrap_err()
            .kind,
        "same_family"
    );
    assert_eq!(record_accept(&p, "m", &repo).unwrap().exit_code, 0);
    assert_eq!(evidence(&p, "u").unwrap().last().unwrap().kind, "accept");
    assert_eq!(record_full(&p, &repo, Some("exit 7")).unwrap().exit_code, 7);
    assert_eq!(record_full(&p, &repo, None).unwrap().exit_code, 0);
    assert_eq!(done_gate(&p, false).unwrap_err().kind, "not_done");
    assert_eq!(astra_gate(&p).unwrap_err().kind, "astra_gate");
    record_stage(&p, "astra", "gpt-6-astra", true).unwrap();
    record_stage(&p, "second_review", "claude-review", false).unwrap();
    fs::create_dir_all(p.join("astra")).unwrap();
    for f in ["plan.json", "review.json", "ruling.md", "plan-final.md"] {
        fs::write(p.join("astra").join(f), "").unwrap();
    }
    assert_eq!(
        astra_gate(&p).unwrap_err().message,
        "empty astra/review.json"
    );
    fs::write(p.join("astra/review.json"), "{} ").unwrap();
    assert_eq!(astra_gate(&p).unwrap_err().message, "empty astra/ruling.md");
    fs::write(p.join("astra/ruling.md"), "ruling").unwrap();
    assert!(astra_gate(&p).is_ok());
    record_review(&p, &["u".into()], "claude-review", true, &repo).unwrap();
    append_evidence(&p, "_full", &row("full", "test", 0, "", "1999")).unwrap();
    proof_fixture::write_full(&p, &repo, || "1999".into());
    assert_eq!(done_gate(&p, false).unwrap_err().kind, "not_done");
    proof_fixture::full_passes_after(&p, &repo, &latest_full_timestamp(&p));
    append_evidence(&p, "_stages", &row("rewrite", "x", 1, "", "9999")).unwrap();
    done_gate(&p, false).unwrap();
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn external_failure_blocks_done_until_a_later_pass() {
    proof_fixture::compose();
    let home = tempfile::tempdir().unwrap();
    let (p, repo) = proof_fixture::goal_repo(home.path());
    proof_fixture::baseline(&repo);
    setup(&p);
    append_evidence(&p, "u", &row("run", "gpt-worker", 0, "", "2000-01-01")).unwrap();
    assert_eq!(record_verify(&p, "u", &repo).unwrap().exit_code, 0);
    proof_fixture::proof_for_verify(&p, "u", &proof_fixture::git_head(&repo));
    assert_eq!(record_accept(&p, "m", &repo).unwrap().exit_code, 0);
    record_review(&p, &["u".into()], "claude-review", true, &repo).unwrap();
    proof_fixture::full_passes(&p, &repo, axiom::base::now_iso);
    done_gate(&p, true).unwrap();
    let log = p.join("ci.log");
    fs::write(&log, "failing job").unwrap();
    let recorded = record_external_full(&p, &repo, "ci-run-7", 2, &log).unwrap();
    assert_eq!(recorded.exit_code, 2);
    let error = done_gate(&p, true).unwrap_err();
    assert_eq!(error.kind, "not_done");
    assert!(error.message.contains("full test must be newer than a failed full test"), "{error}");
    assert_eq!(record_full(&p, &repo, Some("exit 3")).unwrap().exit_code, 3);
    assert_eq!(done_gate(&p, true).unwrap_err().kind, "not_done");
    proof_fixture::full_passes_after(&p, &repo, &latest_full_timestamp(&p));
    done_gate(&p, true).unwrap();
    fs::remove_dir_all(p).unwrap();
}

fn latest_full_timestamp(store: &Path) -> String {
    let journal = fs::read_to_string(store.join("reports/_full.evidence.tsv")).unwrap();
    journal.lines().skip(1).filter_map(|row| row.rsplit_once('\t'))
        .map(|(_, timestamp)| timestamp).max().unwrap().to_owned()
}

#[test]
fn external_failure_keeps_its_evidence() {
    let p = temp();
    setup(&p);
    let repo = p.join("repo");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("file.txt"), "one").unwrap();
    git_repo(&repo);
    let log = p.join("ci.log");
    let mut bytes = vec![0xff, 0];
    bytes.extend(vec![b'x'; 30000]);
    bytes.extend_from_slice(b"\nEND\n");
    fs::write(&log, &bytes).unwrap();

    let result = record_external_full(&p, &repo, "  run/9\tattempt 2 ", -1, &log).unwrap();
    assert_eq!(result.exit_code, -1);
    assert_eq!(result.output.chars().count(), 20000);
    assert!(result.output.ends_with("x\nEND\n"));
    fs::remove_file(&log).unwrap();

    let table = fs::read_to_string(p.join("reports/_full.evidence.tsv")).unwrap();
    let cells: Vec<_> = table.lines().nth(1).unwrap().split('\t').collect();
    assert_eq!(cells.len(), 5, "{table}");
    assert_eq!(cells[0], "full");
    let (label, saved) = cells[1].split_once(" log=").unwrap();
    assert_eq!(label, "external:run/9 attempt 2");
    assert_eq!(cells[2], "-1");
    assert_eq!(cells[3], snapshot(&repo, &[".".into()]));
    assert!(cells[3].starts_with("tree:"), "{table}");
    assert_eq!(
        fs::read_to_string(p.join("reports").join(saved)).unwrap(),
        result.output,
        "the kept copy survives the original log"
    );
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn review_identity_empty_when_brief_unreadable() {
    let p = temp();
    setup(&p);
    fs::write(p.join("file.txt"), "one").unwrap();
    git_repo(&p);
    append_evidence(&p, "u", &row("run", "gpt-worker", 0, "", "1")).unwrap();
    let verified = snapshot(&p, &["file.txt".into()]);
    append_evidence(&p, "u", &row("verify", "test", 0, &verified, "2")).unwrap();
    fs::remove_file(p.join("brief.txt")).unwrap();
    assert_eq!(
        record_review(&p, &["u".into()], "claude-review", true, &p)
            .unwrap_err()
            .kind,
        "io",
        "unreadable brief cannot produce a review snapshot"
    );
    let rows = evidence(&p, "u").unwrap();
    assert_eq!(rows.len(), 2, "review must not be appended");
    assert_eq!(derive_state(&rows, false), "built");
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn accept_checks_all_briefs_before_command() {
    let p = temp();
    setup(&p);
    let marker = p.join("marker");
    fs::write(p.join("modules.md"), "## m\nPURPOSE x\nPATHS file.txt\nDEPENDS none\nCONTRACT x\nACCEPT test `echo executed > marker`\n").unwrap();
    let mut units = fs::read_to_string(p.join("units.tsv")).unwrap();
    units.push_str("v\tm\tpending\t\t\t\t\n");
    fs::write(p.join("units.tsv"), units).unwrap();
    assert_eq!(record_accept(&p, "m", &p).err().unwrap().kind, "no_brief");
    assert!(!marker.exists());
    assert!(evidence(&p, "u").unwrap().is_empty());
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn identities_are_current_git_trees() {
    let root = temp();
    let repo = root.join("repo");
    let store = root.join("store");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&store).unwrap();
    setup(&store);
    fs::write(repo.join("file.txt"), "one").unwrap();
    git_repo(&repo);
    append_evidence(&store, "u", &row("run", "gpt-worker", 0, "", "1")).unwrap();
    let verify = snapshot(&repo, &["file.txt".into()]);
    append_evidence(&store, "u", &row("verify", "test", 0, &verify, "2")).unwrap();
    record_accept(&store, "m", &repo).unwrap();
    record_full(&store, &repo, Some("echo ok")).unwrap();
    let full_path = store.join("reports/_full.evidence.tsv");
    let first_full = fs::read_to_string(&full_path)
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .split('\t')
        .nth(3)
        .unwrap()
        .to_string();
    fs::write(repo.join("file.txt"), "two").unwrap();
    assert_eq!(
        record_review(&store, &["u".into()], "claude-review", true, &repo)
            .unwrap_err()
            .kind,
        "stale_review"
    );
    let new_verify = snapshot(&repo, &["file.txt".into()]);
    append_evidence(&store, "u", &row("verify", "test", 0, &new_verify, "3")).unwrap();
    record_review(&store, &["u".into()], "claude-review", true, &repo).unwrap();
    record_full(&store, &repo, Some("echo ok")).unwrap();
    let rows = evidence(&store, "u").unwrap();
    let review = &rows.last().unwrap().commit;
    assert_ne!(&verify, review);
    assert_eq!(&new_verify, review);
    let full = fs::read_to_string(full_path).unwrap();
    let last_full = full.lines().last().unwrap().split('\t').nth(3).unwrap();
    assert_ne!(first_full, last_full);
    for identity in [
        &verify,
        &rows.iter().find(|r| r.kind == "accept").unwrap().commit,
        review,
        &first_full,
        &last_full.to_string(),
    ] {
        let hash = identity.strip_prefix("tree:").unwrap();
        assert_eq!(hash.len(), 40);
        let output = Command::new("git")
            .args(["cat-file", "-t", hash])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "tree");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_review_stands_until_later_evidence_saw_other_files() {
    let same = "tree:reviewed";
    let other = "tree:changed";
    let verify = |code, commit| row("verify", "test", code, commit, "2");
    let accept = |code, commit| row("accept", "test", code, commit, "3");
    let review = |code, commit| row("review", "claude-review", code, commit, "4");
    let attempt = |rows: Vec<Evidence>| {
        let mut all = vec![
            row("run", "gpt-worker", 0, "", "1"),
            row("scope", "", 0, "", "1"),
        ];
        all.extend(rows);
        all
    };
    let cases: Vec<(&str, Vec<Evidence>, &str)> = vec![
        (
            "accept then review",
            vec![verify(0, same), accept(0, same), review(0, same)],
            "verified",
        ),
        (
            "another accept on the reviewed files",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                accept(0, same),
            ],
            "verified",
        ),
        (
            "review before the first accept",
            vec![verify(0, same), review(0, same), accept(0, same)],
            "verified",
        ),
        (
            "accept saw other files",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                accept(0, other),
            ],
            "built",
        ),
        (
            "accept without a snapshot proves nothing",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                accept(0, ""),
            ],
            "built",
        ),
        (
            "a failed accept outranks a standing review",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                accept(1, same),
            ],
            "accept-failed",
        ),
        (
            "a review cannot clear a failed accept",
            vec![verify(0, same), accept(1, same), review(0, same)],
            "accept-failed",
        ),
        (
            "a failed accept does not consume the review",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                accept(1, same),
                accept(0, same),
            ],
            "verified",
        ),
        (
            "the passing accept after a failure saw other files",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                accept(1, other),
                accept(0, other),
            ],
            "built",
        ),
        (
            "a failed review on the same files is not erased",
            vec![
                verify(0, same),
                accept(0, same),
                review(1, same),
                accept(0, same),
            ],
            "review-failed",
        ),
        (
            "a failed review lapses when the files change",
            vec![
                verify(0, same),
                accept(0, same),
                review(1, same),
                accept(0, other),
            ],
            "built",
        ),
        (
            "a same-family review still does not count",
            vec![
                verify(0, same),
                row("review", "gpt-review", 0, same, "4"),
                accept(0, same),
            ],
            "built",
        ),
        (
            "an unchanged re-verify needs a new accept",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                verify(0, same),
            ],
            "built",
        ),
        (
            "an unchanged re-verify keeps the review",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                verify(0, same),
                accept(0, same),
            ],
            "verified",
        ),
        (
            "a re-verify on other files drops the review",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                verify(0, other),
                accept(0, other),
            ],
            "built",
        ),
        (
            "a failing re-verify wins",
            vec![
                verify(0, same),
                accept(0, same),
                review(0, same),
                verify(1, same),
                accept(0, same),
            ],
            "failed",
        ),
    ];
    for (name, rows, expected) in cases {
        assert_eq!(derive_state(&attempt(rows), true), expected, "{name}");
    }
    assert_eq!(
        derive_state(
            &attempt(vec![verify(0, same), review(0, same), verify(0, same)]),
            false
        ),
        "verified",
        "an unchanged re-verify outside a module"
    );
    assert_eq!(
        derive_state(
            &attempt(vec![verify(0, same), review(0, same), verify(0, other)]),
            false
        ),
        "built",
        "a re-verify on other files outside a module"
    );
    let earlier_attempt = vec![
        row("run", "gpt-worker", 0, "", "1"),
        verify(0, same),
        accept(0, same),
        review(0, same),
        row("run", "gpt-worker", 0, "", "5"),
        verify(0, same),
        accept(0, same),
    ];
    assert_eq!(
        derive_state(&earlier_attempt, true),
        "built",
        "a new worker run starts over even on identical files"
    );
    let legacy_accept = vec![
        row("run", "gpt-worker", 0, "", "1"),
        row("verify", "test", 0, "bare", "2"),
        row("accept", "test", 0, "", "3"),
        row("review", "claude-review", 0, "bare", "4"),
    ];
    assert_eq!(
        derive_state(&legacy_accept, true),
        "verified",
        "a review recorded after an accept without a snapshot still reads as before"
    );
}
