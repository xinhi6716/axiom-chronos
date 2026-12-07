use crate::base::{self, read_view, Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const MODULE_CLAIMED: &str = "module_claimed";
pub const MODULE_RELEASED: &str = "module_released";
pub const MODULE_VERIFIED: &str = "module_verified";
pub const UNIT_STATE: &str = "unit_state";
pub const ACTIVITY_START: &str = "activity_start";
pub const ACTIVITY_FINISH: &str = "activity_finish";
pub const HEARTBEAT: &str = "heartbeat";
pub const PERSON_REQUEST: &str = "person_request";
pub const PERSON_REQUEST_RESOLVED: &str = "person_request_resolved";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub ts: String,
    pub ts_ms: i64,
    pub kind: String,
    pub wish: String,
    pub module: Option<String>,
    pub unit: Option<String>,
    #[serde(default)]
    pub data: Value,
}

pub(crate) fn person_request_resolution(log: &[Event], seq: u64) -> Option<&Event> {
    log.iter().find(|event| event.kind == PERSON_REQUEST_RESOLVED
        && event.data["request_seq"].as_u64() == Some(seq))
}

pub(crate) fn fix_rounds_request<'a>(log: &'a [Event], unit: &str, premise: &Value) -> Option<&'a Event> {
    fix_rounds_request_for(log, unit, premise, None)
}

pub(crate) fn fix_rounds_request_for<'a>(log: &'a [Event], unit: &str, premise: &Value, report: Option<&Value>) -> Option<&'a Event> {
    let request = log.iter().rfind(|event| event.kind == PERSON_REQUEST
        && event.unit.as_deref() == Some(unit) && event.data["subject"] == unit
        && event.data["case"] == "fix_rounds" && event.data["premise"] == *premise
        && event.data.get("selfcheck_sha256") == report)?;
    Some(person_request_resolution(log, request.seq).unwrap_or(request))
}

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}
fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", message)
}
pub(crate) struct EventLock { store: PathBuf, _guard: base::locks::FileGuard }
pub(crate) fn lock_within(store: &Path, op: &str, deadline: Instant) -> Res<EventLock> {
    fs::create_dir_all(store).map_err(io)?;
    let guard = base::locks::file(&store.join("events.lock"), base::locks::Rank::Events, op, deadline)?;
    Ok(EventLock { store: store.to_owned(), _guard: guard })
}
pub(crate) fn try_lock(store: &Path, op: &str) -> Res<EventLock> {
    let guard = base::locks::try_file(&store.join("events.lock"), base::locks::Rank::Events, op)?;
    Ok(EventLock { store: store.to_owned(), _guard: guard })
}
impl EventLock {
    pub(crate) fn verified_once(&self, module: &str, attempt: &str) -> Res<()> {
        let (events, len) = load(&self.store)?;
        if !events.iter().any(|e| e.kind == MODULE_VERIFIED && e.module.as_deref() == Some(module) && e.data["attempt"] == attempt) {
            append_locked(&self.store, &events, len, MODULE_VERIFIED, Some(module), None, json!({"attempt":attempt}))?;
        }
        Ok(())
    }
}
// Return the length of the valid prefix too, so an interrupted append can be repaired.
fn parse(bytes: &[u8]) -> Res<(Vec<Event>, usize)> {
    let mut events = Vec::new();
    let mut offset = 0;
    for part in bytes.split_inclusive(|b| *b == b'\n') {
        let end = offset + part.len();
        if !part.ends_with(b"\n") {
            break;
        }
        match serde_json::from_slice::<Event>(&part[..part.len() - 1]) {
            Ok(event) => events.push(event),
            Err(_) if end == bytes.len() => break,
            Err(e) => return Err(invalid(format!("invalid event: {e}"))),
        }
        offset = end;
    }
    Ok((events, offset))
}
#[cfg(test)]
thread_local! { static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
pub(crate) fn take_test_reads() -> usize { READS.replace(0) }

fn load(store: &Path) -> Res<(Vec<Event>, usize)> {
    #[cfg(test)]
    READS.set(READS.get() + 1);
    let path = store.join("events.jsonl");
    let Some(cached) = read_view::take::<Log>(&path) else {
        return match fs::read(&path) {
            Ok(bytes) => parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((vec![], 0)),
            Err(e) => Err(io(e)),
        };
    };
    let log = refresh(&path, cached)?;
    let loaded = (log.events.clone(), log.valid_len);
    read_view::put(&path, log);
    Ok(loaded)
}

struct Log {
    events: Vec<Event>,
    valid_len: usize,
    stamp: Option<read_view::Stamp>,
}

// The log only grows past its valid prefix, so a changed file is read from where the view stopped.
fn refresh(path: &Path, cached: Option<Log>) -> Res<Log> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Log { events: vec![], valid_len: 0, stamp: None });
        }
        Err(e) => return Err(io(e)),
    };
    let stamp = read_view::Stamp::of(&file.metadata().map_err(io)?);
    let mut log = match cached {
        Some(log) if log.stamp.as_ref() == Some(&stamp) && stamp.len == log.valid_len as u64 => return Ok(log),
        Some(log) if stamp.len >= log.valid_len as u64 => log,
        _ => Log { events: vec![], valid_len: 0, stamp: None },
    };
    file.seek(SeekFrom::Start(log.valid_len as u64)).map_err(io)?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).map_err(io)?;
    let (more, used) = parse(&tail)?;
    log.events.extend(more);
    log.valid_len = log
        .valid_len
        .checked_add(used)
        .ok_or_else(|| invalid("event log length overflow"))?;
    log.stamp = Some(stamp);
    Ok(log)
}

