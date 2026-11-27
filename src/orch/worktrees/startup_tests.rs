use super::*;
use crate::storage::worktree::git_calls;

const WISH: &str = "w-1234567890123-abcdef";

fn repository(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("Cargo.toml"), "[package]\nname = 'fixture'\nversion = '0.1.0'\n").unwrap();
    git(&repo, &["init", "-qb", "main"]).unwrap();
    git(&repo, &["add", "--", "Cargo.toml"]).unwrap();
    git(&repo, &[
        "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "commit", "-qm", "fixture",
    ]).unwrap();
    repo
}

fn writer_fixture(root: &Path) -> (PathBuf, PathBuf) {
    let repo = repository(root);
    let store = root.join("home/orchestrate/demo").join(WISH);
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t\n").unwrap();
    fs::write(store.join("modules.md"), "## m\nPURPOSE fixture\nPATHS Cargo.toml\nDEPENDS none\nCONTRACT fixture\nACCEPT check `echo ok`\n").unwrap();
    git(&repo, &["update-ref", &format!("refs/heads/integration/{WISH}"), "HEAD"]).unwrap();
    (store, repo)
}

fn fake_build(path: &Path, _: &str) -> Res<()> {
    assert!(path.join("Cargo.toml").is_file());
    Ok(())
}

#[test]
fn fresh_writer_preparation_keeps_its_git_process_budget() {
    let temp = tempfile::tempdir().unwrap();
    let (store, repo) = writer_fixture(temp.path());
    git_calls::take();
    let writer = writer_for_with(&store, &repo, "u", &fake_build).unwrap();
    let processes = git_calls::take();
    let linked = writer.path.join(".git").is_file();
    release_writer(&store, &repo, "u").unwrap();
    assert!(linked);
    assert!(processes <= 15,
        "fresh writer preparation started {processes} Git processes (budget 15)");
}

#[test]
fn a_writer_retries_the_peer_commondir_race_on_its_new_branch() {
    let temp = tempfile::tempdir().unwrap();
    let (store, repo) = writer_fixture(temp.path());
    git_calls::fail_next_worktree_add();
    let result = writer_for_with(&store, &repo, "u", &fake_build);
    assert!(result.is_ok(), "a peer commondir race must not strand a newly created writer: {result:?}");
    let writer = result.unwrap();
    assert_eq!(git(&writer.path, &["symbolic-ref", "HEAD"]).unwrap(), format!("refs/heads/w/{WISH}/u"));
    release_writer(&store, &repo, "u").unwrap();
}

#[test]
fn hosted_wish_checkout_keeps_its_git_process_budget() {
    let temp = tempfile::tempdir().unwrap();
    let repo = repository(temp.path());
    let home = temp.path().join("home");
    let store = home.join("orchestrate/demo").join(WISH);
    fs::create_dir_all(&store).unwrap();
    let mut next = serde_json::from_value(json!({
        "wish": "replacement", "wish_id": WISH, "status": "active", "project": "demo"
    })).unwrap();

    git_calls::take();
    crate::orch::wish_checkout::ensure_checkout(&home, &store, repo.to_str(), &mut next, true).unwrap();
    let processes = git_calls::take();
    let checkout = Path::new(next.cwd.as_deref().unwrap());
    assert!(checkout.join("Cargo.toml").is_file() && checkout.join(".git").is_file());
    assert!(processes <= 6,
        "hosted wish checkout started {processes} Git processes (budget 6)");
}
