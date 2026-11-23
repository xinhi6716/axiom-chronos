use super::Bridge;
use crate::{
    base::Res,
    engine::{
        finding_verification::{self, CloseAudit},
        kinds,
    },
    orch::{self, events},
};
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn person_note(
    bridge: &Bridge,
    store: &Path,
    tried: &str,
    requests: &[Value],
) -> Res<String> {
    let tried = tried.split_whitespace().collect::<Vec<_>>().join(" ");
    let data = json!({"case":"goal_close", "requests":requests, "tried":tried});
    let request = orch::with_lock(store, false, || {
        if let Some(event) = events::read_events(store, 0)?
            .into_iter()
            .rev()
            .find(|event| event.kind == kinds::PERSON_REQUEST && event.data == data)
        {
            return Ok(event.seq);
        }
        Ok(events::append_event(store, kinds::PERSON_REQUEST, None, None, data)?.seq)
    })?;
    let evidence = match finding_verification::close_audit_with_command(
        bridge.home()?,
        store,
        Some(&bridge.config.codex),
        Some(request),
    )? {
        CloseAudit::Completed(_) => "attention.json".to_owned(),
        CloseAudit::Unavailable { seq, .. } => format!("events.jsonl#{seq}"),
    };
    Ok(format!(
        "Reason: person_request:{request}\nTried: {tried}\nEvidence: {evidence}"
    ))
}
