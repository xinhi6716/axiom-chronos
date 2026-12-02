//! Change notices for a directory, so that a poller lists and reads again only what changed
//! (AM-2026-12-02-256 (3)). On Windows one thread, "chronos-watch", serves every watch of the
//! process through one I/O completion port: it reads each directory's changes with
//! ReadDirectoryChangesW as they come and keeps those the watch's filter passes until the poller
//! takes them, so a burst of changes the poller does not read passes through the buffer without
//! overflowing it. Since a watch costs a handle and a buffer, not a thread, a poller can watch
//! the directories it lists one by one rather than a whole tree, so that a tree's other changes
//! (a checkout in a writer's worktree) never reach its buffers (AM-2026-12-02-257 (7)). Where
//! notices cannot be had, or may have been lost, the poller is told so, and reads again.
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
    /// The watch could not start: its root is there but cannot be watched now. Nothing was being
    /// watched, so nothing was lost; the next `take` tries again (AM-2026-12-02-258 (4)).
    Unwatched(String),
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

/// The roots of the watches that tell it, each told once its reads keep something for the next
/// `take` (a change, a loss, a failure), so that a poller holding many watches takes only those,
/// and a poll does no more for the watches nothing changed under, however many there are.
#[derive(Clone, Default)]
pub(crate) struct Noticed(std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<PathBuf>>>);

impl Noticed {
    /// The roots told of since the last call.
    pub(crate) fn take(&self) -> std::collections::BTreeSet<PathBuf> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn tell(&self, root: &Path) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(root.to_path_buf());
    }
}

#[cfg(test)]
thread_local!(static UNWATCHABLE: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) });

