use crate::{
    base::{Failure, Res, locks::Rank},
    goal::{self, Goal},
    orch::{
        self,
        events::{self, Event},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Links {
    pub plan_revision: Option<String>,
    pub units: Vec<String>,
    pub scope: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    pub id: String,
    pub states: Vec<(String, u64)>,
}

fn invalid(message: &str) -> Failure {
    Failure::new("invalid_argument", message)
}

// Serialize wrappers across processes, including the goal update and event writes.
fn lock(home: &Path) -> Res<orch::StoreLock> {
    let dir = home.join("goals").join("interjections");
    std::fs::create_dir_all(&dir).map_err(|e| Failure::new("io", e.to_string()))?;
    Rank::Interjection.for_store_lock(|| orch::lock_store(&dir))
}

fn store(home: &Path, session: &str) -> Res<PathBuf> {
    let goal = goal::load(home, session)?
        .ok_or_else(|| Failure::new("not_found", format!("no goal for session {session}")))?;
    let store = orch::store_for_goal(home, &goal)?;
    std::fs::create_dir_all(&store).map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(store)
}

pub fn submit(home: &Path, session: &str, prompt: &str) -> Res<Option<(String, Goal)>> {
    submit_from(home, session, prompt, None)
}

pub(crate) fn submit_from(
    home: &Path, session: &str, prompt: &str, expected_store: Option<&Path>,
) -> Res<Option<(String, Goal)>> {
    let _lock = lock(home)?;
    if prompt.trim_start().starts_with('<') {
        return Ok(None);
    }
    let Some(current) = goal::load(home, session)? else {
        return Ok(None);
    };
    let store = orch::store_for_goal(home, &current)?;
    if expected_store.is_some_and(|expected| expected != store) {
        return Err(Failure::new("held", "the hosted wish is switching stores"));
    }
    std::fs::create_dir_all(&store).map_err(|e| Failure::new("io", e.to_string()))?;
    let _store_lock = orch::lock_store(&store)?;
    let digest = format!("{:x}", Sha256::digest(prompt.as_bytes()));
    if let Some(receipt) = current.other.get("interjection_submission") {
        let (id, recovered) = complete_submission(&store, receipt)?;
        if recovered && receipt["digest"] == digest {
            return Ok(Some((id, current)));
        }
    }
    let Some(goal) = goal::interject_with_receipt(home, session, prompt, Some((&store, &digest)))? else {
        return Ok(None);
    };
    let (id, _) = complete_submission(&store, &goal.other["interjection_submission"])?;
    Ok(Some((id, goal)))
}

fn complete_submission(store: &Path, receipt: &serde_json::Value) -> Res<(String, bool)> {
    let id = receipt["id"].as_str().filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("saved submission has no id"))?;
    if receipt["chars"].as_u64().is_none() || receipt["digest"].as_str().is_none() {
        return Err(invalid("saved submission receipt is incomplete"));
    }
    let mut recovered = false;
    for (kind, data) in [
        ("interjection_sent", json!({"id": id})),
        ("interjection_received", receipt.clone()),
    ] {
        match events::append_if(store, kind, None, None, data.clone(), |rows| {
            match rows.iter().find(|row| row.kind == kind && row.data["id"] == id) {
                Some(row) if row.data == data => Err(Failure::new("already_recorded", kind)),
                Some(_) => Err(invalid("receipt does not match the saved interjection")),
                None => Ok(()),
            }
        }) {
            Ok(_) => recovered = true,
            Err(e) if e.kind == "already_recorded" => (),
            Err(e) => return Err(e),
        }
    }
    Ok((id.to_owned(), recovered))
}

pub fn classify(home: &Path, session: &str, kind: &str) -> Res<Goal> {
    let _lock = lock(home)?;
    let store = store(home, session)?;
    let _store_lock = orch::lock_store(&store)?;
    if let Some(current) = goal::load(home, session)? {
        if let Some(receipt) = current.other.get("interjection_submission") {
            complete_submission(&store, receipt)?;
        }
    }
    if kind == "new_task" {
        return switch_task(home, session, &store, None);
    }
    let pending = goal::load(home, session)?.and_then(|g| g.interjection);
    let principles = pending
        .as_ref()
        .map(|p| super::pstack::resolve_principles(&p.prompt))
        .unwrap_or_default();
    let output_lint = pending.as_ref().and_then(|p| output_lint(&p.prompt));
    let result = goal::classify(home, session, kind)?;
    if let Some(id) = pending.and_then(|i| i.id) {
        events::append_event(
            &store,
            "interjection_classified",
            None,
            None,
            json!({"id": id, "kind": kind, "principles": principles, "output_lint": output_lint}),
        )?;
        if matches!(kind, "answer" | "stop") {
            events::append_event(
                &store,
                "interjection_applied",
                None,
                None,
                json!({"id": id, "links": {"status": result.status, "wish": result.wish_id}, "output_lint": output_lint}),
            )?;
        }
    }
    Ok(result)
}

pub(crate) fn classify_supervised_task(home: &Path, store: &Path, session: &str, id: &str) -> Res<()> {
    let _lock = lock(home)?;
    let _store_lock = orch::lock_store(store)?;
    if let Some(next) = goal::committed_switch(home, session, store)? {
        let applied = events::read_events(store, 0)?.iter().any(|event| {
            event.kind == "interjection_applied" && event.data["id"] == id
                && event.data["links"]["wish"].as_str() == next.wish_id.as_deref()
        });
        if applied {
            return Ok(());
        }
    }
    let current = goal::load(home, session)?
        .ok_or_else(|| invalid("new_task has no active session"))?;
    if orch::store_for_goal(home, &current)? != store {
        return Err(Failure::new("stale_interjection", "new_task belongs to a previous wish"));
    }
    switch_task(home, session, store, Some(id)).map(|_| ())
}

fn switch_task(home: &Path, session: &str, store: &Path, supervised_id: Option<&str>) -> Res<Goal> {
    goal::switch_task(home, session, Some(&|prior, id, next| {
        if orch::store_for_goal(home, prior)? != store {
            return Err(invalid("new_task session changed while taking the store lock"));
        }
        record_switch(store, id, next)
    }), supervised_id)
}

fn output_lint(prompt: &str) -> Option<&'static str> {
    prompt
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .any(|word| word.eq_ignore_ascii_case("unslop"))
        .then_some("unslop")
}

