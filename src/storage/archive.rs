//! Gzip archives for individual storage files.
use crate::base::{self, Failure, Res};
use flate2::{bufread, read::GzDecoder, Compression, GzBuilder};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub const SUFFIX: &str = ".gz";
const PUBLICATION_TAG: &[u8] = b"AX\x31\x00\x01";

pub fn archived_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(SUFFIX);
    PathBuf::from(name)
}

fn has_suffix(path: &Path, suffix: &str) -> bool {
    path.as_os_str()
        .as_encoded_bytes()
        .ends_with(suffix.as_bytes())
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut bytes = Vec::new();
            GzDecoder::new(fs::File::open(archived_path(path))?).read_to_end(&mut bytes)?;
            Ok(bytes)
        }
        Err(e) => Err(e),
    }
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn exists(path: &Path) -> bool {
    path.exists() || archived_path(path).exists()
}

pub fn restore(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let archive = archived_path(path);
    let file = match fs::File::open(&archive) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    GzDecoder::new(file).read_to_end(&mut bytes)?;
    base::atomic_write(path, &bytes)?;
    fs::remove_file(archive)?;
    Ok(true)
}

/// The path `list` gives for the file `name` in `dir`, and whether `name` is its archived form.
fn logical(dir: &Path, name: &OsStr, suffix: &str) -> Option<(PathBuf, bool)> {
    let bytes = name.as_encoded_bytes();
    let archived = if bytes.ends_with(SUFFIX.as_bytes()) {
        // Removing an ASCII suffix leaves a valid self-synchronizing encoded string.
        Some(unsafe { OsStr::from_encoded_bytes_unchecked(&bytes[..bytes.len() - SUFFIX.len()]) })
    } else {
        None
    };
    if let Some(logical) = archived.filter(|s| s.as_encoded_bytes().ends_with(suffix.as_bytes())) {
        Some((dir.join(logical), true))
    } else if bytes.ends_with(suffix.as_bytes()) {
        Some((dir.join(name), false))
    } else {
        None
    }
}

pub fn list(dir: &Path, suffix: &str) -> io::Result<Vec<PathBuf>> {
    let mut paths = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        if let Some((path, _)) = logical(dir, &entry.file_name(), suffix) {
            paths.insert(path);
        }
    }
    Ok(paths.into_iter().collect())
}

/// A file `list` gives, with the metadata of the form `read` reads, as the directory listing has
/// it: on Windows that comes with the listing at no further cost. While a writer holds a file
/// open, NTFS shows its listing entry as it was when opened until the writer closes it; only
/// `fs::metadata` on the file itself sees it grow.
pub struct Listed {
    pub path: PathBuf,
    /// Only the archived form exists.
    pub archived: bool,
    pub metadata: fs::Metadata,
}

/// `list`, with each file's listing metadata; the plain form wins when both exist, as in `read`.
pub fn list_listed(dir: &Path, suffix: &str) -> io::Result<Vec<Listed>> {
    let mut listed = std::collections::BTreeMap::<PathBuf, Listed>::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some((path, archived)) = logical(dir, &entry.file_name(), suffix) else {
            continue;
        };
        if archived && listed.contains_key(&path) {
            continue;
        }
        // A file removed since the listing is left out, as a later listing would.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        listed.insert(path.clone(), Listed { path, archived, metadata });
    }
    Ok(listed.into_values().collect())
}

/// The file's metadata, or `None` while a writer may hold it open. A run's process holds its log
/// for the whole run, and NTFS keeps a held file's listing as a reader last saw it, so the listing
/// does not show it grow. On Windows the file is opened for its attributes alone, shared for
/// reading, writing and deleting, so the probe never keeps a writer from opening the file
/// (AM-2026-12-02-257 (4)); the system then names the processes that hold the file open for its
/// data. Any of the user's own, in whatever desktop session, may be writing; a system service that
/// holds the file a moment (a virus scan, the search indexer) writes no log, and a reader of the
/// user's own only makes the log measured once more. A file system that cannot name them (a
/// network share may not) is asked by the file's share mode instead. Elsewhere a file's listing
/// shows every write, so no writer needs telling apart.
pub fn metadata_unless_held(path: &Path) -> io::Result<Option<fs::Metadata>> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let file = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(path)?;
        #[cfg(test)]
        probe_tests::while_probing(path);
        let held = match held::by_a_writer(&file) {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => held::by_sharing(path)?,
            held => held?,
        };
        if held {
            return Ok(None);
        }
        file.metadata().map(Some)
    }
    #[cfg(not(windows))]
    {
        fs::metadata(path).map(Some)
    }
}

