use super::*;

pub(super) fn append_accept_checks(
    store: &Path,
    repo: &Path,
    spec: &super::super::Module,
    checks: &[(super::super::Unit, Evidence)],
) -> Res<()> {
    let published = with_lock(store, false, || {
        let module = spec.id.as_str();
        let units = read_units(store)?;
        let active = units.iter()
            .filter(|unit| unit.track == module && unit.superseded_by().is_none());
        let latest = active.collect::<Vec<_>>();
        if latest.len() != checks.len()
            || latest.iter().zip(checks).any(|(current, (expected, _))| {
                current.id != expected.id || current.brief != expected.brief
            })
        {
            return Err(Failure::new(
                "conflict",
                format!("module {module} units or briefs changed during ACCEPT"),
            ));
        }
        if !map(store)?.modules.iter().any(|current| {
            current.id == module && current.paths == spec.paths
                && current.accept_command == spec.accept_command && current.contract == spec.contract
        }) {
            return Err(Failure::new("conflict", format!("module {module} changed during ACCEPT")));
        }
        let mut pending = Vec::with_capacity(checks.len());
        for (unit, (_, check)) in latest.into_iter().zip(checks) {
            let rows = evidence(store, &unit.id)?;
            if may_carry(&rows, check) {
                return Ok(false);
            }
            pending.push((unit, rows, check));
        }
        for (unit, mut rows, check) in pending {
            let path = store.join("reports").join(format!("{}.evidence.tsv", unit.id));
            crate::storage::archive::restore(&path).map_err(io)?;
            rows.push(stamp_row(store, check)?);
            write_evidence_rows(&path, &rows)?;
            update_unit_state_from_rows(store, unit, &rows, true)?;
        }
        Ok(true)
    })?;
    if !published {
        for (unit, check) in checks {
            append_check(store, &unit.id, repo, check)?;
        }
    }
    Ok(())
}

fn may_carry(rows: &[Evidence], check: &Evidence) -> bool {
    check.exit_code == 0
        && std::env::var_os(CARRY_ENV).as_deref() != Some(std::ffi::OsStr::new("0"))
        && rows.iter().rposition(|r| r.kind == "review").is_some_and(|index| {
            rows[index].commit != check.commit && review_passes(rows, index)
        })
}

fn changed_paths(repo: &Path, from: &str, to: &str) -> Option<std::collections::BTreeSet<String>> {
    let from = from.strip_prefix("tree:").filter(|s| !s.is_empty())?;
    let to = to.strip_prefix("tree:").filter(|s| !s.is_empty())?;
    let output = base::proc::cmd("git")
        .current_dir(repo)
        .args([
            "diff-tree",
            "-r",
            "--name-only",
            "--no-renames",
            "-z",
            from,
            to,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut paths = std::collections::BTreeSet::new();
    for path in output.stdout.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        paths.insert(std::str::from_utf8(path).ok()?.to_owned());
    }
    Some(paths)
}

/// Append a check and, when its changes are covered by other units, carry the review.
pub fn append_check(
    store: &Path,
    unit: &str,
    repo: &Path,
    check: &Evidence,
) -> Res<Option<Vec<String>>> {
    append_check_with_requirements(store, unit, repo, check, &[])
}

pub(super) fn append_check_with_requirements(
    store: &Path,
    unit: &str,
    repo: &Path,
    check: &Evidence,
    required: &[&str],
) -> Res<Option<Vec<String>>> {
    if !["accept", "verify"].contains(&check.kind.as_str()) {
        return Err(invalid("expected an accept or verify row"));
    }
    let capture = || {
        let units = read_units(store)?;
        let target = units
            .iter()
            .find(|u| u.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
        let rs = evidence(store, unit)?;
        let mut peers = Vec::new();
        if may_carry(&rs, check) {
            for other in units
                .iter()
                .filter(|u| u.id != unit && u.track == target.track)
            {
                peers.push((other.id.clone(), evidence(store, &other.id)?));
            }
        }
        let read = |path: &Path| match std::fs::read(path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e)),
        };
        let fence = (
            target.state.clone(),
            target.track.clone(),
            target.brief.clone(),
            read(Path::new(&target.brief))?,
            read(&store.join("checkpoints").join(format!("{unit}.json")))?,
            read_claims(store)?.into_iter().find(|c| c.unit == unit),
        );
        Ok((fence, rs, peers))
    };
    let snapshot = with_lock(store, false, capture)?;
    let (_, rs, peers) = &snapshot;
    let mut carried = None;
    if check.exit_code == 0
        && std::env::var_os(CARRY_ENV).as_deref() != Some(std::ffi::OsStr::new("0"))
    {
        if let Some(i) = rs.iter().rposition(|r| r.kind == "review") {
            let review = &rs[i];
            if review_passes(&rs, i) && review.commit != check.commit {
                if let Some(mut remaining) =
                    changed_paths(repo, &review.commit, &check.commit).filter(|d| !d.is_empty())
                {
                    let mut ids = carried_by(review).unwrap_or_default();
                    for (other, other_rows) in peers {
                        let Some(latest) = other_rows
                            .iter()
                            .rev()
                            .find(|r| r.commit.starts_with("tree:"))
                        else {
                            continue;
                        };
                        let mut contributed = false;
                        for run in other_rows
                            .iter()
                            .filter(|r| r.kind == "run" && r.exit_code == 0 && r.ts > review.ts)
                        {
                            if let Some(paths) = changed_paths(repo, &run.commit, &latest.commit) {
                                for path in paths {
                                    contributed |= remaining.remove(&path);
                                }
                            }
                        }
                        if contributed && !ids.contains(other) {
                            ids.push(other.clone());
                        }
                        if remaining.is_empty() {
                            break;
                        }
                    }
                    if remaining.is_empty() {
                        let command = review
                            .command
                            .split_once(CARRIED_MARK)
                            .map_or(review.command.as_str(), |(command, _)| command);
                        carried = Some((
                            ids.clone(),
                            row(
                                "review",
                                &format!("{command}{CARRIED_MARK}{}", ids.join(",")),
                                0,
                                check.commit.clone(),
                            ),
                        ));
                    }
                }
            }
        }
    }
    with_lock(store, false, || {
        if capture()? != snapshot {
            return Err(Failure::new(
                "conflict",
                format!("{unit} changed during evidence comparison"),
            ));
        }
        append_evidence_locked(store, unit, check)?;
        for reviewer in required {
            append_evidence_locked(
                store,
                unit,
                &row("require", reviewer, 0, check.commit.clone()),
            )?;
        }
        if let Some((_, review)) = &carried {
            append_evidence_locked(store, unit, review)?;
            review_event(store, unit, review, repo, None)?;
        }
        update_unit_state_locked(store, unit)?;
        Ok(carried.map(|(ids, _)| ids))
    })
}
