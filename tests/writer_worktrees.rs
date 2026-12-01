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
fn failed_candidate_review_cannot_be_rerolled() {
    let (_lane, _) = real_lane();
    let f = cargo_fixture();
    let tip = f.queue("good", "note.txt", "note");
    record_candidate_full_passes(&f, &tip);
    fake_candidate_reviewer(&f, "fail");
    let first = wt::merge_next(&f.store, &f.repo);
    fake_candidate_reviewer(&f, "pass");
    let second = wt::merge_next(&f.store, &f.repo);
    let events = axiom::base::events::read_events(&f.store, 0).unwrap();
    let calls = events.iter().filter(|e| e.data["call"] == "candidate_review").count();
    assert_eq!(calls, 1, "a failed review must not be rerolled: {first:?}, {second:?}");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    assert!(second.unwrap().is_none());

    let row = first.unwrap().unwrap();
    assert_eq!(row["state"], "red");
    assert!(row["reason"].as_str().unwrap().starts_with("candidate_review_failed: "));
    let verdict = &row["candidate_verdict"];
    assert_eq!(verdict["tree"], row["candidate_tree"]);
    assert_eq!(verdict["verdict"], "fail");
    assert_eq!(verdict["findings"][0]["evidence"], "fixture finding");
    assert!(events.iter().any(|e| Some(e.seq) == verdict["receipt_seq"].as_u64()
        && e.data["model"] == verdict["reviewer"]));
    let waits: Vec<_> = events.iter().filter(|e| e.data["site"] == "merge_queue").collect();
    assert_eq!(waits.len(), 2);
    assert_eq!(waits[0].kind, "wait_started");
    assert_eq!(waits[1].kind, "wait_finished");
    assert_eq!(waits[1].data["id"], waits[0].data["id"]);
    assert_eq!(waits[1].data["outcome"], "candidate_review_failed");

    git(&f.repo, &["commit", "--allow-empty", "-m", "same integration tree"]);
    let same_tree_head = git(&f.repo, &["rev-parse", "HEAD"]);
    git(&f.repo, &["update-ref", INTEGRATION, &same_tree_head]);
    let still_rejected = wt::merge_next(&f.store, &f.repo).unwrap().unwrap();
    assert_eq!(still_rejected["candidate_verdict"], *verdict);
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), same_tree_head);

    let changed_head = Fixture::commit(&f.repo, "integration-base.txt", "integration changed");
    git(&f.repo, &["update-ref", INTEGRATION, &changed_head]);
    git(&f.repo, &["switch", "-c", "updated-candidate"]);
    git(&f.repo, &["merge", "--no-ff", "--no-edit", "good"]);
    let changed_tree = git(&f.repo, &["rev-parse", "HEAD^{tree}"]);
    assert_ne!(changed_tree, verdict["tree"].as_str().unwrap());
    proof_fixture::full_passes(&f.store, &f.repo, axiom::base::now_iso);
    git(&f.repo, &["switch", "main"]);
    let landed = wt::merge_next(&f.store, &f.repo).unwrap().unwrap();
    assert_eq!(landed["state"], "merged");
    assert_eq!(landed["candidate_tree"], changed_tree);
    let calls = axiom::base::events::read_events(&f.store, 0).unwrap().into_iter()
        .filter(|e| e.data["call"] == "candidate_review").count();
    assert_eq!(calls, 2, "a changed tree may request a new review once");
}