#[cfg(windows)]
mod held {
    use std::{fs::File, io, os::windows::io::AsRawHandle};
    use windows_sys::Win32::{Foundation::HANDLE, System::IO::IO_STATUS_BLOCK};

    /// FILE_INFORMATION_CLASS FileProcessIdsUsingFileInformation (ntifs.h): the processes that
    /// hold the file open, by handles that may read or write its data. An open for attributes
    /// alone, as the probe's, is not among them.
    const PROCESS_IDS_USING_FILE: u32 = 47;
    const STATUS_BUFFER_OVERFLOW: i32 = 0x8000_0005_u32 as i32;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    /// What a file system that does not answer the question says: STATUS_NOT_IMPLEMENTED,
    /// STATUS_INVALID_INFO_CLASS, STATUS_INVALID_PARAMETER, STATUS_INVALID_DEVICE_REQUEST and
    /// STATUS_NOT_SUPPORTED.
    const CANNOT_NAME: [i32; 5] =
        [0xC000_0002_u32 as i32, 0xC000_0003_u32 as i32, 0xC000_000D_u32 as i32, 0xC000_0010_u32 as i32, 0xC000_00BB_u32 as i32];

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationFile(
            file: HANDLE,
            status: *mut IO_STATUS_BLOCK,
            information: *mut core::ffi::c_void,
            length: u32,
            class: u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn ProcessIdToSessionId(process: u32, session: *mut u32) -> i32;
    }

    /// The desktop session of process `pid`; `None` when it cannot be asked.
    pub(super) fn session_of(pid: u32) -> Option<u32> {
        #[cfg(test)]
        if let Some(session) = super::probe_tests::reported_session(pid) {
            return Some(session);
        }
        let mut session = 0u32;
        // SAFETY: `session` outlives the call.
        (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
    }

    /// Whether a process that may write the log holds `file` open for its data: this process, or
    /// another this process may ask about, whatever its desktop session. The system lets a process
    /// ask about the user's own processes in any session (a run started over SSH or by a scheduled
    /// task runs in session 0), and not about a service or a system process (a virus scan, the
    /// search indexer, csrss or dwm in the user's own session), which writes no log.
    pub(super) fn by_a_writer(file: &File) -> io::Result<bool> {
        let own = std::process::id();
        Ok(match holders(file)? {
            None => true,
            Some(pids) => pids.into_iter().any(|pid| pid == own || session_of(pid).is_some()),
        })
    }

    /// Whether a handle can write to the file at `path`, on a file system that cannot name the
    /// processes holding it: opening it shared for reading and deleting but not for writing then
    /// fails with a sharing violation. The open is closed at once; a writer opening the file in
    /// that moment would fail, which only such a file system risks.
    pub(super) fn by_sharing(path: &std::path::Path) -> io::Result<bool> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
        const ERROR_SHARING_VIOLATION: i32 = 32;
        match File::options().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE).open(path) {
            Ok(_) => Ok(false),
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(true),
            Err(e) => Err(e),
        }
    }

    /// The processes that hold `file` open for its data; `None` when more do than are asked for.
    fn holders(file: &File) -> io::Result<Option<Vec<u32>>> {
        // FILE_PROCESS_IDS_USING_FILE_INFORMATION: a ULONG count, then that many ULONG_PTR ids.
        let mut ids = [0usize; 65];
        // SAFETY: IO_STATUS_BLOCK is plain data; zero is a valid initial state.
        let mut status: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
        // SAFETY: the handle is open for this call, and the buffer and status block outlive it;
        // the length given is the buffer's.
        let result = unsafe {
            NtQueryInformationFile(
                file.as_raw_handle() as HANDLE,
                &mut status,
                ids.as_mut_ptr().cast(),
                std::mem::size_of_val(&ids) as u32,
                PROCESS_IDS_USING_FILE,
            )
        };
        #[cfg(test)]
        let result = super::probe_tests::answered(result);
        match result {
            0 => {
                let count = (ids[0] as u32 as usize).min(ids.len() - 1);
                Ok(Some(ids[1..=count].iter().map(|&pid| pid as u32).collect()))
            }
            STATUS_BUFFER_OVERFLOW | STATUS_INFO_LENGTH_MISMATCH => Ok(None),
            status if CANNOT_NAME.contains(&status) => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("the file system cannot name the processes that hold the file (NTSTATUS {:#010x})", status as u32),
            )),
            status => Err(io::Error::other(format!(
                "cannot tell which processes hold the file (NTSTATUS {:#010x})",
                status as u32
            ))),
        }
    }
}

