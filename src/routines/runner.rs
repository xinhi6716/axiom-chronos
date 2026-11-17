pub use super::RoutineStatus;
use super::{
    followup,
    store::{LaunchRecord, Outcome, Store},
    Cause, Event, LaunchRequest, Routine, WishLauncher,
};
use crate::{
    base::{Failure, Res},
    seams::{sha256_hex, ApprovalRequest, Clock, Decision, DenyAll, PersonApproval},
};

pub fn status(store: &Store, clock: &dyn Clock) -> Res<Vec<RoutineStatus>> {
    let now = clock.now_ms();
    let state = store.state()?;
    Ok(store
        .routines()?
        .into_iter()
        .map(|routine| {
            let last = state.log.iter().rev().find(|r| r.routine == routine.id);
            let (last_outcome, last_error) = match last.map(|r| &r.outcome) {
                Some(Outcome::Launched { .. }) => (Some("launched".into()), None),
                Some(Outcome::Denied) => (
                    Some("denied".into()),
                    Some("Routine launch was denied".into()),
                ),
                Some(Outcome::Failed { message }) => (Some("failed".into()), Some(message.clone())),
                None => (None, None),
            };
            RoutineStatus {
                next_run_ms: next_run(&routine, now),
                last_run_ms: last.map(|r| r.at_ms),
                last_outcome,
                last_error,
                routine: routine.id,
            }
        })
        .collect())
}

fn next_run(routine: &Routine, now: i64) -> Option<i64> {
    if !routine.enabled {
        return None;
    }
    let schedule = routine.schedule.as_ref()?;
    if schedule.every_minutes == 0 {
        return None;
    }
    if now < schedule.start_ms {
        return Some(schedule.start_ms);
    }
    let start = i128::from(schedule.start_ms);
    let interval = i128::from(schedule.every_minutes) * 60_000;
    let next = start + ((i128::from(now) - start) / interval + 1) * interval;
    i64::try_from(next).ok()
}

pub fn retry(
    store: &Store,
    clock: &dyn Clock,
    routine_id: &str,
    launcher: &dyn WishLauncher,
    approval: &dyn PersonApproval,
) -> Res<LaunchRecord> {
    let routine = store
        .routines()?
        .into_iter()
        .find(|r| r.id == routine_id)
        .ok_or_else(|| Failure::new("not_found", "routine not found"))?;
    if followup::builtin(routine_id) {
        return Err(Failure::new(
            "builtin_retry_refused",
            "built-in routines cannot replay claimed actions",
        ));
    }
    let request = store.update_state(|state| {
        let (index, record) = state
            .log
            .iter()
            .enumerate()
            .rev()
            .find(|(_, r)| r.routine == routine_id)
            .ok_or_else(|| Failure::new("nothing_to_retry", "routine has no launch records"))?;
        let key = format!("{routine_id}/{index}");
        if state.retried.contains(&key) {
            return Err(Failure::new(
                "already_retried",
                "launch record already retried",
            ));
        }
        if matches!(record.outcome, Outcome::Launched { .. }) {
            let retried_slot = state.log[..index].iter().enumerate().any(|(i, r)| {
                r.routine == routine_id
                    && r.cause == record.cause
                    && state.retried.contains(&format!("{routine_id}/{i}"))
            });
            return Err(if retried_slot {
                Failure::new("already_retried", "slot already retried successfully")
            } else {
                Failure::new("nothing_to_retry", "newest launch record succeeded")
            });
        }
        let request = match state.launch_requests.get(&index) {
            Some(request) => request.clone(),
            None if matches!(record.cause, Cause::Schedule { .. }) => LaunchRequest {
                routine: routine.id.clone(),
                project_dir: routine.project_dir.clone(),
                wish: routine.wish.clone(),
                cause: record.cause.clone(),
            },
            None => {
                return Err(Failure::new(
                    "missing_launch_context",
                    "Original event launch request is unavailable",
                ))
            }
        };
        state.retried.insert(key);
        Ok(request)
    })??;
    run(
        store,
        clock.now_ms(),
        request,
        launcher,
        if routine.enabled { approval } else { &DenyAll },
    )
}

pub fn due(routine: &Routine, last_due_ms: Option<i64>, now_ms: i64) -> Option<i64> {
    let schedule = routine.schedule.as_ref()?;
    if schedule.every_minutes == 0 || now_ms < schedule.start_ms {
        return None;
    }
    let start = i128::from(schedule.start_ms);
    let interval = i128::from(schedule.every_minutes) * 60_000;
    let latest = start + ((i128::from(now_ms) - start) / interval) * interval;
    let latest = i64::try_from(latest).ok()?;
    if last_due_ms.is_some_and(|last| latest <= last) {
        None
    } else {
        Some(latest)
    }
}
pub fn tick(
    store: &Store,
    clock: &dyn Clock,
    events: &[Event],
    launcher: &dyn WishLauncher,
    approval: &dyn PersonApproval,
) -> Res<Vec<LaunchRecord>> {
    tick_while(store, clock, events, launcher, approval, || true)
}

