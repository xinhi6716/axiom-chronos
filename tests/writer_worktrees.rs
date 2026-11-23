#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;
mod common;
#[path = "fixtures/candidate_review.rs"]
mod candidate_review;

use axiom::{
    base::{Failure, Res},
    orch::worktrees as wt,
    storage::{worktree, Ledger},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, MutexGuard, OnceLock,
    },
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
        fs::write(
            f.store.join("modules.md"),
            "## m\nPURPOSE input\nPATHS new\nDEPENDS none\nCONTRACT fixture\nACCEPT new `true`\n",
        )
        .unwrap();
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
fn release_writer_retries_after_repo_is_restored() {
    if let Some(store) = std::env::var_os("AXIOM_TEST_HELD_WRITER_STORE") {
        let repo = std::env::var_os("AXIOM_TEST_MISSING_WRITER_REPO").unwrap();
        let release = wt::release_writer(Path::new(&store), Path::new(&repo), "a");
        assert!(
            matches!(&release, Err(e) if e.kind == "writer_held"),
            "a peer must report the outstanding writer lease: {release:?}"
        );
        return;
    }
    let f = Fixture::new();
    let repo = f.repo.with_file_name("repo-view");
    git(&f.repo, &["worktree", "add", "--detach", repo.to_str().unwrap()]);
    let writer = wt::writer_for_with(&f.store, &repo, "a", &pass).unwrap();
    let ledger = Ledger::open(&f.home).unwrap();
    let moved = repo.with_file_name("repo-away");
    fs::rename(&repo, &moved).unwrap();
    let release = wt::release_writer(&f.store, &repo, "a");
    let peer = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "release_writer_retries_after_repo_is_restored", "--nocapture"])
        .env("AXIOM_TEST_HELD_WRITER_STORE", &f.store)
        .env("AXIOM_TEST_MISSING_WRITER_REPO", &repo)
        .output()
        .unwrap();
    fs::rename(&moved, &repo).unwrap();
    assert!(
        matches!(&release, Err(e) if e.kind == "writer_held"),
        "release must report a retryable held writer while its repo is missing: {release:?}"
    );
    assert!(peer.status.success(), "{}", String::from_utf8_lossy(&peer.stderr));
    assert!(ledger.in_use(&writer.path).unwrap(), "failed release lost the ledger lease");
    assert!(
        matches!(wt::writer_for_with(&f.store, &repo, "a", &pass), Err(e) if e.kind == "writer_held"),
        "failed release lost the writer lock"
    );
    wt::release_writer(&f.store, &repo, "a").unwrap();
    assert!(!ledger.in_use(&writer.path).unwrap(), "successful retry kept the ledger lease");
    assert!(!writer.path.exists(), "successful retry kept the disposable worktree");
    let next = wt::writer_for_with(&f.store, &repo, "a", &pass).unwrap();
    assert_eq!(next.path, writer.path);
    wt::release_writer(&f.store, &repo, "a").unwrap();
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

const FLOOR: u64 = 100;

fn builds() -> AtomicUsize {
    AtomicUsize::new(0)
}

fn counted(n: &AtomicUsize) -> impl Fn(&Path, &str) -> Res<()> + '_ {
    move |_, _| {
        n.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn checkouts(f: &Fixture) -> Vec<String> {
    fs::read_dir(&f.store)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("merge-"))
        .collect()
}

#[test]
fn writer_below_disk_floor_creates_nothing_and_builds_nothing() {
    let f = Fixture::new();
    let n = builds();
    let free = |_: &Path| Ok(50);
    let space = wt::Space {
        free: &free,
        floor: FLOOR,
    };
    let result = wt::writer_for_space(&f.store, &f.repo, "a", &counted(&n), &space);
    assert!(
        matches!(&result, Err(e) if e.kind == "disk_space"),
        "a writer below the disk floor must be refused: {result:?}"
    );
    assert_eq!(n.load(Ordering::SeqCst), 0, "no build below the disk floor");
    assert!(
        !f.store.join("writer-worktrees/a").exists()
            && git(&f.repo, &["branch", "--list", "w/*"]).is_empty(),
        "a refused writer must create no worktree or branch"
    );
}

