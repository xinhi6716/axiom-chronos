use axiom::{
    base::{Failure, Res},
    orch::worktrees as wt,
    storage::{worktree, Ledger},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const WISH: &str = "w-1234567890123-abcdef";
const INTEGRATION: &str = "refs/heads/integration/w-1234567890123-abcdef";

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().into()
}

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    store: PathBuf,
    repo: PathBuf,
    initial: String,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let store = home.join("orchestrate/project").join(WISH);
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&store).unwrap();
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        let initial = Self::commit(&repo, "base", "initial");
        git(&repo, &["update-ref", INTEGRATION, &initial]);
        let f = Self {
            _tmp: tmp,
            home,
            store,
            repo,
            initial,
        };
        f.units(&["a\tm\tpending\t\t\t\t", "b\tm\tpending\t\t\t\t"]);
        f
    }

    fn units(&self, rows: &[&str]) {
        fs::write(
            self.store.join("units.tsv"),
            format!(
                "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n{}\n",
                rows.join("\n")
            ),
        )
        .unwrap();
    }

    fn commit(repo: &Path, file: &str, contents: &str) -> String {
        fs::write(repo.join(file), contents).unwrap();
        git(repo, &["add", "--", file]);
        git(repo, &["commit", "-m", contents]);
        git(repo, &["rev-parse", "HEAD"])
    }

    fn writer(&self, unit: &str) -> wt::Writer {
        let writer = wt::writer_for_with(&self.store, &self.repo, unit, &pass);
        assert!(
            writer.is_ok(),
            "isolated writer must be allocated and built: {writer:?}"
        );
        writer.unwrap()
    }

    fn queue(&self, branch: &str, file: &str, contents: &str) -> String {
        git(&self.repo, &["switch", "-c", branch, &self.initial]);
        let sha = Self::commit(&self.repo, file, contents);
        git(&self.repo, &["switch", "main"]);
        self.units(&[&format!("a\tm\tverified\t{branch}\t\t{sha}\t")]);
        let outcome = wt::enqueue(&self.store, &self.repo, "m", branch, &[sha.clone()]);
        assert!(
            outcome.is_ok(),
            "verified candidate must enter the merge queue: {outcome:?}"
        );
        sha
    }

    fn step(
        &self,
        build: &dyn Fn(&Path, &str) -> Res<()>,
        gate: &dyn Fn(&Path, &Path, &str) -> Res<()>,
    ) -> serde_json::Value {
        let result = wt::merge_next_with(&self.store, &self.repo, build, gate);
        assert!(
            matches!(result, Ok(Some(_))),
            "ready candidate must produce a queue outcome: {result:?}"
        );
        result.unwrap().unwrap()
    }
}

fn pass(_: &Path, _: &str) -> Res<()> {
    Ok(())
}
fn green(_: &Path, _: &Path, _: &str) -> Res<()> {
    Ok(())
}
fn reject(_: &Path, _: &str) -> Res<()> {
    Err(Failure::new("build_red", "fixture"))
}

#[test]
fn two_units_get_clean_isolated_worktrees() {
    let f = Fixture::new();
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| wt::writer_for_with(&f.store, &f.repo, "a", &pass));
        let b = s.spawn(|| wt::writer_for_with(&f.store, &f.repo, "b", &pass));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert!(
        a.is_ok() && b.is_ok(),
        "parallel writers must both get their own trees: {a:?}; {b:?}"
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    fs::write(a.path.join("dirty-a"), "private").unwrap();
    fs::write(b.path.join("dirty-b"), "private").unwrap();
    assert!(
        !b.path.join("dirty-a").exists() && !a.path.join("dirty-b").exists(),
        "parallel writers must not see each other's files"
    );
    assert_ne!(a.path, b.path);
    assert!(a
        .path
        .starts_with(axiom::storage::ledger::normalize(&f.home)));
    assert_eq!(a.branch, format!("w/{WISH}/a"));
    assert_eq!(b.base, f.initial);
}

