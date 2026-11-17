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
    assert_ne!(a.path, b.path);
    assert!(!b.path.join("dirty-a").exists() && !a.path.join("dirty-b").exists());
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
    assert!(!f.repo.join("unmerged").exists());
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
        assert_eq!(row["state"], "red");
        assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    }
}

#[test]
fn conflicting_candidate_marked_conflict_ref_unmoved() {
    let f = Fixture::new();
    f.queue("candidate", "base", "candidate");
    let current = Fixture::commit(&f.repo, "base", "parallel change");
    git(&f.repo, &["update-ref", INTEGRATION, &current]);
    let row = f.step(&|_, _| panic!("conflicts never reach build"), &green);
    assert_eq!(row["state"], "conflict");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), current);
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
    assert_eq!(f.step(&pass, &green)["state"], "gated");
    assert_eq!(git(&f.repo, &["rev-parse", INTEGRATION]), f.initial);
    assert!(wt::merge_next_with(&f.store, &f.repo, &pass, &green)
        .unwrap()
        .is_none());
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
    assert!(wt::merge_next_with(&f.store, &f.repo, &pass, &green)
        .unwrap()
        .is_none());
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
    assert!(b.path.join("new").exists());
    assert!(!b.path.join("not-verified").exists());
    wt::release_writer(&f.store, &f.repo, "b").unwrap();
}