#[test]
fn writer_build_is_refused_when_disk_drops_after_creation() {
    let f = Fixture::new();
    let n = builds();
    let free = |p: &Path| Ok(if p.exists() { 50 } else { 1000 });
    let space = wt::Space {
        free: &free,
        floor: FLOOR,
    };
    let result = wt::writer_for_space(&f.store, &f.repo, "a", &counted(&n), &space);
    assert!(
        matches!(&result, Err(e) if e.kind == "disk_space"),
        "the disk floor must be checked again before the writer build: {result:?}"
    );
    assert_eq!(n.load(Ordering::SeqCst), 0, "no build below the disk floor");
}

#[test]
fn merge_below_disk_floor_creates_nothing_and_stays_runnable() {
    let f = Fixture::new();
    let tip = f.queue("candidate", "new", "candidate");
    let n = builds();
    let free = |_: &Path| Ok(50);
    let space = wt::Space {
        free: &free,
        floor: FLOOR,
    };
    let result = wt::merge_next_space(&f.store, &f.repo, &counted(&n), &green, &space);
    assert!(
        matches!(&result, Err(e) if e.kind == "disk_space"),
        "a merge below the disk floor must be refused: {result:?}"
    );
    assert_eq!(n.load(Ordering::SeqCst), 0, "no build below the disk floor");
    assert!(
        checkouts(&f).is_empty(),
        "a refused merge must create no validation checkout"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), tip);
}

#[test]
fn merge_build_is_refused_when_disk_drops_after_checkout() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    let n = builds();
    let free = |p: &Path| Ok(if p.join(".git").exists() { 50 } else { 1000 });
    let space = wt::Space {
        free: &free,
        floor: FLOOR,
    };
    let result = wt::merge_next_space(&f.store, &f.repo, &counted(&n), &green, &space);
    assert!(
        matches!(&result, Err(e) if e.kind == "disk_space"),
        "the disk floor must be checked again before the validation build: {result:?}"
    );
    assert_eq!(n.load(Ordering::SeqCst), 0, "no build below the disk floor");
    assert!(
        checkouts(&f).is_empty(),
        "a refused build must leave no validation checkout"
    );
}

fn cargo_fixture() -> Fixture {
    let mut f = Fixture::new();
    proof_fixture::init_completion_repo(&f.repo);
    candidate_review::registry(&f.repo);
    fs::write(f.store.join("modules.md"),
        "## m\nPURPOSE fixture\nPATHS note.txt src/lib.rs\nDEPENDS none\nCONTRACT fixture\nACCEPT test `echo ok`\n").unwrap();
    fs::create_dir_all(f.repo.join("src")).unwrap();
    fs::write(
        f.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        f.repo.join("src/lib.rs"),
        "pub fn one() -> u8 {\n    1\n}\n",
    )
    .unwrap();
    let lock = Command::new("cargo")
        .current_dir(&f.repo)
        .args(["generate-lockfile", "--offline"])
        .output()
        .unwrap();
    assert!(lock.status.success(), "fixture lockfile must generate");
    git(&f.repo, &["add", "--", "."]);
    git(&f.repo, &["commit", "-m", "cargo fixture"]);
    f.initial = git(&f.repo, &["rev-parse", "HEAD"]);
    git(&f.repo, &["update-ref", INTEGRATION, &f.initial]);
    f
}

fn real_lane() -> (MutexGuard<'static, ()>, PathBuf) {
    static LOCK: Mutex<()> = Mutex::new(());
    static DATA: OnceLock<tempfile::TempDir> = OnceLock::new();
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    axiom::cli::compose::compose();
    let data = DATA.get_or_init(|| tempfile::tempdir().unwrap());
    std::env::set_var("CLAUDE_PLUGIN_DATA", data.path());
    (guard, data.path().join("build-lanes").join("0"))
}

fn record_candidate_full_passes(f: &Fixture, commit: &str) {
    git(&f.repo, &["switch", "--detach", commit]);
    candidate_review::full_passes(&f.store, &f.repo, "good", commit);
    git(&f.repo, &["switch", "main"]);
}

