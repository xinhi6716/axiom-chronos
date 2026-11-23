use super::{Goal, fresh, io_error, load, lock, path, progress, required, save};
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Handoff {
    parked: Goal,
    next: Goal,
    interjection_id: Option<String>,
    receipt_required: bool,
    #[serde(default)]
    supervised: bool,
}

fn read(file: &Path) -> Res<Option<Handoff>> {
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(io_error),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

pub(crate) fn committed_switch(home: &Path, session: &str, store: &Path) -> Res<Option<Goal>> {
    let file = path(home, session)?.with_extension("new-task");
    let Some(handoff) = read(&file)? else {
        return Ok(None);
    };
    if handoff.next.wish_id.as_deref().is_none_or(|wish| store.ends_with(wish)) {
        return Ok(None);
    }
    Ok(load(home, session)?.filter(|current| current.wish_id == handoff.next.wish_id))
}

pub(super) fn supervised_pending(home: &Path, session: &str, current: &Goal) -> Res<bool> {
    let file = path(home, session)?.with_extension("new-task");
    Ok(read(&file)?.is_some_and(|handoff| handoff.supervised && handoff.parked.wish_id == current.wish_id))
}

pub(super) fn check_pending(home: &Path, session: &str, current: &Goal) -> Res<()> {
    let held = || Failure::new("held", "retry the pending new_task switch first");
    let file = path(home, session)?.with_extension("new-task");
    if read(&file)?.is_some_and(|handoff| handoff.parked.wish_id == current.wish_id) {
        return Err(held());
    }
    if current.wish_id.as_deref() != Some(session) {
        return Ok(());
    }
    for entry in fs::read_dir(home.join("goals")).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let file = entry.path();
        if !file.extension().is_some_and(|ext| ext == "new-task")
            || !entry.file_type().map_err(io_error)?.is_file()
        {
            continue;
        }
        let Some(source) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if read(&file)?.is_some_and(|handoff| handoff.parked.wish_id == current.wish_id)
            && load(home, source)?.is_some_and(|goal| goal.wish_id == current.wish_id)
        {
            return Err(held());
        }
    }
    Ok(())
}

fn prepare(
    home: &Path, session: &str, mut parked: Goal, receipt_required: bool, supervised_id: Option<&str>,
) -> Res<Handoff> {
    let pending = parked
        .interjection
        .take()
        .ok_or_else(|| Failure::new("invalid_argument", "no pending interjection"))?;
    let prior = parked
        .wish_id
        .as_deref()
        .ok_or_else(|| Failure::new("not_found", "wish has no id"))?;
    if !base::is_wish_id(prior) || prior == session || parked.project.is_none() {
        return Err(Failure::new(
            "invalid_argument",
            "new_task needs a project wish and an independent session id",
        ));
    }
    if let Some(id) = supervised_id {
        if pending.id.as_deref() != Some(id) {
            return Err(stale_decision());
        }
        let store = crate::orch::store_for_goal(home, &parked)?;
        let events = base::events::read_events(&store, 0)?;
        let resolved: HashSet<_> = events.iter()
            .filter(|event| event.kind == "decision_resolved")
            .filter_map(|event| event.data["id"].as_str()?.strip_prefix("steer-"))
            .collect();
        parked.queued.retain(|item| !item.id.as_deref().is_some_and(|id| resolved.contains(id)));
    }
    if !parked.queued.is_empty() || parked.batch.is_some() {
        return Err(Failure::new(
            "held",
            "resolve outstanding interjections or the live batch before switching tasks",
        ));
    }
    let mut next = fresh(home, &pending.prompt, parked.cwd.as_deref());
    next.project.clone_from(&parked.project);
    if let Some(index) = pending
        .amendment_index
        .filter(|&i| parked.amendments.get(i) == Some(&pending.prompt))
    {
        parked.amendments.remove(index);
    }
    parked.status = "waiting".into();
    parked.note = Some(format!(
        "Parked for {}. Resume from the pending decision in the original wish store.",
        next.wish_id.as_deref().unwrap()
    ));
    Ok(Handoff {
        parked,
        next,
        interjection_id: pending.id,
        receipt_required,
        supervised: supervised_id.is_some(),
    })
}

fn stale_decision() -> Failure {
    Failure::new("stale_interjection", "new_task does not match the pending interjection")
}

type Recorder<'a> = dyn Fn(&Goal, &str, &Goal) -> Res<()> + 'a;

pub(crate) fn switch_task(
    home: &Path,
    session: &str,
    record: Option<&Recorder<'_>>,
    supervised: Option<(&Path, &str)>,
) -> Res<Goal> {
    let mut guard = Some(lock(home)?);
    let current = required(home, session)?;
    let supervised_id = match supervised {
        Some((store, id)) if crate::orch::store_for_goal(home, &current)? == store => Some(id),
        Some(_) => return Err(stale_decision()),
        None => None,
    };
    let file = path(home, session)?.with_extension("new-task");
    let mut handoff = match read(&file)? {
        Some(handoff) if handoff.parked.wish_id == current.wish_id => {
            if handoff.supervised && supervised_id.is_none() {
                return Err(Failure::new("held", "the supervisor is preparing the new_task checkout"));
            }
            if supervised_id.is_some_and(|id| handoff.interjection_id.as_deref() != Some(id)) {
                return Err(stale_decision());
            }
            handoff
        }
        Some(handoff)
            if handoff.next.wish_id == current.wish_id && current.interjection.is_none() =>
        {
            return Ok(current);
        }
        _ => {
            check_pending(home, session, &current)?;
            let handoff = prepare(home, session, current, record.is_some(), supervised_id)?;
            base::atomic_write(&file, &serde_json::to_vec(&handoff).map_err(io_error)?)
                .map_err(io_error)?;
            handoff
        }
    };
    let prior = handoff
        .parked
        .wish_id
        .as_deref()
        .filter(|id| base::is_wish_id(id) && *id != session)
        .ok_or_else(|| {
            Failure::new("invalid_argument", "invalid prior wish in the new_task handoff")
        })?;
    let store = crate::orch::store_for_goal(home, &handoff.next)?;
    let receipt = match (handoff.interjection_id.as_deref(), record) {
        (Some(id), Some(record)) => Some((id, record)),
        (Some(_), None) if handoff.receipt_required => {
            return Err(Failure::new("held", "retry new_task through interjections"));
        }
        _ => None,
    };
    fs::create_dir_all(&store).map_err(io_error)?;
    if handoff.supervised {
        drop(guard.take());
    }
    crate::orch::wish_checkout::ensure_checkout(
        home, &store, handoff.parked.cwd.as_deref(), &mut handoff.next, handoff.supervised,
    )?;
    let _guard = match guard {
        Some(guard) => guard,
        None => {
            let guard = lock(home)?;
            let active = required(home, session)?;
            if active.wish_id == handoff.next.wish_id {
                return Ok(active);
            }
            if active.wish_id != handoff.parked.wish_id {
                return Err(stale_decision());
            }
            guard
        }
    };
    if handoff.supervised {
        super::write_land_policy(&store, false)?;
    }
    progress::clear(home, session)?;
    if let Some((id, record)) = receipt {
        record(&handoff.parked, id, &handoff.next)?;
    }
    save(home, prior, &handoff.parked)?;
    save(home, session, &handoff.next)?;
    Ok(handoff.next)
}