#[test]
fn an_evidence_run_after_a_merge_check_in_its_pool_lane_builds_its_own_checkout() {
    let (_lane, _) = real_lane();
    let f = cargo_fixture();
    let tip = f.queue("good", "note.txt", "note");
    record_candidate_full_passes(&f, &tip);
    fake_candidate_reviewer(&f, "fail");
    // Another wish's unit of module m, whose preferred pool lane is lane 0, where the merge
    // queue checks its candidates; its VERIFY is the project's type check.
    let other = f.home.join("orchestrate/project/w-2234567890123-abcdef");
    assert_eq!(axiom::orch::run(&other, &["init".into()], true, false).exit_code, 0);
    fs::write(other.join("modules.md"), "## m\nPURPOSE x\nPATHS src/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n")
        .unwrap();
    let brief = other.join("t.brief");
    fs::write(&brief, "GOAL x\nSCOPE src/lib.rs\nVERIFY cargo check --locked --offline\n").unwrap();
    fs::write(
        other.join("units.tsv"),
        format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nt\tm\tpending\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    let verify = || {
        let run = axiom::orch::Evidence {
            kind: "run".into(),
            command: "worker".into(),
            exit_code: 0,
            commit: String::new(),
            ts: "now".into(),
        };
        axiom::orch::append_evidence(&other, "t", &run).unwrap();
        axiom::orch::record_verify(&other, "t", &f.repo).unwrap()
    };
    let first = verify();
    assert_eq!(first.exit_code, 0, "{}", first.output);
    let checked = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(&checked, Ok(Some(row)) if row["candidate_tree"].is_string()), "{checked:?}");
    // The checkout gains a type error in a file older than the merge check's artifacts.
    let lib = f.repo.join("src/lib.rs");
    fs::write(&lib, "pub fn one() -> u8 {\n    \"one\"\n}\n").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    fs::File::options().write(true).open(&lib).unwrap().set_modified(old).unwrap();
    let second = verify();
    assert_ne!(
        second.exit_code,
        0,
        "an evidence run in a pool lane must check its own checkout after the merge queue's check built another checkout there: {}",
        second.output
    );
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
    let retry = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(retry, Ok(None)),
        "a committed registry rejection must stay terminal until the candidate or base changes: {retry:?}");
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
fn enqueue_can_restore_a_previously_superseded_tip() {
    let f = Fixture::new();
    let earlier = f.queue("candidate", "new", "earlier verified tip");
    let newer = Fixture::commit(&f.repo, "other", "newer verified tip");
    let reference = "refs/heads/candidate";
    let enqueue = |tip: &str| {
        f.units(&[&format!("a\tm\tverified\tcandidate\t\t{tip}\t")]);
        let result = wt::enqueue(&f.store, &f.repo, "m", "candidate", &[tip.to_owned()]);
        assert!(matches!(&result, Ok(row) if row["state"] == "queued" && row["tip"] == tip));
    };
    git(&f.repo, &["update-ref", reference, &newer, &earlier]);
    enqueue(&newer);
    git(&f.repo, &["update-ref", reference, &earlier, &newer]);
    enqueue(&earlier);

    assert_queue_continues(
        &f,
        "m",
        "candidate",
        "re-enqueue must make the restored tip the latest candidate",
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), earlier);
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
    f.queue("interrupted", "new", "interrupted");
    let checkout = leave_validation_checkout(&f);
    let stale = checkout.parent().unwrap();
    let name = stale.file_name().unwrap().to_str().unwrap();
    f.queue("candidate", "new", "candidate");
    let merged = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(matches!(&merged, Ok(Some(row)) if row["state"] == "merged"));
    assert!(
        !stale.exists(),
        "a stale validation checkout left by a crash must be swept"
    );
    assert!(
        !git(&f.repo, &["worktree", "list", "--porcelain"]).contains(name),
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

#[test]
fn merge_sweep_preserves_foreign_worktree_and_files() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    let parent = f.store.join("merge-123-456");
    fs::create_dir(&parent).unwrap();
    let foreign = parent.join("checkout");
    git(
        &f.repo,
        &["worktree", "add", "--detach", "--", foreign.to_str().unwrap(), &f.initial],
    );
    fs::write(foreign.join("private"), "belongs to the operator").unwrap();
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    assert_eq!(
        fs::read_to_string(foreign.join("private")).ok().as_deref(),
        Some("belongs to the operator"),
        "merge recovery must never remove a checkout based on its name alone"
    );
}

#[test]
fn candidate_changed_during_validation_cannot_land() {
    let f = Fixture::new();
    map(&f);
    let current = f.queue("main-line", "input", "already landed");
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    let tip = f.queue("candidate", "new", "candidate");
    dependant(&f);
    let newer = Fixture::commit(&f.repo, "other", "new branch tip");
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &|_, _, _| {
        git(&f.repo, &["update-ref", "refs/heads/candidate", &newer, &tip]);
        Ok(())
    });
    assert_eq!(
        git(&f.repo, &["rev-parse", INTEGRATION]),
        current,
        "integration must stay put when the validated branch tip changes"
    );
    assert!(matches!(&result, Err(e) if e.kind == "candidate_moved"), "expected candidate_moved: {result:?}");
    assert_queue_continues(
        &f,
        "n",
        "second",
        "moved candidate must not block its dependant",
    );
    assert_moved_row(&f, &tip);

    let enqueue = || wt::enqueue(&f.store, &f.repo, "m", "candidate", std::slice::from_ref(&newer));
    assert!(matches!(enqueue(), Err(e) if e.kind == "candidate_unverified"));
    f.units(&[&format!("a\tm\tverified\tcandidate\t\t{newer}\t")]);
    assert!(matches!(enqueue(), Ok(row) if row["state"] == "queued" && row["tip"] == newer));
    assert_queue_continues(
        &f,
        "m",
        "candidate",
        "new verified tip must land after re-queue",
    );
    assert_eq!(git(&f.repo, &["merge-base", INTEGRATION, &newer]), newer);
}

