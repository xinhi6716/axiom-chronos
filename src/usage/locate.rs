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
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Counts reading a log to learn its session.
fn note_identity_read() {
    #[cfg(test)]
    IDENTITY_READS.set(IDENTITY_READS.get() + 1);
}
/// Counts listing a directory of the home.
fn note_listing() {
    #[cfg(test)]
    LISTINGS.set(LISTINGS.get() + 1);
}
/// The logs read for their session, the transcripts looked for and the home's directories listed
/// since the last call.
#[cfg(test)]
pub(super) fn take_test_reads() -> (usize, usize, usize) {
    (IDENTITY_READS.replace(0), TRANSCRIPT_LOOKUPS.replace(0), LISTINGS.replace(0))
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

/// Each log's identity, or that it has none, with the log's stamp when it was read. Only logs
/// that had settled when read, and whose reading was final, are kept, so any later change to one
/// shows in its stamp; logs gone from their directory are dropped when that directory is listed.
static KNOWN: Mutex<BTreeMap<PathBuf, (Stamp, Option<Identity>)>> = Mutex::new(BTreeMap::new());

/// What reading the log told, and whether that is final while its stamp stays: the log could be
/// read, and it named its session, or it is archived, or no writer holds it. A writer that holds a
/// log may still add the init line, and NTFS lists a held log as a reader last saw it, so its
/// stamp would not show the line (AM-2026-12-02-256 (1)). A failed read says nothing of the log.
fn identify(log: &Path, archived: bool) -> (Option<Identity>, bool) {
    note_identity_read();
    let bytes = crate::storage::archive::read(log).ok();
    let gemini = gemini::identity_in(log, bytes.as_deref());
    let is_gemini = gemini.is_some();
    let identity = bytes
        .as_deref()
        .and_then(scan::log_identity_in)
        .or(gemini)
        .map(|(session, cwd)| Identity {
            session,
            cwd,
            gemini: is_gemini,
        });
    let last = bytes.is_some()
        && (identity.is_some()
            || archived
            || matches!(crate::storage::archive::metadata_unless_held(log), Ok(Some(_))));
    (identity, last)
}

/// Every log in `dir`, in `list` order, with its identity when it has one.
fn identities(dir: &Path) -> Res<Vec<(PathBuf, Option<Identity>)>> {
    note_listing();
    let listed = match crate::storage::archive::list_listed(dir, ".jsonl") {
        Ok(listed) => listed,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(io_failure(dir, e)),
    };
    let read_at = SystemTime::now();
    let stamps: Vec<Stamp> = listed.iter().map(|entry| Stamp::of(&entry.metadata)).collect();
    // What is known is taken under the lock; the logs not known are read without holding it.
    let kept: Vec<Option<Option<Identity>>> = {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let present: HashSet<&Path> = listed.iter().map(|entry| entry.path.as_path()).collect();
        known.retain(|path, _| path.parent() != Some(dir) || present.contains(path.as_path()));
        listed
            .iter()
            .zip(&stamps)
            .map(|(entry, stamp)| {
                let (seen, identity) = known.get(&entry.path)?;
                (seen == stamp).then(|| identity.clone())
            })
            .collect()
    };
    let mut read = Vec::new();
    let out = listed
        .iter()
        .zip(stamps)
        .zip(kept)
        .map(|((entry, stamp), kept)| {
            let identity = kept.unwrap_or_else(|| {
                let (identity, last) = identify(&entry.path, entry.archived);
                read.push((entry.path.clone(), stamp, identity.clone(), last));
                identity
            });
            (entry.path.clone(), identity)
        })
        .collect();
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    for (path, stamp, identity, last) in read {
        if last && stamp.settled_at(read_at) {
            known.insert(path, (stamp, identity));
        } else {
            known.remove(&path);
        }
    }
    Ok(out)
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
    // The session's goal is found by its name, plain or archived, without listing every goal.
    if run.cwd.is_none() {
        run.cwd = goal_cwd(&locations.home.join("goals").join(format!("{session}.json")));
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