fn record_switch(store: &Path, id: &str, next: &Goal) -> Res<()> {
    let principles = super::pstack::resolve_principles(&next.wish);
    let output_lint = output_lint(&next.wish);
    for (kind, data) in [
        (
            "interjection_classified",
            json!({"id": id, "kind": "new_task", "principles": principles, "output_lint": output_lint}),
        ),
        (
            "interjection_applied",
            json!({"id": id, "links": {"status": next.status, "wish": next.wish_id}, "output_lint": output_lint}),
        ),
    ] {
        let result = events::append_if(store, kind, None, None, data.clone(), |rows| {
            match rows.iter().find(|row| row.kind == kind && row.data["id"] == id) {
                Some(row) if row.data == data => Err(Failure::new("already_recorded", kind)),
                Some(_) => Err(invalid("new_task receipt does not match the staged handoff")),
                None => Ok(()),
            }
        });
        if let Err(error) = result {
            if error.kind != "already_recorded" {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn classified_kind(events: &[Event], id: &str) -> Res<String> {
    let mut kind = None;
    for event in events.iter().filter(|e| e.data["id"].as_str() == Some(id)) {
        match event.kind.as_str() {
            "interjection_classified" => kind = event.data["kind"].as_str().map(str::to_owned),
            "interjection_applied" | "interjection_declined" => {
                return Err(invalid("interjection already resolved"))
            }
            _ => (),
        }
    }
    match kind {
        Some(kind) if kind == "new_task" => {
            Err(Failure::new("held", "retry the pending new_task switch first"))
        }
        Some(kind) => Ok(kind),
        None => Err(invalid("unknown or unclassified interjection")),
    }
}

pub fn apply(home: &Path, session: &str, id: &str, links: Links) -> Res<Event> {
    let _lock = lock(home)?;
    let store = store(home, session)?;
    let _store_lock = orch::lock_store(&store)?;
    let history = events::read_events(&store, 0)?;
    let kind = classified_kind(&history, id)?;
    let classified = history
        .iter()
        .rfind(|e| e.kind == "interjection_classified" && e.data["id"] == id);
    let output_lint = classified.and_then(|e| e.data["output_lint"].as_str());
    let principles = classified
        .and_then(|e| e.data["principles"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut changed = None;
    if kind == "replan" || !principles.is_empty() {
        let id = links
            .plan_revision
            .as_deref()
            .ok_or_else(|| invalid("replan or principle steering requires a plan revision"))?;
        crate::base::require_slug("revision", id)?;
        let bytes = std::fs::read(store.join("revisions").join(format!("{id}.json")))
            .map_err(|_| invalid("replan requires a stored revision with affected_references"))?;
        let revision: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| invalid("malformed revision"))?;
        if !principles.is_empty() {
            changed = Some(
                revision["decision_changed"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        invalid(
                            "principle steering requires decision_changed in the linked revision",
                        )
                    })?
                    .to_owned(),
            );
        }
        if kind == "replan"
            && !revision["affected_references"]
                .as_array()
                .is_some_and(|refs| {
                    !refs.is_empty()
                        && refs
                            .iter()
                            .all(|r| r.as_str().is_some_and(|s| !s.trim().is_empty()))
                })
        {
            return Err(invalid(
                "replan requires a revision listing affected references",
            ));
        }
    }
    events::append_event(
        &store,
        "interjection_applied",
        None,
        None,
        json!({"id": id, "links": links, "principles": principles, "decision_changed": changed, "output_lint": output_lint}),
    )
}

pub fn decline(home: &Path, session: &str, id: &str, reason: &str) -> Res<Event> {
    if reason.trim().is_empty() {
        return Err(invalid("decline requires a reason"));
    }
    let _lock = lock(home)?;
    let store = store(home, session)?;
    let _store_lock = orch::lock_store(&store)?;
    classified_kind(&events::read_events(&store, 0)?, id)?;
    events::append_event(
        &store,
        "interjection_declined",
        None,
        None,
        json!({"id": id, "reason": reason}),
    )
}

pub fn receipts(store: &Path) -> Res<Vec<Receipt>> {
    let mut receipts: Vec<Receipt> = Vec::new();
    for event in events::read_events(store, 0)? {
        if ![
            "interjection_sent",
            "interjection_received",
            "interjection_classified",
            "interjection_applied",
            "interjection_declined",
        ]
        .contains(&event.kind.as_str())
        {
            continue;
        }
        let Some(id) = event.data["id"].as_str() else {
            continue;
        };
        let index = match receipts.iter().position(|r| r.id == id) {
            Some(index) => index,
            None => {
                receipts.push(Receipt {
                    id: id.to_owned(),
                    states: Vec::new(),
                });
                receipts.len() - 1
            }
        };
        receipts[index].states.push((event.kind, event.seq));
    }
    Ok(receipts)
}

pub fn paused(store: &Path) -> Res<Option<String>> {
    let mut paused = Vec::new();
    for event in events::read_events(store, 0)? {
        let Some(id) = event.data["id"].as_str() else {
            continue;
        };
        match event.kind.as_str() {
            "interjection_classified" if event.data["kind"] == "pause_batch" => {
                paused.push(id.to_owned())
            }
            "interjection_applied" | "interjection_declined" => paused.retain(|p| p != id),
            _ => (),
        }
    }
    Ok(paused.into_iter().next())
}