#[test]
fn candidate_deleted_during_validation_does_not_stall_queue() {
    let f = Fixture::new();
    map(&f);
    let current = f.queue("main-line", "input", "already landed");
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    let tip = f.queue("candidate", "new", "candidate");
    dependant(&f);
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &|_, _, _| {
        git(&f.repo, &["update-ref", "-d", "refs/heads/candidate", &tip]);
        Ok(())
    });
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), current);
    assert_queue_continues(
        &f,
        "n",
        "second",
        "deleted candidate must not stall the next module",
    );
    assert!(
        matches!(&result, Err(e) if e.kind == "candidate_moved"),
        "deleted branch must return candidate_moved: {result:?}"
    );
    assert_moved_row(&f, &tip);

    git(&f.repo, &["update-ref", "refs/heads/candidate", &tip]);
    f.units(&[&format!("a\tm\tverified\tcandidate\t\t{tip}\t")]);
    let result = wt::enqueue(&f.store, &f.repo, "m", "candidate", std::slice::from_ref(&tip));
    assert!(
        matches!(&result, Ok(row) if row["state"] == "queued"),
        "recreated verified branch must re-queue even at the same tip: {result:?}"
    );
    assert_queue_continues(
        &f,
        "m",
        "candidate",
        "recreated branch must land after re-queue",
    );
}

#[test]
fn candidate_deleted_before_validation_is_retired_without_building() {
    let f = Fixture::new();
    let tip = f.queue("candidate", "new", "candidate");
    f.queue("later", "next", "later candidate");
    git(&f.repo, &["update-ref", "-d", "refs/heads/candidate", &tip]);
    let n = builds();
    let result = wt::merge_next_with(&f.store, &f.repo, &counted(&n), &green);
    assert_eq!(n.load(Ordering::Relaxed), 0, "missing branch must not build");
    assert_queue_continues(
        &f,
        "m",
        "later",
        "missing candidate must be retired before validation",
    );
    assert!(
        matches!(&result, Err(e) if e.kind == "candidate_moved"),
        "missing branch must return candidate_moved: {result:?}"
    );
    assert_moved_row(&f, &tip);
}

#[test]
fn candidate_changed_to_symbolic_ref_cannot_remain_gated() {
    let f = Fixture::new();
    let tip = f.queue("candidate", "new", "candidate");
    f.queue("later", "next", "later candidate");
    git(&f.repo, &["update-ref", "refs/heads/alias-target", &tip]);
    fs::write(f.store.join("merge-policy.json"), r#"{"land":false}"#).unwrap();
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &|_, _, _| {
        git(
            &f.repo,
            &["symbolic-ref", "refs/heads/candidate", "refs/heads/alias-target"],
        );
        Ok(())
    });
    assert!(
        matches!(&result, Err(e) if e.kind == "candidate_moved"),
        "a symbolic replacement must be retired even when its resolved tip matches: {result:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    let row = f.step(&pass, &green);
    assert_eq!(row["branch"], "later");
    assert_eq!(row["state"], "gated");
    assert_moved_row(&f, &tip);
}

fn assert_queue_continues(f: &Fixture, module: &str, branch: &str, message: &str) {
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(
        matches!(&result, Ok(Some(row)) if row["module"] == module && row["branch"] == branch && row["state"] == "merged"),
        "{message}: {result:?}"
    );
}

fn assert_moved_row(f: &Fixture, tip: &str) {
    let history = fs::read_to_string(f.store.join("merge-queue.jsonl")).unwrap();
    let row = history
        .lines()
        .rev()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|row| row["branch"] == "candidate" && row["tip"] == tip)
        .unwrap();
    assert_eq!(row["state"], "red");
    assert!(row["reason"].as_str().unwrap().starts_with("candidate_moved: "));
    assert!(row.get("land_commit").is_none());
    assert!(row.get("wait_id").is_none());
}

#[test]
fn integration_alias_cannot_enter_the_merge_queue() {
    let f = Fixture::new();
    git(&f.repo, &["symbolic-ref", "refs/heads/alias", INTEGRATION]);
    f.units(&[&format!("a\tm\tverified\talias\t\t{}\t", f.initial)]);
    let result = wt::enqueue(&f.store, &f.repo, "m", "alias", &[f.initial.clone()]);
    assert!(
        matches!(&result, Err(e) if e.kind == "integration_ref"),
        "a symbolic alias must not enter the queue as an independent writer branch: {result:?}"
    );
    assert!(!f.store.join("merge-queue.jsonl").exists());
}