fn fake_candidate_reviewer(f: &Fixture, response: &str) {
    std::env::set_var("AXIOM_CLAUDE_CMD", candidate_review::reviewer(&f.home, response));
}
fn fake_candidate_verdict(f: &Fixture, tree: &str, reviewer: &str) {
    fs::write(f.store.join("evidence/candidate-verdict.json"), serde_json::json!({
        "tree": tree, "verdict": "pass", "reviewer": reviewer, "worker": "gpt-6.2-sol"
    }).to_string()).unwrap();
}

#[test]
fn real_merge_lands_a_building_candidate_and_rejects_a_broken_one() {
    let (_lane, _) = real_lane();
    let f = cargo_fixture();
    let good = f.queue("good", "note.txt", "note");
    record_candidate_full_passes(&f, &good);
    let tree = git(&f.repo, &["rev-parse", &format!("{good}^{{tree}}")]);
    let verdict_path = f.store.join("evidence/candidate-verdict.json");
    fake_candidate_verdict(&f, &tree, "claude-opus");
    let forged = fs::read(&verdict_path).unwrap();
    let mut policy = axiom::engine::policy::load(&f.store).unwrap();
    let mut models = axiom::engine::policy::Models::default();
    for (mode, diagnostic) in [
        ("missing", "missing candidate verdict"),
        ("same-family", "independent reviewer"),
        ("stale", "differs from"),
    ] {
        if mode == "same-family" {
            models.cross_judge_pool = vec!["gpt-6.2-astra".into()];
            policy.models = Some(models.clone());
            axiom::engine::policy::save(&f.store, &policy).unwrap();
        } else {
            policy.models = None;
            axiom::engine::policy::save(&f.store, &policy).unwrap();
        }
        fake_candidate_reviewer(&f, mode);
        let result = wt::merge_next(&f.store, &f.repo);
        assert!(matches!(&result, Err(error) if error.kind == "integration_gate"
            && error.message.contains(diagnostic)), "{mode}: {result:?}");
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
        assert_eq!(fs::read(&verdict_path).unwrap(), forged, "a rejected decision must not publish a verdict");
    }
    fake_candidate_reviewer(&f, "pass");
    let land_policy = f.store.join("merge-policy.json");
    fs::write(&land_policy, r#"{"land":false}"#).unwrap();
    let first = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(&first, Ok(Some(row)) if row["state"] == "gated"),
        "a candidate that builds and receives its exact verdict must pass the real gate: {first:?}");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    let first_verdict: serde_json::Value = serde_json::from_slice(&fs::read(&verdict_path).unwrap()).unwrap();
    assert_eq!(first_verdict["tree"], tree);
    assert_eq!(first_verdict["worker"], "gpt-6.2-sol");
    assert_eq!(first_verdict["reviewer"], "opus");
    assert!(first_verdict["receipt_seq"].is_number());

    let moved = Fixture::commit(&f.repo, "integration-base.txt", "integration changed");
    git(&f.repo, &["update-ref", INTEGRATION, &moved]);
    git(&f.repo, &["switch", "-c", "fixture-candidate"]);
    git(&f.repo, &["merge", "--no-ff", "--no-edit", "good"]);
    let changed_tree = git(&f.repo, &["rev-parse", "HEAD^{tree}"]);
    assert_ne!(changed_tree, tree);
    proof_fixture::full_passes(&f.store, &f.repo, axiom::base::now_iso);
    git(&f.repo, &["switch", "main"]);
    fs::write(&land_policy, r#"{"land":true}"#).unwrap();
    fake_candidate_reviewer(&f, "missing");
    let stale = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(&stale, Err(error) if error.kind == "integration_gate"
        && error.message.contains("missing candidate verdict")),
        "previous decision must not authorize a changed candidate: {stale:?}");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), moved);
    fake_candidate_reviewer(&f, "pass");
    let landed = wt::merge_next(&f.store, &f.repo);
    assert!(
        matches!(&landed, Ok(Some(row)) if row["state"] == "merged"),
        "a candidate that builds must land through the real lane: {landed:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", &format!("{INTEGRATION}^{{tree}}")]), changed_tree);
    let integrated = git(&f.repo, &["rev-parse", INTEGRATION]);
    let final_verdict: serde_json::Value = serde_json::from_slice(&fs::read(&verdict_path).unwrap()).unwrap();
    assert_eq!(final_verdict["tree"], changed_tree);
    assert_ne!(final_verdict["receipt_seq"], first_verdict["receipt_seq"]);
    f.queue("bad", "src/lib.rs", "this is not rust");
    let rejected = wt::merge_next(&f.store, &f.repo);
    assert!(
        matches!(&rejected, Ok(Some(row)) if row["state"] == "red"
            && row["reason"].as_str().is_some_and(|r| r.starts_with("build_red"))),
        "a candidate that does not build must be red through the real lane: {rejected:?}"
    );
    assert_eq!(
        git(&f.repo, &["rev-parse", INTEGRATION]),
        integrated,
        "a red candidate must not move integration"
    );
    assert!(
        checkouts(&f).is_empty(),
        "a red build must leave no checkout"
    );
}