#[cfg(all(test, windows))]
#[path = "archive_probe_tests.rs"]
mod probe_tests;

#[derive(Debug)]
pub struct Compressed {
    pub original_bytes: u64,
    pub archived_bytes: u64,
}

pub fn compress(path: &Path) -> Res<Compressed> {
    compress_inner(path).map_err(|e| Failure::new("io", e.to_string()))
}

/// Admit a new publication or a retry of the same publication. Compression
/// rechecks both identities and verifies the payload before unlinking.
pub(super) fn can_compress(path: &Path) -> io::Result<bool> {
    let archive = archived_path(path);
    match fs::symlink_metadata(&archive) {
        Ok(metadata) if !metadata.is_file() => return Ok(false),
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e),
    }
    let published = match open_archive(&archive) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e),
    };
    let mut decoder = bufread::GzDecoder::new(BufReader::new(&published));
    let Some(header) = decoder.header() else {
        if let Err(e) = decoder.read(&mut []) {
            match e.kind() {
                io::ErrorKind::InvalidInput | io::ErrorKind::UnexpectedEof
                    if e.raw_os_error().is_none() => (),
                _ => return Err(e),
            }
        }
        return Ok(false);
    };
    let Some(extra) = header.extra().filter(|extra| extra.starts_with(PUBLICATION_TAG)) else {
        return Ok(false);
    };
    let source = match open_source(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    Ok(extra == publication_header(&file_id(&source)?, &published)?.as_slice())
}

fn compress_inner(path: &Path) -> io::Result<Compressed> {
    if has_suffix(path, SUFFIX) {
        return Err(not_regular());
    }
    let mut source = open_source(path)?;
    let source_id = file_id(&source)?;
    let mut original = Vec::new();
    source.read_to_end(&mut original)?;
    let archive = archived_path(path);
    let published = match open_archive(&archive) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            publish_verified(&archive, &source_id, &original)?;
            open_archive(&archive)?
        }
        Err(e) => return Err(e),
    };
    let mut decoder = bufread::GzDecoder::new(BufReader::new(&published));
    let expected = publication_header(&source_id, &published)?;
    if decoder.header().and_then(|h| h.extra()) != Some(expected.as_slice()) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "gzip belongs to a different publication",
        ));
    }
    verify(&mut decoder, &original)?;
    let archived_bytes = published.metadata()?.len();
    unlink_source(path, &source_id)?;
    Ok(Compressed {
        original_bytes: original.len() as u64,
        archived_bytes,
    })
}

fn not_regular() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file")
}

fn regular(file: File) -> io::Result<File> {
    if !file.metadata()?.file_type().is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

fn read_options() -> OpenOptions {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options
}

#[cfg(windows)]
fn open_source(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
    regular(
        read_options()
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(path)?,
    )
}

#[cfg(unix)]
fn open_source(path: &Path) -> io::Result<File> {
    open_archive(path)
}

fn open_archive(path: &Path) -> io::Result<File> {
    regular(read_options().open(path)?)
}

type FileId = [u8; 24];

#[cfg(windows)]
fn file_id(file: &File) -> io::Result<FileId> {
    use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
    };
    let mut info = MaybeUninit::<FILE_ID_INFO>::uninit();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    let mut id = [0; 24];
    id[..8].copy_from_slice(&info.VolumeSerialNumber.to_le_bytes());
    id[8..].copy_from_slice(&info.FileId.Identifier);
    Ok(id)
}