#[test]
fn stalled_merge_candidate_alerts_from_the_real_queue() {
    use axiom::{base::events, orch::watch};

    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    let row = f.step(&|_, _| {
        let concurrent = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
        assert!(matches!(&concurrent, Err(e) if e.kind == "merge_busy"));
        let start = events::read_events(&f.store, 0).unwrap().into_iter().find(|e| {
            e.kind == "wait_started" && e.data["site"] == "merge_queue"
        });
        assert!(start.is_some(), "queue validation must register its wait with watch");
        let start = start.unwrap();
        let at = u64::try_from(start.ts_ms).unwrap().checked_add(90_000).unwrap();
        let actions = watch::tick_at(&f.store, at, |_| Some(true)).unwrap();
        assert!(actions.iter().any(|a| {
            a["what"] == "merge_queue" && a["action"] == "alert" && a["id"] == start.data["id"]
        }), "watch must alert on the actual stalled candidate: {actions:?}");
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
        Ok(())
    }, &green);
    assert_eq!(row["state"], "merged");
    let journal = events::read_events(&f.store, 0).unwrap();
    let start = journal.iter().find(|e| e.kind == "wait_started").unwrap();
    assert!(journal.iter().any(|e| {
        e.kind == "wait_finished" && e.data["id"] == start.data["id"]
    }), "successful landing must close the same wait");

    f.queue("restart", "next", "interrupted candidate");
    let interrupted = std::panic::catch_unwind(|| {
        wt::merge_next_with(
            &f.store,
            &f.repo,
            &|_, _| panic!("fixture interrupts validation after the wait is durable"),
            &green,
        )
    });
    assert!(interrupted.is_err(), "fixture must reach validation before interrupting");
    let journal = events::read_events(&f.store, 0).unwrap();
    let interrupted = journal.iter().rfind(|e| e.kind == "wait_started").unwrap();
    let finish_count = |journal: &[events::Event]| {
        journal.iter().filter(|e| {
            e.kind == "wait_finished" && e.data["id"] == interrupted.data["id"]
        }).count()
    };
    assert_ne!(interrupted.data["id"], start.data["id"]);
    assert_eq!(finish_count(&journal), 0);
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    assert_eq!(
        finish_count(&events::read_events(&f.store, 0).unwrap()),
        1,
        "restart must close the interrupted attempt's wait exactly once"
    );
    assert!(wt::merge_next_with(&f.store, &f.repo, &pass, &green).unwrap().is_none());
}

fn leave_validation_checkout(f: &Fixture) -> PathBuf {
    let kept = Mutex::new(None);
    f.step(
        &|path, _| {
            let lease = Ledger::open(&f.home).unwrap().lease(path).unwrap();
            *kept.lock().unwrap() = Some((path.to_path_buf(), lease));
            reject(path, "")
        },
        &green,
    );
    let (path, lease) = kept.into_inner().unwrap().unwrap();
    drop(lease);
    assert!(
        path.exists(),
        "fixture must leave a registered validation checkout"
    );
    path
}

#[test]
fn am110_preserves_a_replacement_checkout_from_the_same_repo() {
    let f = Fixture::new();
    f.queue("interrupted", "new", "interrupted");
    let path = leave_validation_checkout(&f);
    let path_arg = path.to_str().unwrap();
    git(
        &f.repo,
        &["worktree", "remove", "--force", "--force", "--", path_arg],
    );
    git(
        &f.repo,
        &["worktree", "add", "--detach", "--", path_arg, &f.initial],
    );
    fs::write(path.join("private"), "operator data").unwrap();
    f.queue("next", "next", "next candidate");
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert_eq!(
        fs::read_to_string(path.join("private")).ok().as_deref(),
        Some("operator data"),
        "a replacement checkout from the same repository must retain its files"
    );
    assert!(matches!(result, Ok(Some(row)) if row["state"] == "merged"));
    let entry = Ledger::open(&f.home).unwrap().get(&path).unwrap().unwrap();
    assert_eq!(entry.meta["engine_created"], false);
}

