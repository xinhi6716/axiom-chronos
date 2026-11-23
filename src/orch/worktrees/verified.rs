use super::*;

pub(in crate::orch) fn verified_writer(
    store: &Path,
    repo: &Path,
    unit: &str,
    check: &super::super::Evidence,
) -> Res<Option<(String, String)>> {
    if check.kind != "verify"
        || check.exit_code != 0
        || ledger::normalize(repo) != writer_path(store, unit)
    {
        return Ok(None);
    }
    let brief = super::super::unit_brief(store, unit)?;
    if super::super::unit_kind(&brief) == Some("prototype") {
        return Ok(None);
    }
    let ctx = Context::new(store, repo)?;
    let branch = ctx.branch(unit);
    let reference = format!("refs/heads/{branch}");
    let failure = || Failure::new("tree_changed", "the engine writer changed during VERIFY");
    if !owned(&ctx, &Ledger::open(&ctx.home)?, repo, unit)? {
        return Err(Failure::new(
            "writer_path_conflict",
            "VERIFY must use the registered engine writer",
        ));
    }

    let dirty = !git(repo, &["status", "--porcelain", "--untracked-files=all"])?.is_empty();
    if dirty && (land_policy(store)?.is_none() || !super::super::needs_accept(store, unit)?) {
        return Ok(None);
    }
    let snapshot = || super::super::evidence::snapshots::required_snapshot(repo, &brief.scope);
    if snapshot()? != check.commit {
        return Err(failure());
    }
    if dirty {
        let tracked = git(
            repo,
            &["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"],
        )?;
        let untracked = git(repo, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        if tracked
            .split_terminator('\0')
            .chain(untracked.split_terminator('\0'))
            .any(|path| !super::super::covers(&brief.scope, path))
        {
            return Err(Failure::new(
                "outside_scope",
                "cannot commit changes outside the verified scope",
            ));
        }
        worktree::checkpoint_verified(repo, unit)?;
    }
    let sha = commit(repo, "HEAD")?;
    clean_checkout(repo, &sha)?;
    require_candidate_tip(repo, &reference, &sha)?;
    if snapshot()? != check.commit {
        return Err(failure());
    }
    Ok(Some((branch, sha)))
}
