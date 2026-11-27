use super::{git, Failure, Path, Res};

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