/// Notices of changes in one directory, and under it when `subtree`.
pub(crate) struct Watch {
    root: PathBuf,
    buffer: usize,
    subtree: bool,
    keep: Keep,
    /// A test makes the watch's waits fail, to see the failure reported.
    #[cfg(test)]
    fail_waits: bool,
    /// Told of the root each time the reads keep something.
    told: Option<Noticed>,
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
            told: None,
            #[cfg(windows)]
            reader: None,
        }
    }

    /// The same watch, telling `noticed` of its root each time its reads keep something.
    pub(crate) fn telling(self, noticed: &Noticed) -> Self {
        Self { told: Some(noticed.clone()), ..self }
    }

    /// Whether the watch's reads are running, so that what they keep will be told.
    pub(crate) fn running(&self) -> bool {
        #[cfg(windows)]
        return self.reader.is_some();
        #[cfg(not(windows))]
        false
    }

    /// A watch whose every wait for notices fails, as when the system cannot wait on its handles.
    #[cfg(test)]
    pub(crate) fn failing_waits(root: &Path, subtree: bool, keep: Keep) -> Self {
        Self { fail_waits: true, ..Self::new(root, subtree, keep) }
    }

    /// Makes `dir` one that can be listed but not watched, on this thread, as a share with notices off is.
    #[cfg(test)]
    pub(crate) fn cannot_watch(dir: &Path) {
        UNWATCHABLE.with(|dirs| dirs.borrow_mut().push(dir.to_path_buf()));
    }

    /// What changed since the last call. A watch that is not running is started (again), and
    /// says `Started` when it could be. A root that is not there has nothing to watch: nothing
    /// changed, and the watch is tried again at the next call, which says `Started` once the
    /// root is there. A failed watch says `Lost` and starts again next time; one that cannot
    /// start says `Unwatched`.
    pub(crate) fn take(&mut self) -> Changes {
        #[cfg(windows)]
        {
            let Some(reader) = &mut self.reader else {
                #[cfg(test)]
                let fail_waits = self.fail_waits;
                #[cfg(not(test))]
                let fail_waits = false;
                #[cfg(test)]
                if UNWATCHABLE.with(|dirs| dirs.borrow().contains(&self.root)) {
                    return Changes::Unwatched(format!("cannot watch {}: no notices here", self.root.display()));
                }
                return match win::Reader::start(&self.root, self.buffer, self.subtree, self.keep, fail_waits, self.told.clone()) {
                    Ok(reader) => {
                        self.reader = Some(reader);
                        Changes::Started
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Changes::Paths(Vec::new()),
                    Err(e) => Changes::Unwatched(format!("cannot watch {}: {e}", self.root.display())),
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
            let _ = (self.buffer, self.subtree, self.keep, &self.told);
            Changes::Lost(format!("no change notices for {} here", self.root.display()))
        }
    }
}

/// Waits until every watch has kept what it noticed before this call, so that a poll made right
/// after a change in a watched directory sees it rather than the poll after.
pub(crate) fn catch_up() {
    #[cfg(windows)]
    win::catch_up();
}

#[cfg(windows)]
mod win {
    use super::{Change, Changes, Keep, Noticed};
    use std::{
        collections::{BTreeMap, HashMap},
        ffi::OsString,
        io,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::{Path, PathBuf},
        ptr::{null, null_mut},
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc, Arc, Mutex,
        },
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
        Storage::FileSystem::{
            CreateFileW, ReadDirectoryChangesW, FILE_ACTION_MODIFIED, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
            FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_EXISTING,
        },
        System::{
            Threading::{CreateEventW, ResetEvent, INFINITE},
            IO::{CancelIoEx, CreateIoCompletionPort, GetOverlappedResult, GetQueuedCompletionStatus, PostQueuedCompletionStatus, OVERLAPPED},
        },
    };

    const FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION;
    /// A notice's fixed part: NextEntryOffset, Action and FileNameLength.
    const HEAD: usize = 12;
    /// The completion key of a wake posted to a hub; each watch's key is its id, from 1 on.
    const WAKE: usize = 0;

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

    fn event() -> io::Result<Owned> {
        // SAFETY: a manual-reset event with no name or attributes.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Owned(event))
    }

    /// What a watch's reads kept for the next `take`: each path once, as only its name or only
    /// what is kept about it changed (the latter only when every notice of it said so).
    #[derive(Default)]
    struct Kept {
        paths: BTreeMap<PathBuf, bool>,
        lost: bool,
        failed: Option<String>,
    }

    /// What a watch asks of its hub's thread, which alone starts, reads and stops its reads.
    enum Request {
        /// Start reading; answered once the first read is waiting.
        Start(Box<Reads>, mpsc::Sender<io::Result<()>>),
        /// Stop reading; answered once no read is left running and the directory is closed.
        Stop(usize, mpsc::Sender<()>),
        /// Answered once what every read noticed before it is kept.
        Flush(mpsc::Sender<()>),
    }

    /// A thread and the completion port it waits on for every read of the watches it serves.
    struct Hub {
        port: Owned,
        /// Whether the thread has ended, and the requests it has yet to take.
        requests: Mutex<(bool, Vec<Request>)>,
        /// Each wait of the thread fails once it reads for a watch (tests only).
        fail_waits: bool,
    }

    impl Hub {
        fn start(fail_waits: bool) -> io::Result<Arc<Hub>> {
            // SAFETY: a new completion port, with no file handle yet.
            let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1) };
            if port.is_null() {
                return Err(io::Error::last_os_error());
            }
            let hub = Arc::new(Hub { port: Owned(port), requests: Mutex::new((false, Vec::new())), fail_waits });
            let served = hub.clone();
            std::thread::Builder::new().name("chronos-watch".into()).spawn(move || serve(&served))?;
            Ok(hub)
        }

        /// The hub every watch of the process shares, started again should its thread end.
        fn shared() -> io::Result<Arc<Hub>> {
            let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hub) = shared.as_ref().filter(|hub| !hub.ended()) {
                return Ok(hub.clone());
            }
            let hub = Hub::start(false)?;
            *shared = Some(hub.clone());
            Ok(hub)
        }

        fn ended(&self) -> bool {
            self.requests.lock().unwrap_or_else(|e| e.into_inner()).0
        }

        /// Hands `request` to the thread, which takes it at its next wake.
        fn send(&self, request: Request) -> io::Result<()> {
            {
                let mut requests = self.requests.lock().unwrap_or_else(|e| e.into_inner());
                if requests.0 {
                    return Err(io::Error::other("the watch thread ended"));
                }
                requests.1.push(request);
            }
            // SAFETY: the port is open; a wake carries no OVERLAPPED.
            if unsafe { PostQueuedCompletionStatus(self.port.0, 0, WAKE, null()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    /// The hub every watch of the process shares, once one has started.
    static SHARED: Mutex<Option<Arc<Hub>>> = Mutex::new(None);

    /// Waits until the shared hub has kept what each of its reads noticed before this call.
    pub(super) fn catch_up() {
        let Some(hub) = SHARED.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
        let (answer, flushed) = mpsc::channel();
        if hub.send(Request::Flush(answer)).is_ok() {
            let _ = flushed.recv();
        }
    }

    /// Marks the hub ended when its thread leaves `serve`, however it leaves: requests not yet
    /// taken are dropped, so that no watch waits for an answer that will not come.
    struct Ending<'a>(&'a Hub);
    impl Drop for Ending<'_> {
        fn drop(&mut self) {
            let mut requests = self.0.requests.lock().unwrap_or_else(|e| e.into_inner());
            requests.0 = true;
            requests.1.clear();
        }
    }

    /// The hub's thread: starts and stops reads as asked, and on each completed read keeps what
    /// it noticed and starts the next. If the wait itself fails, every watch it serves is told,
    /// and the thread ends; a watch started after uses a new hub (AM-2026-12-02-257 (3)).
    fn serve(hub: &Hub) {
        let _ending = Ending(hub);
        let mut reads: HashMap<usize, Box<Reads>> = HashMap::new();
        loop {
            let requests = std::mem::take(&mut hub.requests.lock().unwrap_or_else(|e| e.into_inner()).1);
            let mut flushed = Vec::new();
            for request in requests {
                match request {
                    Request::Start(mut started, answer) => {
                        let read = started.read();
                        if read.is_ok() {
                            reads.insert(started.id, started);
                        }
                        let _ = answer.send(read);
                    }
                    Request::Stop(id, answer) => match reads.get_mut(&id) {
                        Some(stopping) if stopping.reading => {
                            // SAFETY: the read on this directory is running; its completion comes
                            // to the port and drops it below.
                            unsafe { CancelIoEx(stopping.dir.0, &stopping.overlapped) };
                            stopping.stopped = Some(answer);
                        }
                        _ => {
                            reads.remove(&id);
                            let _ = answer.send(());
                        }
                    },
                    Request::Flush(answer) => flushed.push(answer),
                }
            }
            // A flush is answered once every read completed before it was asked is kept: such a
            // read's completion is at the port by the time this thread runs again.
            let waiting = if flushed.is_empty() { INFINITE } else { 0 };
            loop {
                match next(hub, &mut reads, waiting) {
                    Next::Handled => {}
                    Next::Idle => break,
                    Next::Woken => {
                        if waiting == INFINITE {
                            break;
                        }
                    }
                    Next::Failed => return,
                }
            }
            for answer in flushed {
                let _ = answer.send(());
            }
        }
    }

    /// What taking the next completion did.
    enum Next {
        /// A read completed and was dealt with.
        Handled,
        /// Nothing was at the port within the wait.
        Idle,
        /// A wake: requests may be waiting.
        Woken,
        /// The wait itself failed; every watch has been told.
        Failed,
    }

    /// Takes the next completion at the hub's port, waiting up to `waiting` milliseconds, and deals
    /// with it.
    fn next(hub: &Hub, reads: &mut HashMap<usize, Box<Reads>>, waiting: u32) -> Next {
        let port = if hub.fail_waits && !reads.is_empty() { null_mut() } else { hub.port.0 };
        let (mut bytes, mut key, mut overlapped) = (0u32, 0usize, null_mut::<OVERLAPPED>());
        // SAFETY: the out-parameters live for the call.
        let ok = unsafe { GetQueuedCompletionStatus(port, &mut bytes, &mut key, &mut overlapped, waiting) };
        if overlapped.is_null() {
            if ok != 0 {
                return Next::Woken;
            }
            let error = io::Error::last_os_error();
            if waiting != INFINITE && error.raw_os_error() == Some(WAIT_TIMEOUT as i32) {
                return Next::Idle;
            }
            let failed = format!("waiting for change notices failed: {error}");
            for read in reads.values() {
                read.kept.lock().unwrap_or_else(|e| e.into_inner()).failed = Some(failed.clone());
                read.tell();
            }
            // Each read left running is cancelled and waited for as it drops.
            reads.clear();
            return Next::Failed;
        }
        let Some(read) = reads.get_mut(&key) else { return Next::Handled };
        read.reading = false;
        if let Some(answer) = read.stopped.take() {
            reads.remove(&key);
            let _ = answer.send(());
            return Next::Handled;
        }
        let error = (ok == 0).then(io::Error::last_os_error);
        if !read.complete(bytes, error) || read.read().map_err(|e| read.fail(e)).is_err() {
            reads.remove(&key);
        }
        Next::Handled
    }

    /// One watch, as its callers hold it: dropping it stops its reads.
    pub(super) struct Reader {
        id: usize,
        kept: Arc<Mutex<Kept>>,
        hub: Arc<Hub>,
    }

    impl Reader {
        /// Opens `root` and starts reading its changes; returns once the first read is waiting,
        /// so that no change after this call is missed.
        pub(super) fn start(root: &Path, bytes: usize, subtree: bool, keep: Keep, fail_waits: bool, told: Option<Noticed>) -> io::Result<Self> {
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
            let dir = Owned(dir);
            let hub = if fail_waits { Hub::start(true)? } else { Hub::shared()? };
            static IDS: AtomicUsize = AtomicUsize::new(WAKE + 1);
            let id = IDS.fetch_add(1, Ordering::Relaxed);
            // SAFETY: both handles are open; the directory's reads complete to the port under `id`.
            if unsafe { CreateIoCompletionPort(dir.0, hub.port.0, id, 0) }.is_null() {
                return Err(io::Error::last_os_error());
            }
            let kept = Arc::new(Mutex::new(Kept::default()));
            let reads = Box::new(Reads {
                id,
                dir,
                done: event()?,
                // SAFETY: OVERLAPPED is plain data; all zeros is its documented initial state.
                overlapped: unsafe { std::mem::zeroed() },
                buffer: vec![0; bytes.div_ceil(4).max(HEAD)],
                reading: false,
                subtree,
                keep,
                kept: kept.clone(),
                told: told.map(|noticed| (noticed, root.to_path_buf())),
                stopped: None,
            });
            let (answer, started) = mpsc::channel();
            hub.send(Request::Start(reads, answer))?;
            started.recv().map_err(|_| io::Error::other("the watch thread ended"))??;
            Ok(Self { id, kept, hub })
        }

        /// What the reads kept since the last call.
        pub(super) fn take(&mut self) -> io::Result<Changes> {
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(failed) = kept.failed.take() {
                return Err(io::Error::other(failed));
            }
            // A thread that ended without saying why (it panicked) hears of no change again.
            if self.hub.ended() {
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
            let (answer, stopped) = mpsc::channel();
            if self.hub.send(Request::Stop(self.id, answer)).is_ok() {
                let _ = stopped.recv();
            }
        }
    }

    /// The reads of one directory's changes, kept in a box the hub's thread owns: the system
    /// writes into the buffer and the OVERLAPPED until a read completes or is cancelled, so they
    /// must not move.
    struct Reads {
        id: usize,
        dir: Owned,
        /// Set when a read completes, besides its completion at the port, so that a read that is
        /// cancelled can be waited for where the port is not read.
        done: Owned,
        overlapped: OVERLAPPED,
        /// DWORD-aligned, as the notices must be.
        buffer: Vec<u32>,
        reading: bool,
        subtree: bool,
        keep: Keep,
        kept: Arc<Mutex<Kept>>,
        /// Told of the watch's root each time the reads keep something.
        told: Option<(Noticed, PathBuf)>,
        /// Who asked the reads to stop, answered once the cancelled read has completed.
        stopped: Option<mpsc::Sender<()>>,
    }

    // The handle and the read belong to this value alone, on the hub's thread.
    unsafe impl Send for Reads {}

    impl Reads {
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

        /// Keeps what a completed read of `bytes` noticed, or what its `error` says; false when the
        /// reads cannot go on.
        fn complete(&mut self, bytes: u32, error: Option<io::Error>) -> bool {
            let paths = match (&error, bytes) {
                (None, 0) | (Some(_), _) => Vec::new(),
                (None, bytes) => self.paths(bytes as usize),
            };
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            match error {
                Some(e) if e.raw_os_error() == Some(ERROR_NOTIFY_ENUM_DIR as i32) => kept.lost = true,
                Some(e) => {
                    kept.failed = Some(e.to_string());
                    drop(kept);
                    self.tell();
                    return false;
                }
                None if bytes == 0 => kept.lost = true,
                None if !kept.lost => {
                    for change in paths.into_iter().filter(|change| (self.keep)(&change.path)) {
                        *kept.paths.entry(change.path).or_insert(true) &= change.modified;
                    }
                }
                None => {}
            }
            let keeps = kept.lost || !kept.paths.is_empty();
            drop(kept);
            if keeps {
                self.tell();
            }
            true
        }

        fn fail(&self, error: io::Error) {
            self.kept.lock().unwrap_or_else(|e| e.into_inner()).failed = Some(error.to_string());
            self.tell();
        }

        /// Tells whoever the watch tells that its reads kept something.
        fn tell(&self) {
            if let Some((noticed, root)) = &self.told {
                noticed.tell(root);
            }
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
            // the handle closes after, in `Owned`. Its completion still comes to the port, where
            // its key finds no reads.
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
