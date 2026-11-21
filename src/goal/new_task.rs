use super::{Goal, fresh, io_error, load, lock, path, progress, required, save};
use crate::base::{self, Failure, Res};
use crate::storage::{Owner, ledger::normalize, worktree};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Handoff {
    parked: Goal,
    next: Goal,
    interjection_id: Option<String>,
    receipt_required: bool,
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

pub(crate) fn worktree_root(cwd: &Path) -> Res<Option<&Path>> {
    for dir in cwd.ancestors() {
        match fs::metadata(dir.join(".git")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_error(e)),
            Ok(meta) if meta.is_dir() => return Ok(None),
            Ok(_) => {
                if worktree::common_dir(dir)?.is_none() {
                    return Err(Failure::new("git", format!("cannot resolve {}", dir.display())));
                }
                return Ok(worktree::is_linked_worktree(dir)?.then_some(dir));
            }
        }
    }
    Ok(None)
}

fn git(cwd: &Path, args: &[&str]) -> Res<Vec<u8>> {
    let out = base::proc::cmd("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .map_err(|e| Failure::new("git", e.to_string()))?;
    if !out.status.success() {
        return Err(Failure::new("git", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout)
}

fn ensure_checkout(home: &Path, store: &Path, source: Option<&str>, next: &mut Goal) -> Res<()> {
    let Some(cwd) = source.map(Path::new) else {
        return Ok(());
    };
    match fs::metadata(cwd) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !cwd.is_absolute() => return Ok(()),
        Err(e) => return Err(io_error(e)),
        Ok(meta) if !meta.is_dir() => {
            return Err(io_error("goal working directory is not a directory"));
        }
        Ok(_) => {}
    }
    let cwd = fs::canonicalize(cwd).map_err(io_error)?;
    let Some(root) = worktree_root(&cwd)? else {
        return Ok(());
    };
    let checkout = store.join("worktree");
    let checkout_path = checkout
        .to_str()
        .ok_or_else(|| io_error("worktree path is not UTF-8"))?;
    let exists = match fs::symlink_metadata(&checkout) {
        Ok(meta) if meta.is_dir() => true,
        Ok(_) => return Err(io_error("new_task worktree path is occupied")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(io_error(e)),
    };
    if !exists {
        git(root, &["worktree", "add", "--detach", "--", checkout_path, "HEAD"])?;
    }
    let same_repo = worktree::common_dir(root)?
        .zip(worktree::common_dir(&checkout)?)
        .is_some_and(|(a, b)| normalize(&a) == normalize(&b));
    if !same_repo || worktree_root(&checkout)? != Some(checkout.as_path()) {
        return Err(Failure::new(
            "git",
            "new_task checkout is not a linked worktree of the original repository",
        ));
    }
    if exists
        && !git(&checkout, &["status", "--porcelain", "--untracked-files=normal"])?.is_empty()
    {
        return Err(Failure::new("git", "new_task checkout has uncommitted changes"));
    }
    let owner = Owner {
        project: next.project.clone().ok_or_else(|| io_error("new_task has no project"))?,
        wish: next.wish_id.clone(),
    };
    worktree::register_engine(home, &checkout, &owner)?
        .ok_or_else(|| Failure::new("git", "new_task checkout disappeared"))?;
    next.cwd = Some(checkout_path.into());
    Ok(())
}

fn prepare(home: &Path, session: &str, mut parked: Goal, receipt_required: bool) -> Res<Handoff> {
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
    })
}

type Recorder<'a> = dyn Fn(&Goal, &str, &Goal) -> Res<()> + 'a;

pub(crate) fn switch_task(
    home: &Path,
    session: &str,
    record: Option<&Recorder<'_>>,
) -> Res<Goal> {
    let _lock = lock(home)?;
    let current = required(home, session)?;
    let file = path(home, session)?.with_extension("new-task");
    let mut handoff = match read(&file)? {
        Some(handoff) if handoff.parked.wish_id == current.wish_id => handoff,
        Some(handoff)
            if handoff.next.wish_id == current.wish_id && current.interjection.is_none() =>
        {
            return Ok(current);
        }
        _ => {
            check_pending(home, session, &current)?;
            let handoff = prepare(home, session, current, record.is_some())?;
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
    ensure_checkout(home, &store, handoff.parked.cwd.as_deref(), &mut handoff.next)?;
    progress::clear(home, session)?;
    if let Some((id, record)) = receipt {
        record(&handoff.parked, id, &handoff.next)?;
    }
    save(home, prior, &handoff.parked)?;
    save(home, session, &handoff.next)?;
    Ok(handoff.next)
}
