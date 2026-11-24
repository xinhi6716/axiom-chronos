use super::*;
use crate::{base::events, orch::forensics};

pub(super) fn record_after(store: &Path, history: &[Row], row: &Row) -> Res<Value> {
    let result = record(store, row)?;
    sync_conflict_notice(store, history, row)?;
    Ok(result)
}

pub(super) fn wait_event(store: &Path, row: &Row, id: &str, kind: &str) -> Res<()> {
    let pid = std::process::id();
    let mut data = json!({
        "site": "merge_queue", "id": id, "attempt": id, "branch": row.branch,
        "tip": row.tip, "pid": pid, "pid_start": forensics::process_start_token(pid),
    });
    if kind == "wait_finished" && red_kind(row) == Some(CANDIDATE_REVIEW_FAILED) {
        data["outcome"] = json!(CANDIDATE_REVIEW_FAILED);
        data["tree"] = json!(row.candidate_tree);
    }
    events::append_event(
        store,
        kind,
        Some(&row.module),
        None,
        data,
    )?;
    Ok(())
}

fn recover_wait(store: &Path, history: &[Row]) -> Res<()> {
    let Some(row) = history.last().filter(|row| row.retry.is_none()) else {
        return Ok(());
    };
    let Some(id) = row.wait_id.as_deref() else {
        return Ok(());
    };
    let latest = events::read_events(store, 0)?
        .into_iter()
        .rev()
        .find(|event| {
            matches!(event.kind.as_str(), "wait_started" | "wait_finished")
                && event.data["id"] == id
                && event.data["attempt"] == id
        });
    if latest.is_some_and(|event| event.kind == "wait_started") {
        wait_event(store, row, id, "wait_finished")?;
    }
    Ok(())
}

fn held_conflict(row: &Row) -> bool {
    row.state == State::Conflict
        && row
            .reason
            .as_deref()
            .is_some_and(|r| r.starts_with(CONFLICT_HOLD))
}

fn sync_conflict_notice(store: &Path, history: &[Row], row: &Row) -> Res<()> {
    let previous = history
        .iter()
        .rev()
        .find(|r| r.module == row.module && r.branch == row.branch);
    let (held, kind) = if held_conflict(row) {
        (row, "person_request")
    } else if let Some(previous) = previous.filter(|r| held_conflict(r)) {
        (previous, "person_request_resolved")
    } else {
        return Ok(());
    };
    let id = format!(
        "merge-conflict/{}/{}/{}",
        held.module, held.branch, held.tip
    );
    let last = events::read_events(store, 0)?
        .into_iter()
        .rev()
        .find(|event| {
            matches!(
                event.kind.as_str(),
                "person_request" | "person_request_resolved"
            ) && event.data["id"] == id
        });
    if last.as_ref().map(|e| e.kind.as_str()) != Some(kind)
        && (kind == "person_request" || last.is_some())
    {
        events::append_event(
            store,
            kind,
            Some(&held.module),
            None,
            json!({
                "id": id, "tip": held.tip, "branch": held.branch,
                "what_changes": "Candidate held after three merge conflicts. Resolve locally and re-verify.",
                "evidence": "merge-queue.jsonl",
            }),
        )?;
    }
    Ok(())
}

pub(super) fn landing_ref(ctx: &Context) -> String {
    format!("refs/axiom/worktree-landing/{}", ctx.wish)
}

pub(super) fn reconcile(
    store: &Path,
    repo: &Path,
    ctx: &Context,
    history: &mut Vec<Row>,
) -> Res<Option<Value>> {
    recover_wait(store, history)?;
    let mut recovered = None;
    if let Some((last, previous)) = history.split_last() {
        sync_conflict_notice(store, previous, last)?;
    }
    if let Some(last) = history
        .last()
        .filter(|row| row.state == State::Gated && row.land_commit.is_some())
    {
        require_direct_ref(repo, &ctx.integration, "integration_ref")?;
        let head = commit(repo, &ctx.integration)?;
        let landed = last.land_commit.as_deref().unwrap();
        let probe = run_git(
            repo,
            ["cat-file", "--batch-check=%(objecttype)"],
            Some(&format!("{landed}\n")),
        )?;
        if !probe.stderr.is_empty() {
            return Err(Failure::new("git", text(&probe.stderr)));
        }
        let kind = checked(probe)?;
        let mut row = last.clone();
        row.wait_id = None;
        match kind.as_str() {
            "commit" if landed != last.pre_ref && ancestor(repo, landed, &head)? => {
                row.state = State::Merged;
            }
            "commit" => return Ok(None),
            missing if missing == format!("{landed} missing") => {
                row.state = State::Queued;
                row.land_commit = None;
            }
            _ => {
                return Err(Failure::new(
                    "queue_invalid",
                    "landing object is not a commit",
                ))
            }
        }
        close_deferred(store, last)?;
        row.retry = None;
        let result = record(store, &row)?;
        if row.state == State::Merged {
            recovered = Some(result);
        }
        history.push(row);
    }
    git(repo, &["update-ref", "--no-deref", "-d", &landing_ref(ctx)])?;
    Ok(recovered)
}