#[test]
fn am110_recovers_committed_landing_before_all_queue_entries() {
    for entry in ["withdraw", "enqueue", "merge"] {
        let f = Fixture::new();
        map(&f);
        let tip = f.queue("landed", "new", "landed");
        assert_eq!(f.step(&pass, &green)["state"], "merged");
        let queue = f.store.join("merge-queue.jsonl");
        let saved = fs::read_to_string(&queue).unwrap();
        let (prefix, final_row) = saved.trim_end().rsplit_once('\n').unwrap();
        assert!(final_row.contains("\"state\":\"merged\""));
        fs::write(&queue, format!("{prefix}\n")).unwrap();
        git(&f.repo, &["switch", "--detach", &tip]);
        let later = Fixture::commit(&f.repo, "later", "later integration commit");
        git(&f.repo, &["switch", "main"]);
        git(&f.repo, &["update-ref", INTEGRATION, &later, &tip]);
        match entry {
            "withdraw" => {
                let result = wt::withdraw(&f.store, &f.repo, "m", "landed");
                assert!(
                    matches!(result, Err(e) if e.kind == "withdraw_merged"),
                    "withdraw must recover a landing already committed to integration"
                );
            }
            "enqueue" => {
                let result = wt::enqueue(&f.store, &f.repo, "m", "landed", &[tip]).unwrap();
                assert_eq!(
                    result["state"], "merged",
                    "enqueue must return the reconciled landing"
                );
            }
            _ => {
                let result = f.step(
                    &|_, _| Err(Failure::new("unexpected_build", "fixture")),
                    &green,
                );
                assert_eq!(
                    result["state"], "merged",
                    "merge must reconcile without rebuilding"
                );
            }
        }
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), later);
        dependant(&f);
        assert_eq!(f.step(&pass, &green)["module"], "n");
    }
}

#[test]
fn am110_recovers_torn_tail_but_rejects_corrupt_complete_rows() {
    use std::io::Write;

    let f = Fixture::new();
    let tip = f.queue("candidate", "new", "candidate");
    let journal = f.store.join("merge-queue.jsonl");
    let prefix = fs::read(&journal).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&journal)
        .unwrap()
        .write_all(b"{\"module\":\"\xe4\xb8")
        .unwrap();
    let recovered = wt::enqueue(&f.store, &f.repo, "m", "candidate", &[tip.clone()]);
    assert!(
        matches!(recovered, Ok(row) if row["state"] == "queued"),
        "replay must discard only the torn trailing record"
    );
    assert_eq!(fs::read(&journal).unwrap(), prefix);
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    let mut corrupt = prefix.clone();
    corrupt.extend_from_slice(b"{\"v\":\n");
    corrupt.extend_from_slice(&prefix);
    fs::write(&journal, &corrupt).unwrap();
    let result = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(matches!(result, Err(e) if e.kind == "queue_invalid"));
    assert_eq!(
        fs::read(&journal).unwrap(),
        corrupt,
        "terminated corrupt records must be retained"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), tip);
}

#[test]
fn am110_real_ci_red_retires_only_that_candidate() {
    let (_lane, _) = real_lane();
    let f = cargo_fixture();
    let bad = f.queue("good", "note.txt", "CI will reject this tree");
    let initial = wt::merge_next(&f.store, &f.repo);
    assert!(matches!(initial, Err(e) if e.kind == "integration_gate"));
    let queue = f.store.join("merge-queue.jsonl");
    assert!(fs::read_to_string(&queue)
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .contains("\"building\""));
    record_candidate_full_passes(&f, &bad);
    let tree = git(&f.repo, &["rev-parse", &format!("{bad}^{{tree}}")]);
    axiom::orch::validation::record_ci_observation(
        &f.store,
        &tree,
        "windows",
        "fixture-red",
        1,
        "cargo test",
        "fixture toolchain",
        true,
    )
    .unwrap();
    let result = wt::merge_next(&f.store, &f.repo);
    assert!(
        matches!(&result, Ok(Some(row)) if row["state"] == "red"
            && row["reason"].as_str().is_some_and(|reason| reason.contains("fixture-red"))),
        "the real gate's explicit CI rejection must be terminal: {result:?}"
    );
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    let good = f.queue("next", "note.txt", "next candidate");
    assert_eq!(f.step(&pass, &green)["land_commit"], good);
}

#[test]
fn am110_deleted_conflict_no_longer_blocks_dependant() {
    let f = Fixture::new();
    map(&f);
    f.queue("landed", "base", "landed change");
    assert_eq!(f.step(&pass, &green)["state"], "merged");
    f.queue("alternative", "base", "conflicting change");
    assert_eq!(f.step(&pass, &green)["state"], "conflict");
    dependant(&f);
    let blocked = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(matches!(blocked, Ok(None)));
    git(&f.repo, &["branch", "-D", "alternative"]);
    let outcome = wt::merge_next_with(&f.store, &f.repo, &pass, &green);
    assert!(
        matches!(&outcome, Ok(Some(row)) if row["module"] == "n" && row["state"] == "merged"),
        "deleting a held conflict must unblock the dependant: {outcome:?}"
    );
}