fn update<T>(store: &Path, operation: &str, write: impl FnOnce(&mut Log) -> Res<T>) -> Res<T> {
    let path = store.join("events.jsonl");
    // Validate the existing prefix before contending with other writers. Under
    // the fence, refresh only the suffix that arrived since that read.
    let log = refresh(&path, read_view::take::<Log>(&path).flatten())?;
    let _lock = lock_within(store, operation, base::locks::Rank::Events.deadline())?;
    let mut log = refresh(&path, Some(log))?;
    let result = write(&mut log);
    read_view::put(&path, log);
    result
}

fn append_locked(
    store: &Path,
    events: &[Event],
    valid_len: usize,
    kind: &str,
    module: Option<&str>,
    unit: Option<&str>,
    data: Value,
) -> Res<Event> {
    let seq = events.last().map_or(Ok(1), |e| {
        e.seq
            .checked_add(1)
            .ok_or_else(|| invalid("event sequence overflow"))
    })?;
    let ts_ms = super::clock::event_ms_locked(store, events)?;
    let ts = super::iso_ms(ts_ms);
    let event = Event {
        seq,
        ts,
        ts_ms,
        kind: kind.into(),
        wish: super::wish_of_store(store),
        module: module.map(str::to_owned),
        unit: unit.map(str::to_owned),
        data,
    };
    let mut line = serde_json::to_vec(&event).map_err(|e| invalid(e.to_string()))?;
    line.push(b'\n');
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(store.join("events.jsonl"))
        .map_err(io)?;
    if f.metadata().map_err(io)?.len() != valid_len as u64 {
        f.set_len(valid_len as u64).map_err(io)?;
    }
    f.seek(SeekFrom::End(0)).map_err(io)?;
    if f.write(&line).map_err(io)? != line.len() {
        return Err(io(std::io::Error::new(
            std::io::ErrorKind::WriteZero,
            "incomplete event write",
        )));
    }
    Ok(event)
}
pub fn append_event(
    store: &Path,
    kind: &str,
    module: Option<&str>,
    unit: Option<&str>,
    data: Value,
) -> Res<Event> {
    update(store, kind, |log| append_locked(store, &log.events, log.valid_len, kind, module, unit, data))
}
pub fn append_if(
    store: &Path,
    kind: &str,
    module: Option<&str>,
    unit: Option<&str>,
    data: Value,
    pred: impl FnOnce(&[Event]) -> Res<()>,
) -> Res<Event> {
    update(store, kind, |log| {
        pred(&log.events)?;
        append_locked(store, &log.events, log.valid_len, kind, module, unit, data)
    })
}

