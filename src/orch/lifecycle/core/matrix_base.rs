use super::*;
use std::{fs, path::Component};

fn invalid(error: impl std::fmt::Display) -> Failure {
    Failure::new("red_invalid", format!("matrix row base checkout: {error}"))
}

pub(super) fn test_file(repo: &Path, name: &str) -> Res<PathBuf> {
    let path = Path::new(name);
    if !path.components().all(|c| matches!(c, Component::Normal(s) if !s.eq_ignore_ascii_case(".git") ) || c == Component::CurDir) {
        return Err(invalid("test file must be inside the checkout"));
    }
    let root = fs::canonicalize(repo).map_err(invalid)?;
    let mut target = root.clone();
    for component in path.components() {
        target.push(component);
        match fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() || !fs::canonicalize(&target).map_err(invalid)?.starts_with(&root) =>
                return Err(invalid("test file traverses a link outside its owned path")),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(invalid(e)),
            _ => {}
        }
    }
    Ok(target)
}

pub(super) fn with_base<T>(store: &Path, repo: &Path, cp: &Checkpoint, run: impl FnOnce(&Path) -> Res<T>) -> Res<T> {
    let commit = cp.original_commit.as_deref().filter(|id|
        matches!(id.len(), 40 | 64) && id.bytes().all(|c| c.is_ascii_hexdigit())
    ).ok_or_else(|| invalid("attempt has no recorded original Git commit"))?;
    let (home, owner) = crate::orch::store::storage_context(store)?;
    let dir = scratch_dir(store, &[&cp.unit, &cp.attempt_id, "original", &base::unique()]);
    crate::storage::ensure_dir(&home, &dir, crate::storage::Class::Scratch, &owner)?;
    let lease = crate::storage::Ledger::open(&home)?.lease(&dir)?;
    let result = (|| {
        let source = std::path::absolute(repo).map_err(invalid)?;
        let git = |args: &[&std::ffi::OsStr]| -> Res<()> {
            let output = base::proc::checked_cmd("git")?.current_dir(&dir)
                .env("GIT_ALLOW_PROTOCOL", "file").env("GIT_TERMINAL_PROMPT", "0")
                .args(["-c", "core.hooksPath=.git/no-hooks"]).args(args).output().map_err(invalid)?;
            if !output.status.success() {
                return Err(invalid(String::from_utf8_lossy(&output.stderr).trim()));
            }
            Ok(())
        };
        git(&["init".as_ref(), "-q".as_ref(), "--template=".as_ref()])?;
        git(&["fetch".as_ref(), "--quiet".as_ref(), "--no-tags".as_ref(), "--depth=1".as_ref(),
            source.as_os_str(), commit.as_ref()])?;
        git(&["checkout".as_ref(), "--quiet".as_ref(), "--detach".as_ref(), commit.as_ref()])?;
        run(&dir)
    })();
    drop(lease);
    let cleanup = crate::storage::retention::remove_scratch(&home, &dir, &owner, "unit_ended", false);
    if cleanup.outcome != "done" {
        eprintln!("matrix base cleanup: {}", cleanup.outcome);
    }
    result
}
