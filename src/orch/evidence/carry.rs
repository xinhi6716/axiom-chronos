use super::super::{store::DiskClaim, Module, Unit};
use super::*;
use std::collections::BTreeMap;

pub(super) struct AcceptCheck {
    pub(super) unit: Unit,
    pub(super) brief: String,
    pub(super) verify: Vec<Evidence>,
    pub(super) row: Evidence,
}

pub(super) fn verify_rows(rows: &[Evidence]) -> impl Iterator<Item = &Evidence> {
    rows.iter().filter(|row| row.kind == "verify")
}

type Histories = BTreeMap<String, Vec<Evidence>>;

#[derive(PartialEq)]
struct CarrySnapshot {
    histories: Histories,
    units: Vec<(String, String, Option<Vec<u8>>)>,
    claims: Vec<DiskClaim>,
}

pub(super) fn append_accept_checks(
    store: &Path,
    repo: &Path,
    spec: &Module,
    checks: &[AcceptCheck],
    output: &str,
    candidate: &snapshots::PublicationFence,
    reused: bool,
) -> Res<bool> {
    let mut reusable = true;
    let snapshot = candidate.with_lock(store, || {
        let units = accept_fence(store, spec, checks)?;
        let histories = accept_histories(store, &units)?;
        for check in checks {
            if verify_rows(&histories[&check.unit.id]).ne(&check.verify) {
                return Err(Failure::new(
                    "conflict",
                    format!("VERIFY history for unit {} changed during ACCEPT", check.unit.id),
                ));
            }
        }
        if reused {
            let previously_accepted_scope = |check: &AcceptCheck| {
                let rows = &histories[&check.unit.id];
                current_accept(rows, &check.row)
                    || latest_accept_stage(rows).is_some_and(|row| {
                        row.kind == "verify" && row.exit_code == 0 && row.commit == check.row.commit
                    }) && rows.iter().any(|row| same_accept(row, &check.row))
            };
            reusable = checks.iter().all(previously_accepted_scope);
            if !reusable || checks.iter().all(|check| current_accept(&histories[&check.unit.id], &check.row)) {
                return Ok(None);
            }
        }
        if checks
            .iter()
            .any(|check| carryable_review(&histories[&check.unit.id], &check.row).is_some())
        {
            return carry_snapshot(store, &units, histories).map(Some);
        }
        publish_accept(
            store,
            repo,
            spec,
            checks,
            output,
            &units,
            histories,
            &BTreeMap::new(),
            candidate,
            reused,
        )?;
        Ok(None)
    })?;
    let Some(snapshot) = snapshot else {
        return Ok(reusable);
    };
    let mut planned_trees = BTreeMap::new();
    let mut reviews = BTreeMap::new();
    for check in checks {
        let unit = check.unit.id.as_str();
        let peers = snapshot.units.iter().filter_map(|(peer, _, _)| {
            let rows = &snapshot.histories[peer];
            (peer != unit).then(|| {
                let latest = planned_trees
                    .get(peer.as_str())
                    .copied()
                    .or_else(|| latest_tree(rows));
                (peer.as_str(), rows.as_slice(), latest)
            })
        });
        if let Some((_, review)) =
            plan_carried_review(repo, &snapshot.histories[unit], &check.row, peers)
        {
            reviews.insert(unit, review);
        }
        planned_trees.insert(unit, check.row.commit.as_str());
    }
    candidate.with_lock(store, || {
        let units = accept_fence(store, spec, checks)?;
        let histories = accept_histories(store, &units)?;
        let current = carry_snapshot(store, &units, histories)?;
        if current != snapshot {
            return Err(Failure::new(
                "conflict",
                format!("module {} changed during ACCEPT review comparison", spec.id),
            ));
        }
        publish_accept(
            store,
            repo,
            spec,
            checks,
            output,
            &units,
            current.histories,
            &reviews,
            candidate,
            reused,
        )
    })?;
    Ok(true)
}

fn same_accept(row: &Evidence, check: &Evidence) -> bool {
    row.kind == "accept" && row.exit_code == 0 && row.commit == check.commit && row.command == check.command
}

