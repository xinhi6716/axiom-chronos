//! What the engine pushes, and so how often the window is drawn, must not grow with the number of
//! wishes nobody is working on (AM-2026-12-02-256 (5)): at 200 open wishes whose processes were
//! gone, the app drew 116 frames a minute, two for each ledger of the backlog the engine worked
//! through one wish per tick.
use super::*;
use std::io::Write as _;

/// `n` open wishes whose processes are gone, each with a log written just now, and `live` more
/// whose logs a writer holds open; the writers are returned.
fn open_wishes(home: &Path, n: usize, live: usize) -> Vec<fs::File> {
    let mut writers = Vec::new();
    for i in 0..n + live {
        let session = format!("s{i}");
        goal_file(home, &session, json!({"wish":format!("wish {i}"),"project":"proj","status":"active","cwd":"E:\\codex\\proj"}));
        let path = home.join("logs").join(format!("20261109-1000{i:02}-wish.jsonl"));
        let init = json!({"type":"system","subtype":"init","session_id":session,"cwd":"E:\\codex\\proj"});
        if i < n {
            write(&path, &format!("{init}\n"));
        } else {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut writer = fs::File::create(&path).unwrap();
            writer.write_all(format!("{init}\n").as_bytes()).unwrap();
            writers.push(writer);
        }
    }
    writers
}

/// Ticks the engine and answers what its helpers send back, until no ledger is due.
fn work_through_ledgers(rig: &mut Rig) -> Vec<Vec<String>> {
    let mut replies = Vec::new();
    for _ in 0..40 {
        rig.engine.tick();
        if !rig.engine.ledger_busy {
            break;
        }
        match rig._receiver.recv_timeout(Duration::from_secs(30)).expect("the ledger helper answers") {
            Command::Ledger(done) => {
                replies.push(done.iter().map(|reply| reply.session.clone()).collect());
                rig.engine.handle(Command::Ledger(done));
            }
            other => {
                rig.engine.handle(other);
            }
        }
    }
    replies
}

/// A ledger is for a wish whose process may be live, and for the one on screen: an open wish
/// whose process is gone gets none until it is opened, so the backlog does not grow with them.
#[cfg(windows)]
#[test]
fn ledgers_are_read_only_for_wishes_a_live_writer_holds_and_the_one_on_screen() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    let _writers = open_wishes(&home, 6, 1);
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    work_through_ledgers(&mut rig);
    let mut read: Vec<&String> = rig.engine.ledgers.keys().collect();
    read.sort();
    assert_eq!(read, ["s6"], "ledgers were read for the wishes {read:?}, not only the one a live writer holds");
    rig.engine.handle(Command::Follow("s2".into()));
    work_through_ledgers(&mut rig);
    assert!(rig.engine.ledgers.contains_key("s2"), "the wish on screen gets its ledger");
}

/// The ledgers due at once are read in one helper run and reach the screen in one batch.
#[cfg(windows)]
#[test]
fn the_ledgers_due_at_once_come_back_together() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    let _writers = open_wishes(&home, 0, 3);
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    let replies = work_through_ledgers(&mut rig);
    assert_eq!(replies.len(), 1, "the three live wishes' ledgers came back in {} replies: {replies:?}", replies.len());
}

/// A live run's elapsed time runs on with the clock. The engine leaves it to the screen that draws
/// it, so an open wish reads the same to the engine as its minutes pass and pushes nothing.
#[test]
fn an_active_run_reads_the_same_to_the_engine_as_its_minutes_pass() {
    let dir = tempfile::tempdir().unwrap();
    open_wishes(dir.path(), 1, 0);
    let now = SystemTime::now();
    let first = map_one(dir.path(), None, now);
    let later = map_one(dir.path(), None, now + Duration::from_secs(61));
    assert_eq!(first.status, RunStatus::Active, "the wish was written just now");
    assert_eq!(first, later, "an active run read differently to the engine a minute later");
    let start = first.started_at.unwrap();
    assert_eq!(
        first.elapsed_at(start + 3 * 3600 + 5 * 60 + 7).as_deref(),
        Some("3 h 5 m"),
        "the screen draws a live run's elapsed time from its start"
    );
}

/// An open wish typed into Claude Code has no run log in the home, and its ledger is all there is
/// of its usage: it gets one while it is open.
#[test]
fn an_open_wish_with_no_run_log_gets_its_ledger() {
    let mut rig = rig();
    let home = rig.engine.home.clone();
    goal_file(&home, "typed", json!({"wish":"typed in claude code","project":"proj","status":"active","cwd":"E:\\codex\\proj"}));
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    work_through_ledgers(&mut rig);
    assert!(rig.engine.ledgers.contains_key("typed"), "the open wish with no run log got no ledger: {:?}", rig.engine.ledgers.keys().collect::<Vec<_>>());
}

/// An open wish typed into Claude Code keeps getting its ledger while it runs: each time its
/// transcript shows a change, once the ledger's wait is over, not only the first time
/// (AM-2026-12-02-257 (8)).
#[test]
fn an_open_wish_with_no_run_log_gets_its_ledger_again_when_its_transcript_changes() {
    let mut rig = rig();
    let (home, projects) = (rig.engine.home.clone(), rig.engine.projects.clone());
    goal_file(&home, "typed", json!({"wish":"typed in claude code","project":"proj","status":"active","cwd":"E:\\codex\\proj"}));
    // Claude Code's directory for E:\codex\proj.
    let transcript = projects.join("E--codex-proj").join("typed.jsonl");
    write(&transcript, &format!("{}\n", json!({"type":"user","sessionId":"typed","cwd":"E:\\codex\\proj"})));
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    work_through_ledgers(&mut rig);
    assert!(rig.engine.ledgers.contains_key("typed"), "the open wish with no run log got no ledger");
    // The ledger's wait is over, and the session goes on writing its transcript.
    rig.engine.ledgers.get_mut("typed").unwrap().at -= LEDGER_EVERY + Duration::from_secs(1);
    std::thread::sleep(Duration::from_millis(20));
    fs::OpenOptions::new().append(true).open(&transcript).unwrap().write_all(format!("{}\n", json!({"type":"assistant","sessionId":"typed"})).as_bytes()).unwrap();
    let again = work_through_ledgers(&mut rig);
    assert!(again.iter().flatten().any(|session| session == "typed"), "the open wish whose transcript changed got no ledger again: {again:?}");
}
