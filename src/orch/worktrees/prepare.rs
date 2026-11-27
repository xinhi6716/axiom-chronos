use super::{commit, git, require_direct_ref, worktree_cmd, Failure, Path, Res};
use std::{fs, io::ErrorKind};

pub(super) fn clean_checkout(repo: &Path, expected: &str) -> Res<()> {
    let status = git(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "--untracked-files=all",
        ],
    )?;
    let mut rows = status.lines();
    let head = rows.next().and_then(|row| row.strip_prefix("# branch.oid "));
    if head != Some(expected) || rows.any(|row| !row.starts_with("# ")) {
        return Err(Failure::new(
            "tree_changed",
            "validation changed the candidate checkout",
        ));
    }
    Ok(())
}

pub(super) fn create_writer_checkout(
    repo: &Path,
    path: &Path,
    branch: &str,
    integration: &str,
    owned_branch: bool,
) -> Res<bool> {
    let reference = format!("refs/heads/{branch}");
    let existing = match git(repo, &["branch", "--no-track", "--", branch, integration]) {
        Ok(_) => None,
        Err(error) => {
            let Ok(tip) = commit(repo, &reference) else {
                return Err(error);
            };
            if !owned_branch {
                return Err(Failure::new(
                    "ownership_conflict",
                    "writer branch is not engine-owned",
                ));
            }
            Some(tip)
        }
    };
    let add = || worktree_cmd(repo, &["worktree", "add", "--"], path, &[branch]);
    if let Err(error) = add() {
        let expected = existing.as_deref().unwrap_or(integration);
        if !peer_commondir_error(&error)
            || !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound)
            || require_direct_ref(repo, &reference, "ownership_conflict").is_err()
            || !commit(repo, &reference).is_ok_and(|tip| tip == expected)
        {
            return Err(error);
        }
        add()?;
    }
    Ok(existing.is_none())
}

fn peer_commondir_error(error: &Failure) -> bool {
    error.kind == "git"
        && error.message.replace('\\', "/").lines().any(|line| {
            line.split_once("/commondir:")
                .is_some_and(|(path, _)| path.contains("/worktrees/"))
        })
}