fn current_accept(rows: &[Evidence], check: &Evidence) -> bool {
    latest_accept_stage(rows).is_some_and(|row| same_accept(row, check))
}

fn latest_accept_stage(rows: &[Evidence]) -> Option<&Evidence> {
    rows.iter().rfind(|row| matches!(row.kind.as_str(), "verify" | "run" | "accept"))
}

fn accept_fence(store: &Path, spec: &Module, checks: &[AcceptCheck]) -> Res<Vec<Unit>> {
    let module = &spec.id;
    if !map(store)?.modules.iter().any(|current| {
        &current.id == module
            && current.paths == spec.paths
            && current.accept_command == spec.accept_command
            && current.contract == spec.contract
    }) {
        return Err(Failure::new(
            "conflict",
            format!("module {module} changed during ACCEPT"),
        ));
    }
    let units: Vec<_> = read_units(store)?
        .into_iter()
        .filter(|unit| &unit.track == module)
        .collect();
    let active: Vec<_> = units
        .iter()
        .filter(|unit| unit.superseded_by().is_none())
        .collect();
    let conflict = || {
        Failure::new(
            "conflict",
            format!("module {module} units or briefs changed during ACCEPT"),
        )
    };
    if active.len() != checks.len() {
        return Err(conflict());
    }
    for (unit, check) in active.into_iter().zip(checks) {
        if unit.id != check.unit.id
            || unit.brief != check.unit.brief
            || read_optional(Path::new(&unit.brief))?.as_deref() != Some(check.brief.as_bytes())
        {
            return Err(conflict());
        }
    }
    Ok(units)
}

fn read_optional(path: &Path) -> Res<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io(err)),
    }
}

fn accept_histories(store: &Path, units: &[Unit]) -> Res<Histories> {
    units
        .iter()
        .filter(|unit| unit.superseded_by().is_none())
        .map(|unit| Ok((unit.id.clone(), evidence(store, &unit.id)?)))
        .collect()
}

fn carry_snapshot(store: &Path, units: &[Unit], mut histories: Histories) -> Res<CarrySnapshot> {
    let mut states = Vec::with_capacity(units.len());
    for unit in units {
        let checkpoint = if unit.superseded_by().is_some() {
            histories.insert(unit.id.clone(), evidence(store, &unit.id)?);
            None
        } else {
            read_optional(&store.join("checkpoints").join(format!("{}.json", unit.id)))?
        };
        states.push((unit.id.clone(), unit.state.clone(), checkpoint));
    }
    let claims = read_claims(store)?
        .into_iter()
        .filter(|claim| histories.contains_key(&claim.unit))
        .collect();
    Ok(CarrySnapshot {
        histories,
        units: states,
        claims,
    })
}

fn publish_accept(
    store: &Path,
    repo: &Path,
    spec: &Module,
    checks: &[AcceptCheck],
    output: &str,
    units: &[Unit],
    mut histories: Histories,
    reviews: &BTreeMap<&str, Evidence>,
    candidate: &snapshots::PublicationFence,
    reused: bool,
) -> Res<()> {
    let (home, owner) = crate::orch::store::storage_context(store)?;
    let reports = store.join("reports");
    crate::storage::ensure_dir(&home, &reports, crate::storage::Class::Evidence, &owner)?;
    let output_path = super::runner::accept_output_path(store, &spec.id);
    candidate.check()?;
    base::atomic_write(&output_path, output.as_bytes()).map_err(io)?;
    let active = units.iter().filter(|unit| unit.superseded_by().is_none());
    for (unit, check) in active.zip(checks) {
        let path = reports.join(format!("{}.evidence.tsv", unit.id));
        crate::storage::archive::restore(&path).map_err(io)?;
        let rows = histories
            .get_mut(&unit.id)
            .ok_or_else(|| invalid("missing ACCEPT history"))?;
        if reused && current_accept(rows, &check.row) {
            continue;
        }
        rows.push(stamp_row(store, &check.row)?);
        let review = reviews.get(unit.id.as_str());
        if let Some(review) = review {
            rows.push(stamp_row(store, review)?);
        }
        write_evidence_rows(&path, rows)?;
        if let Some(review) = review {
            review_event(store, &unit.id, review, repo, None)?;
        }
        update_unit_state_from_rows(store, unit, rows, true, None)?;
    }
    Ok(())
}

