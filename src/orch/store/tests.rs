use super::*;
use super::locking::*;

use std::process::Stdio;

#[test]
fn a_holder_that_never_lets_go_ends_the_wait_with_an_error() {
    let t = tempfile::tempdir().unwrap();
    let mut command = crate::base::proc::cmd(if cfg!(windows) { "cmd" } else { "sh" });
    command.args(if cfg!(windows) {
        ["/C", "more"]
    } else {
        ["-c", "cat"]
    });
    let mut holder = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let lock = t.path().join(".orch.lock");
    std::fs::write(
        &lock,
        format!(
            "{}
",
            holder.id()
        ),
    )
    .unwrap();
    let started = Instant::now();
    let refused = acquire(
        t.path(),
        false,
        &mut String::new(),
        Duration::from_millis(150),
    )
    .err()
    .expect("a live holder keeps the lock");
    assert!(refused.message.contains("store lock held"));
    assert!(started.elapsed() >= Duration::from_millis(150));
    assert_eq!(
        std::fs::read_to_string(&lock).unwrap().trim(),
        holder.id().to_string()
    );
    drop(holder.stdin.take());
    holder.wait().unwrap();
}

fn lock_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".orch.lock"))
        .collect()
}

#[test]
fn a_reclaimer_that_died_mid_reclaim_does_not_keep_a_dead_holders_lock() {
    let short = Duration::from_millis(300);
    let t = tempfile::tempdir().unwrap();
    let lock = t.path().join(".orch.lock");
    // Pid 4294967295 held the lock and died; pid 4294967294 claimed the reclaim and died too.
    std::fs::write(&lock, "4294967295\n").unwrap();
    let marker = t.path().join(".orch.lock.4294967295.stale");
    std::fs::write(&marker, "4294967294\n").unwrap();
    let mut note = String::new();
    let held = acquire(t.path(), false, &mut note, short)
        .expect("an abandoned reclaim marker is itself reclaimed");
    assert!(note.contains("replacing stale store lock"), "{note}");
    drop(held);
    assert!(
        lock_files(t.path()).is_empty(),
        "{:?}",
        lock_files(t.path())
    );

    // A reclaimer that died before writing its pid leaves an empty marker.
    std::fs::write(&lock, "4294967295\n").unwrap();
    let empty = std::fs::File::create(&marker).unwrap();
    empty
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    drop(empty);
    drop(acquire(t.path(), false, &mut String::new(), short).expect("an old empty marker"));
    assert!(
        lock_files(t.path()).is_empty(),
        "{:?}",
        lock_files(t.path())
    );

    // A live reclaimer keeps its claim, and every level of a dead chain is cleared once it ends.
    let mut command = crate::base::proc::cmd(if cfg!(windows) { "cmd" } else { "sh" });
    command.args(if cfg!(windows) {
        ["/C", "more"]
    } else {
        ["-c", "cat"]
    });
    let mut claimant = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    std::fs::write(&lock, "4294967295\n").unwrap();
    std::fs::write(&marker, "4294967294\n").unwrap();
    let second = t
        .path()
        .join(".orch.lock.4294967295.stale.4294967294.stale");
    std::fs::write(&second, format!("{}\n", claimant.id())).unwrap();
    assert!(acquire(t.path(), false, &mut String::new(), short).is_err());
    assert_eq!(std::fs::read_to_string(&lock).unwrap().trim(), "4294967295");
    drop(claimant.stdin.take());
    claimant.wait().unwrap();
    drop(acquire(t.path(), false, &mut String::new(), short).expect("the claimant died"));
    assert!(
        lock_files(t.path()).is_empty(),
        "{:?}",
        lock_files(t.path())
    );
}

