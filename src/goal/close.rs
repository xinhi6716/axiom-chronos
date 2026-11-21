use crate::base::{Failure, Res};
use std::path::{Component, Path};

pub(super) fn check_blocked(store: &Path, note: &str) -> Res<()> {
    let field = |key| {
        note.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
            .unwrap_or("")
    };
    let reason = field("Reason:");
    let authority = match reason.split_once(':') {
        Some((kind @ ("approval_denied" | "person_request"), number)) => {
            let seq = number.trim().parse::<u64>().ok();
            let wish = crate::base::wish_of_store(store);
            crate::base::events::read_events(store, 0)?
                .iter()
                .any(|e| Some(e.seq) == seq && e.kind == kind && e.wish == wish)
        }
        _ => crate::base::goal::is_reserved(reason),
    };
    if !authority {
        return Err(Failure::new("blocked_authority", "Reason: must name a reserved action, approval_denied:<event seq> or person_request:<event seq>"));
    }
    let evidence = Path::new(field("Evidence:"));
    let valid = !field("Tried:").is_empty()
        && evidence
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
        && store
            .canonicalize()
            .ok()
            .zip(store.join(evidence).canonicalize().ok())
            .is_some_and(|(root, path)| {
                path.starts_with(root) && path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
            });
    if !valid {
        return Err(Failure::new(
            "blocked_write_up",
            "provide Tried: <attempt> and Evidence: <nonempty file relative to this wish store>",
        ));
    }
    Ok(())
}
