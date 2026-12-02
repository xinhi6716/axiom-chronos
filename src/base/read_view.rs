//! One command's view of the store files it reads more than once.
//!
//! `open` starts a fresh view for the calling thread and dropping the guard ends it, so nothing
//! survives into the next command, nested or not. Every lookup re-checks the file's length and timestamps,
//! and `base::atomic_write` forgets the path it replaces, so a reader never sees an older copy
//! than the file on disk. Outside a view every call reads the file directly.

use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

type Slots = HashMap<(PathBuf, TypeId), Box<dyn Any>>;

thread_local! {
    static VIEW: RefCell<Option<Slots>> = const { RefCell::new(None) };
}

#[must_use = "the view ends when the guard drops"]
pub struct ReadView {
    outer: Option<Slots>,
}

impl Drop for ReadView {
    fn drop(&mut self) {
        let outer = self.outer.take();
        VIEW.with(|view| *view.borrow_mut() = outer);
    }
}

fn replace(next: Option<Slots>) -> ReadView {
    ReadView { outer: VIEW.with(|view| view.replace(next)) }
}

/// Starts a fresh view for one command; the enclosing view resumes when the guard drops.
pub fn open() -> ReadView {
    replace(Some(HashMap::new()))
}

/// Reads directly until the guard drops, for a loop that outlives one command.
pub fn suspend() -> ReadView {
    replace(None)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stamp {
    pub(crate) len: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

/// File times are only as fine as the file system keeps them (two seconds on FAT), so a file that
/// had changed within this long when it was read may change again under the same stamp.
pub(crate) const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

impl Stamp {
    pub(crate) fn of(meta: &fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            created: meta.created().ok(),
        }
    }

    /// Whether any later change to the file gives a different stamp: when it was read at
    /// `read_at`, it had not changed for longer than file times can be coarse.
    pub(crate) fn settled_at(&self, read_at: SystemTime) -> bool {
        self.modified
            .and_then(|modified| read_at.duration_since(modified).ok())
            .is_some_and(|age| age > SETTLE)
    }

    /// The first moment from which `settled_at` holds; `None` when the file's time is not known.
    pub(crate) fn settles(&self) -> Option<SystemTime> {
        self.modified?.checked_add(SETTLE + std::time::Duration::from_millis(1))
    }
}

/// Removes the entry of type `T` for `path`. `None` means no view is open.
pub(crate) fn take<T: 'static>(path: &Path) -> Option<Option<T>> {
    VIEW.with(|view| {
        let mut view = view.borrow_mut();
        let slots = view.as_mut()?;
        Some(
            slots
                .remove(&(path.to_path_buf(), TypeId::of::<T>()))
                .and_then(|entry| entry.downcast::<T>().ok())
                .map(|entry| *entry),
        )
    })
}

pub(crate) fn put<T: 'static>(path: &Path, value: T) {
    VIEW.with(|view| {
        if let Some(slots) = view.borrow_mut().as_mut() {
            slots.insert((path.to_path_buf(), TypeId::of::<T>()), Box::new(value));
        }
    });
}

/// Drops every entry for `path`, after this process replaced or removed it.
pub fn forget(path: &Path) {
    VIEW.with(|view| {
        if let Some(slots) = view.borrow_mut().as_mut() {
            slots.retain(|(entry, _), _| entry != path);
        }
    });
}

struct Text {
    stamp: Stamp,
    text: String,
}

/// `fs::read_to_string`, read at most once per view while the file is unchanged.
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    let path = path.as_ref();
    let Some(cached) = take::<Text>(path) else {
        return fs::read_to_string(path);
    };
    if let Some(cached) = cached {
        if Stamp::of(&fs::metadata(path)?) == cached.stamp {
            let text = cached.text.clone();
            put(path, cached);
            return Ok(text);
        }
    }
    let mut file = File::open(path)?;
    let stamp = Stamp::of(&file.metadata()?);
    let mut text = String::with_capacity(usize::try_from(stamp.len).unwrap_or(0));
    file.read_to_string(&mut text)?;
    put(path, Text { stamp, text: text.clone() });
    Ok(text)
}

/// `read_to_string` that treats a missing file as `None`.
pub fn read_optional(path: impl AsRef<Path>) -> io::Result<Option<String>> {
    match read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