/// A thread of this process that never releases the store lock must not freeze the
/// other threads: their wait ends with an error at the deadline, like a wait on another
/// process does.
#[test]
fn a_thread_that_never_lets_go_ends_another_threads_wait_with_an_error() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().to_path_buf();
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn({
        let store = store.clone();
        move || {
            let _call = call_scope("orch unit add pn-usage-2 --fixes pn-usage");
            let lock = lock_store(&store).unwrap();
            held_tx.send(()).unwrap();
            let _ = release_rx.recv();
            drop(lock);
        }
    });
    held_rx.recv().unwrap();
    let wait = Duration::from_millis(300);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn({
        let store = store.clone();
        move || {
            let started = Instant::now();
            let result = acquire(&store, false, &mut String::new(), wait).map(drop);
            let _ = done_tx.send((result, started.elapsed()));
        }
    });
    let (result, elapsed) = done_rx
        .recv_timeout(wait + Duration::from_secs(10))
        .expect("a waiter must not hang behind a holder in its own process");
    let refused = result.expect_err("a held lock refuses the waiter");
    assert!(elapsed >= wait, "{elapsed:?}");
    assert!(
        refused
            .message
            .contains(&format!("store lock held by pid {}", std::process::id())),
        "{}",
        refused.message
    );
    assert!(
        refused.message.contains(
            "(orch unit add pn-usage-2 --fixes pn-usage, since 20"
        ) && refused.message.ends_with("in another thread of this process"),
        "{}",
        refused.message
    );
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    drop(acquire(&store, false, &mut String::new(), wait).expect("released"));
}

#[test]
fn a_thread_that_takes_the_lock_it_holds_is_refused_at_once() {
    let t = tempfile::tempdir().unwrap();
    let _call = call_scope("orch handoff --next x");
    let held = lock_store(t.path()).unwrap();
    let started = Instant::now();
    let refused = acquire(t.path(), false, &mut String::new(), Duration::from_secs(30))
        .err()
        .expect("a nested take refuses");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(
        refused.message.contains(&format!(
            "store lock held by pid {} (orch handoff --next x, since 20",
            std::process::id()
        )) && refused.message.contains("this same thread"),
        "{}",
        refused.message
    );
    drop(held);
    drop(lock_store(t.path()).expect("released"));
}

#[test]
fn a_patient_thread_waits_past_the_deadline_and_others_still_fail() {
    let t = tempfile::tempdir().unwrap();
    let store = t.path().to_path_buf();
    let wait = Duration::from_millis(150);
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let holder = std::thread::spawn({
        let store = store.clone();
        move || {
            let lock = lock_store(&store).unwrap();
            held_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(700));
            drop(lock);
        }
    });
    held_rx.recv().unwrap();
    let impatient = acquire(&store, false, &mut String::new(), wait)
        .err()
        .expect("an ordinary wait ends at its deadline");
    assert_eq!(impatient.kind, LOCK_TIMEOUT, "{}", impatient.message);
    let started = Instant::now();
    let patient = std::thread::spawn({
        let store = store.clone();
        move || {
            let _patient = patient_scope();
            acquire(&store, false, &mut String::new(), wait).map(drop)
        }
    });
    patient.join().unwrap().expect("a patient wait outlasts the holder");
    assert!(started.elapsed() > wait, "{:?}", started.elapsed());
    holder.join().unwrap();
    assert!(!PATIENT.with(|p| p.get()));
}

