use super::{adjudicate, arr, close, dual, opt, ruling, s, Bridge};
use crate::{
    base::{Failure, Res},
    engine::{
        adjudicator::{Case, Outcome},
        dual_core, interjections, policy,
    },
    goal::{self, steps::StepOutcome},
    orch,
};
use serde_json::{json, Value};
use std::path::Path;

fn batch(a: &Value) -> Res<Option<goal::Batch>> {
    let given = ["progress_file", "marker_file", "pid"]
        .iter()
        .filter(|k| a.get(**k).is_some_and(|v| !v.is_null()))
        .count();
    if given == 0 {
        return Ok(None);
    }
    let pid = a
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok());
    match (opt(a, "progress_file"), opt(a, "marker_file"), pid) {
        (Some(progress_file), Some(marker_file), Some(pid)) => Ok(Some(goal::Batch {
            progress_file: progress_file.into(),
            marker_file: marker_file.into(),
            pid,
        })),
        _ => Err(Failure::new(
            "invalid_argument",
            "progress_file, marker_file and pid go together: two paths and a process id",
        )),
    }
}

fn step_items(v: &Value) -> Res<Vec<(String, StepOutcome)>> {
    let invalid = |m: &str| Failure::new("invalid_argument", m);
    let items = v
        .as_array()
        .ok_or_else(|| invalid("steps must be an array of {id, done} or {id, skip}"))?;
    items
        .iter()
        .map(|item| {
            let id = match &item["id"] {
                Value::String(id) => id.clone(),
                Value::Number(n) => n.to_string(),
                _ => return Err(invalid("each step needs an id: its name or its 1-based number")),
            };
            let given = |k: &str| item.get(k).filter(|v| !v.is_null());
            match (given("done"), given("skip")) {
                (Some(Value::String(pointer)), None) => Ok((id, StepOutcome::Done(pointer.clone()))),
                (None, Some(Value::String(reason))) => Ok((id, StepOutcome::Skip(reason.clone()))),
                _ => Err(invalid("each step takes exactly one of done (an evidence pointer) or skip (a reason)")),
            }
        })
        .collect()
}

