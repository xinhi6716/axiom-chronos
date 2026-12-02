//! An open wish typed into Claude Code, with no run log, is seen at work by its transcript in
//! Claude Code's projects directory (AM-2026-12-02-257 (8)). The transcript is found as the
//! ledger finds it, wherever Claude Code keeps it.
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
    let mut poller = Poller::new(home.path()).with_transcripts(projects.path().to_path_buf());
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
