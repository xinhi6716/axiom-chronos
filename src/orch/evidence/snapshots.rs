use super::{invalid, io};
use crate::base::{self, Res};
use std::{
    collections::{btree_map::Entry, BTreeMap},
    path::{Path, PathBuf},
};

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Paths<'a> {
    dirs: Vec<&'a str>,
    files: Vec<&'a str>,
}

impl<'a> Paths<'a> {
    fn existing(repo: &Path, scope: &'a [String]) -> Res<Self> {
        let mut paths = Self {
            dirs: Vec::new(),
            files: Vec::new(),
        };
        for path in scope {
            match repo.join(path).metadata() {
                Ok(meta) if meta.is_file() && !path.ends_with('/') => paths.files.push(path),
                Ok(_) => paths.dirs.push(path),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) => {}
                Err(error) => return Err(io(error)),
            }
        }
        Ok(paths)
    }
}

fn git_tree(repo: &Path, index: Option<&Path>, args: &[&str]) -> Res<String> {
    let mut command = base::proc::cmd("git");
    command.current_dir(repo).args(args);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output = command.output().map_err(io)?;
    if !output.status.success() {
        return Err(invalid(format!(
            "could not snapshot candidate tree: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|error| invalid(error.to_string()))?
        .trim()
        .into())
}

struct Index(PathBuf);

impl Drop for Index {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn tree(repo: &Path, paths: &Paths<'_>) -> Res<String> {
    let index = Index(std::env::temp_dir().join(format!(
        "orch-index-{}-{}",
        std::process::id(),
        base::unique()
    )));
    let run = |args: &[&str]| git_tree(repo, Some(&index.0), args);
    if !paths.dirs.is_empty() {
        let mut args = vec!["add", "-A", "--"];
        args.extend(&paths.dirs);
        run(&args)?;
    }
    if !paths.files.is_empty() {
        let mut args = vec!["--literal-pathspecs", "add", "-A", "--force", "--"];
        args.extend(&paths.files);
        run(&args)?;
    }
    let hash = run(&["write-tree"])?;
    if hash.is_empty() {
        return Err(invalid("could not snapshot candidate tree: git returned no tree"));
    }
    Ok(format!("tree:{hash}"))
}

fn require_worktree(repo: &Path) -> Res<()> {
    if git_tree(repo, None, &["rev-parse", "--is-inside-work-tree"])? != "true" {
        return Err(invalid("could not snapshot candidate tree outside a Git worktree"));
    }
    Ok(())
}

pub(super) fn required_snapshot(repo: &Path, scope: &[String]) -> Res<String> {
    require_worktree(repo)?;
    tree(repo, &Paths::existing(repo, scope)?)
}

pub(super) fn scoped_snapshots<'a>(
    repo: &Path,
    scopes: impl Iterator<Item = &'a Vec<String>>,
) -> Res<Vec<String>> {
    require_worktree(repo)?;
    let mut trees = BTreeMap::new();
    scopes
        .map(|scope| {
            let paths = Paths::existing(repo, scope)?;
            let snapshot = match trees.entry(paths) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let snapshot = tree(repo, entry.key())?;
                    entry.insert(snapshot)
                }
            };
            Ok(snapshot.clone())
        })
        .collect()
}
