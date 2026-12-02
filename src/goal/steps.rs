//! Playbook steps of a wish goal (AM-2026-12-01-250): the goal notice shows the routed
//! playbook's steps verbatim, the goal tool records each as done with a pointer or skipped with
//! a reason, and goal close refuses done until every step is resolved. The records are
//! self-attested; the per-step artifact gates and the ordered journal are 3.1 (PM-32).
use super::{lock, required_for_update, set_other, Goal};
use crate::base::{Failure, Res};
use crate::playbook::{journal, Entry};
use serde_json::{json, Value};
use std::path::Path;

/// Set where the goal notice shows the steps: only goals whose coordinator saw them are gated.
const SHOWN: &str = "playbook_steps";

/// What a coordinator records for one step.
pub enum StepOutcome {
    Done(String),
    Skip(String),
}

/// The routed entry of a goal whose steps can be recorded: a wish store and a known playbook.
fn routed(goal: &Goal) -> Res<Option<&'static Entry>> {
    match goal.other.get("playbook").and_then(Value::as_str) {
        Some(id) if goal.project.is_some() => journal::routed(id),
        _ => Ok(None),
    }
}

fn gated(goal: &Goal) -> Res<Option<&'static Entry>> {
    if goal.other.get(SHOWN).is_some_and(|v| !v.is_null()) {
        routed(goal)
    } else {
        Ok(None)
    }
}

/// The done-branch gate: each step of the routed playbook is resolved. Never re-classifies.
pub(super) fn gate(goal: &Goal, store: &Path, session: &str) -> Res<()> {
    match gated(goal)? {
        Some(entry) => journal::check(store, entry, session),
        None => Ok(()),
    }
}

fn listing(entry: &Entry, steps: &[&crate::playbook::Step]) -> String {
    let mut text = String::new();
    for step in steps {
        let number = entry.steps.iter().position(|s| s.id == step.id).map_or(0, |i| i + 1);
        text.push_str(&format!("\n{number}. {}: {}", step.id, journal::shown(entry, step)));
    }
    text
}

/// The goal-notice text with the routed playbook's steps; marks the goal as shown, so it is gated.
pub fn notice(home: &Path, session: &str, goal: &Goal) -> Res<Option<String>> {
    let Some(entry) = routed(goal)? else {
        return Ok(None);
    };
    if goal.other.get(SHOWN).is_none_or(Value::is_null) {
        set_other(home, session, SHOWN, json!(1))?;
    }
    let id = crate::playbook::id(entry.playbook);
    let steps: Vec<_> = entry.steps.iter().collect();
    Ok(Some(format!(
        "Playbook {id}. Record each step with the bridge goal tool as it lands, and at the latest before the close step: {{\"session\":\"{session}\",\"steps\":[{{\"id\":\"<step id or number>\",\"done\":\"<evidence pointer>\"}}]}}, or {{\"id\":..., \"skip\":\"<reason>\"}} for a step that does not apply. Recording on the close call is only a recovery path. Goal close refuses done until every step is recorded. If the goal tool's mode reply names another playbook, record its steps instead. The steps, verbatim:{}",
        listing(entry, &steps)
    )))
}

/// The playbook id and the steps not yet recorded, for the goal tool's mode and steps replies.
pub fn playbook_reply(home: &Path, goal: &Goal) -> Res<Option<Value>> {
    let Some(entry) = routed(goal)? else {
        return Ok(None);
    };
    let store = crate::orch::store_for_goal(home, goal)?;
    let (rows, error) = match journal::read(&store) {
        Ok(rows) => (rows, None),
        Err(e) => (vec![], Some(e.message)),
    };
    let unrecorded: Vec<Value> = journal::unrecorded(entry, &rows)
        .into_iter()
        .map(|step| json!({"id": step.id, "text": journal::shown(entry, step)}))
        .collect();
    let mut reply = json!({"id": crate::playbook::id(entry.playbook), "unrecorded": unrecorded});
    if let Some(error) = error {
        reply["journal_error"] = json!(error);
    }
    Ok(Some(reply))
}

