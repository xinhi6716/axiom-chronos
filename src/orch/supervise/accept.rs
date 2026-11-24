use super::{
    cycle, lifecycle, orch, settle, state, AttemptEnd, Failure, Lease, Neighbours, Path, Res,
    Stage, Usage, Writer,
};
use crate::base;
use serde_json::json;

pub(super) fn recover(
    store: &Path,
    repo: &Path,
    n: &dyn Neighbours,
    unit: &str,
    writer: &Writer,
    entry: &state::Entry,
) -> Res<()> {
    let lease = &entry.lease;
    if !entry.completed.contains(&Stage::Accept) {
        let Some(states) = lifecycle::completed_accept(store, unit, &lease.attempt_id)? else {
            if entry.receipt_open {
                super::super::settle_until_free(store, n, &lease.attempt_id, AttemptEnd::Crashed, &entry.usage)?;
            }
            return state::transition(
                store,
                unit,
                lease,
                Stage::RecoverAccept,
                Stage::Interrupted,
                Some("ACCEPT completion was not recorded".into()),
            );
        };
        request_reviews(store, lease, writer, states)?;
        state::checkpoint(store, unit, lease, Stage::RecoverAccept, |entry| {
            entry.completed.push(Stage::Accept);
        })?;
    }
    settle(
        store,
        repo,
        n,
        unit,
        lease,
        Stage::RecoverAccept,
        entry.receipt_open,
        &entry.usage,
        true,
        Ok(()),
    )
}

pub(super) fn accept_verified(
    store: &Path,
    repo: &Path,
    n: &dyn Neighbours,
    unit: &str,
    lease: &Lease,
    writer: &Writer,
    opened: bool,
    usage: &Usage,
) -> Res<()> {
    state::transition(store, unit, lease, Stage::ReadyAccept, Stage::Accept, None)?;
    cycle::progress("ACCEPT start");
    let result = n.accept(store, &writer.path, unit).and_then(|outcome| {
        if let Some(reason) = outcome["Skipped"]["reason"].as_str() {
            return match reason {
                "already_accepted" | "already_passed" | "not_module" | "units_pending"
                | "units_running" | "claimed" => Ok(()),
                _ => Err(Failure::new("accept_blocked", outcome.to_string())),
            };
        }
        let ran = outcome.get("Ran").unwrap_or(&outcome);
        match ran["exit_code"].as_i64() {
            Some(0) => {
                let units: Vec<(String, String)> = match ran.get("states") {
                    Some(value) => serde_json::from_value(value.clone())
                        .map_err(|e| Failure::new("invalid_accept", e.to_string()))?,
                    None => Vec::new(),
                };
                state::checkpoint(store, unit, lease, Stage::Accept, |_| ())?;
                request_reviews(store, lease, writer, units)
            }
            Some(code) => Err(Failure::new(
                "accept_failed",
                format!("ACCEPT for {unit} exited {code}"),
            )),
            None => Err(Failure::new(
                "invalid_accept",
                format!("ACCEPT for {unit} has no exit or skip reason"),
            )),
        }
    });
    cycle::progress("ACCEPT end");
    settle(
        store,
        repo,
        n,
        unit,
        lease,
        Stage::Accept,
        opened,
        usage,
        true,
        result,
    )
}

fn request_reviews(
    store: &Path,
    lease: &Lease,
    writer: &Writer,
    states: Vec<(String, String)>,
) -> Res<()> {
    for (unit, status) in states {
        if status != "built" {
            continue;
        }
        base::require_slug("review unit", &unit)?;
        let id = format!("review/{}/{unit}", lease.attempt_id);
        let review_attempt = orch::current_attempt(store, &unit)?;
        let result = orch::events::append_if(
            store,
            "review_pending",
            Some(&writer.module),
            Some(&unit),
            json!({"id":id,"role":"reviewer","attempt":lease.attempt_id,"review_attempt":review_attempt}),
            |rows| {
                if rows
                    .iter()
                    .any(|row| row.kind == "review_pending" && row.data["id"] == id)
                {
                    return Err(Failure::new("already_pending", &id));
                }
                Ok(())
            },
        );
        match result {
            Err(error) if error.kind == "already_pending" => (),
            result => {
                result?;
            }
        }
    }
    Ok(())
}
