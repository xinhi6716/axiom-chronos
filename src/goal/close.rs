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

/// The store directories an attempt leaves its artifacts in: reports, Astra's plans and
/// reviews, and receipts. The rest of a store is engine bookkeeping. These directories are not
/// pure attempt output either: astra/ holds the planning files every wish writes, which the
/// ruling admits, and a store lock under them leaves a holder record, which LOCK_FILES refuses.
const ATTEMPT_DIRS: [&str; 3] = ["reports", "astra", "receipts"];

/// A store lock file and the record of who holds it. A crashed holder leaves its record behind,
/// and the record names a lock holder, not an attempt.
const LOCK_FILES: [&str; 2] = ["lock", "holder"];

/// The report a review or answer wish writes, relative to its store: the coordinator may write
/// it with Write while the goal is active, and cites it when the wish closes inconclusive
/// (AM-2026-12-02-255 (1)).
pub(crate) const READ_ONLY_REPORT: &str = "reports/answer.md";

/// The write-up half of a blocked close, without its authority reason: an inconclusive close
/// of a project wish ends it like a blocked one (AM-2026-12-02-251 (1)). With no authority
/// half, its evidence must be a file the attempt left under an attempt directory
/// (AM-2026-12-02-255 (1)).
pub(super) fn check_inconclusive(store: &Path, note: &str) -> Res<()> {
    let refused = Failure::new(
        "blocked_write_up",
        format!("an inconclusive close of a project wish needs Tried: <attempt> and Evidence: <nonempty file the attempt left under reports/, astra/ or receipts/ of this wish store>; a review or answer wish writes its report to {READ_ONLY_REPORT} with Write and cites that; the rest of the store is engine bookkeeping, which is no attempt evidence"),
    );
    let cited = store.join(field(note, "Evidence:")).canonicalize().ok();
    let root = store.canonicalize().ok();
    let attempt = cited.zip(root).is_some_and(|(cited, root)| {
        ATTEMPT_DIRS
            .iter()
            .any(|dir| cited.starts_with(root.join(dir)) && cited != root.join(dir))
            && !cited
                .extension()
                .is_some_and(|ext| LOCK_FILES.iter().any(|lock| ext.eq_ignore_ascii_case(lock)))
    });
    if !attempt {
        return Err(refused);
    }
    write_up(store, note, false, refused)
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
