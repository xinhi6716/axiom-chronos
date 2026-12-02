//! The probe that asks whether a writer holds a log keeps no writer from opening it
//! (AM-2026-12-02-257 (4)): a writer that opened the log while the probe held it would fail.
use super::metadata_unless_held;
use std::{cell::RefCell, fs, io::Write, path::Path};

thread_local! {
    static WHILE_PROBING: RefCell<Option<Box<dyn FnMut(&Path)>>> = const { RefCell::new(None) };
}

/// Runs what a test set for this thread while the probe holds `path` open.
pub(super) fn while_probing(path: &Path) {
    WHILE_PROBING.with_borrow_mut(|act| {
        if let Some(act) = act {
            act(path);
        }
    });
}

/// What `act` gave when the probe of `path`, run on this thread, held the file open.
fn probed<T: 'static>(path: &Path, act: impl Fn(&Path) -> T + 'static) -> Option<T> {
    let seen = std::rc::Rc::new(RefCell::new(None));
    let kept = seen.clone();
    WHILE_PROBING.set(Some(Box::new(move |path| *kept.borrow_mut() = Some(act(path)))));
    let _ = metadata_unless_held(path);
    WHILE_PROBING.set(None);
    seen.take()
}

fn log(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("20261109-100000-wish.jsonl");
    fs::write(&path, b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s0\"}\n").unwrap();
    path
}

#[test]
fn a_writer_can_open_a_log_for_writing_while_the_probe_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = log(dir.path());
    let opened = probed(&path, |path| {
        fs::OpenOptions::new().append(true).open(path).and_then(|mut f| f.write_all(b"{}\n")).map_err(|e| e.to_string())
    });
    assert_eq!(opened, Some(Ok(())), "a writer could not open the log for writing while the probe held it");
}

/// A writer that holds the log, in this process or another, makes it held; once it lets the log
/// go, the probe gives the log's metadata.
#[test]
fn a_log_is_held_while_a_writer_has_it_open_and_free_once_it_closes() {
    let dir = tempfile::tempdir().unwrap();
    let path = log(dir.path());
    let writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    assert!(matches!(metadata_unless_held(&path), Ok(None)), "a log its writer holds open is held");
    drop(writer);
    let free = metadata_unless_held(&path).unwrap();
    assert_eq!(free.map(|meta| meta.len()), Some(fs::metadata(&path).unwrap().len()), "a log no writer holds gives its metadata");
}