/// The bridge `goal` tool: record playbook steps, close a session goal, classify an
/// interjection, set the mode.
pub(super) fn call(b: &Bridge, a: &Value) -> Res<Value> {
    let keys = ["status", "classify", "mode", "interjection"];
    let ops = keys
        .iter()
        .filter(|k| a.get(**k).is_some_and(|v| !v.is_null()))
        .count();
    let given_steps = a.get("steps").filter(|v| !v.is_null());
    let closing = opt(a, "status").is_some();
    if !((ops == 1 && (given_steps.is_none() || closing)) || (ops == 0 && given_steps.is_some())) {
        return Err(Failure::new(
            "invalid_argument",
            "exactly one of status, classify, mode, interjection is required; steps may come alone or with status",
        ));
    }
    let steps = given_steps.map(step_items).transpose()?;
    let home = b.home()?;
    let session = s(a, "session");
    b.record_provenance(home, session)?;
    let recorded = match &steps {
        Some(items) => Some(goal::steps::record(home, session, items)?),
        None => None,
    };
    let mut adjudications = Vec::new();
    let mut person_requests = Vec::new();
    let mut dual_result = None;
    let g = if let Some(v) = opt(a, "status") {
        let current = goal::load(home, session)?
            .ok_or_else(|| Failure::new("not_found", "goal not found"))?;
        let mut status = v.to_owned();
        let mut note = opt(a, "note").map(str::to_owned);
        let mut keep_active = false;
        if matches!(v, "done" | "blocked" | "inconclusive") && current.project.is_some() {
            let path = orch::store_for_goal(home, &current)?;
            let cwd = Path::new(current.cwd.as_deref().unwrap_or("."));
            dual_result = dual(
                b,
                &path,
                cwd,
                dual_core::Kind::GoalClose,
                None,
                v,
                note.as_deref().unwrap_or(v),
            )?;
            if dual_result.as_ref().is_some_and(|v| {
                v.as_str().is_some_and(|s| {
                    s.starts_with("Overruled")
                        || s.starts_with("ToPerson")
                        || s == "Reserved"
                })
            }) {
                status = "blocked".into();
                note = Some("dual-core decision requires a person".into());
                person_requests.push(json!("dual-core decision requires a person"));
            } else if policy::load(&path)?.adjudicator.enabled {
                if v == "done" && path.join("units.tsv").exists() {
                    let units = orch::read_units(&path)?;
                    let events = orch::events::read_events(&path, 0)?;
                    for unit in &units {
                        let Some(verdict) = orch::read_verdict(&path, &unit.id)? else {
                            continue;
                        };
                        let waived = orch::waivers(&orch::evidence(&path, &unit.id)?);
                        for finding in verdict.findings.iter().filter(|f| {
                            f.needs_check() && !waived.iter().any(|w| w.number == f.number)
                        }) {
                            let subject = format!("{}#{}", unit.id, finding.number);
                            if events.iter().any(|e| {
                                e.kind == "adjudication"
                                    && e.data["case"] == "needs_check"
                                    && e.data["subject"] == subject
                                    && e.data["decision"] == "pass"
                                    && !events.iter().any(|later| {
                                        later.kind == "adjudication_overturned"
                                            && later.data["id"] == e.data["id"]
                                    })
                            }) {
                                continue;
                            }
                            let case = Case::NeedsCheck {
                                unit: unit.id.clone(),
                                finding: finding.number,
                                needs: format!("{:?}", finding.needs),
                            };
                            match adjudicate(b, &path, cwd, &case)? {
                                Outcome::Ruled(r) => {
                                    if r.decision == "block" {
                                        person_requests.push(json!(format!(
                                            "{subject}: {}",
                                            r.reason
                                        )));
                                    }
                                    adjudications.push(ruling(&r));
                                }
                                Outcome::Person { reason } => person_requests
                                    .push(json!(format!("{subject}: {reason}"))),
                            }
                        }
                    }
                    if !person_requests.is_empty() {
                        status = "blocked".into();
                        note = Some(format!(
                            "Needs person: {}",
                            person_requests
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("; ")
                        ));
                    }
                } else if v == "blocked"
                    && current.status != "waiting"
                    && !note.as_deref().unwrap_or("").trim().is_empty()
                {
                    let case = Case::CloseAsk {
                        question: note.clone().unwrap_or_default(),
                    };
                    match adjudicate(b, &path, cwd, &case)? {
                        Outcome::Ruled(r) => {
                            keep_active = r.decision == "answer"
                                && r.answer
                                    .as_deref()
                                    .is_some_and(|s| !s.trim().is_empty());
                            adjudications.push(ruling(&r));
                        }
                        Outcome::Person { reason } => person_requests.push(json!(reason)),
                    }
                }
            }
            if status == "blocked" && !person_requests.is_empty() {
                note = Some(close::person_note(b, &path, note.as_deref().unwrap_or(v), &person_requests)?);
            }
        }
        if keep_active {
            if current.status == "active" {
                json!(current)
            } else {
                json!(goal::reopen(home, session)?)
            }
        } else {
            goal::set_status_with_batch(home, session, &status, note.as_deref(), batch(a)?)?
                ["goal"]
                .clone()
        }
    } else if let Some(v) = opt(a, "mode") {
        json!(goal::set_mode(home, session, v)?)
    } else if let Some(v) = opt(a, "classify") {
        crate::laya::router::observe_interjection(home, session, v); // laya-shadow
        let g = if goal::load(home, session)?.is_some_and(|g| g.project.is_some()) {
            interjections::classify(home, session, v)?
        } else {
            goal::classify(home, session, v)?
        };
        if v == "stop" {
            b.cancel();
        }
        json!(g)
    } else if let Some(v) = a.get("interjection").filter(|v| v.is_object()) {
        let applied = v.get("applied").filter(|x| !x.is_null());
        let declined = v.get("declined").filter(|x| !x.is_null());
        if applied.is_some() == declined.is_some() || s(v, "id").is_empty() {
            return Err(Failure::new(
                "invalid_argument",
                "interjection requires id and exactly one of applied or declined",
            ));
        }
        if let Some(links) = applied {
            if !links.is_object() {
                return Err(Failure::new(
                    "invalid_argument",
                    "applied must be an object",
                ));
            }
            interjections::apply(
                home,
                session,
                s(v, "id"),
                interjections::Links {
                    plan_revision: opt(links, "plan_revision").map(str::to_owned),
                    units: arr(links, "units")?,
                    scope: arr(links, "scope")?,
                },
            )?;
        } else {
            let reason = declined.and_then(Value::as_str).ok_or_else(|| {
                Failure::new("invalid_argument", "declined must be a reason")
            })?;
            interjections::decline(home, session, s(v, "id"), reason)?;
        }
        json!(goal::load(home, session)?
            .ok_or_else(|| Failure::new("not_found", "goal not found"))?)
    } else if steps.is_some() {
        json!(goal::load(home, session)?
            .ok_or_else(|| Failure::new("not_found", "goal not found"))?)
    } else {
        return Err(Failure::new("invalid_argument", "invalid goal operation"));
    };
    let playbook = if opt(a, "mode").is_some() || (steps.is_some() && !closing) {
        let current = goal::load(home, session)?
            .ok_or_else(|| Failure::new("not_found", "goal not found"))?;
        goal::steps::playbook_reply(home, &current)?
    } else {
        None
    };
    let mut reply = json!({"status":g["status"],"mode":g["mode"],"reason":g["reason"]});
    for key in ["batch", "provenance"] {
        if !g[key].is_null() {
            reply[key] = g[key].clone();
        }
    }
    let mut result = json!({"status":"completed","goal":reply});
    if !adjudications.is_empty() {
        result["adjudication"] = if adjudications.len() == 1 {
            adjudications.remove(0)
        } else {
            json!(adjudications)
        };
    }
    if !person_requests.is_empty() {
        result["person_requests"] = json!(person_requests);
    }
    if let Some(v) = dual_result {
        result["dual_core"] = v;
    }
    if let Some(v) = recorded {
        result["steps"] = v;
    }
    if let Some(v) = playbook {
        result["playbook"] = v;
    }
    Ok(result)
}
