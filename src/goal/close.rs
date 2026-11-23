use crate::base::{Failure, Res};
use std::path::{Component, Path};

pub(super) fn check_blocked(store: &Path, note: &str) -> Res<()> {
    let field = |key| {
        note.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
            .unwrap_or("")
    };
    let evidence = field("Evidence:");
    let event_ref = evidence.strip_prefix("events.jsonl#");
    let (authority, lane_evidence) = match field("Reason:").split_once(':') {
        Some((kind @ ("approval_denied" | "person_request"), number)) => {
            let seq = number.trim().parse::<u64>().ok();
            let wish = crate::base::wish_of_store(store);
            let history = crate::base::events::read_events(store, 0)?;
            let authority = history
                .iter()
                .find(|e| Some(e.seq) == seq && e.kind == kind && e.wish == wish);
            let lane_evidence = authority.is_some_and(|request| {
                kind == "person_request"
                    && request.data["case"] == "goal_close"
                    && event_ref
                        .and_then(|s| s.parse::<u64>().ok())
                        .is_some_and(|seq| {
                            history.iter().any(|e| {
                                e.seq == seq
                                    && e.seq > request.seq
                                    && e.wish == wish
                                    && e.kind == "review_lane"
                                    && e.data["lane"] == "trail_audit"
                                    && matches!(
                                        e.data["status"].as_str(),
                                        Some("failed" | "not_run")
                                    )
                                    && e.data["person_request_seq"].as_u64() == Some(request.seq)
                            })
                        })
            });
            (authority.is_some(), lane_evidence)
        }
        _ => (crate::base::goal::is_reserved(field("Reason:")), false),
    };
    if !authority {
        return Err(Failure::new("blocked_authority", "Reason: must name a reserved action, approval_denied:<event seq> or person_request:<event seq>"));
    }
    let valid = if event_ref.is_some() {
        lane_evidence
    } else {
        let evidence = Path::new(evidence);
        evidence
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
            && store
                .canonicalize()
                .ok()
                .zip(store.join(evidence).canonicalize().ok())
                .is_some_and(|(root, path)| {
                    path.starts_with(root)
                        && path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
                })
    };
    if field("Tried:").is_empty() || !valid {
        return Err(Failure::new(
            "blocked_write_up",
            "provide Tried: <attempt> and Evidence: <nonempty file in this wish store or its linked close-audit failure>",
        ));
    }
    Ok(())
}