#[test]
fn am110_third_conflict_holds_and_notifies_once() {
    use axiom::base::events::read_events;

    let f = Fixture::new();
    let tip = f.queue("conflict", "base", "candidate change");
    let requests = || {
        read_events(&f.store, 0)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "person_request" && event.data["tip"] == tip)
            .count()
    };
    for attempt in 1..=3 {
        let head = Fixture::commit(&f.repo, "base", &format!("integration {attempt}"));
        git(&f.repo, &["update-ref", INTEGRATION, &head]);
        let row = f.step(&pass, &green);
        assert_eq!(row["state"], "conflict");
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), head);
        if attempt < 3 {
            assert_eq!(requests(), 0);
        }
    }
    assert_eq!(
        requests(),
        1,
        "the third conflict must durably notify the operator"
    );
    let head = Fixture::commit(&f.repo, "base", "fourth integration head");
    git(&f.repo, &["update-ref", INTEGRATION, &head]);
    assert!(wt::merge_next_with(&f.store, &f.repo, &pass, &green)
        .unwrap()
        .is_none());
    assert_eq!(
        requests(),
        1,
        "restarting a held candidate must not duplicate its warning"
    );
}

#[test]
fn am110_validation_checkout_is_leased_through_gate_and_then_released() {
    let f = Fixture::new();
    f.queue("candidate", "new", "candidate");
    let ledger = Ledger::open(&f.home).unwrap();
    let checkout = Mutex::new(None);
    let row = f.step(
        &|path, _| {
            assert!(
                ledger.in_use(path).unwrap(),
                "storage must see the validation build lease"
            );
            *checkout.lock().unwrap() = Some(path.to_path_buf());
            Ok(())
        },
        &|_, path, _| {
            assert!(
                ledger.in_use(path).unwrap(),
                "storage must see the validation gate lease"
            );
            Err(Failure::new("gate_red", "fixture"))
        },
    );
    assert_eq!(row["state"], "red");
    let path = checkout.into_inner().unwrap().unwrap();
    assert!(
        !ledger.in_use(&path).unwrap() && !path.exists(),
        "cleanup must release the validation lease and remove the checkout"
    );
}

#[test]
fn am110_writer_release_and_reopen_preserve_a_recreated_checkout() {
    let f = Fixture::new();
    let writer = f.writer("a");
    let path = writer.path.to_str().unwrap();
    git(&f.repo, &["worktree", "remove", "--", path]);
    git(&f.repo, &["worktree", "add", "--", path, &writer.branch]);
    wt::release_writer(&f.store, &f.repo, "a").unwrap();
    assert!(
        writer.path.exists(),
        "writer release must preserve a clean replacement at the managed path"
    );
    let result = wt::writer_for_with(&f.store, &f.repo, "a", &pass);
    assert!(
        matches!(result, Err(e) if e.kind == "ownership_conflict"),
        "writer allocation must refuse a replacement with the old path and branch"
    );
}

#[test]
fn am110_storage_remove_refuses_a_replacement_validation_checkout() {
    replaced_validation_checkout_is_preserved(false);
}

#[test]
fn am121_legacy_validation_registration_cannot_authorize_removal() {
    replaced_validation_checkout_is_preserved(true);
}

fn replaced_validation_checkout_is_preserved(legacy: bool) {
    let f = Fixture::new();
    f.queue("interrupted", "new", "interrupted");
    let path = leave_validation_checkout(&f);
    if legacy {
        Ledger::open(&f.home)
            .unwrap()
            .set_meta(&path, serde_json::json!({"validation_checkout_id": null}))
            .unwrap();
    }
    let path_arg = path.to_str().unwrap();
    git(
        &f.repo,
        &["worktree", "remove", "--force", "--force", "--", path_arg],
    );
    let replacement = Fixture::commit(&f.repo, "earlier", "replacement commit");
    let advanced = Fixture::commit(&f.repo, "later", "later integration");
    git(&f.repo, &["update-ref", INTEGRATION, &advanced]);
    git(
        &f.repo,
        &["worktree", "add", "--detach", "--", path_arg, &replacement],
    );
    assert!(
        worktree::scan(&f.home, 0)
            .unwrap()
            .iter()
            .any(|entry| { entry.path == path && entry.state == worktree::State::Merged }),
        "fixture must make the replacement eligible for confirmed cleanup"
    );
    let result = worktree::remove(&f.home, &path, true, 0);
    assert!(
        matches!(&result, Err(e) if e.kind == "not_engine_worktree") && path.exists(),
        "confirmed storage removal must preserve a replacement even before the queue sweeps: {result:?}"
    );
}

