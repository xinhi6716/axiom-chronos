//! An open wish typed into Claude Code, with no run log, is seen at work by its transcript in
//! Claude Code's projects directory (AM-2026-12-02-257 (8)). The transcript is found as the
//! ledger finds it, wherever Claude Code keeps it, and one that stays quiet is measured less and
//! less often.
use super::{Poller, Snapshot};
use std::{io::Write, path::Path, time::Duration};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn append(path: &Path, text: &str) {
    std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
}

/// An open wish typed into Claude Code in E:\codex\proj, with no run log.
fn typed_goal(home: &Path) {
    write(&home.join("goals/typed.json"), r#"{"wish":"typed in claude code","project":"proj","status":"active","cwd":"E:\\codex\\proj"}"#);
}

/// How long a session typed into Claude Code may go quiet while its process lives, as the desktop
/// takes it.
const QUIET: Duration = Duration::from_secs(30 * 60);

/// The engine's poll while nothing runs, as the desktop takes it.
const IDLE: Duration = Duration::from_secs(5);

const USER: &str = "{\"type\":\"user\",\"sessionId\":\"typed\"}\n";
const ASSISTANT: &str = "{\"type\":\"assistant\",\"sessionId\":\"typed\"}\n";

/// The last activity the snapshot shows for the typed wish.
fn activity(snapshot: &Option<Snapshot>) -> Option<String> {
    snapshot.as_ref()?.wishes.iter().find(|wish| wish.session == "typed")?.last_activity.clone()
}

/// Claude Code names a transcript's directory after where it was started, which a session may
/// leave before the wish is typed: the transcript is still found, and its changes move the wish's
/// last activity.
#[test]
fn a_typed_wish_moves_with_its_transcript_kept_where_claude_code_was_started() {
    let (home, projects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    typed_goal(home.path());
    // Claude Code was started in E:\codex; the session moved to E:\codex\proj before the wish.
    let transcript = projects.path().join("E--codex").join("typed.jsonl");
    write(&transcript, USER);
    let mut poller = Poller::new(home.path()).with_transcripts(projects.path().to_path_buf(), QUIET, IDLE);
    let mut snapshot = None;
    poller.refresh(&mut snapshot);
    let before = activity(&snapshot);
    assert!(before.is_some(), "the typed wish is shown");
    std::thread::sleep(Duration::from_millis(50));
    append(&transcript, ASSISTANT);
    let moved = (0..5).any(|_| {
        poller.refresh(&mut snapshot);
        activity(&snapshot) != before
    });
    assert!(moved, "the wish's last activity stayed {before:?} though its transcript, kept where Claude Code was started, changed");
}

/// Waits until what was just written has settled, so that only a change shown, or a read left to
/// do, can make a poll read it again.
fn settle() {
    std::thread::sleep(crate::base::read_view::SETTLE + Duration::from_millis(500));
}

/// A typed wish whose window closed an hour ago and left its goal open: its transcript, in the
/// directory Claude Code gives its cwd, was last written then.
fn left_open(home: &Path, projects: &Path) -> std::path::PathBuf {
    typed_goal(home);
    let transcript = projects.join("E--codex-proj").join("typed.jsonl");
    write(&transcript, USER);
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(60 * 60);
    std::fs::File::options().write(true).open(&transcript).unwrap().set_modified(hour_ago).unwrap();
    settle();
    transcript
}

/// A transcript quiet for longer than its session's process may be is measured less and less
/// often, so wishes left open when their window closed cost the idle polls almost nothing.
#[cfg(windows)]
#[test]
fn a_transcript_quiet_for_longer_than_its_process_lives_is_measured_less_and_less_often() {
    let (home, projects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    left_open(home.path(), projects.path());
    let mut poller = Poller::new(home.path()).with_transcripts(projects.path().to_path_buf(), QUIET, IDLE);
    let mut snapshot = None;
    poller.refresh(&mut snapshot);
    assert!(activity(&snapshot).is_some(), "the typed wish is shown");
    crate::base::listing::take_test_stats();
    for _ in 0..20 {
        poller.refresh(&mut snapshot);
    }
    let looks = crate::base::listing::take_test_stats();
    assert!(looks < 10, "twenty idle polls looked at a transcript quiet for an hour {looks} times");
}

/// A transcript quiet for long that is written again is seen, its last activity moving, within
/// the longest wait.
#[test]
fn a_transcript_quiet_for_long_that_is_written_again_moves_its_wish() {
    let (home, projects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let transcript = left_open(home.path(), projects.path());
    let mut poller = Poller::new(home.path()).with_transcripts(projects.path().to_path_buf(), QUIET, IDLE);
    let mut snapshot = None;
    for _ in 0..10 {
        poller.refresh(&mut snapshot);
    }
    let before = activity(&snapshot);
    append(&transcript, ASSISTANT);
    let moved = (0..70).any(|_| {
        poller.refresh(&mut snapshot);
        activity(&snapshot) != before
    });
    assert!(moved, "the wish's last activity stayed {before:?} though its transcript, quiet for an hour, was written again");
}

/// A typed wish quiet for longer than its process may be that is written again (a long tool call
/// ended) is seen within the engine's poll while nothing runs, not after the longest backoff of
/// polls, during which it would show as interrupted (AM-2026-12-02-258 (7)).
#[test]
fn a_transcript_quiet_for_long_that_is_written_again_is_seen_within_the_idle_poll() {
    let (home, projects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let transcript = left_open(home.path(), projects.path());
    let idle = Duration::from_millis(300);
    let mut poller = Poller::new(home.path()).with_transcripts(projects.path().to_path_buf(), QUIET, idle);
    let mut snapshot = None;
    // The waits between looks have grown to the longest.
    for _ in 0..72 {
        poller.refresh(&mut snapshot);
    }
    let before = activity(&snapshot);
    append(&transcript, ASSISTANT);
    std::thread::sleep(idle + Duration::from_millis(50));
    poller.refresh(&mut snapshot);
    assert_ne!(activity(&snapshot), before, "a transcript quiet for an hour, written again, was not seen a whole idle poll later");
}