pub(crate) fn tick_while(
    store: &Store,
    clock: &dyn Clock,
    events: &[Event],
    launcher: &dyn WishLauncher,
    approval: &dyn PersonApproval,
    mut keep_going: impl FnMut() -> bool,
) -> Res<Vec<LaunchRecord>> {
    let now = clock.now_ms();
    let mut records = Vec::new();
    for routine in store.routines()?.into_iter().filter(|r| r.enabled) {
        if !keep_going() {
            break;
        }
        let builtin = followup::builtin(&routine.id);
        let services = || {
            launcher
                .followup_services()
                .map(|services| services.run(store, clock, approval))
                .ok_or_else(|| {
                    Failure::new(
                        "routine_runtime_unavailable",
                        "built-in routine runtime is not configured",
                    )
                })
        };
        let scheduled = store.update_state(|state| {
            let slot = due(&routine, state.last_due_ms.get(&routine.id).copied(), now)?;
            state.last_due_ms.insert(routine.id.clone(), slot);
            Some(slot)
        })?;
        if let Some(due_ms) = scheduled {
            let request = LaunchRequest {
                routine: routine.id.clone(),
                project_dir: routine.project_dir.clone(),
                wish: routine.wish.clone(),
                cause: Cause::Schedule { due_ms },
            };
            if builtin {
                let result = services().and_then(|run| match routine.id.as_str() {
                    "maintain-verify" => run
                        .work
                        .maintenance_directory(&routine.project_dir)
                        .and_then(|dir| run.begin_maintenance(&routine, &dir)),
                    "laya-distill" => run
                        .distill(&format!("slot:{due_ms}"))
                        .map(|_| format!("distill:{due_ms}")),
                    _ => Err(Failure::new(
                        "invalid_schedule",
                        "this built-in requires an issue event",
                    )),
                });
                records.push(append(store, now, request, result_outcome(result))?);
            } else {
                records.push(run(store, now, request, launcher, approval)?);
            }
        }
        if routine.id == "repro" {
            if let Ok(run) = services() {
                for (source, result) in run.poll_project(&routine)? {
                    let request = LaunchRequest {
                        routine: routine.id.clone(),
                        project_dir: routine.project_dir.clone(),
                        wish: routine.wish.clone(),
                        cause: Cause::Event {
                            id: source.event_id,
                            kind: super::EventKind::GithubIssue,
                            url: format!(
                                "https://github.com/{}/issues/{}",
                                source.issue.repo, source.issue.number
                            ),
                        },
                    };
                    records.push(append(store, now, request, result_outcome(result))?);
                }
            }
        }
        for event in events.iter().filter(|event| {
            routine.triggers.iter().any(|trigger| {
                trigger.kind == event.kind && trigger.repo.eq_ignore_ascii_case(&event.repo)
            })
        }) {
            let key = format!("{}/{}", routine.id, event.id);
            if !store.update_state(|state| state.seen.insert(key))? {
                continue;
            }
            let request = LaunchRequest {
                routine: routine.id.clone(),
                project_dir: routine.project_dir.clone(),
                wish: format!("{}\n\n{}\n{}", routine.wish, event.title, event.url),
                cause: Cause::Event {
                    id: event.id.clone(),
                    kind: event.kind.clone(),
                    url: event.url.clone(),
                },
            };
            if builtin {
                let result = services().and_then(|run| match routine.id.as_str() {
                    "triage" => run
                        .begin_triage(&routine, event)
                        .map(|source| source.event_id),
                    "repro" => run
                        .begin_repro(&routine, event, i64::MAX)
                        .map(|source| format!("watch:{}", source.event_id)),
                    _ => Err(Failure::new(
                        "invalid_trigger",
                        "this built-in requires a schedule",
                    )),
                });
                records.push(append(store, now, request, result_outcome(result))?);
            } else {
                records.push(run(store, now, request, launcher, approval)?);
            }
        }
    }
    Ok(records)
}
fn run(
    store: &Store,
    now: i64,
    request: LaunchRequest,
    launcher: &dyn WishLauncher,
    approval: &dyn PersonApproval,
) -> Res<LaunchRecord> {
    if let Some(playbook) = crate::playbook::classify(&request.wish, "routine") {
        if let Err(error) = followup::check_playbook(crate::playbook::id(playbook)) {
            return append(store, now, request, result_outcome(Err(error)));
        }
    }
    let serialized =
        serde_json::to_vec(&request).map_err(|e| Failure::new("json", e.to_string()))?;
    let approval_request = ApprovalRequest {
        subject: format!("routine:{}", request.routine),
        action: "launch_wish".into(),
        summary: request.wish.clone(),
        digest: sha256_hex(&serialized),
    };
    let outcome = match approval.decide(&approval_request) {
        Decision::Denied => Outcome::Denied,
        Decision::Approved => match launcher.launch(&request) {
            Ok(id) => Outcome::Launched { id },
            Err(error) => Outcome::Failed {
                message: error.to_string(),
            },
        },
    };
    append(store, now, request, outcome)
}

fn result_outcome(result: Res<String>) -> Outcome {
    match result {
        Ok(id) => Outcome::Launched { id },
        Err(error) if error.kind == "denied" => Outcome::Denied,
        Err(error) => Outcome::Failed {
            message: error.to_string(),
        },
    }
}

fn append(store: &Store, now: i64, request: LaunchRequest, outcome: Outcome) -> Res<LaunchRecord> {
    let record = LaunchRecord {
        routine: request.routine.clone(),
        cause: request.cause.clone(),
        outcome,
        at_ms: now,
    };
    store.update_state(|state| {
        state.launch_requests.insert(state.log.len(), request);
        state.log.push(record.clone());
    })?;
    Ok(record)
}