fn carryable_review<'a>(rows: &'a [Evidence], check: &Evidence) -> Option<&'a Evidence> {
    if check.exit_code != 0
        || std::env::var_os(CARRY_ENV).as_deref() == Some(std::ffi::OsStr::new("0"))
    {
        return None;
    }
    let index = rows.iter().rposition(|row| row.kind == "review")?;
    let review = &rows[index];
    (review.commit != check.commit && review_passes(rows, index)).then_some(review)
}

fn latest_tree(rows: &[Evidence]) -> Option<&str> {
    rows.iter()
        .rev()
        .find(|row| row.commit.starts_with("tree:"))
        .map(|row| row.commit.as_str())
}

fn plan_carried_review<'a>(
    repo: &Path,
    rows: &[Evidence],
    check: &Evidence,
    peers: impl Iterator<Item = (&'a str, &'a [Evidence], Option<&'a str>)>,
) -> Option<(Vec<String>, Evidence)> {
    let review = carryable_review(rows, check)?;
    let mut remaining =
        changed_paths(repo, &review.commit, &check.commit).filter(|paths| !paths.is_empty())?;
    let mut ids = carried_by(review).unwrap_or_default();
    for (other, other_rows, latest) in peers {
        let Some(latest) = latest else {
            continue;
        };
        let mut contributed = false;
        for run in other_rows
            .iter()
            .filter(|row| row.kind == "run" && row.exit_code == 0 && row.ts > review.ts)
        {
            if let Some(paths) = changed_paths(repo, &run.commit, latest) {
                for path in paths {
                    contributed |= remaining.remove(&path);
                }
            }
        }
        if contributed && !ids.iter().any(|id| id == other) {
            ids.push(other.to_owned());
        }
        if remaining.is_empty() {
            let command = review
                .command
                .split_once(CARRIED_MARK)
                .map_or(review.command.as_str(), |(command, _)| command);
            let carried = row(
                "review",
                &format!("{command}{CARRIED_MARK}{}", ids.join(",")),
                0,
                check.commit.clone(),
            );
            return Some((ids, carried));
        }
    }
    None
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
    append_check_with_requirements(store, unit, repo, check, &[], || Ok(Vec::new()), || Ok(()))
}

pub(in crate::orch) fn append_check_with_requirements(
    store: &Path,
    unit: &str,
    repo: &Path,
    check: &Evidence,
    required: &[&str],
    produce: impl FnOnce() -> Res<Vec<Evidence>>,
    publish: impl FnOnce() -> Res<()>,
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
        if carryable_review(&rs, check).is_some() {
            for other in units
                .iter()
                .filter(|u| u.id != unit && u.track == target.track)
            {
                peers.push((other.id.clone(), evidence(store, &other.id)?));
            }
        }
        let fence = (
            target.state.clone(),
            target.track.clone(),
            target.brief.clone(),
            read_optional(Path::new(&target.brief))?,
            read_optional(&store.join("checkpoints").join(format!("{unit}.json")))?,
            read_claims(store)?.into_iter().find(|c| c.unit == unit),
        );
        Ok((fence, rs, peers))
    };
    let snapshot = with_lock(store, false, capture)?;
    let writer = crate::orch::worktrees::verified_writer(store, repo, unit, check)?;
    let produced = produce();
    let (_, rs, peers) = &snapshot;
    let carried = plan_carried_review(
        repo,
        rs,
        check,
        peers
            .iter()
            .map(|(id, rows)| (id.as_str(), rows.as_slice(), latest_tree(rows))),
    );
    let carried = with_lock(store, false, || {
        if capture()? != snapshot {
            return Err(Failure::new(
                "conflict",
                format!("{unit} changed during evidence comparison"),
            ));
        }
        publish()?;
        append_evidence_locked(store, unit, check)?;
        if let Ok(rows) = &produced {
            for row in rows {
                append_evidence_locked(store, unit, row)?;
            }
        }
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
        super::update_unit_state_with_writer_locked(store, unit, writer)?;
        Ok(carried.map(|(ids, _)| ids))
    })?;
    produced.map(|_| carried)
}
