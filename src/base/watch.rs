//! Change notices for a directory, so that a poller lists and reads again only what changed
//! (AM-2026-12-02-256 (3)). On Windows a thread of the watch reads the directory's changes with
//! ReadDirectoryChangesW as they come and keeps those its filter passes until the poller takes
//! them, so a burst of changes the poller does not read (a checkout, a build) passes through the
//! buffer without overflowing it. Where notices cannot be had, or may have been lost, the poller
//! is told so, and reads everything again.
// The desktop engine is the only reader of change notices.
#![cfg_attr(not(feature = "app"), allow(dead_code))]
use std::path::{Path, PathBuf};

/// The notice buffer. The system keeps notices that come between two reads in a buffer of the
/// same size; past that it drops them and says so.
const BUFFER: usize = 64 << 10;

/// What changed under the root since the last `take`.
#[derive(Debug, PartialEq)]
pub(crate) enum Changes {
    /// These paths, relative to the root; empty when nothing changed.
    Paths(Vec<Change>),
    /// The watch has just started: what changed before it is not known.
    Started,
    /// Notices may have been lost: the notice buffer overflowed, the watch failed, or no notices
    /// can be had. The reason says which.
    Lost(String),
}

/// One change: the path, relative to the root, and whether only what is kept about it changed
/// (its length or times) rather than its name (created, removed or renamed).
#[derive(Debug, PartialEq)]
pub(crate) struct Change {
    pub(crate) path: PathBuf,
    pub(crate) modified: bool,
}

/// Which changes under the root to keep, by their path relative to it.
pub(crate) type Keep = fn(&Path) -> bool;

/// Notices of changes in one directory, and under it when `subtree`.
pub(crate) struct Watch {
    root: PathBuf,
    buffer: usize,
    subtree: bool,
    keep: Keep,
    /// A test makes the watch's waits fail, to see the failure reported.
    #[cfg(test)]
    fail_waits: bool,
    #[cfg(windows)]
    reader: Option<win::Reader>,
}

impl Watch {
    /// A watch on `root`, started by the first `take`, keeping the changes `keep` passes.
    pub(crate) fn new(root: &Path, subtree: bool, keep: Keep) -> Self {
        Self::with_buffer(root, subtree, keep, BUFFER)
    }

    /// A watch whose notice buffer holds `bytes`: tests make it small to see it overflow.
    pub(crate) fn with_buffer(root: &Path, subtree: bool, keep: Keep, bytes: usize) -> Self {
        Self {
            root: root.to_path_buf(),
            buffer: bytes,
            subtree,
            keep,
            #[cfg(test)]
            fail_waits: false,
            #[cfg(windows)]
            reader: None,
        }
    }

    /// A watch whose every wait for notices fails, as when the system cannot wait on its handles.
    #[cfg(test)]
    pub(crate) fn failing_waits(root: &Path, subtree: bool, keep: Keep) -> Self {
        Self { fail_waits: true, ..Self::new(root, subtree, keep) }
    }

