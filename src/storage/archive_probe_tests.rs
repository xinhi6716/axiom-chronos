//! The probe that asks whether a writer holds a log keeps no writer from opening it
//! (AM-2026-12-02-257 (4)): a writer that opened the log while the probe held it would fail.
use super::{metadata_unless_held, probe_held, Held};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::Write,
    path::Path,
    process::{Child, Stdio},
    time::{Duration, Instant},
};

thread_local! {
    static WHILE_PROBING: RefCell<Option<Box<dyn FnMut(&Path)>>> = const { RefCell::new(None) };
    static SESSION_REPORTED: Cell<Option<u32>> = const { Cell::new(None) };
    static NAMES_NO_HOLDERS: Cell<bool> = const { Cell::new(false) };
}

/// What the file system answers, on this thread, when asked which processes hold a file: as a
/// test makes it, a file system that cannot name them (STATUS_INVALID_INFO_CLASS).
pub(super) fn answered(status: i32) -> i32 {
    if NAMES_NO_HOLDERS.get() {
        0xC000_0003_u32 as i32
    } else {
        status
    }
}

/// The desktop session a test makes the system report, on this thread, for a process other than
/// this one.
pub(super) fn reported_session(pid: u32) -> Option<u32> {
    SESSION_REPORTED.get().filter(|_| pid != std::process::id())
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

/// A child process that has written a line to `path` and holds it open for appending until it
/// ends, a few seconds later.
fn holding(path: &Path) -> Child {
    use std::os::windows::process::CommandExt;
    let before = fs::metadata(path).unwrap().len();
    let name = path.file_name().unwrap().to_str().unwrap();
    let mut command = crate::base::proc::cmd("cmd");
    command
        .current_dir(path.parent().unwrap())
        .raw_arg(format!("/d /c \"(echo held& ping -n 4 127.0.0.1 >nul) >> {name}\""))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while fs::metadata(path).unwrap().len() == before {
        assert!(Instant::now() < until, "the child process never wrote to the log");
        std::thread::sleep(Duration::from_millis(10));
    }
    child
}

/// A writer in another process holds the log until it ends, and the log is held that long.
#[test]
fn a_log_a_writer_in_another_process_holds_is_held_until_it_exits() {
    let dir = tempfile::tempdir().unwrap();
    let path = log(dir.path());
    let mut writer = holding(&path);
    let held = metadata_unless_held(&path);
    writer.wait().unwrap();
    assert!(matches!(held, Ok(None)), "a log a writer in another process holds open was {held:?}, not held");
    let free = metadata_unless_held(&path).unwrap();
    assert_eq!(free.map(|meta| meta.len()), Some(fs::metadata(&path).unwrap().len()), "a log whose writer ended gives its metadata");
}

/// A run of the user's started in another desktop session (over SSH, or by a scheduled task, both
/// in session 0) may be writing the log it holds, so the log is held: were it not, its listing
/// would show none of the run's writes until the run closed it (AM-2026-12-02-257 (4)).
#[test]
fn a_log_a_writer_of_this_user_holds_from_another_session_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let path = log(dir.path());
    let mut writer = holding(&path);
    let other = match super::held::session_of(std::process::id()) {
        Some(0) => 1,
        _ => 0,
    };
    SESSION_REPORTED.set(Some(other));
    let held = metadata_unless_held(&path);
    SESSION_REPORTED.set(None);
    writer.wait().unwrap();
    assert!(matches!(held, Ok(None)), "a log a writer of this user holds from session {other} was {held:?}, not held");
}

/// On a file system that cannot name the processes holding a file (SMB, FAT, exFAT), a log may
/// be held whether or not a writer has it: asking its share mode instead would open its data and
/// keep a writer out meanwhile (AM-2026-12-02-258 (6)). Its metadata is as the probe's own open
/// reads it, so the poller measures it through that, on each poll only while its wish is open.
#[test]
fn a_log_on_a_file_system_that_cannot_name_its_holders_may_be_held_and_is_measured_through_the_probe() {
    let dir = tempfile::tempdir().unwrap();
    let path = log(dir.path());
    NAMES_NO_HOLDERS.set(true);
    let free = probe_held(&path);
    let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writer.write_all(b"{}\n").unwrap();
    let held = probe_held(&path);
    drop(writer);
    let unless_held = metadata_unless_held(&path);
    NAMES_NO_HOLDERS.set(false);
    let len = fs::metadata(&path).unwrap().len();
    assert!(matches!(free, Ok(Held::Unknown(_))), "a log no writer holds was {free:?}, not one that may be held");
    assert!(matches!(&held, Ok(Held::Unknown(meta)) if meta.len() == len), "a log a writer holds was {held:?}, not one that may be held, {len} bytes long");
    assert!(matches!(unless_held, Ok(None)), "a log that may be held gave its metadata as if free: {unless_held:?}");
}

/// Makes the file system, on this thread, one that cannot name the processes holding a file, as
/// a network share may be, for a reader of logs elsewhere to see.
pub(crate) fn cannot_name_holders(on: bool) {
    NAMES_NO_HOLDERS.set(on);
}

/// On a file system that cannot name the processes holding a file (SMB, FAT, exFAT), the probe
/// still keeps no writer from opening the log while it looks (AM-2026-12-02-258 (6)).
#[test]
fn a_writer_can_open_a_log_for_writing_while_the_probe_holds_it_where_holders_cannot_be_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = log(dir.path());
    NAMES_NO_HOLDERS.set(true);
    let opened = probed(&path, |path| {
        fs::OpenOptions::new().append(true).open(path).and_then(|mut f| f.write_all(b"{}\n")).map_err(|e| e.to_string())
    });
    NAMES_NO_HOLDERS.set(false);
    assert_eq!(opened, Some(Ok(())), "a writer could not open the log for writing while the probe held it, on a file system that cannot name its holders");
}
