use super::Bridge;
use crate::{
    base::Res,
    engine::{finding_verification, kinds},
    orch::events,
};
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn person_note(
    bridge: &Bridge, store: &Path, tried: &str, requests: &[Value],
) -> Res<String> {
    let tried = tried.split_whitespace().collect::<Vec<_>>().join(" ");
    let event = events::append_event(
        store, kinds::PERSON_REQUEST, None, None,
        json!({"case":"goal_close", "requests":requests, "tried":tried}),
    )?;
    finding_verification::close_audit_with_command(bridge.home()?, store, Some(&bridge.config.codex))?;
    Ok(format!("Reason: person_request:{}\nTried: {tried}\nEvidence: attention.json", event.seq))
}