fn am121_interrupted_landing(f: &Fixture) -> serde_json::Value {
    f.queue("candidate", "new", "candidate");
    let integration = Fixture::commit(&f.repo, "advanced", "advanced integration");
    git(&f.repo, &["update-ref", INTEGRATION, &integration]);
    let lock = f.repo.join(".git").join(format!("{INTEGRATION}.lock"));
    let result = wt::merge_next_with(
        &f.store,
        &f.repo,
        &|_, _| {
            fs::write(&lock, "").unwrap();
            Ok(())
        },
        &green,
    );
    fs::remove_file(lock).unwrap();
    assert!(matches!(result, Err(e) if e.kind == "git"));
    let history = fs::read_to_string(f.store.join("merge-queue.jsonl")).unwrap();
    let row: serde_json::Value = serde_json::from_str(history.lines().last().unwrap()).unwrap();
    assert_eq!(row["state"], "gated");
    assert_eq!(row["pre_ref"], integration);
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), integration);
    row
}

fn prune_fixture_commits(repo: &Path) {
    git(repo, &["reflog", "expire", "--expire=now", "--all"]);
    git(repo, &["prune", "--expire=now"]);
}

#[test]
fn am121_gated_merge_commit_survives_checkout_cleanup_and_pruning() {
    let f = Fixture::new();
    let row = am121_interrupted_landing(&f);
    let head = row["land_commit"].as_str().unwrap();
    prune_fixture_commits(&f.repo);
    assert!(
        git(&f.repo, &["rev-list", "--all"])
            .lines()
            .any(|oid| oid == head),
        "an interrupted landing must keep its gated merge commit reachable after pruning"
    );
    let tip = row["tip"].as_str().unwrap().to_owned();
    let queued = wt::enqueue(&f.store, &f.repo, "m", "candidate", &[tip]).unwrap();
    assert_eq!(
        queued["state"], "gated",
        "enqueue must preserve an intact gate"
    );
    assert!(
        git(&f.repo, &["rev-list", "--all"])
            .lines()
            .any(|oid| oid == head),
        "re-enqueueing an intact landing must retain its temporary ref"
    );
    let outcome = f.step(&pass, &green);
    assert_eq!(outcome["state"], "merged");
    assert!(
        git(&f.repo, &["for-each-ref", "refs/axiom/worktree-landing"]).is_empty(),
        "a completed landing must release its temporary Git ref"
    );
}

#[test]
fn am121_requeues_legacy_gated_commit_pruned_by_git() {
    for entry in ["enqueue", "withdraw", "merge"] {
        let f = Fixture::new();
        let row = am121_interrupted_landing(&f);
        let head = row["land_commit"].as_str().unwrap();
        let refs = git(
            &f.repo,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/axiom/worktree-landing",
            ],
        );
        for reference in refs.lines() {
            git(&f.repo, &["update-ref", "-d", reference]);
        }
        prune_fixture_commits(&f.repo);
        assert!(
            !f.repo
                .join(".git/objects")
                .join(&head[..2])
                .join(&head[2..])
                .exists(),
            "legacy fixture must lose the unreferenced merge commit"
        );
        let tip = row["tip"].as_str().unwrap().to_owned();
        let result = match entry {
            "enqueue" => wt::enqueue(&f.store, &f.repo, "m", "candidate", &[tip]),
            "withdraw" => wt::withdraw(&f.store, &f.repo, "m", "candidate"),
            _ => wt::merge_next_with(&f.store, &f.repo, &pass, &green)
                .and_then(|row| row.ok_or_else(|| Failure::new("empty_queue", "fixture"))),
        };
        let expected = match entry {
            "enqueue" => "queued",
            "withdraw" => "withdrawn",
            _ => "merged",
        };
        assert!(
            matches!(&result, Ok(row) if row["state"] == expected),
            "{entry} must recover a pruned legacy landing as pending: {result:?}"
        );
    }
}

fn am121_legacy_paused_writer(f: &Fixture, committed: bool) -> wt::Writer {
    claim(f, "attempt-1");
    let writer = f.writer("a");
    let head = if committed {
        Some(Fixture::commit(&writer.path, "resume-me", "saved work"))
    } else {
        fs::write(writer.path.join("resume-me"), "saved WIP").unwrap();
        None
    };
    wt::settle_writer(&f.store, &f.repo, "a", "attempt-1", wt::Disposition::Paused).unwrap();
    if let Some(head) = head {
        assert_eq!(git(&writer.path, &["rev-parse", "HEAD"]), head, "pause keeps already committed work");
    }
    let admin = git(&writer.path, &["rev-parse", "--absolute-git-dir"]);
    fs::remove_file(Path::new(&admin).join("axiom-writer")).unwrap();
    Ledger::open(&f.home)
        .unwrap()
        .set_meta(&writer.path, serde_json::json!({"writer_delivered": null}))
        .unwrap();
    writer
}