#[cfg(unix)]
fn file_id(file: &File) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    let mut id = [0; 24];
    id[..8].copy_from_slice(&metadata.dev().to_le_bytes());
    id[8..16].copy_from_slice(&metadata.ino().to_le_bytes());
    Ok(id)
}

/// This gzip extra subfield binds a publication to both files even across a
/// process restart. Copying the gzip creates a different filesystem identity.
fn publication_header(source_id: &FileId, archive: &File) -> io::Result<Vec<u8>> {
    let archive_id = file_id(archive)?;
    Ok([PUBLICATION_TAG, source_id, &archive_id].concat())
}

fn verify(decoder: &mut bufread::GzDecoder<BufReader<&File>>, original: &[u8]) -> io::Result<()> {
    let mut buffer = [0; 8192];
    for expected in original.chunks(buffer.len()) {
        let actual = &mut buffer[..expected.len()];
        decoder.read_exact(actual)?;
        if actual != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "gzip payload differs from the source",
            ));
        }
    }
    if decoder.read(&mut buffer[..1])? != 0 || !decoder.get_mut().fill_buf()?.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "gzip contains trailing data",
        ));
    }
    Ok(())
}

fn publish_verified(archive: &Path, source_id: &FileId, original: &[u8]) -> io::Result<()> {
    let mut temp_name = archive.as_os_str().to_os_string();
    temp_name.push(format!(".{}.tmp", base::unique()));
    let temp = PathBuf::from(temp_name);
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        let header = publication_header(source_id, &file)?;
        let mut encoder = GzBuilder::new()
            .extra(header)
            .write(file, Compression::default());
        encoder.write_all(original)?;
        let mut file = encoder.finish()?;
        file.sync_all()?;
        file.rewind()?;
        verify(&mut bufread::GzDecoder::new(BufReader::new(&file)), original)?;
        drop(file);
        publish(&temp, archive)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(windows)]
fn publish(temp: &Path, archive: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    let temp = fs::canonicalize(temp)?;
    let archive = temp.with_file_name(archive.file_name().ok_or_else(not_regular)?);
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let temp = wide(&temp);
    let archive = wide(&archive);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if unsafe { MoveFileExW(temp.as_ptr(), archive.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(5 | 32)) || Instant::now() >= deadline {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn publish(temp: &Path, archive: &Path) -> io::Result<()> {
    fs::hard_link(temp, archive)?;
    fs::remove_file(temp)
}

fn verify_source_id(file: &File, expected: &FileId) -> io::Result<()> {
    if &file_id(file)? != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source identity changed before unlink",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn unlink_source(path: &Path, expected: &FileId) -> io::Result<()> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::GENERIC_READ,
        Storage::FileSystem::{
            FileDispositionInfoEx, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_FLAG_DELETE,
            FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX,
        },
    };
    let file = regular(
        read_options()
            .access_mode(GENERIC_READ | DELETE)
            .open(path)?,
    )?;
    verify_source_id(&file, expected)?;
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfoEx,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn unlink_source(path: &Path, expected: &FileId) -> io::Result<()> {
    verify_source_id(&open_source(path)?, expected)?;
    fs::remove_file(path)
}

pub fn eligible(path: &Path, now: SystemTime, after_days: u64) -> bool {
    if has_suffix(path, SUFFIX) {
        return false;
    }
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_file() {
        return false;
    }
    let Some(seconds) = after_days.checked_mul(24 * 60 * 60) else {
        return false;
    };
    metadata
        .modified()
        .ok()
        .and_then(|mtime| now.duration_since(mtime).ok())
        .is_some_and(|age| age > Duration::from_secs(seconds))
}
