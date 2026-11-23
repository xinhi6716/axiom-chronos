use super::*;

pub(in crate::orch) fn supervise_land(store: &Path, repo: &Path) -> Res<()> {
    let mapped = match modules(store) {
        Ok(map) => map,
        Err(error) if error.kind == "map_missing" => return Ok(()),
        Err(error) => return Err(error),
    };
    for unit in read_units(store)?.into_iter().filter(|unit| {
        unit.state == "verified"
            && unit.superseded_by().is_none()
            && oid(&unit.sha)
            && !unit.branch.is_empty()
            && mapped.modules.iter().any(|module| module.id == unit.track)
    }) {
        let result = candidate_ref(repo, &unit.branch)
            .and_then(|reference| require_candidate_tip(repo, &reference, &unit.sha))
            .and_then(|()| {
                enqueue_candidate(
                    store,
                    repo,
                    &unit.track,
                    &unit.branch,
                    std::slice::from_ref(&unit.sha),
                    true,
                )
                .map(|_| ())
            });
        if let Err(error) = result {
            if error.kind != CANDIDATE_MOVED {
                record_blocked(store, &unit.track, &unit.branch, &unit.sha, &error)?;
            }
        }
    }
    if store.join("merge-queue.jsonl").try_exists().map_err(io)? {
        merge_next_observed(store, repo, true)?;
    }
    Ok(())
}

pub(super) fn record_blocked(
    store: &Path,
    module: &str,
    branch: &str,
    tip: &str,
    error: &Failure,
) -> Res<()> {
    let event = crate::orch::events::append_if(
        store,
        "land_blocked",
        Some(module),
        None,
        json!({"branch": branch, "tip": tip, "kind": error.kind, "message": error.message}),
        |events| {
            if events.iter().any(|event| {
                event.kind == "land_blocked"
                    && event.module.as_deref() == Some(module)
                    && event.data["branch"] == branch
                    && event.data["tip"] == tip
                    && event.data["kind"] == error.kind
            }) {
                return Err(Failure::new(
                    "already_recorded",
                    "landing failure already recorded",
                ));
            }
            Ok(())
        },
    );
    match event {
        Ok(_) => Ok(()),
        Err(error) if error.kind == "already_recorded" => Ok(()),
        Err(error) => Err(error),
    }
}
