//! Where a session's records are: its stream logs, its goal and its Claude transcript.
//!
//! A log's session is in its first lines, which stay as the log grows, so what reading a log told
//! is kept while the log's listing shows it unchanged. Asking for one session reads only the logs
//! not seen before and looks only for that session's transcript (AM-2026-12-02-252: the desktop
//! asks for one session's ledger per engine tick).

use super::{entries_with_suffix, gemini, io_failure, scan, transcript_dir_name, Locations, Run};
use crate::base::{self, read_view::Stamp, Failure, Res};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

#[cfg(test)]
thread_local! {
    static IDENTITY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TRANSCRIPT_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Counts reading a log to learn its session.
fn note_identity_read() {
    #[cfg(test)]
    IDENTITY_READS.set(IDENTITY_READS.get() + 1);
}
/// The logs read for their session and the transcripts looked for since the last call.
#[cfg(test)]
pub(super) fn take_test_reads() -> (usize, usize) {
    (IDENTITY_READS.replace(0), TRANSCRIPT_LOOKUPS.replace(0))
}

pub(super) fn find_transcript(
    projects: &Path,
    session: &str,
    cwd: Option<&str>,
) -> Res<Option<PathBuf>> {
    #[cfg(test)]
    TRANSCRIPT_LOOKUPS.set(TRANSCRIPT_LOOKUPS.get() + 1);
    let name = format!("{session}.jsonl");
    if let Some(cwd) = cwd {
        let path = projects.join(transcript_dir_name(cwd)).join(&name);
        if crate::storage::archive::exists(&path) {
            return Ok(Some(path));
        }
    }
    let reader = match std::fs::read_dir(projects) {
        Ok(reader) => reader,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_failure(projects, e)),
    };
    let mut dirs = Vec::new();
    for entry in reader {
        dirs.push(entry.map_err(|e| io_failure(projects, e))?.path());
    }
    dirs.sort();
    Ok(dirs
        .into_iter()
        .map(|d| d.join(&name))
        .find(|p| crate::storage::archive::exists(p)))
}

/// What a log says about itself: its session, the directory it ran in, and whether it is a
/// Gemini log.
#[derive(Clone)]
struct Identity {
    session: String,
    cwd: Option<String>,
    gemini: bool,
}

/// Each log's identity with the log's stamp when it was read. Only logs that had settled when
/// read are kept, so any later change to one shows in its stamp; logs gone from their directory
/// are dropped when that directory is listed.
static KNOWN: Mutex<BTreeMap<PathBuf, (Stamp, Identity)>> = Mutex::new(BTreeMap::new());

fn identify(log: &Path) -> Option<Identity> {
    note_identity_read();
    let gemini = gemini::identity(log);
    let is_gemini = gemini.is_some();
    let (session, cwd) = scan::log_identity(log).or(gemini)?;
    Some(Identity {
        session,
        cwd,
        gemini: is_gemini,
    })
}

/// Every log in `dir`, in `list` order, with its identity when it has one.
fn identities(dir: &Path) -> Res<Vec<(PathBuf, Option<Identity>)>> {
    let listed = match crate::storage::archive::list_listed(dir, ".jsonl") {
        Ok(listed) => listed,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(io_failure(dir, e)),
    };
    let read_at = SystemTime::now();
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let present: HashSet<&Path> = listed.iter().map(|entry| entry.path.as_path()).collect();
    known.retain(|path, _| path.parent() != Some(dir) || present.contains(path.as_path()));
    Ok(listed
        .iter()
        .map(|entry| {
            let stamp = Stamp::of(&entry.metadata);
            if let Some((seen, identity)) = known.get(&entry.path) {
                if *seen == stamp {
                    return (entry.path.clone(), Some(identity.clone()));
                }
            }
            let identity = identify(&entry.path);
            match &identity {
                Some(identity) if stamp.settled_at(read_at) => {
                    known.insert(entry.path.clone(), (stamp, identity.clone()));
                }
                _ => {
                    known.remove(&entry.path);
                }
            }
            (entry.path.clone(), identity)
        })
        .collect())
}

fn goal_cwd(goal: &Path) -> Option<String> {
    crate::storage::archive::read(goal)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| v["cwd"].as_str().map(str::to_owned))
}

pub(super) fn discover(locations: &Locations) -> Res<BTreeMap<String, Run>> {
    let mut runs = BTreeMap::<String, Run>::new();
    for (log, identity) in identities(&locations.home.join("logs"))? {
        let Some(identity) = identity else {
            continue;
        };
        let run = runs.entry(identity.session).or_default();
        run.cwd = run.cwd.take().or(identity.cwd);
        run.touch(&log);
        if identity.gemini {
            run.gemini_logs.push(log.clone());
        }
        run.logs.push(log);
    }
    for goal in entries_with_suffix(&locations.home.join("goals"), ".json")? {
        let Some(session) = goal.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let run = runs.entry(session.to_owned()).or_default();
        run.cwd = run.cwd.take().or(goal_cwd(&goal));
        run.touch(&goal);
    }
    for (session, run) in &mut runs {
        run.transcript = find_transcript(&locations.projects, session, run.cwd.as_deref())?;
        if let Some(transcript) = run.transcript.clone() {
            run.touch(&transcript);
        }
    }
    Ok(runs)
}

/// One session's records as `discover` gives them for it: its logs in listing order, the
/// directory its first log names or else its goal, and its transcript. Its activity is left
/// unread: only the search for the latest run compares it.
fn session_run(locations: &Locations, session: &str) -> Res<Run> {
    let mut run = Run::default();
    for (log, identity) in identities(&locations.home.join("logs"))? {
        let Some(identity) = identity.filter(|identity| identity.session == session) else {
            continue;
        };
        run.cwd = run.cwd.take().or(identity.cwd);
        if identity.gemini {
            run.gemini_logs.push(log.clone());
        }
        run.logs.push(log);
    }
    let goal = entries_with_suffix(&locations.home.join("goals"), ".json")?
        .into_iter()
        .find(|goal| goal.file_stem().and_then(|s| s.to_str()) == Some(session));
    if let Some(goal) = goal {
        run.cwd = run.cwd.take().or(goal_cwd(&goal));
    }
    run.transcript = find_transcript(&locations.projects, session, run.cwd.as_deref())?;
    Ok(run)
}

pub(super) fn locate(locations: &Locations, session: Option<&str>) -> Res<(String, Run)> {
    let Some(session) = session else {
        return discover(locations)?
            .into_iter()
            .filter(|(_, run)| run.has_records())
            .max_by_key(|(_, run)| run.activity)
            .ok_or_else(|| {
                Failure::new("not_found", "no runs found; name one with --session <id>")
            });
    };
    base::require_slug("session", session)?;
    let run = session_run(locations, session)?;
    if run.has_records() {
        return Ok((session.to_owned(), run));
    }
    let transcript = find_transcript(&locations.projects, session, None)?
        .ok_or_else(|| Failure::new("not_found", format!("no records for session {session}")))?;
    Ok((
        session.to_owned(),
        Run {
            transcript: Some(transcript),
            ..Run::default()
        },
    ))
}
