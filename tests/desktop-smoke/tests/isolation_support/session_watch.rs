use std::{fs, io, path::Path, thread, time::Duration};

pub fn observe_until_exit(
    record: &Path,
    mut sample: impl FnMut() -> Result<(), String>,
    mut exited: impl FnMut() -> Result<bool, String>,
) -> Result<(), String> {
    loop {
        sample().map_err(|error| persist_error(record, error))?;
        if exited().map_err(|error| persist_error(record, error))? {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

pub fn persist_error(record: &Path, error: String) -> String {
    match axiom::base::atomic_write(record, error.as_bytes()) {
        Ok(()) => error,
        Err(write) => format!("{error}; persist window watch error: {write}"),
    }
}

pub fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}