#[test]
fn am121_legacy_paused_writer_resumes_its_checkpoint() {
    let f = Fixture::new();
    let old = am121_legacy_paused_writer(&f, false);
    claim(&f, "attempt-2");
    let resumed = wt::writer_for_with(&f.store, &f.repo, "a", &pass);
    assert!(
        matches!(&resumed, Ok(writer) if writer.path == old.path && writer.base == old.base),
        "a legacy paused writer must reopen on its saved base: {resumed:?}"
    );
    assert_eq!(git(&old.path, &["show", "HEAD:resume-me"]), "saved WIP");
    fs::write(old.path.join("new-wip"), "more work").unwrap();
    wt::settle_writer(&f.store, &f.repo, "a", "attempt-2", wt::Disposition::Paused).unwrap();
}

#[test]
fn am121_legacy_paused_writer_resumes_already_committed_work() {
    let f = Fixture::new();
    let old = am121_legacy_paused_writer(&f, true);
    let head = git(&old.path, &["rev-parse", "HEAD"]);
    claim(&f, "attempt-2");
    let resumed = wt::writer_for_with(&f.store, &f.repo, "a", &pass);
    assert!(
        matches!(&resumed, Ok(writer) if writer.path == old.path && writer.base == old.base),
        "a legacy paused writer that committed its work must reopen on its saved base: {resumed:?}"
    );
    assert_eq!(git(&old.path, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&old.path, &["show", "HEAD:resume-me"]), "saved work");
    wt::settle_writer(&f.store, &f.repo, "a", "attempt-2", wt::Disposition::Paused).unwrap();
}

#[test]
fn am121_legacy_paused_writer_refuses_replacement_at_the_same_checkpoint() {
    for (committed, contents) in [(false, "saved WIP"), (true, "saved work")] {
        let f = Fixture::new();
        let old = am121_legacy_paused_writer(&f, committed);
        let path = old.path.to_str().unwrap();
        git(&f.repo, &["worktree", "remove", "--", path]);
        git(&f.repo, &["worktree", "add", "--", path, &old.branch]);
        let result = wt::writer_for_with(&f.store, &f.repo, "a", &pass);
        assert!(
            matches!(result, Err(e) if e.kind == "ownership_conflict"),
            "a replacement with the same branch and checkpoint must not inherit legacy ownership"
        );
        let admin = git(&old.path, &["rev-parse", "--absolute-git-dir"]);
        assert!(!Path::new(&admin).join("axiom-writer").exists());
        assert_eq!(git(&old.path, &["show", "HEAD:resume-me"]), contents);
    }
}

#[test]
fn am121_undelivered_writer_refreshes_integration_and_verified_input() {
    let f = Fixture::new();
    map(&f);
    let input_branch = format!("w/{WISH}/a");
    git(&f.repo, &["switch", "-c", &input_branch]);
    let input = Fixture::commit(&f.repo, "new", "obsolete input");
    let units = |sha: &str| {
        f.units(&[
            &format!("a\tm\tverified\t{input_branch}\t\t{sha}\t"),
            "b\tn\tpending\t\t\t\t",
        ]);
    };
    units(&input);
    git(&f.repo, &["switch", "main"]);
    let failed = wt::writer_for_with(&f.store, &f.repo, "b", &reject);
    assert!(matches!(failed, Err(e) if e.kind == "build_red"));
    let current = Fixture::commit(&f.repo, "integration-fix", "fixed integration");
    git(&f.repo, &["update-ref", INTEGRATION, &current]);
    git(&f.repo, &["switch", &input_branch]);
    git(&f.repo, &["reset", "--hard", &f.initial]);
    let rewritten = Fixture::commit(&f.repo, "replacement-input", "verified replacement");
    git(&f.repo, &["switch", "main"]);
    units(&rewritten);
    let retried = wt::writer_for_with(&f.store, &f.repo, "b", &|path, _| {
        if path.join("integration-fix").is_file()
            && path.join("replacement-input").is_file()
            && !path.join("new").exists()
        {
            Ok(())
        } else {
            Err(Failure::new("build_red", "retry saw an obsolete base"))
        }
    });
    assert!(
        retried.is_ok(),
        "an undelivered writer must build from current integration and only current verified inputs: {retried:?}"
    );
    wt::release_writer(&f.store, &f.repo, "b").unwrap();
}