/// The Stop reason's advice: the gated goal's unrecorded step ids. It never blocks on its own.
pub fn unrecorded_line(home: &Path, goal: &Goal) -> Option<String> {
    let entry = match gated(goal) {
        Ok(entry) => entry?,
        Err(e) => return Some(format!("Playbook steps cannot be checked: {e}.")),
    };
    let store = crate::orch::store_for_goal(home, goal).ok()?;
    let id = crate::playbook::id(entry.playbook);
    match journal::read(&store) {
        Ok(rows) => {
            let missing: Vec<_> = journal::unrecorded(entry, &rows).iter().map(|s| s.id).collect();
            (!missing.is_empty()).then(|| {
                format!("Unrecorded playbook steps ({id}): {}; record them with the goal tool steps.", missing.join(", "))
            })
        }
        Err(e) => Some(format!("Playbook steps ({id}) cannot be read: {e}.")),
    }
}

fn cut(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}...", &line[..at]),
        None => line,
    }
}

/// Records steps for the session's goal. The journal is written under the goal lock; the
/// decisions.tsv rows follow after it is released, since the store lock ranks below it.
pub fn record(home: &Path, session: &str, items: &[(String, StepOutcome)]) -> Res<Value> {
    let (store, entry, recorded) = {
        let _lock = lock(home)?;
        let goal = required_for_update(home, session)?;
        if goal.status == "done" {
            return Err(Failure::new("invalid_argument", format!("goal {session} is already done")));
        }
        let entry = routed(&goal)?.ok_or_else(|| {
            Failure::new("invalid_argument", "steps need a goal with a project and a recorded playbook")
        })?;
        let store = crate::orch::store_for_goal(home, &goal)?;
        let items: Vec<_> = items
            .iter()
            .map(|(id, outcome)| {
                let outcome = match outcome {
                    StepOutcome::Done(pointer) => journal::Outcome::Done(pointer.clone()),
                    StepOutcome::Skip(reason) => journal::Outcome::Skip(reason.clone()),
                };
                (id.clone(), outcome)
            })
            .collect();
        let recorded = journal::record(&store, entry, &items)?;
        (store, entry, recorded)
    };
    let id = crate::playbook::id(entry.playbook);
    for (step, row) in &recorded.rows {
        let (decision, why, evidence) = match row.state.strip_prefix("skip:") {
            Some(reason) => ("skip", reason.trim().to_owned(), journal::FILE.to_owned()),
            None => ("done", cut(step.text, 200), row.evidence.clone()),
        };
        crate::orch::decide::decide_changed(
            &store,
            &json!({"phase": format!("playbook:{id}/{}", step.id), "decision": decision,
                "why": why, "evidence": evidence, "result": "recorded"}),
        )?;
    }
    let mut reply = json!({"recorded": recorded.rows.iter().map(|(s, _)| s.id).collect::<Vec<_>>()});
    if let Some(aside) = recorded.replaced {
        reply["replaced_journal"] = json!(aside);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use crate::goal::{load, set_status};

    #[test]
    fn a_broken_entry_for_a_known_playbook_fails_the_close_and_an_unknown_id_closes() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("goals")).unwrap();
        let goal = |playbook: &str| {
            serde_json::json!({"wish":"fix the counter","cwd":home.path(),"status":"active","amendments":[],
                "project":"repo","wish_id":"w-0000000000001-00000a","playbook":playbook,"playbook_steps":1})
            .to_string()
        };
        std::fs::write(home.path().join("goals/broken.json"), goal("bug-fix")).unwrap();
        std::fs::write(home.path().join("goals/removed.json"), goal("orchestrate")).unwrap();
        let (refused, removed) = crate::playbook::with_damaged_bug_fix(|| {
            (
                set_status(home.path(), "broken", "done", None),
                set_status(home.path(), "removed", "done", None),
            )
        });
        assert_eq!(
            refused.err().map(|e| e.kind).as_deref(),
            Some("invalid_playbook_catalog"),
            "a known playbook whose entry is broken fails the close explicitly instead of skipping the gate"
        );
        assert_eq!(load(home.path(), "broken").unwrap().unwrap().status, "active");
        assert!(removed.is_ok(), "an id the catalog no longer has is no gated playbook: {removed:?}");
    }
}
