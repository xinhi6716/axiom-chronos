use super::{io_error, text};
use crate::base::{self, events::Event, Failure, Res};
use serde_json::Value;
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{BufRead, BufReader, Seek, SeekFrom, Write},
    path::Path,
};

pub(super) struct FileLock(File);

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(super) fn try_lock(store: &Path, name: &str, busy: &str) -> Res<FileLock> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join(name))
        .map_err(io_error)?;
    match file.try_lock() {
        Ok(()) => Ok(FileLock(file)),
        Err(TryLockError::WouldBlock) => Err(Failure::new(busy, format!("{name} is held"))),
        Err(TryLockError::Error(err)) => Err(io_error(err)),
    }
}

/// Shared watch events form an ordered prefix of the journal, including transitions with the same incident key.
fn acknowledge(pending: &mut &[Value], event: &Event) {
    if let Some((row, rest)) = pending.split_first() {
        if row["kind"] == event.kind && *row == event.data {
            *pending = rest;
        }
    }
}

pub(super) fn publish(store: &Path, history: &[Value], observed: &[Event]) -> Res<()> {
    let mut pending = history;
    for event in observed {
        acknowledge(&mut pending, event);
    }
    if pending.is_empty() {
        return Ok(());
    }
    let _guard = match try_lock(store, "events.lock", "events_busy") {
        Ok(guard) => guard,
        Err(err) if err.kind == "events_busy" => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join("events.jsonl"))
        .map_err(io_error)?;
    let mut reader = BufReader::new(&file);
    let mut line = Vec::new();
    let mut valid_len = 0;
    let mut seq = 0;
    pending = history;
    loop {
        line.clear();
        reader.read_until(b'\n', &mut line).map_err(io_error)?;
        if !line.ends_with(b"\n") {
            break;
        }
        match serde_json::from_slice::<Event>(&line) {
            Ok(event) => {
                acknowledge(&mut pending, &event);
                seq = event.seq;
                valid_len += line.len() as u64;
            }
            Err(_) if reader.fill_buf().map_err(io_error)?.is_empty() => break,
            Err(err) => {
                return Err(Failure::new(
                    "invalid_argument",
                    format!("invalid event: {err}"),
                ))
            }
        }
    }
    if pending.is_empty() {
        return Ok(());
    }
    if file.metadata().map_err(io_error)?.len() != valid_len {
        file.set_len(valid_len).map_err(io_error)?;
    }
    file.seek(SeekFrom::Start(valid_len)).map_err(io_error)?;
    for row in pending {
        seq = seq
            .checked_add(1)
            .ok_or_else(|| Failure::new("invalid_argument", "event sequence overflow"))?;
        let kind = text(row, "kind")
            .filter(|kind| matches!(*kind, "alert" | "stall") && !row["key"].is_null())
            .ok_or_else(|| {
                Failure::new(
                    "invalid_data",
                    "watch action has no incident key or event kind",
                )
            })?;
        let ts = base::now_iso();
        let event = Event {
            seq,
            ts_ms: base::parse_timestamp(&ts)
                .ok_or_else(|| Failure::new("invalid_data", "invalid current timestamp"))?,
            ts,
            kind: kind.into(),
            wish: base::wish_of_store(store),
            module: text(row, "module").map(str::to_owned),
            unit: text(row, "unit").map(str::to_owned),
            data: row.clone(),
        };
        let mut bytes = serde_json::to_vec(&event)
            .map_err(|err| Failure::new("invalid_data", err.to_string()))?;
        bytes.push(b'\n');
        file.write_all(&bytes).map_err(io_error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::try_lock;

    #[test]
    fn releasing_watch_lock_allows_reentry_with_a_duplicate_handle_open() {
        let store = tempfile::tempdir().unwrap();
        let acquire = || try_lock(store.path(), "watch.lock", "watch_busy");
        let lock = acquire().unwrap();
        let duplicate = lock.0.try_clone().unwrap();
        assert!(
            matches!(acquire(), Err(err) if err.kind == "watch_busy"),
            "a second writer must stay excluded while the watch lock is held"
        );
        drop(lock);
        assert!(
            acquire().is_ok(),
            "a finished watch operation must release its lock while a duplicate handle remains open"
        );
        drop(duplicate);
    }
}