#[cfg(test)]
mod compare_append_tests {
    use super::*;
    #[test]
    fn heartbeat_checks_the_event_prefix_before_waiting_for_the_writer() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        fs::write(store.join("events.jsonl"), b"broken prefix\nbroken tail\n").unwrap();
        let lock = File::create(store.join("events.lock")).unwrap();
        lock.lock().unwrap();
        let error = base::locks::with_test_tick(Duration::from_millis(2), || heartbeat(store))
            .unwrap_err();
        assert_eq!(error.kind, "invalid_argument",
            "prefix validation must not wait for a contended event writer: {error:?}");
    }

    #[test]
    fn append_rechecks_a_repaired_tail_even_with_the_same_file_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        let first = append_event(store, "first", None, None, json!({})).unwrap();
        let mut second = first.clone();
        second.seq = 2;
        second.kind = "second".into();
        let mut line = serde_json::to_vec(&second).unwrap();
        line.push(b'\n');
        let mut torn = line.clone();
        torn[0] = b'!';
        let path = store.join("events.jsonl");
        let mut file = OpenOptions::new().read(true).write(true).open(&path).unwrap();
        let prefix = file.seek(SeekFrom::End(0)).unwrap();
        file.write_all(&torn).unwrap();
        let stamp = file.metadata().unwrap().modified().unwrap();
        let _view = read_view::open();
        assert_eq!(read_events(store, 0).unwrap(), [first]);
        file.seek(SeekFrom::Start(prefix)).unwrap();
        file.write_all(&line).unwrap();
        file.set_times(fs::FileTimes::new().set_modified(stamp)).unwrap();
        drop(file);

        let third = append_event(store, "third", None, None, json!({})).unwrap();
        assert_eq!(third.seq, 3, "repair under a coarse file stamp must not lose a complete foreign row");
        assert_eq!(read_events(store, 1).unwrap(), [second, third]);
    }

    #[test]
    fn predicate_checks_history_before_append() {
        let dir = tempfile::tempdir().unwrap();
        append_event(dir.path(), "first", None, None, json!({})).unwrap();
        let result = append_if(dir.path(), "second", None, None, json!({}), |events| {
            assert_eq!(events.len(), 1);
            Err(Failure::new("conflict", "already present"))
        });
        assert_eq!(result.unwrap_err().kind, "conflict");
        assert_eq!(read_events(dir.path(), 0).unwrap().len(), 1);
        let event = append_if(dir.path(), "second", None, None, json!({}), |events| {
            assert_eq!(events[0].kind, "first");
            Ok(())
        })
        .unwrap();
        assert_eq!(event.seq, 2);
    }
    #[test]
    fn concurrent_predicates_allow_only_one_append() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    append_if(&path, "once", None, None, json!({}), |events| {
                        if events.iter().any(|event| event.kind == "once") {
                            Err(Failure::new("conflict", "already appended"))
                        } else {
                            Ok(())
                        }
                    })
                })
            })
            .collect();
        assert_eq!(
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .filter(|r| r.is_ok())
                .count(),
            1
        );
        assert_eq!(read_events(dir.path(), 0).unwrap().len(), 1);
    }
}
pub fn read_events(store: &Path, after: u64) -> Res<Vec<Event>> {
    Ok(load(store)?
        .0
        .into_iter()
        .filter(|e| e.seq > after)
        .collect())
}
pub fn last_seq(store: &Path) -> Res<u64> {
    Ok(load(store)?.0.last().map_or(0, |e| e.seq))
}
pub fn wait_events(store: &Path, after: u64, timeout: Duration) -> Res<Vec<Event>> {
    let start = Instant::now();
    loop {
        let rows = read_events(store, after)?;
        if !rows.is_empty() || start.elapsed() >= timeout {
            return Ok(rows);
        }
        std::thread::sleep(
            timeout
                .saturating_sub(start.elapsed())
                .min(Duration::from_millis(100)),
        );
    }
}
#[derive(Serialize, Clone, Debug)]
pub struct Activity {
    pub id: String,
    pub module: String,
    pub actor: String,
    pub phase: String,
    pub started_at: String,
}
fn activities(events: &[Event]) -> Vec<Activity> {
    let mut open: Vec<Activity> = Vec::new();
    for e in events {
        let Some(id) = e.data.get("activity").and_then(Value::as_str) else {
            continue;
        };
        if e.kind == ACTIVITY_START {
            if let (Some(module), Some(actor), Some(phase)) = (
                e.module.as_ref(),
                e.data.get("actor").and_then(Value::as_str),
                e.data.get("phase").and_then(Value::as_str),
            ) {
                open.push(Activity {
                    id: id.into(),
                    module: module.clone(),
                    actor: actor.into(),
                    phase: phase.into(),
                    started_at: e.ts.clone(),
                });
            }
        } else if e.kind == ACTIVITY_FINISH {
            open.retain(|a| a.id != id);
        }
    }
    open
}
fn validate(actor: &str, phase: &str) -> Res<()> {
    if !["core", "dispatcher"].contains(&actor) || !["brief", "review", "decide"].contains(&phase) {
        return Err(invalid("invalid actor or phase"));
    }
    Ok(())
}
fn validate_outcome(outcome: &str) -> Res<()> {
    if !["finished", "cancelled", "failed", "exit"].contains(&outcome) {
        return Err(invalid("invalid outcome"));
    }
    Ok(())
}
pub fn activity_start(store: &Path, module: &str, actor: &str, phase: &str) -> Res<Event> {
    validate(actor, phase)?;
    update(store, ACTIVITY_START, |log| {
        let seq = log.events.last().map_or(Ok(1), |e| {
            e.seq
                .checked_add(1)
                .ok_or_else(|| invalid("event sequence overflow"))
        })?;
        append_locked(
            store,
            &log.events,
            log.valid_len,
            ACTIVITY_START,
            Some(module),
            None,
            json!({"activity": format!("a{seq}"), "actor": actor, "phase": phase}),
        )
    })
}
pub fn activity_finish(
    store: &Path,
    module: &str,
    actor: &str,
    phase: &str,
    id: Option<&str>,
    outcome: &str,
) -> Res<Option<Event>> {
    validate(actor, phase)?;
    validate_outcome(outcome)?;
    update(store, ACTIVITY_FINISH, |log| {
        let open = activities(&log.events);
        let selected = open.iter().rev().find(|a| {
            a.module == module && a.actor == actor && a.phase == phase && id.is_none_or(|id| a.id == id)
        });
        selected
            .map(|a| {
                append_locked(
                    store,
                    &log.events,
                    log.valid_len,
                    ACTIVITY_FINISH,
                    Some(module),
                    None,
                    json!({"activity": a.id, "actor": actor, "phase": phase, "outcome": outcome}),
                )
            })
            .transpose()
    })
}
pub fn open_activities(store: &Path) -> Res<Vec<Activity>> {
    Ok(activities(&load(store)?.0))
}
pub fn close_open_activities(
    store: &Path,
    module: Option<&str>,
    outcome: &str,
) -> Res<Vec<String>> {
    validate_outcome(outcome)?;
    update(store, "close activities", |log| {
        let open = activities(&log.events);
        let mut ids = Vec::new();
        for a in open
            .into_iter()
            .filter(|a| module.is_none_or(|m| a.module == m))
        {
            let event = append_locked(
                store,
                &log.events,
                log.valid_len,
                ACTIVITY_FINISH,
                Some(&a.module),
                None,
                json!({"activity": a.id, "actor": a.actor, "phase": a.phase, "outcome": outcome}),
            )?;
            log.valid_len = usize::try_from(fs::metadata(store.join("events.jsonl")).map_err(io)?.len())
                .map_err(|_| invalid("event log length overflow"))?;
            ids.push(a.id);
            log.events.push(event);
        }
        Ok(ids)
    })
}
fn latest(events: &[Event]) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|e| e.kind != HEARTBEAT)
        .map(|e| e.ts.clone())
}
pub fn latest_activity_at(store: &Path) -> Res<Option<String>> {
    Ok(latest(&load(store)?.0))
}
pub fn heartbeat(store: &Path) -> Res<Event> {
    update(store, HEARTBEAT, |log| {
        let emitted_at = super::iso_ms(super::clock::event_ms_locked(store, &log.events)?);
        append_locked(
            store,
            &log.events,
            log.valid_len,
            HEARTBEAT,
            None,
            None,
            json!({"emitted_at": emitted_at, "latest_activity_at": latest(&log.events)}),
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressKind {
    WorkerStarted,
    CodexTurn,
    VerifyStart,
    VerifyEnd,
    MatrixStart,
    MatrixEnd,
}

impl ProgressKind {
    pub const ALL: [ProgressKind; 6] = [
        Self::WorkerStarted,
        Self::CodexTurn,
        Self::VerifyStart,
        Self::VerifyEnd,
        Self::MatrixStart,
        Self::MatrixEnd,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorkerStarted => "worker_started",
            Self::CodexTurn => "codex_turn",
            Self::VerifyStart => "verify_start",
            Self::VerifyEnd => "verify_end",
            Self::MatrixStart => "matrix_start",
            Self::MatrixEnd => "matrix_end",
        }
    }

    pub fn parse(s: &str) -> Option<ProgressKind> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == s)
    }
}

pub const WORKER_STARTED: &str = ProgressKind::WorkerStarted.as_str();
pub const CODEX_TURN: &str = ProgressKind::CodexTurn.as_str();
pub const VERIFY_START: &str = ProgressKind::VerifyStart.as_str();
pub const VERIFY_END: &str = ProgressKind::VerifyEnd.as_str();
pub const MATRIX_START: &str = ProgressKind::MatrixStart.as_str();
pub const MATRIX_END: &str = ProgressKind::MatrixEnd.as_str();

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub kind: ProgressKind,
    pub unit: String,
    pub attempt: Option<String>,
    pub detail: Value,
}

pub fn append_progress(store: &Path, p: &Progress) -> Res<Option<Event>> {
    append_event_within(store, p, base::locks::Rank::Events.deadline()).map(Some)
}

pub fn append_event_within(store: &Path, ev: &Progress, deadline: Instant) -> Res<Event> {
    let _guard = lock_within(store, ev.kind.as_str(), deadline)?;
    let (events, len) = load(store)?;
    append_locked(store, &events, len, ev.kind.as_str(), None, Some(&ev.unit), json!({"attempt":ev.attempt, "detail":ev.detail}))
}
