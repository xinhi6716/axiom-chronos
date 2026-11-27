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

#[test]
fn fresh_writer_preparation_keeps_its_git_process_budget() {
    let temp = tempfile::tempdir().unwrap();
    let repo = repository(temp.path());
    let store = temp.path().join("home/orchestrate/demo").join(WISH);
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t\n").unwrap();
    fs::write(store.join("modules.md"), "## m\nPURPOSE fixture\nPATHS Cargo.toml\nDEPENDS none\nCONTRACT fixture\nACCEPT check `echo ok`\n").unwrap();
    git(&repo, &["update-ref", &format!("refs/heads/integration/{WISH}"), "HEAD"]).unwrap();

    git_calls::take();
    let writer = writer_for_with(&store, &repo, "u", &|path, _| {
        assert!(path.join("Cargo.toml").is_file());
        Ok(())
    }).unwrap();
    let processes = git_calls::take();
    let linked = writer.path.join(".git").is_file();
    release_writer(&store, &repo, "u").unwrap();
    assert!(linked);
    assert!(processes <= 19,
        "fresh writer preparation started {processes} Git processes (budget 19)");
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