fn live_process() -> std::process::Child {
    let mut command = crate::base::proc::cmd(if cfg!(windows) { "cmd" } else { "sh" });
    command.args(if cfg!(windows) {
        ["/C", "more"]
    } else {
        ["-c", "cat"]
    });
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn the_lock_file_names_its_holder_and_waiters_report_it() {
    let short = Duration::from_millis(150);
    let t = tempfile::tempdir().unwrap();
    let lock = t.path().join(".orch.lock");

    // A live holder from another process: the refusal names its pid, call and start.
    let mut holder = live_process();
    std::fs::write(
        &lock,
        format!(
            "{}\ncall orch unit add pn-usage-2 --fixes pn-usage\nstarted 2026-11-14T13:37:59Z\n",
            holder.id()
        ),
    )
    .unwrap();
    let refused = acquire(t.path(), false, &mut String::new(), short)
        .err()
        .expect("a live holder keeps the lock");
    assert!(
        refused.message.contains(&format!(
            "store lock held by pid {} (orch unit add pn-usage-2 --fixes pn-usage, since 2026-11-14T13:37:59Z)",
            holder.id()
        )),
        "{}",
        refused.message
    );
    assert!(!refused.message.contains('\n'), "{}", refused.message);
    drop(holder.stdin.take());
    holder.wait().unwrap();

    // A dead holder's record is reclaimed by its pid.
    std::fs::write(
        &lock,
        "4294967295\ncall orch verify u1 --repo r\nstarted 2026-11-14T13:00:00Z\n",
    )
    .unwrap();
    let mut note = String::new();
    let held = acquire(t.path(), false, &mut note, short).expect("a dead holder is replaced");
    assert!(
        note.contains("replacing stale store lock (pid 4294967295 is dead)"),
        "{note}"
    );
    assert!(note.contains("orch verify u1 --repo r"), "{note}");

    // The lock this process holds records its pid, its call and when it started.
    let text = std::fs::read_to_string(&lock).unwrap();
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(std::process::id().to_string().as_str()), "{text}");
    assert!(
        lines.clone().any(|l| l.starts_with("call ") && l.len() > "call ".len()),
        "{text}"
    );
    assert!(
        lines.any(|l| l
            .strip_prefix("started ")
            .is_some_and(|s| s.starts_with("20") && s.ends_with('Z'))),
        "{text}"
    );
    drop(held);
    assert!(!lock.exists());
}

/// `unit add --fixes` scans the evidence of every unit; that scan runs before the store
/// lock, which is held only to re-check the units and write.
#[test]
fn unit_add_fixes_holds_the_store_lock_briefly_on_a_large_store() {
    use std::sync::atomic::{AtomicBool, Ordering};
    const UNITS: usize = 800;
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    let call = |args: &[&str]| {
        run(
            p,
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            false,
            false,
        )
    };
    assert_eq!(call(&["init"]).exit_code, 0);
    let brief = p.join("brief.md");
    std::fs::write(&brief, "GOAL g\nRISK trivial\nSCOPE src/a\nVERIFY echo ok\n").unwrap();
    let fix = p.join("fix.md");
    std::fs::write(&fix, "GOAL g\nRISK trivial\nSCOPE src/a\nVERIFY echo ok\n").unwrap();
    std::fs::write(
        p.join("modules.md"),
        "## core\nPURPOSE x\nPATHS src/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\nROUTING\n  default terra/medium trivial reason\n",
    )
    .unwrap();
    let brief = brief.to_str().unwrap();
    let mut units = format!("{HEADER}\n");
    for i in 0..UNITS {
        units.push_str(&format!("u{i}\tcore\tpending\t\t\t\t{brief}\n"));
    }
    units.push_str(&format!("origin\tcore\tpending\t\t\t\t{brief}\n"));
    std::fs::write(p.join("units.tsv"), units).unwrap();

    let lock = p.join(".orch.lock");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let probe = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let (mut longest, mut since) = (Duration::ZERO, None::<Instant>);
            while !stop.load(Ordering::Relaxed) {
                if lock.exists() {
                    longest = longest.max(since.get_or_insert_with(Instant::now).elapsed());
                } else {
                    since = None;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            longest
        }
    });
    let started = Instant::now();
    let out = call(&[
        "unit",
        "add",
        "fix",
        "--track",
        "core",
        "--brief",
        fix.to_str().unwrap(),
        "--fixes",
        "origin",
    ]);
    let total = started.elapsed();
    stop.store(true, Ordering::Relaxed);
    let held = probe.join().unwrap();
    assert_eq!(out.exit_code, 0, "{}", out.stderr);
    let rows = read_units(p).unwrap();
    assert_eq!(rows.len(), UNITS + 2);
    assert_eq!(rows[UNITS].superseded_by(), Some("fix"));
    assert_eq!(fixed_unit(p, "fix").unwrap().as_deref(), Some("origin"));
    eprintln!("unit add --fixes held the store lock {held:?} of {total:?}");
    assert!(
        held < Duration::from_secs(2),
        "the store lock was held for {held:?} of {total:?}"
    );
}