    /// What changed since the last call. A watch that is not running is started (again), and
    /// says `Started` when it could be. A root that is not there has nothing to watch: nothing
    /// changed, and the watch is tried again at the next call, which says `Started` once the
    /// root is there. A failed watch says `Lost` and starts again next time.
    pub(crate) fn take(&mut self) -> Changes {
        #[cfg(windows)]
        {
            let Some(reader) = &mut self.reader else {
                #[cfg(test)]
                let fail_waits = self.fail_waits;
                #[cfg(not(test))]
                let fail_waits = false;
                return match win::Reader::start(&self.root, self.buffer, self.subtree, self.keep, fail_waits) {
                    Ok(reader) => {
                        self.reader = Some(reader);
                        Changes::Started
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Changes::Paths(Vec::new()),
                    Err(e) => Changes::Lost(format!("cannot watch {}: {e}", self.root.display())),
                };
            };
            match reader.take() {
                Ok(changes) => changes,
                Err(e) => {
                    self.reader = None;
                    Changes::Lost(format!("watching {} failed: {e}", self.root.display()))
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (self.buffer, self.subtree, self.keep);
            Changes::Lost(format!("no change notices for {} here", self.root.display()))
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{Change, Changes, Keep};
    use std::{
        collections::BTreeMap,
        ffi::OsString,
        io,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::{Path, PathBuf},
        ptr::{null, null_mut},
        sync::{mpsc, Arc, Mutex},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0},
        Storage::FileSystem::{
            CreateFileW, ReadDirectoryChangesW, FILE_ACTION_MODIFIED, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
            FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_EXISTING,
        },
        System::{
            Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE},
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    };

    const FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION;
    /// A notice's fixed part: NextEntryOffset, Action and FileNameLength.
    const HEAD: usize = 12;

    /// A handle this module owns, closed when dropped.
    struct Owned(HANDLE);
    // A handle is a kernel object reference, usable from any thread.
    unsafe impl Send for Owned {}
    unsafe impl Sync for Owned {}
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by this module and is closed once, here.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn event() -> io::Result<Owned> {
        // SAFETY: a manual-reset event with no name or attributes.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Owned(event))
    }

    /// `root` as a NUL-terminated verbatim path (`\\?\C:\…`, or `\\?\UNC\server\share\…`), which
    /// CreateFileW opens past the old 260-character limit (AM-2026-12-02-257 (6)). A verbatim path
    /// is taken as it is, so it is made absolute, its separators and dots resolved, first.
    fn verbatim(root: &Path) -> io::Result<Vec<u16>> {
        let absolute: Vec<u16> = std::path::absolute(root)?.as_os_str().encode_wide().collect();
        let sep = u16::from(b'\\');
        let mut wide: Vec<u16> = match absolute.as_slice() {
            [a, b, c, d, ..] if [*a, *b, *d] == [sep; 3] && [u16::from(b'?'), u16::from(b'.')].contains(c) => absolute,
            [a, b, share @ ..] if [*a, *b] == [sep; 2] => r"\\?\UNC\".encode_utf16().chain(share.iter().copied()).collect(),
            _ => r"\\?\".encode_utf16().chain(absolute.iter().copied()).collect(),
        };
        wide.push(0);
        Ok(wide)
    }

    /// What the watch's thread kept for the next `take`: each path once, as only its name or
    /// only what is kept about it changed (the latter only when every notice of it said so).
    #[derive(Default)]
    struct Kept {
        paths: BTreeMap<PathBuf, bool>,
        lost: bool,
        failed: Option<String>,
    }

    /// The watch's thread and what it keeps. Dropping it stops the thread.
    pub(super) struct Reader {
        kept: Arc<Mutex<Kept>>,
        stop: Arc<Owned>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Reader {
        /// Opens `root` and starts the thread; returns once its first read is waiting, so that
        /// no change after this call is missed.
        pub(super) fn start(root: &Path, bytes: usize, subtree: bool, keep: Keep, fail_waits: bool) -> io::Result<Self> {
            let wide = verbatim(root)?;
            // SAFETY: `wide` is a NUL-terminated path; the handle is owned and closed by `Owned`.
            let dir = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    null_mut(),
                )
            };
            if dir == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let reads = Box::new(Reads {
                dir: Owned(dir),
                done: event()?,
                // SAFETY: OVERLAPPED is plain data; all zeros is its documented initial state.
                overlapped: unsafe { std::mem::zeroed() },
                buffer: vec![0; bytes.div_ceil(4).max(HEAD)],
                reading: false,
                subtree,
                fail_waits,
            });
            let (kept, stop) = (Arc::new(Mutex::new(Kept::default())), Arc::new(event()?));
            let (ready, started) = mpsc::channel();
            let thread = {
                let (kept, stop) = (kept.clone(), stop.clone());
                std::thread::Builder::new()
                    .name("chronos-watch".into())
                    .spawn(move || reads.run(&kept, &stop, keep, ready))?
            };
            match started.recv() {
                Ok(Ok(())) => Ok(Self { kept, stop, thread: Some(thread) }),
                Ok(Err(e)) => {
                    let _ = thread.join();
                    Err(e)
                }
                Err(_) => Err(io::Error::other("the watch thread ended")),
            }
        }

        /// What the thread kept since the last call.
        pub(super) fn take(&mut self) -> io::Result<Changes> {
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(failed) = kept.failed.take() {
                return Err(io::Error::other(failed));
            }
            // A thread that ended without saying why (it panicked) hears of no change again.
            if self.thread.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
                return Err(io::Error::other("the watch thread ended"));
            }
            if std::mem::take(&mut kept.lost) {
                kept.paths.clear();
                return Ok(Changes::Lost("change notices overflowed".into()));
            }
            let paths = std::mem::take(&mut kept.paths);
            Ok(Changes::Paths(paths.into_iter().map(|(path, modified)| Change { path, modified }).collect()))
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            // SAFETY: `stop` is an event this module created.
            unsafe { SetEvent(self.stop.0) };
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// The reads of one directory's changes, kept in a box: the system writes into the buffer and
    /// the OVERLAPPED until a read completes or is cancelled, so they must not move.
    struct Reads {
        dir: Owned,
        done: Owned,
        overlapped: OVERLAPPED,
        /// DWORD-aligned, as the notices must be.
        buffer: Vec<u32>,
        reading: bool,
        subtree: bool,
        /// Waits on no valid handle, so that each wait fails (tests only).
        fail_waits: bool,
    }

    // The handles and the read belong to this value alone, on the watch's thread.
    unsafe impl Send for Reads {}

    impl Reads {
        /// Reads changes until `stop` is set, keeping those `keep` passes in `kept`.
        fn run(mut self: Box<Self>, kept: &Mutex<Kept>, stop: &Owned, keep: Keep, ready: mpsc::Sender<io::Result<()>>) {
            let mut ready = Some(ready);
            loop {
                let started = self.read();
                if let Some(ready) = ready.take() {
                    let failed = started.is_err();
                    let _ = ready.send(started);
                    if failed {
                        return;
                    }
                } else if let Err(e) = started {
                    kept.lock().unwrap_or_else(|e| e.into_inner()).failed = Some(e.to_string());
                    return;
                }
                let done = if self.fail_waits { null_mut() } else { self.done.0 };
                let handles = [done, stop.0];
                // SAFETY: both handles are events this module owns, alive for this call.
                let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                // Only the stop event ends the watch quietly; a wait that fails, or wakes for no
                // handle it waits on, is recorded, so the poller reads everything again rather
                // than hearing of no change ever after (AM-2026-12-02-257 (3)).
                if woke == WAIT_OBJECT_0 + 1 {
                    return;
                }
                if woke != WAIT_OBJECT_0 {
                    let error = match woke {
                        WAIT_FAILED => io::Error::last_os_error(),
                        other => io::Error::other(format!("the wait returned {other:#x}")),
                    };
                    kept.lock().unwrap_or_else(|e| e.into_inner()).failed = Some(format!("waiting for change notices failed: {error}"));
                    return;
                }
                let mut bytes = 0u32;
                // SAFETY: `overlapped` belongs to the read on `dir`, which has completed.
                let done = unsafe { GetOverlappedResult(self.dir.0, &self.overlapped, &mut bytes, 0) };
                self.reading = false;
                let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
                if done == 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(ERROR_NOTIFY_ENUM_DIR as i32) {
                        kept.failed = Some(error.to_string());
                        return;
                    }
                    kept.lost = true;
                } else if bytes == 0 {
                    kept.lost = true;
                } else if !kept.lost {
                    for change in self.paths(bytes as usize).into_iter().filter(|change| keep(&change.path)) {
                        *kept.paths.entry(change.path).or_insert(true) &= change.modified;
                    }
                }
            }
        }

        /// Starts the next read. Notices that come before it are kept by the system.
        fn read(&mut self) -> io::Result<()> {
            // SAFETY: the buffer and the OVERLAPPED live in this box until the read completes or
            // `Drop` has cancelled it and waited for it.
            unsafe {
                ResetEvent(self.done.0);
                self.overlapped = std::mem::zeroed();
                self.overlapped.hEvent = self.done.0;
                let started = ReadDirectoryChangesW(
                    self.dir.0,
                    self.buffer.as_mut_ptr().cast(),
                    u32::try_from(self.buffer.len() * 4).unwrap_or(u32::MAX),
                    i32::from(self.subtree),
                    FILTER,
                    null_mut(),
                    &mut self.overlapped,
                    None,
                );
                if started == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            self.reading = true;
            Ok(())
        }

        /// The changes the first `len` bytes of the buffer name.
        fn paths(&self, len: usize) -> Vec<Change> {
            let len = len.min(self.buffer.len() * 4);
            let base = self.buffer.as_ptr().cast::<u8>();
            let mut out = Vec::new();
            let mut at = 0usize;
            while at + HEAD <= len {
                // SAFETY: the system wrote DWORD-aligned notices into the first `len` bytes; the
                // name's length is checked against them before it is read.
                let notice = unsafe { &*base.add(at).cast::<FILE_NOTIFY_INFORMATION>() };
                let name_len = notice.FileNameLength as usize;
                if at + HEAD + name_len > len {
                    break;
                }
                // SAFETY: as above; the name follows the fixed part, in UTF-16.
                let name = unsafe {
                    std::slice::from_raw_parts(base.add(at + HEAD).cast::<u16>(), name_len / 2)
                };
                out.push(Change {
                    path: PathBuf::from(OsString::from_wide(name)),
                    modified: notice.Action == FILE_ACTION_MODIFIED,
                });
                match notice.NextEntryOffset as usize {
                    0 => break,
                    next => at += next,
                }
            }
            out
        }
    }

    impl Drop for Reads {
        fn drop(&mut self) {
            // SAFETY: a read still running is cancelled and waited for before its buffer goes;
            // the handles close after, in `Owned`.
            unsafe {
                if self.reading {
                    CancelIoEx(self.dir.0, &self.overlapped);
                    let mut bytes = 0u32;
                    GetOverlappedResult(self.dir.0, &self.overlapped, &mut bytes, 1);
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn all(_: &Path) -> bool {
        true
    }

    fn settle(watch: &mut Watch) -> Vec<PathBuf> {
        let mut seen = Vec::new();
        for _ in 0..50 {
            match watch.take() {
                Changes::Paths(paths) if !paths.is_empty() => seen.extend(paths.into_iter().map(|change| change.path)),
                Changes::Paths(_) if !seen.is_empty() => return seen,
                Changes::Paths(_) => {}
                other => panic!("the watch reported {other:?}"),
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        seen
    }

    #[test]
    fn a_change_under_the_root_is_noticed_by_its_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        let mut watch = Watch::new(dir.path(), true, all);
        assert_eq!(watch.take(), Changes::Started);
        assert_eq!(watch.take(), Changes::Paths(Vec::new()), "nothing changed yet");
        std::fs::write(dir.path().join("a/b/c.json"), "{}").unwrap();
        let seen = settle(&mut watch);
        assert!(seen.contains(&PathBuf::from("a\\b\\c.json")), "the write was noticed: {seen:?}");
    }

    #[test]
    fn notices_past_the_buffer_are_reported_lost() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = Watch::with_buffer(dir.path(), true, all, 64);
        assert_eq!(watch.take(), Changes::Started);
        for i in 0..40 {
            std::fs::write(dir.path().join(format!("file-with-a-long-name-{i}.json")), "{}").unwrap();
        }
        let mut lost = false;
        for _ in 0..50 {
            match watch.take() {
                Changes::Lost(_) => {
                    lost = true;
                    break;
                }
                _ => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        assert!(lost, "forty notices in a 64-byte buffer were not reported lost");
    }

    /// A root made after the watch was first asked is watched from then on.
    #[test]
    fn a_root_made_later_is_watched_once_it_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("later");
        let mut watch = Watch::new(&root, false, all);
        assert_eq!(watch.take(), Changes::Paths(Vec::new()), "a missing root has nothing to watch");
        std::fs::create_dir(&root).unwrap();
        assert_eq!(watch.take(), Changes::Started);
        std::fs::write(root.join("a.json"), "{}").unwrap();
        assert!(settle(&mut watch).contains(&PathBuf::from("a.json")), "the write in the root made later was noticed");
    }

    /// A root whose path is longer than the old 260-character limit is watched like any other
    /// (AM-2026-12-02-257 (6)): a home deep in a user's folders still gets change notices.
    #[test]
    fn a_root_past_the_old_path_limit_is_watched() {
        let dir = tempfile::tempdir().unwrap();
        let root = ["a", "b", "c"].iter().fold(dir.path().to_path_buf(), |path, part| path.join(part.repeat(100)));
        std::fs::create_dir_all(&root).unwrap();
        assert!(root.as_os_str().len() > 260, "the fixture's root is past the limit");
        let mut watch = Watch::new(&root, false, all);
        assert_eq!(watch.take(), Changes::Started, "the watch of a root past the old path limit started");
        std::fs::write(root.join("a.json"), "{}").unwrap();
        assert!(settle(&mut watch).contains(&PathBuf::from("a.json")), "the write under the long root was noticed");
    }

    /// A watch whose wait for notices fails says so, so that its poller reads everything again
    /// and records why, rather than hearing of no change ever again (AM-2026-12-02-257 (3)).
    #[test]
    fn a_watch_whose_wait_fails_reports_its_notices_lost() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = Watch::failing_waits(dir.path(), false, all);
        assert_eq!(watch.take(), Changes::Started);
        let mut seen = Vec::new();
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            match watch.take() {
                Changes::Lost(reason) => {
                    assert!(reason.contains("failed"), "the loss names the failure: {reason}");
                    return;
                }
                other => seen.push(other),
            }
        }
        panic!("a watch whose wait failed reported {:?} and never its notices lost", seen.last());
    }

    /// The changes the filter drops are not kept, and do not crowd out the rest.
    #[test]
    fn changes_the_filter_drops_are_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("skip")).unwrap();
        let mut watch = Watch::new(dir.path(), true, |path| !path.starts_with("skip"));
        assert_eq!(watch.take(), Changes::Started);
        for i in 0..1000 {
            std::fs::write(dir.path().join(format!("skip/a-file-with-a-rather-long-name-{i:04}.json")), "{}").unwrap();
        }
        std::fs::write(dir.path().join("kept.json"), "{}").unwrap();
        let mut seen = settle(&mut watch);
        seen.dedup();
        assert_eq!(seen, [PathBuf::from("kept.json")], "only the change the filter passes is kept");
    }
}