#[test]
fn real_merge_refuses_a_busy_lane_and_stays_runnable() {
    let (_lane, lane) = real_lane();
    let f = cargo_fixture();
    let tip = f.queue("good", "note.txt", "note");
    record_candidate_full_passes(&f, &tip);
    fake_candidate_reviewer(&f, "pass");
    fs::create_dir_all(&lane).unwrap();
    let held = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lane.join("axiom-merge.lock"))
        .unwrap();
    held.try_lock().unwrap();
    let busy = wt::merge_next(&f.store, &f.repo);
    assert!(
        matches!(&busy, Err(e) if e.kind == "lane_busy"),
        "a held validation lane must refuse the merge: {busy:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    drop(held);
    let landed = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(&landed, Ok(Some(row)) if row["state"] == "merged"), "{landed:?}");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), tip);
}

#[test]
fn am110_real_ci_failure_retires_candidate_but_missing_evidence_can_retry() {
    let (_lane, _) = real_lane();
    let f = cargo_fixture();
    let tip = f.queue("good", "note.txt", "CI will reject this tree");
    let tree = git(&f.repo, &["rev-parse", &format!("{tip}^{{tree}}")]);
    let other_tree = git(&f.repo, &["rev-parse", "HEAD^{tree}"]);
    let queue = f.store.join("merge-queue.jsonl");
    let assert_retryable = |diagnostic: &str| {
        let outcome = wt::merge_next(&f.store, &f.repo);
        assert!(matches!(&outcome, Err(error) if error.kind == "integration_gate"
            && error.message.contains(diagnostic)), "{outcome:?}");
        let rows = fs::read_to_string(&queue).unwrap();
        assert!(rows.lines().last().unwrap().contains("\"building\""));
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    };
    assert_retryable("");
    fs::create_dir_all(f.store.join("evidence")).unwrap();
    let observations = f.store.join("evidence/ci.jsonl");
    for (observed, exit, diagnostic) in [(&other_tree, serde_json::json!(1), ""), (&tree, serde_json::Value::Null, "invalid CI exit")] {
        let row = serde_json::json!({"tree": observed, "platform": "windows", "run_id": "fixture-other", "exit": exit});
        fs::write(&observations, format!("{row}\n")).unwrap();
        assert_retryable(diagnostic);
    }
    axiom::orch::validation::record_ci_observation(
        &f.store, &tree, "windows", "fixture-red", 1, "cargo test", "fixture toolchain", true,
    ).unwrap();
    let result = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(&result, Ok(Some(row)) if row["state"] == "red"
        && row["reason"].as_str().is_some_and(|reason| reason.contains("fixture-red"))),
        "exact Windows CI failure must retire the candidate: {result:?}");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    assert!(wt::merge_next(&f.store, &f.repo).unwrap().is_none());
}

#[test]
fn committed_registry_change_is_checked_against_the_trusted_queue_base() {
    let (_lane, _) = real_lane();
    let f = cargo_fixture();
    let registry = "engine/registry/gates.json";
    let candidate = f.queue("registry", registry,
        r#"{"version":1,"includes":["tests/desktop-smoke/release-gates.json"],"entries":[],"ci_suites":[]}"#);
    assert_ne!(git(&f.repo, &["rev-parse", INTEGRATION]), candidate);
    let result = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(&result, Err(error) if error.kind == "registry_conflict"
        && error.message.contains("ci_suites")),
        "the committed candidate cannot delete CI gates from its trusted queue base: {result:?}");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
}