#[test]
fn held_worktree_refuses_second_writer() {
    let f = Fixture::new();
    let result = wt::writer_for_with(&f.store, &f.repo, "a", &pass);
    assert!(
        result.is_ok(),
        "first writer must take the lease: {result:?}"
    );
    let second = wt::writer_for_with(&f.store, &f.repo, "a", &pass);
    assert!(
        matches!(second, Err(e) if e.kind == "writer_held"),
        "second writer must be refused"
    );
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
    assert!(
        !result.unwrap().path.exists(),
        "unchanged engine worktree can be removed on release"
    );
}

#[test]
fn writer_worktrees_register_in_storage_ledger() {
    let f = Fixture::new();
    let writer = f.writer("a");
    let ledger = Ledger::open(&f.home).unwrap();
    assert!(
        ledger.in_use(&writer.path).unwrap(),
        "leased worktree must be protected by storage"
    );
    assert_eq!(
        ledger.get(&writer.path).unwrap().unwrap().meta["engine_created"],
        true
    );
    assert!(worktree::remove(&f.home, &writer.path, true, i64::MAX).is_err());
}

#[test]
fn failed_attempt_changes_never_reach_integration_ref() {
    let f = Fixture::new();
    let writer = f.writer("a");
    fs::write(writer.path.join("unmerged"), "keep until disposition").unwrap();
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
    assert!(writer.path.join("unmerged").exists());
    assert!(
        !f.repo.join("unmerged").exists(),
        "failed attempt edits must stay outside the primary checkout"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
}

#[test]
fn red_or_unbuilt_candidate_does_not_advance_ref() {
    for bad_build in [true, false] {
        let f = Fixture::new();
        f.queue("candidate", "new", "candidate");
        let build = if bad_build { reject } else { pass };
        let row = f.step(&build, &|_, _, _| {
            assert!(!bad_build, "unbuilt candidates never call the gate");
            Err(Failure::new("gate_red", "fixture"))
        });
        assert_eq!(
            git(&f.repo, &["rev-parse", INTEGRATION]),
            f.initial,
            "rejected or unbuilt candidates must not move integration"
        );
        assert_eq!(row["state"], "red");
        assert!(wt::merge_next_with(&f.store, &f.repo, &pass, &green)
            .unwrap()
            .is_none());
    }
}

#[test]
fn conflicting_candidate_marked_conflict_ref_unmoved() {
    let f = Fixture::new();
    f.queue("candidate", "base", "candidate");
    let current = Fixture::commit(&f.repo, "base", "parallel change");
    git(&f.repo, &["update-ref", INTEGRATION, &current]);
    let row = f.step(&pass, &green);
    assert_eq!(row["state"], "conflict", "a Git conflict must be recorded");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), current);
}

