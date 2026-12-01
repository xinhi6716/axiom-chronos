use crate::base::{Failure, Res};
use std::path::{Component, Path};

fn field<'a>(note: &'a str, key: &str) -> &'a str {
    note.lines()
        .find_map(|l| l.strip_prefix(key))
        .map(str::trim)
        .unwrap_or("")
}

pub(super) fn check_blocked(store: &Path, note: &str) -> Res<()> {
    let evidence = field(note, "Evidence:");
    let event_ref = evidence.strip_prefix("events.jsonl#");
    let (authority, lane_evidence) = match field(note, "Reason:").split_once(':') {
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
        _ => (crate::base::goal::is_reserved(field(note, "Reason:")), false),
    };
    if !authority {
        return Err(Failure::new("blocked_authority", "Reason: must name a reserved action, approval_denied:<event seq> or person_request:<event seq>"));
    }
    write_up(
        store,
        note,
        lane_evidence,
        Failure::new(
            "blocked_write_up",
            "provide Tried: <attempt> and Evidence: <nonempty file in this wish store or its linked close-audit failure>",
        ),
    )
}

/// Engine bookkeeping that a project store holds whether or not anything was tried.
const BOOKKEEPING: [&str; 9] = [
    "units.tsv",
    "ledger.tsv",
    "claims.tsv",
    "events.jsonl",
    "decisions.tsv",
    "step-journal.json",
    "policy.json",
    "merge-policy.json",
    "status.json",
];

/// The write-up half of a blocked close, without its authority reason: an inconclusive close
/// of a project wish ends it like a blocked one (AM-2026-12-02-251 (1)). With no authority
/// half, its evidence must be something the attempt left, not the store's bookkeeping.
pub(super) fn check_inconclusive(store: &Path, note: &str) -> Res<()> {
    let refused = || {
        Failure::new(
            "blocked_write_up",
            format!(
                "an inconclusive close of a project wish needs Tried: <attempt> and Evidence: <nonempty file the attempt left in this wish store, such as a report, receipt or review>; the store's bookkeeping ({}) is no attempt evidence",
                BOOKKEEPING.join(", ")
            ),
        )
    };
    let cited = store.join(field(note, "Evidence:")).canonicalize().ok();
    if cited.is_some() && BOOKKEEPING.iter().any(|file| store.join(file).canonicalize().ok() == cited) {
        return Err(refused());
    }
    write_up(store, note, false, refused())
}

fn write_up(store: &Path, note: &str, lane_evidence: bool, refused: Failure) -> Res<()> {
    let evidence = field(note, "Evidence:");
    let valid = if evidence.starts_with("events.jsonl#") {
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
    if field(note, "Tried:").is_empty() || !valid {
        return Err(refused);
    }
    Ok(())
}