#[test]
fn map_amend_fences_the_registry_to_the_registered_writer_base() {
    let f = cargo_fixture();
    let writer = f.writer("a");
    fs::write(writer.path.join("note.txt"), "candidate note\n").unwrap();
    Fixture::commit(&writer.path, "engine/registry/gates.json",
        r#"{"version":1,"includes":["tests/desktop-smoke/release-gates.json"],"entries":[],"ci_suites":[]}"#);
    let amendment = f.store.join("amendment");
    fs::write(&amendment, "Clarify the candidate check.").unwrap();
    let map = f.store.join("modules.md");
    let before = fs::read(&map).unwrap();
    let output = axiom::orch::run(&f.store, &[
        "map".into(), "amend".into(), "m".into(), "--repo".into(), writer.path.to_string_lossy().into_owned(),
        "--text".into(), amendment.to_string_lossy().into_owned(),
    ], true, false);
    assert!(output.exit_code != 0 && output.stderr.contains("ci_suites"),
        "map amend must refuse a committed registry deletion on its writer: {output:?}");
    assert_eq!(fs::read(&map).unwrap(), before);
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn real_writer_build_accepts_a_good_tree_and_refuses_a_broken_one() {
    let f = cargo_fixture();
    let good = wt::writer_for(&f.store, &f.repo, "a");
    assert!(
        good.is_ok(),
        "a writer on a building tree must pass the real cargo check: {good:?}"
    );
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
    fs::write(f.repo.join("src/lib.rs"), "this is not rust").unwrap();
    git(&f.repo, &["commit", "-am", "break the build"]);
    let broken = git(&f.repo, &["rev-parse", "HEAD"]);
    git(&f.repo, &["update-ref", INTEGRATION, &broken]);
    let refused = wt::writer_for(&f.store, &f.repo, "b");
    assert!(
        matches!(&refused, Err(e) if e.kind == "build_red"),
        "a writer on a broken tree must be refused by the real cargo check: {refused:?}"
    );
}

#[test]
fn missing_module_map_fails_instead_of_skipping_dependency_gating() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    fs::remove_file(f.store.join("modules.md")).unwrap();
    let merged = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(
        matches!(&merged, Err(e) if e.kind == "map_missing"),
        "merging without a module map must fail explicitly: {merged:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    let tip = git(&f.repo, &["rev-parse", "refs/heads/candidate"]);
    let queued = wt::enqueue(&f.store, &f.repo, "m", "candidate", &[tip]);
    assert!(
        matches!(&queued, Err(e) if e.kind == "map_missing"),
        "enqueueing without a module map must fail explicitly: {queued:?}"
    );
}

fn dependant(f: &Fixture) {
    git(&f.repo, &["switch", "-c", "second", &f.initial]);
    let sha = Fixture::commit(&f.repo, "next", "dependant");
    git(&f.repo, &["switch", "main"]);
    f.units(&[&format!("b\tn\tverified\tsecond\t\t{sha}\t")]);
    assert!(
        wt::enqueue(&f.store, &f.repo, "n", "second", &[sha]).is_ok(),
        "verified dependant must enter the queue"
    );
}

#[test]
fn red_side_branch_does_not_block_dependants_of_a_merged_branch() {
    let f = Fixture::new();
    map(&f);
    f.queue("side", "side", "alternative");
    let red = f.step(&reject, &green);
    assert_eq!(red["state"], "red");
    f.queue("main-line", "new", "input");
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    dependant(&f);
    let outcome = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(
        matches!(&outcome, Ok(Some(row)) if row["module"] == "n" && row["state"] == "merged"),
        "a red side branch must not block dependants once the module has merged: {outcome:?}"
    );
}

#[test]
fn red_branch_alone_never_unblocks_dependants() {
    let f = Fixture::new();
    map(&f);
    f.queue("side", "side", "alternative");
    assert_eq!(f.step(&reject, &green)["state"], "red");
    dependant(&f);
    let outcome = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(
        matches!(&outcome, Ok(None)),
        "a module with no merged branch must keep its dependants waiting: {outcome:?}"
    );
}

#[test]
fn withdrawn_branch_stops_gating_and_never_validates() {
    let f = Fixture::new();
    map(&f);
    f.queue("side", "side", "alternative");
    let withdrawn = wt::withdraw(&f.store, &f.repo, "m", "side");
    assert!(
        matches!(&withdrawn, Ok(row) if row["state"] == "withdrawn"),
        "a queued branch must be withdrawable: {withdrawn:?}"
    );
    assert!(
        matches!(
            wt::merge_next_with(&f.store, &f.repo, &pass, &green),
            Ok(None)
        ),
        "a withdrawn candidate must never be validated"
    );
    f.queue("main-line", "new", "input");
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    dependant(&f);
    assert_eq!(
        f.step(&pass, &green)["module"],
        "n",
        "a withdrawn side branch must not gate dependants"
    );
    let merged = wt::withdraw(&f.store, &f.repo, "m", "main-line");
    assert!(
        matches!(&merged, Err(e) if e.kind == "withdraw_merged"),
        "a merged branch cannot be withdrawn: {merged:?}"
    );
}

#[test]
fn enqueue_after_withdraw_queues_the_same_tip_again() {
    let f = Fixture::new();
    let tip = f.queue("side", "side", "alternative");
    assert!(
        wt::withdraw(&f.store, &f.repo, "m", "side").is_ok(),
        "a queued branch must be withdrawable"
    );
    let again = wt::enqueue(&f.store, &f.repo, "m", "side", &[tip]);
    assert!(
        matches!(&again, Ok(row) if row["state"] == "queued"),
        "an explicit re-queue must replace a withdrawn row: {again:?}"
    );
}

#[test]
fn validation_checkout_is_registered_and_gone_after_a_red_build() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    let seen = Mutex::new(None);
    let row = f.step(
        &|path, _| {
            let entry = Ledger::open(&f.home).unwrap().get(path).unwrap();
            *seen.lock().unwrap() = Some((
                path.to_path_buf(),
                entry.is_some_and(|e| {
                    e.state == axiom::storage::EntryState::Present
                        && e.meta["engine_created"] == true
                }),
            ));
            Err(Failure::new("build_red", "fixture"))
        },
        &green,
    );
    assert_eq!(row["state"], "red");
    let (path, registered) = seen.lock().unwrap().take().unwrap();
    assert!(
        registered,
        "the validation checkout must be an engine-created ledger entry"
    );
    assert!(
        checkouts(&f).is_empty() && !path.exists(),
        "a red build must leave no validation checkout"
    );
    let entry = Ledger::open(&f.home).unwrap().get(&path).unwrap();
    assert!(
        entry.is_none_or(|e| e.state != axiom::storage::EntryState::Present),
        "a removed validation checkout must leave the ledger"
    );
}

#[test]
fn stale_validation_checkouts_are_swept_before_the_next_merge() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    let stale = f.store.join("merge-1-0");
    fs::create_dir_all(&stale).unwrap();
    git(
        &f.repo,
        &[
            "worktree",
            "add",
            "--detach",
            "--",
            stale.join("checkout").to_str().unwrap(),
            &f.initial,
        ],
    );
    let merged = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(matches!(&merged, Ok(Some(row)) if row["state"] == "merged"));
    assert!(
        !stale.exists(),
        "a stale validation checkout left by a crash must be swept"
    );
    assert!(
        !git(&f.repo, &["worktree", "list", "--porcelain"]).contains("merge-1-0"),
        "a swept checkout must leave the git worktree list"
    );
}

#[test]
fn prototype_module_never_enqueued() {
    let fixture = Fixture::new();
    git(&fixture.repo, &["switch", "-c", "candidate"]);
    let tip = Fixture::commit(&fixture.repo, "new", "prototype");
    git(&fixture.repo, &["switch", "main"]);
    let brief = fixture.store.join("prototype.brief");
    fs::write(&brief, "GOAL test\nKIND prototype\nSCOPE new\nVERIFY echo ok\nDECISION adopt if proven\n").unwrap();
    fixture.units(&[&format!("a\tm\tverified\tcandidate\t\t{tip}\t{}", brief.display())]);
    let result = wt::enqueue(&fixture.store, &fixture.repo, "m", "candidate", &[tip]);
    assert!(matches!(&result, Err(error) if error.kind == "prototype_not_mergeable"),
        "verified prototype must be refused by queue: {result:?}");
    assert!(!fixture.store.join("merge-queue.jsonl").exists());
}