fn retry_after_infrastructure_failure(kind: &str, during_gate: bool) {
    let f = Fixture::new();
    let tip = f.queue("candidate", "new", "candidate");
    let fail = || Err(Failure::new(kind, "fixture"));
    let result = wt::merge_next_with(
        &f.store,
        &f.repo,
        &|_, _| if during_gate { Ok(()) } else { fail() },
        &|_, _, _| fail(),
    );
    assert!(
        matches!(&result, Err(e) if e.kind == kind),
        "{kind} must return a retryable error: {result:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), tip);
}

#[test]
fn disk_space_failure_leaves_candidate_runnable() {
    retry_after_infrastructure_failure("disk_space", false);
}

#[test]
fn busy_build_lane_leaves_candidate_runnable() {
    retry_after_infrastructure_failure("lane_busy", false);
}

#[test]
fn gate_io_failure_leaves_candidate_runnable() {
    retry_after_infrastructure_failure("io", true);
}

#[test]
fn legacy_infrastructure_red_can_still_land() {
    let f = Fixture::new();
    let tip = f.queue("candidate", "new", "candidate");
    let queue = f.store.join("merge-queue.jsonl");
    let queued = fs::read_to_string(&queue).unwrap();
    let mut old_row: serde_json::Value = serde_json::from_str(&queued).unwrap();
    old_row["state"] = "red".into();
    old_row["reason"] = "lane_busy: fixture".into();
    fs::write(queue, format!("{queued}{old_row}\n")).unwrap();
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(
        matches!(&result, Ok(Some(row)) if row["state"] == "merged"),
        "a legacy lane_busy red row must become runnable: {result:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), tip);
}

#[test]
fn merge_record_names_pre_ref() {
    let f = Fixture::new();
    let sha = f.queue("candidate", "new", "candidate");
    let row = f.step(&pass, &|store, checkout, tree| {
        assert_eq!(store, f.store);
        assert!(checkout.join("new").exists());
        assert_eq!(tree, git(checkout, &["rev-parse", "HEAD^{tree}"]));
        Ok(())
    });
    assert_eq!(
        row["pre_ref"], f.initial,
        "PO-49: record the rollback point"
    );
    assert_eq!(row["state"], "merged");
    assert_eq!(row["provenance"][0], sha);
    assert_eq!(
        git(&f.repo, &["rev-parse", &format!("{INTEGRATION}^{{tree}}")]),
        row["candidate_tree"].as_str().unwrap()
    );
    assert!(
        !f.repo.join("new").exists(),
        "landing must not modify the primary checkout"
    );
}

fn map(f: &Fixture) {
    fs::write(
        f.store.join("modules.md"),
        "## m\nPURPOSE input\nPATHS new\nDEPENDS none\nCONTRACT fixture\nACCEPT new `true`\n\
         ## n\nPURPOSE dependant\nPATHS next\nDEPENDS m\nCONTRACT fixture\nACCEPT next `true`\n",
    )
    .unwrap();
}

#[test]
fn land_false_stops_at_gated() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    fs::write(f.store.join("merge-policy.json"), r#"{"land":false}"#).unwrap();
    let row = f.step(&pass, &green);
    assert_eq!(
        git(&f.repo, &["rev-parse", INTEGRATION]),
        f.initial,
        "land=false must keep the integration ref at its original commit"
    );
    assert_eq!(row["state"], "gated");
    assert!(
        wt::merge_next_with(&f.store, &f.repo, &pass, &green)
            .unwrap()
            .is_none(),
        "the queue must leave a gated candidate pending while landing is disabled"
    );
}

#[test]
fn queue_advances_dependency_before_dependant() {
    let f = Fixture::new();
    map(&f);
    git(&f.repo, &["switch", "-c", "second"]);
    let sha = Fixture::commit(&f.repo, "next", "dependant");
    git(&f.repo, &["switch", "main"]);
    f.units(&[&format!("b\tn\tverified\tsecond\t\t{sha}\t")]);
    assert!(
        wt::enqueue(&f.store, &f.repo, "n", "second", &[sha]).is_ok(),
        "verified dependant must enter the queue"
    );
    assert!(
        wt::merge_next_with(&f.store, &f.repo, &pass, &green)
            .unwrap()
            .is_none(),
        "a verified dependant must wait for its unmerged dependency"
    );
    f.queue("first", "new", "dependency");
    assert_eq!(f.step(&pass, &green)["module"], "m");
    assert_eq!(f.step(&pass, &green)["module"], "n");
}

#[test]
fn writer_branch_bases_only_on_dag_inputs() {
    let f = Fixture::new();
    map(&f);
    let a = f.writer("a");
    let sha = Fixture::commit(&a.path, "new", "verified input");
    Fixture::commit(&a.path, "not-verified", "newer than input");
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
    f.units(&[
        &format!("a\tm\tverified\t{}\t\t{sha}\t", a.branch),
        "b\tn\tpending\t\t\t\t",
    ]);
    let b = f.writer("b");
    assert!(
        b.path.join("new").exists(),
        "dependent writer must contain its verified cross-module input"
    );
    assert!(
        !b.path.join("not-verified").exists(),
        "dependent writer must exclude later unverified changes"
    );
    wt::release_writer(&f.store, &f.repo, "b").unwrap();
}

#[test]
fn writer_retries_after_input_conflict_is_fixed() {
    let f = Fixture::new();
    map(&f);
    let a = f.writer("a");
    let conflicting = Fixture::commit(&a.path, "base", "input change");
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
    let current = Fixture::commit(&f.repo, "base", "integration change");
    git(&f.repo, &["update-ref", INTEGRATION, &current]);
    let inputs = |sha: &str| {
        f.units(&[
            &format!("a\tm\tverified\t{}\t\t{sha}\t", a.branch),
            "b\tn\tpending\t\t\t\t",
        ]);
    };
    inputs(&conflicting);
    let first = wt::writer_for_with(&f.store, &f.repo, "b", &pass);
    assert!(matches!(first, Err(e) if e.kind == "merge_conflict"));
    let listed = git(&f.repo, &["worktree", "list", "--porcelain"]);
    let refs = git(&f.repo, &["for-each-ref", "--format=%(refname)"]);
    let checkout = f.store.join("writer-worktrees/b");
    let left_checkout = checkout.exists();
    let live_entry = Ledger::open(&f.home)
        .unwrap()
        .entries()
        .unwrap()
        .iter()
        .any(|entry| entry.path == axiom::storage::ledger::normalize(&checkout));

    git(&a.path, &["merge", "--no-edit", "-X", "theirs", &current]);
    let fixed = Fixture::commit(&a.path, "new", "revalidated input");
    inputs(&fixed);
    let retry = wt::writer_for_with(&f.store, &f.repo, "b", &pass);
    assert!(
        retry.is_ok(),
        "writer must be reusable after repairing a conflicting input: {retry:?}"
    );
    assert!(!left_checkout && !live_entry);
    assert!(!listed.contains("/writer-worktrees/b"));
    assert!(!refs.lines().any(|r| r == format!("refs/heads/w/{WISH}/b")));
    let writer = retry.unwrap();
    assert_eq!(writer.base, fixed);
    assert_eq!(
        git(&writer.path, &["show", "HEAD:base"]),
        "integration change"
    );
    wt::release_writer(&f.store, &f.repo, "b").unwrap();
}

#[test]
fn writer_conflict_aborts_merge_in_existing_checkout() {
    let f = Fixture::new();
    let writer = f.writer("b");
    let original = Fixture::commit(&writer.path, "base", "saved writer work");
    wt::release_writer(&f.store, &f.repo, "b").unwrap();
    Ledger::open(&f.home)
        .unwrap()
        .set_meta(&writer.path, serde_json::json!({"writer_base": null}))
        .unwrap();
    let current = Fixture::commit(&f.repo, "base", "integration change");
    git(&f.repo, &["update-ref", INTEGRATION, &current]);

    let result = wt::writer_for_with(&f.store, &f.repo, "b", &pass);
    assert!(matches!(result, Err(e) if e.kind == "merge_conflict"));
    assert!(
        git(&writer.path, &["status", "--porcelain"]).is_empty(),
        "composition conflict must leave a reused writer checkout clean"
    );
    assert_eq!(git(&writer.path, &["rev-parse", "HEAD"]), original);
    assert_eq!(git(&f.repo, &["rev-parse", &writer.branch]), original);
}

fn claim(f: &Fixture, attempt: &str) {
    fs::write(
        f.store.join("claims.tsv"),
        format!("unit\tattempt\tscope\tstarted\na\t{attempt}\tbase\t0\n"),
    )
    .unwrap();
}

fn journal(f: &Fixture) -> Vec<serde_json::Value> {
    match fs::read_to_string(f.store.join("writer-attempts/a.jsonl")) {
        Ok(text) => text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn failed_and_superseded_writers_preserve_and_journal_unmerged_work() {
    for (end, label) in [
        (wt::Disposition::Failed, "failed"),
        (wt::Disposition::Superseded, "superseded"),
    ] {
        let f = Fixture::new();
        claim(&f, "attempt-1");
        let writer = f.writer("a");
        let tip = Fixture::commit(&writer.path, "mine", "unmerged commit");
        fs::write(writer.path.join("private"), "untracked edit").unwrap();
        fs::write(writer.path.join("base"), "staged edit").unwrap();
        git(&writer.path, &["add", "--", "base"]);
        let result = wt::settle_writer(&f.store, &f.repo, "a", "attempt-1", end);
        assert!(
            result.is_ok(),
            "terminal attempts must have a durable preserved disposition: {result:?}"
        );
        let row = result.unwrap();
        assert_eq!(
            journal(&f).last(),
            Some(&row),
            "terminal attempts must journal their preserved work"
        );
        assert_eq!(row["attempt_id"], "attempt-1");
        assert_eq!(row["outcome"], label);
        let archive = Path::new(row["path"].as_str().unwrap());
        assert_eq!(git(archive, &["rev-parse", "HEAD"]), tip);
        assert_eq!(git(archive, &["show", ":base"]), "staged edit");
        assert_eq!(
            fs::read_to_string(archive.join("private")).unwrap(),
            "untracked edit"
        );
        claim(&f, "attempt-2");
        let retry = f.writer("a");
        assert_eq!(git(&retry.path, &["rev-parse", "HEAD"]), f.initial);
        assert!(!retry.path.join("private").exists());
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
        wt::release_writer(&f.store, &f.repo, "a").unwrap();
    }
}

#[test]
fn pause_commits_wip_on_writer_branch() {
    let f = Fixture::new();
    claim(&f, "attempt-1");
    let writer = f.writer("a");
    fs::remove_file(writer.path.join("base")).unwrap();
    fs::write(writer.path.join("resume-me"), "work in progress").unwrap();
    let result = wt::settle_writer(&f.store, &f.repo, "a", "attempt-1", wt::Disposition::Paused);
    assert!(
        result.is_ok(),
        "pause must checkpoint the writer before surrendering its lease: {result:?}"
    );
    let row = result.unwrap();
    let tip = git(&f.repo, &["rev-parse", &writer.branch]);
    assert_ne!(tip, f.initial, "pause must commit the outstanding edits");
    assert_eq!(row["head"], tip);
    assert_eq!(row["outcome"], "paused");
    assert_eq!(journal(&f).last(), Some(&row));
    assert_eq!(git(&writer.path, &["rev-parse", "HEAD^"]), f.initial);
    assert!(git(&writer.path, &["log", "-1", "--format=%s"]).starts_with("wip: attempt-1"));
    assert_eq!(
        git(&writer.path, &["ls-tree", "--name-only", "HEAD"]),
        "resume-me"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    let resumed = f.writer("a");
    assert_eq!(
        git(&resumed.path, &["show", "HEAD:resume-me"]),
        "work in progress"
    );
    let clean =
        wt::settle_writer(&f.store, &f.repo, "a", "attempt-1", wt::Disposition::Paused).unwrap();
    assert_eq!(
        clean["head"], tip,
        "clean pauses must not fabricate a commit"
    );
}

#[test]
fn stale_disposition_cannot_checkpoint_another_writer() {
    let f = Fixture::new();
    claim(&f, "successor");
    let writer = f.writer("a");
    fs::write(writer.path.join("pending"), "still mine").unwrap();
    let result = wt::settle_writer(
        &f.store,
        &f.repo,
        "a",
        "predecessor",
        wt::Disposition::Paused,
    );
    assert!(
        matches!(result, Err(e) if e.kind == "conflict"),
        "a stale disposition must be fenced"
    );
    assert_eq!(git(&writer.path, &["rev-parse", "HEAD"]), f.initial);
    assert!(Ledger::open(&f.home).unwrap().in_use(&writer.path).unwrap());
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
}
