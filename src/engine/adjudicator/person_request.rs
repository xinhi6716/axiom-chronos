use super::{
    events::{
        fix_rounds_request, person_request_resolution, PERSON_REQUEST, PERSON_REQUEST_RESOLVED,
    },
    *,
};
use kinds::{ADJUDICATION, ADJUDICATION_OVERTURNED};

pub(crate) fn record(store: &Path, case: &Case, reason: &str, ruling: Option<&str>) -> Res<Event> {
    let mut data = json!({"case":case.name(),"subject":case.subject(),
        "decisions":case.decisions(),"reason":reason});
    if let Case::FixRounds { unit } = case {
        return orch::with_lock(store, false, || {
            let premise = binding(store, unit)?;
            let log = events::read_events(store, 0)?;
            if let Some(event) =
                fix_rounds_request(&log, unit, &premise).filter(|event| !overturned(&log, event))
            {
                return Ok(event.clone());
            }
            if ruling.is_some_and(|id| {
                !log.iter().any(|event| {
                    event.kind == ADJUDICATION
                        && event.data["id"] == id
                        && event.data["premise"] == premise
                })
            }) {
                return Err(Failure::new(
                    "premise_check",
                    "the verified premise changed before the owner request",
                ));
            }
            data["premise"] = premise;
            data["adjudication"] = json!(ruling);
            events::append_event(store, PERSON_REQUEST, None, Some(unit), data)
        });
    }
    if let Case::SelfCheckCoverage { report_sha256, .. } = case {
        data["selfcheck_sha256"] = json!(report_sha256);
    }
    events::append_event(store, PERSON_REQUEST, None, case.unit(), data)
}

fn binding(store: &Path, unit: &str) -> Res<Value> {
    match orch::premise::standing_receipt(store, unit) {
        Ok(receipt) if receipt.unit == unit => Ok(receipt.binding()),
        Ok(_) => Ok(Value::Null),
        Err(e) if matches!(e.kind.as_str(), "premise_check" | "not_found") => Ok(Value::Null),
        Err(e) => Err(e),
    }
}

pub(crate) fn fix_status(store: &Path, repo: &Path, unit: &str) -> Res<Option<Event>> {
    let premise = binding(store, unit)?;
    let log = events::read_events(store, 0)?;
    let event = fix_rounds_request(&log, unit, &premise).filter(|event| !overturned(&log, event));
    if event.is_some()
        && !premise.is_null()
        && orch::premise::require_standing_receipt(store, unit, Some(repo))?.binding() != premise
    {
        return Err(Failure::new(
            "premise_check",
            "the verified premise changed before reading the owner request",
        ));
    }
    Ok(event.cloned())
}

fn overturned(log: &[Event], ruling: &Event) -> bool {
    log.iter()
        .any(|event| event.kind == ADJUDICATION_OVERTURNED && event.data["id"] == ruling.data["id"])
}

pub(crate) fn is_ruling(event: &Event) -> bool {
    event.kind == ADJUDICATION
        || (event.kind == PERSON_REQUEST_RESOLVED
            && event.data["case"] == "fix_rounds"
            && event.data["on_behalf_of_person"] == false)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    decision: String,
    reason: String,
    #[serde(default)]
    evidence: Vec<String>,
    why_answer: Option<Value>,
}

/// Called from the owner message on wish resume. The bridge cannot issue an owner reply.
pub(crate) fn resume_message(
    home: &Path,
    goal: &base::goal::Goal,
    repo: &Path,
    message: &str,
) -> Res<Option<Event>> {
    let Some(message) = message.strip_prefix("person_request:") else {
        return Ok(None);
    };
    let (seq, reply) = message
        .split_once(char::is_whitespace)
        .and_then(|(seq, reply)| seq.parse::<u64>().ok().map(|seq| (seq, reply.trim())))
        .ok_or_else(|| {
            Failure::new(
                "invalid_argument",
                "use person_request:<event seq> followed by a JSON decision and reason",
            )
        })?;
    let reply: Reply = serde_json::from_str(reply).map_err(|error| {
        Failure::new(
            "invalid_argument",
            format!("invalid person_request reply: {error}"),
        )
    })?;
    resolve(&orch::store_for_goal(home, goal)?, repo, seq, reply).map(Some)
}

