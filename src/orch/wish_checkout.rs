use crate::{
    base::{self, goal::{DiskProbe, Goal}, Failure, Res},
    storage::{ledger::normalize, preflight, worktree, Owner, Policy},
};
use std::{fs, path::Path};

fn io_error(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}

pub(crate) fn worktree_root(cwd: &Path) -> Res<Option<&Path>> {
    for dir in cwd.ancestors() {
        match fs::metadata(dir.join(".git")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_error(e)),
            Ok(meta) if meta.is_dir() => return Ok(None),
            Ok(_) => {
                if worktree::common_dir(dir)?.is_none() {
                    return Err(Failure::new("git", format!("cannot resolve {}", dir.display())));
                }
                return Ok(worktree::is_linked_worktree(dir)?.then_some(dir));
            }
        }
    }
    Ok(None)
}

fn git(cwd: &Path, args: &[&str]) -> Res<Vec<u8>> {
    #[cfg(test)]
    worktree::git_calls::record();
    let out = base::proc::cmd("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .map_err(|e| Failure::new("git", e.to_string()))?;
    if !out.status.success() {
        return Err(Failure::new("git", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout)
}

pub(crate) fn ensure_checkout(
    home: &Path, store: &Path, source: Option<&str>, next: &mut Goal, include_main_checkout: bool,
) -> Res<()> {
    let Some(cwd) = source.map(Path::new) else {
        if include_main_checkout {
            return Err(io_error("new_task has no project directory"));
        }
        return Ok(());
    };
    match fs::metadata(cwd) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !cwd.is_absolute() => return Ok(()),
        Err(e) => return Err(io_error(e)),
        Ok(meta) if !meta.is_dir() => {
            return Err(io_error("goal working directory is not a directory"));
        }
        Ok(_) => {}
    }
    let cwd = fs::canonicalize(cwd).map_err(io_error)?;
    let root = if include_main_checkout {
        &cwd
    } else {
        let Some(root) = worktree_root(&cwd)? else { return Ok(()) };
        root
    };
    let source_repo = worktree::common_dir(root)?
        .ok_or_else(|| Failure::new("git", "new_task source is not a Git checkout"))?;
    let checkout = normalize(&store.join("worktree"));
    let checkout_path = checkout
        .to_str()
        .ok_or_else(|| io_error("worktree path is not UTF-8"))?;
    let exists = match fs::symlink_metadata(&checkout) {
        Ok(meta) if meta.is_dir() => true,
        Ok(_) => return Err(io_error("new_task worktree path is occupied")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(io_error(e)),
    };
    if !exists {
        git(root, &["worktree", "add", "--detach", "--", checkout_path, "HEAD"])?;
    }
    if worktree::common_dir(&checkout)?.as_ref() != Some(&source_repo) {
        return Err(Failure::new(
            "git",
            "new_task checkout is not a linked worktree of the original repository",
        ));
    }
    if exists
        && !git(&checkout, &["status", "--porcelain", "--untracked-files=normal"])?.is_empty()
    {
        return Err(Failure::new("git", "new_task checkout has uncommitted changes"));
    }
    let owner = Owner {
        project: next.project.clone().ok_or_else(|| io_error("new_task has no project"))?,
        wish: next.wish_id.clone(),
    };
    worktree::register_engine(home, &checkout, &owner)?
        .ok_or_else(|| Failure::new("git", "new_task checkout is not a linked worktree root"))?;
    next.cwd = Some(checkout_path.into());
    Ok(())
}

pub(crate) fn record_disk_resumed(home: &Path, goal: &Goal, probe: &dyn DiskProbe) -> Res<()> {
    let cwd = goal
        .cwd
        .as_deref()
        .map(Path::new)
        .ok_or_else(|| Failure::new("invalid_argument", "goal has no working directory"))?;
    let policy = Policy::load(home)?;
    let need = preflight::need(
        &policy,
        preflight::Kind::Wish,
        goal.need_bytes,
        Some(cwd),
        None,
    )?;
    let cwd_check = preflight::check(home, probe, &policy, cwd, preflight::Kind::Wish, need)?;
    if !cwd_check.ok {
        return Err(Failure::new(preflight::REASON, cwd_check.line()));
    }
    let check = preflight::check(home, probe, &policy, home, preflight::Kind::Wish, need)?;
    if !check.ok {
        return Err(Failure::new(preflight::REASON, check.line()));
    }
    let store = super::store_for_goal(home, goal)?;
    base::events::append_event(
        &store,
        preflight::EVENT_DISK_RESUMED,
        None,
        None,
        serde_json::json!(check),
    )?;
    Ok(())
}
