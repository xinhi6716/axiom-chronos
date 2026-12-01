//! Change notices for a directory tree, so that a poller lists and reads again only what changed
//! (AM-2026-12-02-256 (3)). On Windows the root's directory handle is read with
//! ReadDirectoryChangesW, overlapped, and asked without waiting once a poll. Where notices cannot
//! be had, or may have been lost, the poller is told so, and reads everything again.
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

/// Notices of changes anywhere under one directory.
pub(crate) struct Watch {
    root: PathBuf,
    buffer: usize,
    #[cfg(windows)]
    reader: Option<Box<win::Reader>>,
}

impl Watch {
    /// A watch on `root`, started by the first `take`.
    pub(crate) fn new(root: &Path) -> Self {
        Self::with_buffer(root, BUFFER)
    }

    /// A watch whose notice buffer holds `bytes`: tests make it small to see it overflow.
    pub(crate) fn with_buffer(root: &Path, bytes: usize) -> Self {
        Self {
            root: root.to_path_buf(),
            buffer: bytes,
            #[cfg(windows)]
            reader: None,
        }
    }

    /// What changed since the last call. A watch that is not running is started (again), and
    /// says `Started` when it could be; a failed watch says `Lost` and starts again next time.
    pub(crate) fn take(&mut self) -> Changes {
        #[cfg(windows)]
        {
            let Some(reader) = &mut self.reader else {
                return match win::Reader::start(&self.root, self.buffer) {
                    Ok(reader) => {
                        self.reader = Some(reader);
                        Changes::Started
                    }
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
            let _ = self.buffer;
            Changes::Lost(format!("no change notices for {} here", self.root.display()))
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{Change, Changes};
    use std::{
        ffi::OsString,
        io,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::{Path, PathBuf},
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_IO_INCOMPLETE, ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, ReadDirectoryChangesW, FILE_ACTION_MODIFIED, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
            FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_EXISTING,
        },
        System::{
            Threading::{CreateEventW, ResetEvent},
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
    /// The most reads one `take` completes.
    const READS: usize = 64;

    /// A read of the directory's changes, kept in a box: the system writes into the buffer and
    /// the OVERLAPPED until the read completes or is cancelled, so they must not move.
    pub(super) struct Reader {
        dir: HANDLE,
        event: HANDLE,
        overlapped: OVERLAPPED,
        /// DWORD-aligned, as the notices must be.
        buffer: Vec<u32>,
        reading: bool,
    }

    // The handles and the read belong to this value alone, on whichever thread holds it.
    unsafe impl Send for Reader {}

    impl Reader {
        pub(super) fn start(root: &Path, bytes: usize) -> io::Result<Box<Self>> {
            let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: `wide` is a NUL-terminated path; the handles are closed by `Drop`.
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
            // SAFETY: a manual-reset event with no name or attributes.
            let event = unsafe { CreateEventW(null(), 1, 0, null()) };
            if event.is_null() {
                let error = io::Error::last_os_error();
                // SAFETY: `dir` was opened above and is not used again.
                unsafe { CloseHandle(dir) };
                return Err(error);
            }
            let mut reader = Box::new(Self {
                dir,
                event,
                // SAFETY: OVERLAPPED is plain data; all zeros is its documented initial state.
                overlapped: unsafe { std::mem::zeroed() },
                buffer: vec![0; bytes.div_ceil(4).max(HEAD)],
                reading: false,
            });
            reader.read()?;
            Ok(reader)
        }

        /// Starts the next read. Notices that come before it are kept by the system.
        fn read(&mut self) -> io::Result<()> {
            // SAFETY: the buffer and the OVERLAPPED live in this box until the read completes or
            // `Drop` has cancelled it and waited for it.
            unsafe {
                ResetEvent(self.event);
                self.overlapped = std::mem::zeroed();
                self.overlapped.hEvent = self.event;
                let started = ReadDirectoryChangesW(
                    self.dir,
                    self.buffer.as_mut_ptr().cast(),
                    u32::try_from(self.buffer.len() * 4).unwrap_or(u32::MAX),
                    1,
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

        /// What the reads gave, without waiting for them. A read that completed is started again
        /// at once, and notices the system kept meanwhile complete it at once, so they are all
        /// taken now rather than one read a poll; at most `READS` reads, the rest next time.
        pub(super) fn take(&mut self) -> io::Result<Changes> {
            let (mut changes, mut lost) = (Vec::new(), false);
            for _ in 0..READS {
                let mut bytes = 0u32;
                // SAFETY: `overlapped` belongs to the read started on `dir`.
                let done = unsafe { GetOverlappedResult(self.dir, &self.overlapped, &mut bytes, 0) };
                if done == 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() == Some(ERROR_IO_INCOMPLETE as i32) {
                        break;
                    }
                    self.reading = false;
                    if error.raw_os_error() != Some(ERROR_NOTIFY_ENUM_DIR as i32) {
                        return Err(error);
                    }
                    lost = true;
                } else {
                    self.reading = false;
                    match bytes {
                        0 => lost = true,
                        bytes => changes.extend(self.paths(bytes as usize)),
                    }
                }
                self.read()?;
            }
            Ok(match lost {
                true => Changes::Lost("change notices overflowed".into()),
                false => Changes::Paths(changes),
            })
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

    impl Drop for Reader {
        fn drop(&mut self) {
            // SAFETY: a read still running is cancelled and waited for before its buffer goes.
            unsafe {
                if self.reading {
                    CancelIoEx(self.dir, &self.overlapped);
                    let mut bytes = 0u32;
                    GetOverlappedResult(self.dir, &self.overlapped, &mut bytes, 1);
                }
                CloseHandle(self.dir);
                CloseHandle(self.event);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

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
        let mut watch = Watch::new(dir.path());
        assert_eq!(watch.take(), Changes::Started);
        assert_eq!(watch.take(), Changes::Paths(Vec::new()), "nothing changed yet");
        std::fs::write(dir.path().join("a/b/c.json"), "{}").unwrap();
        let seen = settle(&mut watch);
        assert!(seen.contains(&PathBuf::from("a\\b\\c.json")), "the write was noticed: {seen:?}");
    }

    #[test]
    fn notices_past_the_buffer_are_reported_lost() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = Watch::with_buffer(dir.path(), 64);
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
}