fn resolve(store: &Path, repo: &Path, seq: u64, reply: Reply) -> Res<Event> {
    let log = events::read_events(store, 0)?;
    let request = log
        .iter()
        .find(|event| {
            event.seq == seq
                && event.kind == PERSON_REQUEST
                && event.wish == orch::wish_of_store(store)
                && event.data["case"] == "fix_rounds"
                && event.data.get("selfcheck_sha256").is_none()
        })
        .ok_or_else(|| {
            Failure::new(
                "not_found",
                format!("no FixRounds person_request:{seq} in this wish"),
            )
        })?;
    let unit = request
        .unit
        .as_deref()
        .filter(|unit| request.data["subject"] == *unit)
        .ok_or_else(|| {
            Failure::new("invalid_argument", "request has no standing FixRounds unit")
        })?;
    let case = Case::FixRounds { unit: unit.into() };
    if !case.decisions().contains(&reply.decision.as_str()) || reply.reason.trim().is_empty() {
        return Err(Failure::new(
            "invalid_argument",
            "reply needs a reason and a decision of grant_fix, block or waive",
        ));
    }
    // Watch pairs request and resolution by ID. Adjudicator requests use their event sequence as ID.
    let id = seq.to_string();
    let premise = &request.data["premise"];
    let data = json!({"id":id,"request_seq":seq,"case":case.name(),"subject":unit,
        "decision":reply.decision,"reason":reply.reason,"evidence":reply.evidence,
        "why_answer":reply.why_answer,"premise":premise,"on_behalf_of_person":false});
    let check_reply = |log: &[Event], event: &Event| {
        if overturned(log, event) {
            Err(Failure::new(
                "conflict",
                format!("person_request:{seq} answer was overturned"),
            ))
        } else if event.data == data {
            Ok(event.clone())
        } else {
            Err(Failure::new(
                "conflict",
                format!("person_request:{seq} already has an answer"),
            ))
        }
    };
    let publish = || {
        let log = events::read_events(store, 0)?;
        if let Some(event) = person_request_resolution(&log, seq) {
            return check_reply(&log, event);
        }
        if fix_rounds_request(&log, unit, premise).map(|event| event.seq) != Some(seq) {
            return Err(Failure::new(
                "conflict",
                "the FixRounds request has been superseded",
            ));
        }
        events::append_event(
            store,
            PERSON_REQUEST_RESOLVED,
            request.module.as_deref(),
            Some(unit),
            data.clone(),
        )
    };
    let event = if let Some(event) = person_request_resolution(&log, seq) {
        check_reply(&log, event)?
    } else if reply.decision == "block" {
        orch::with_lock(store, false, publish)?
    } else {
        let standing = orch::premise::require_standing_receipt(store, unit, Some(repo))?;
        if standing.unit != unit || standing.binding() != *premise {
            return Err(Failure::new(
                "premise_check",
                "the FixRounds request no longer matches the verified premise",
            ));
        }
        if !orch::store::fix_rounds_exhausted(store, unit)? {
            return Err(Failure::new(
                "conflict",
                "FixRounds is no longer awaiting a decision",
            ));
        }
        if reply.decision == "waive" {
            let evidence = evidence_for(store, repo, &case)?;
            let cited: Vec<_> = evidence
                .iter()
                .filter(|item| reply.evidence.contains(&item.id))
                .collect();
            let trail = coverage::trail_for_fix(store, repo, &case, &standing)?.citations();
            if let Some(gap) = waiver_gap(store, repo, &cited, &trail, reply.why_answer.as_ref())? {
                return Err(Failure::new(
                    gap,
                    "waive requires a cited runtime artifact and a why answer",
                ));
            }
            validate_why_answer(reply.why_answer.as_ref().unwrap(), &trail)?;
            waiver_verdict(store, &standing, &orch::evidence(store, unit)?)?;
        }
        orch::premise::publish_on_standing_premise(store, unit, premise, publish)?
    };
    apply(
        store,
        &case,
        &Ruling {
            id,
            decision: reply.decision,
            reason: reply.reason,
            evidence: reply.evidence,
            answer: None,
        },
    )?;
    Ok(event)
}
