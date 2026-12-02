use axiom::{goal, orch};
use std::fs;

#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod completion_fixture;

#[test]
fn goal_persists_classified_playbook() {
    let home = tempfile::tempdir().unwrap();
    let g = goal::open(home.path(), "s", "unmatched work", None).unwrap();
    assert_eq!(
        g.other.get("playbook").and_then(|v| v.as_str()),
        Some("figure-it-out"),
        "persist the router fallback on goal creation"
    );
    assert_eq!(
        goal::load(home.path(), "s").unwrap().unwrap().other["playbook"],
        "figure-it-out"
    );
}

#[test]
fn persisted_forensics_mode_follows_the_live_router() {
    let home = tempfile::tempdir().unwrap();
    goal::open(home.path(), "s", "capture a live profile", home.path().to_str()).unwrap();
    goal::set_mode(home.path(), "s", "change").unwrap();
    let g = goal::load(home.path(), "s").unwrap().unwrap();
    assert_eq!(g.mode.as_deref(), Some("answer"), "a runtime-forensics goal persists the router's answer mode");
    assert_eq!(g.other["playbook"], "runtime-forensics");
}

fn close_fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let g = goal::open(home.path(), "s", "test closure", home.path().to_str()).unwrap();
    let store = orch::store_for_goal(home.path(), &g).unwrap();
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(
        store.join("reports/attempt.txt"),
        "local verification failed",
    )
    .unwrap();
    (home, store)
}

#[test]
fn blocked_close_without_reserved_reason_refused() {
    let (home, store) = close_fixture();
    let close = |note| goal::set_status(home.path(), "s", "blocked", Some(note));
    let note = "Reason: person_request:1\nTried: local verification\nEvidence: reports/attempt.txt";
    assert!(
        close(note).is_err(),
        "a claimed person_request needs a matching event in this wish"
    );
    let e = orch::events::append_event(
        &store,
        "person_request",
        None,
        None,
        serde_json::json!({"reason":"requires owner"}),
    )
    .unwrap();
    assert_eq!(e.seq, 1);
    assert!(close(note).is_ok());

    let wrong = "Reason: approval_denied:1\nTried: local verification\nEvidence: reports/attempt.txt";
    assert_eq!(close(wrong).unwrap_err().kind, "blocked_authority");
    let other = "Reason: I stopped looking\nTried: local verification\nEvidence: reports/attempt.txt";
    assert_eq!(close(other).unwrap_err().kind, "blocked_authority");

    let approval = orch::events::append_event(&store, "approval_denied", None, None, serde_json::json!({})).unwrap();
    let reason = format!("Reason: approval_denied:{}\nTried: local verification\nEvidence: reports/attempt.txt", approval.seq);
    assert!(close(&reason).is_ok());

    use std::io::Write;
    let mut foreign = approval;
    foreign.seq += 1;
    foreign.wish = "w-1234567890123-other1".into();
    let mut log = fs::OpenOptions::new().append(true).open(store.join("events.jsonl")).unwrap();
    writeln!(log, "{}", serde_json::to_string(&foreign).unwrap()).unwrap();
    let reason = format!("Reason: approval_denied:{}\nTried: local verification\nEvidence: reports/attempt.txt", foreign.seq);
    assert_eq!(close(&reason).unwrap_err().kind, "blocked_authority");
}

#[test]
fn blocked_close_without_write_up_refused() {
    let (home, _) = close_fixture();
    let close = |note| goal::set_status(home.path(), "s", "blocked", Some(note));
    assert!(
        close("Reason: credential required").is_err(),
        "reserved authority alone is not an evidence-backed write-up"
    );
    assert!(
        close("Reason: credential required\nTried: checked\nEvidence: reports/absent.txt").is_err()
    );
    assert!(
        close("Reason: credential required\nTried: checked\nEvidence: reports/attempt.txt").is_ok()
    );
}

#[test]
fn inconclusive_close_of_a_project_wish_needs_the_write_up() {
    let (home, store) = close_fixture();
    assert!(!store.join("policy.json").exists(), "the default policy: dual-core is off");
    let close = |note| goal::set_status(home.path(), "s", "inconclusive", Some(note));
    for note in [
        "insufficient evidence",
        "Tried: two runs of the cache change",
        "Tried: two runs of the cache change\nEvidence: reports/absent.txt",
        "Evidence: reports/attempt.txt",
    ] {
        assert_eq!(
            close(note).err().map(|e| e.kind).as_deref(),
            Some("blocked_write_up"),
            "an inconclusive close of a project wish needs Tried: and an Evidence: file in the wish store: {note:?}"
        );
        assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "active");
    }
    let note = "Tried: two runs of the cache change\nEvidence: reports/attempt.txt";
    assert!(close(note).is_ok(), "the write-up needs no person or reserved authority reason");
    assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "inconclusive");
}

#[test]
fn inconclusive_evidence_is_an_attempt_artifact_not_the_stores_bookkeeping() {
    let (home, store) = close_fixture();
    let bookkeeping = ["units.tsv", "events.jsonl", "decisions.tsv", "claims.tsv", "step-journal.json"];
    for file in bookkeeping {
        fs::write(store.join(file), "written by the engine for every wish\n").unwrap();
    }
    let close = |evidence: &str| {
        let note = format!("Tried: two runs of the cache change\nEvidence: {evidence}");
        goal::set_status(home.path(), "s", "inconclusive", Some(&note))
    };
    for evidence in bookkeeping.into_iter().chain(["UNITS.TSV"]) {
        assert_eq!(
            close(evidence).err().map(|e| e.kind).as_deref(),
            Some("blocked_write_up"),
            "store bookkeeping exists whether or not anything was tried, so it is no attempt evidence: {evidence}"
        );
        assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "active");
    }
    assert!(close("reports/attempt.txt").is_ok(), "a file the attempt left in the store is evidence");
}

/// AM-2026-12-02-255 (1): the evidence is an allow-list, not a deny-list of bookkeeping.
#[test]
fn inconclusive_evidence_is_a_file_under_reports_astra_or_receipts() {
    let (home, store) = close_fixture();
    goal::set_mode(home.path(), "s", "answer").unwrap();
    assert!(!store.join("policy.json").exists(), "the default policy: dual-core is off");
    assert_eq!(orch::run(&store, &["init".to_string()], false, false).exit_code, 0);
    orch::events::append_event(&store, "person_request", None, None, serde_json::json!({})).unwrap();
    fs::write(store.join("answer.md"), "an answer left at the top of the store").unwrap();
    fs::create_dir_all(store.join("briefs")).unwrap();
    fs::write(store.join("briefs/u1.md"), "GOAL a brief").unwrap();
    let close = |evidence: &str| {
        let note = format!("Tried: read the cache code and ran its tests\nEvidence: {evidence}");
        goal::set_status(home.path(), "s", "inconclusive", Some(&note))
    };
    assert!(close("timestamp.ms").is_err(), "the store clock file is no attempt evidence");
    let top_level: Vec<String> = fs::read_dir(&store)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    assert!(
        top_level.iter().any(|file| file == "timestamp.ms") && top_level.iter().any(|file| file == "answer.md"),
        "the store has its clock and a top-level answer: {top_level:?}"
    );
    for evidence in top_level.iter().map(String::as_str).chain(["briefs/u1.md"]) {
        assert_eq!(
            close(evidence).err().map(|e| e.kind).as_deref(),
            Some("blocked_write_up"),
            "only a file under reports/, astra/ or receipts/ is attempt evidence: {evidence}"
        );
        assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "active");
    }
    let report = store.join("reports/answer.md");
    let write = serde_json::json!({"hook_event_name":"PreToolUse","session_id":"s","tool_name":"Write","tool_input":{"file_path":report}});
    assert!(
        axiom::hook::handle(&write, Some(home.path()), false).is_none_or(|v| v["hookSpecificOutput"]["permissionDecision"] != "deny"),
        "the coordinator of an answer wish may write its report there"
    );
    fs::write(&report, "the answer and the runs behind it").unwrap();
    assert!(
        close("reports/answer.md").is_ok(),
        "a read-only wish cites the report it wrote under reports/"
    );
    assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "inconclusive");
}

#[test]
fn inconclusive_evidence_under_astra_or_receipts_closes() {
    for evidence in ["astra/review.json", "receipts/routing.jsonl"] {
        let (home, store) = close_fixture();
        let path = store.join(evidence);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let note = format!("Tried: an Astra review of the plan\nEvidence: {evidence}");
        let close = || goal::set_status(home.path(), "s", "inconclusive", Some(&note));
        fs::write(&path, "").unwrap();
        assert_eq!(
            close().err().map(|e| e.kind).as_deref(),
            Some("blocked_write_up"),
            "an empty file is no evidence: {evidence}"
        );
        fs::write(&path, "{\"left\":\"by the attempt\"}").unwrap();
        assert!(close().is_ok(), "a file the attempt left under astra/ or receipts/ is evidence: {evidence}");
    }
}

/// A directory link: a symlink, or on Windows without Developer Mode a junction.
fn dir_link(link: &std::path::Path, target: &std::path::Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(windows)]
    return std::os::windows::fs::symlink_dir(target, link).is_ok()
        || std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success() && link.is_dir());
}

/// The cited path is judged where it lands: climbing out of reports/, an absolute path, the
/// bare directory and a directory link under reports/ back into the store are all refused.
#[test]
fn inconclusive_evidence_is_judged_where_the_cited_path_lands() {
    let (home, store) = close_fixture();
    assert_eq!(orch::run(&store, &["init".to_string()], false, false).exit_code, 0);
    orch::events::append_event(&store, "person_request", None, None, serde_json::json!({})).unwrap();
    assert!(store.join("timestamp.ms").is_file(), "the store has its clock");
    let close = |evidence: &str| {
        let note = format!("Tried: two runs of the cache change\nEvidence: {evidence}");
        goal::set_status(home.path(), "s", "inconclusive", Some(&note))
    };
    let mut refused = vec![
        "reports/../timestamp.ms".to_string(),
        store.join("reports/attempt.txt").display().to_string(),
        "reports".to_string(),
        "reports/.".to_string(),
    ];
    if dir_link(&store.join("reports").join("store"), &store) {
        refused.push("reports/store/timestamp.ms".to_string());
    } else {
        eprintln!("SKIPPED the link case of inconclusive_evidence_is_judged_where_the_cited_path_lands: neither a symlink nor a junction can be created here");
    }
    for evidence in &refused {
        assert_eq!(
            close(evidence).err().map(|e| e.kind).as_deref(),
            Some("blocked_write_up"),
            "the cited path does not land on a file under reports/, astra/ or receipts/: {evidence}"
        );
        assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "active");
    }
    assert!(close("reports/attempt.txt").is_ok(), "the file itself, cited relative to the store, is evidence");
}

/// Every reader and writer of the receipts journals takes their lock and leaves a holder record
/// while it holds it; a holder that crashes leaves the record behind. It names a lock holder,
/// not an attempt.
#[test]
fn a_lock_holder_record_under_receipts_is_no_attempt_evidence() {
    let (home, store) = close_fixture();
    let holder = store.join("receipts/runs.holder");
    let record = {
        let _guard = axiom::base::locks::lock_runs(&store, "a holder that later crashes").unwrap();
        fs::read_to_string(&holder).unwrap()
    };
    assert!(!record.is_empty() && !holder.exists(), "a held lock leaves a record and a released one removes it");
    fs::write(&holder, &record).unwrap();
    let note = "Tried: two runs of the cache change\nEvidence: receipts/runs.holder";
    assert_eq!(
        goal::set_status(home.path(), "s", "inconclusive", Some(note)).err().map(|e| e.kind).as_deref(),
        Some("blocked_write_up"),
        "a stale lock-holder record is no attempt evidence"
    );
    assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().status, "active");
}

#[test]
fn inconclusive_close_not_reported_done() {
    let (home, _) = close_fixture();
    let result = goal::set_status(
        home.path(),
        "s",
        "inconclusive",
        Some("Tried: two runs of the change\nEvidence: reports/attempt.txt"),
    );
    assert!(
        result.is_ok(),
        "an inconclusive goal can close without claiming success"
    );
    assert_eq!(
        goal::load(home.path(), "s").unwrap().unwrap().status,
        "inconclusive"
    );
}

#[test]
fn legacy_and_interjections() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fs::create_dir(home.join("goals")).unwrap();
    for prior in ["active", "done", "blocked"] {
        for kind in ["amend", "answer", "stop"] {
            let original = serde_json::json!({"wish":"修理", "cwd":null, "status":prior, "amendments":["先前"], "note":"舊備註", "extra":42});
            fs::write(
                home.join("goals/s.json"),
                serde_json::to_vec(&original).unwrap(),
            )
            .unwrap();
            let opened = goal::interject(home, "s", "請停止？").unwrap().unwrap();
            assert_eq!(opened.status, "active");
            let result = goal::classify(home, "s", kind).unwrap();
            match kind {
                "amend" => {
                    assert_eq!(result.status, "active");
                    assert_eq!(result.amendments.len(), 2);
                }
                "answer" => {
                    assert_eq!(result.status, prior);
                    assert_eq!(result.note.as_deref(), Some("舊備註"));
                    assert_eq!(result.amendments, ["先前"]);
                }
                _ => {
                    assert_eq!(result.status, "blocked");
                    assert_eq!(result.note.as_deref(), Some("請停止？"));
                    assert_eq!(result.reason.as_deref(), Some("user_stop"));
                }
            }
            assert!(result.interjection.is_none());
            assert_eq!(result.other["extra"], 42);
            let raw = fs::read_to_string(home.join("goals/s.json")).unwrap();
            assert!(raw.contains("舊備註") || kind == "stop");
            assert!(raw.contains("\n \"wish\""));
            assert!(raw.contains("修理"));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&raw).unwrap()["extra"],
                42
            );
        }
    }
    goal::interject(home, "s", "pending").unwrap();
    assert_eq!(
        goal::classify(home, "s", "invalid").unwrap_err().kind,
        "invalid_argument"
    );
    goal::classify(home, "s", "amend").unwrap();
    let before = fs::read(home.join("goals/s.json")).unwrap();
    assert!(goal::interject(home, "s", " <task-notification>")
        .unwrap()
        .is_none());
    assert_eq!(before, fs::read(home.join("goals/s.json")).unwrap());
    assert_eq!(
        goal::classify(home, "s", "amend").unwrap_err().kind,
        "invalid_argument"
    );
    assert_eq!(fs::read_dir(home.join("goals")).unwrap().count(), 1);
}

#[test]
fn modes_status_and_project_gate() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    goal::open(home, "session-1", "[astra] 願望", Some("project")).unwrap();
    assert!(!goal::creative_requested(
        &goal::load(home, "session-1").unwrap().unwrap()
    ));
    goal::set_mode(home, "session-1", "change").unwrap();
    assert_eq!(
        goal::set_mode(home, "session-1", "review")
            .unwrap_err()
            .kind,
        "mode_locked"
    );
    assert_eq!(
        goal::set_status(home, "session-1", "blocked", Some(" "))
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
    assert_eq!(
        goal::set_status(home, "session-1", "done", None)
            .unwrap_err()
            .kind,
        "not_done"
    );
    goal::interject(home, "session-1", "問題").unwrap();
    goal::set_mode(home, "session-1", "review").unwrap();
    assert_eq!(
        goal::set_status(home, "session-1", "done", None).unwrap()["status"],
        "completed"
    );
    assert!(goal::find_active(home, "project").unwrap().is_none());
    assert_eq!(
        goal::load(home, "../bad").unwrap_err().kind,
        "invalid_argument"
    );
}

#[test]
fn done_requires_verified_units_and_current_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (store, repo) = completion_fixture::goal_repo(home);
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir(store.join("inbox")).unwrap();
    let brief = store.join("unit.brief");
    fs::write(&brief, "GOAL test\nSCOPE unit.txt\nVERIFY git diff --check\n").unwrap();
    fs::write(repo.join("unit.txt"), "review me\n").unwrap();
    let header = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
    fs::write(
        store.join("units.tsv"),
        format!("{header}unit\tt\tpending\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    let pending = goal::set_status(home, "s", "done", None).unwrap_err();
    assert_eq!(pending.kind, "not_done", "unit status is checked before full integration evidence");
    assert!(pending.message.contains("unit=pending"));
    let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&store, "unit", "sol", &repo, false).unwrap() else {
        panic!("the pending unit must run");
    };
    let worker = serde_json::json!({"status":"completed","file_changes":[]});
    orch::finish_unit(&store, "unit", &attempt_id, &repo, "sol", "gpt-worker", &worker).unwrap();
    let review = || orch::record_review(&store, &["unit".into()], "claude-review", true, &repo).unwrap();
    assert_eq!(review(), [("unit".into(), "verified".into())]);
    assert_eq!(
        goal::set_status(home, "s", "done", None).unwrap_err().kind,
        "not_done"
    );
    let stale = orch::evidence(&store, "unit").unwrap().into_iter().map(|r| r.ts).min().unwrap();
    completion_fixture::write_full(&store, &repo, || stale);
    assert_eq!(
        goal::set_status(home, "s", "done", None).unwrap_err().kind,
        "not_done"
    );
    let mut repeated = orch::evidence(&store, "unit").unwrap().into_iter().map(|r| r.ts).max();
    completion_fixture::full_passes(&store, &repo, || {
        repeated.take().unwrap_or_else(axiom::base::now_iso)
    });
    orch::append_evidence(&store, "_stages", &orch::Evidence {
        kind: "rewrite".into(), command: "model".into(), exit_code: 0,
        commit: String::new(), ts: axiom::base::now_iso(),
    }).unwrap();
    completion_fixture::assert_current_evidence(&store, &repo);
    assert_eq!(
        goal::set_status(home, "s", "done", None).unwrap()["status"],
        "completed"
    );
}

#[test]
fn legacy_without_note_round_trips_raw_format() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fs::create_dir(home.join("goals")).unwrap();
    fs::write(home.join("goals/s.json"), "{\n \"wish\": \"修理願望\",\n \"cwd\": \"project\",\n \"status\": \"active\",\n \"amendments\": [],\n \"extra\": 42\n}").unwrap();
    goal::interject(home, "s", "追加").unwrap();
    goal::classify(home, "s", "amend").unwrap();
    let raw = fs::read_to_string(home.join("goals/s.json")).unwrap();
    assert!(raw.contains("修理願望"));
    assert!(raw.contains("\n \"wish\""));
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["cwd"], "project");
    assert_eq!(value["extra"], 42);
    for key in [
        "note",
        "mode",
        "mode_locked",
        "asked",
        "dispatched",
        "reason",
        "interjection",
    ] {
        assert!(value.get(key).is_none(), "unexpected {key}");
    }
}

#[test]
fn pending_interjections_preserve_origin_and_clear_reason() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    goal::open(home, "s", "wish", None).unwrap();
    goal::interject(home, "s", "stop").unwrap();
    goal::classify(home, "s", "stop").unwrap();
    let first = goal::interject(home, "s", "first").unwrap().unwrap();
    assert_eq!(first.status, "active");
    goal::interject(home, "s", "second").unwrap();
    let result = goal::classify(home, "s", "answer").unwrap();
    assert_eq!(result.status, "blocked");
    assert_eq!(result.note.as_deref(), Some("stop"));
    assert_eq!(result.amendments, ["stop", "first"]);
}

#[test]
fn interject_clears_reason() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    goal::open(home, "s", "wish", None).unwrap();
    goal::interject(home, "s", "stop").unwrap();
    goal::classify(home, "s", "stop").unwrap();
    assert!(goal::interject(home, "s", "again")
        .unwrap()
        .unwrap()
        .reason
        .is_none());
}

#[test]
fn set_status_clears_pending_interjection() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    goal::open(home, "s", "wish", None).unwrap();
    goal::interject(home, "s", "pending").unwrap();
    goal::set_status(home, "s", "blocked", Some("blocked")).unwrap();
    assert!(goal::load(home, "s")
        .unwrap()
        .unwrap()
        .interjection
        .is_none());
}

#[test]
fn find_active_selects_newest_matching_project() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    goal::open(home, "first", "one", Some("project")).unwrap();
    goal::open(home, "second", "two", Some("project")).unwrap();
    goal::open(home, "other", "other", Some("other")).unwrap();
    for session in ["first", "second", "other"] {
        std::thread::sleep(std::time::Duration::from_millis(1100));
        goal::mark_asked(home, session).unwrap();
    }
    assert_eq!(
        goal::find_active(home, "project").unwrap().unwrap().0,
        "second"
    );
}

#[test]
fn interrupt_reopen_and_markers() {
    let t = tempfile::tempdir().unwrap();
    for (wish, creative) in [
        ("[creative] x", true),
        ("[no-architect] [creative] x", true),
        ("[astra] x", false),
        ("x", false),
    ] {
        let g = axiom::goal::open(t.path(), "markers", wish, None).unwrap();
        assert_eq!(axiom::goal::creative_requested(&g), creative);
    }
    axiom::goal::interject(t.path(), "markers", "amend").unwrap();
    let file = t.path().join("goals/markers.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    data["project"] = "project".into();
    data["mode"] = "creative".into();
    data["mode_locked"] = true.into();
    data["asked"] = true.into();
    data["dispatched"] = true.into();
    data["unknown_key"] = serde_json::json!({"retained": true});
    std::fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(axiom::goal::interrupt(t.path(), "missing", "crash")
        .unwrap()
        .is_none());
    let g = axiom::goal::interrupt(t.path(), "markers", "crash")
        .unwrap()
        .unwrap();
    assert_eq!(g.reason.as_deref(), Some("interrupted"));
    assert_eq!(
        g.note.as_deref(),
        Some("crash. Resume with: axiom wish --resume markers")
    );
    assert!(g.interjection.is_none());
    let before = std::fs::read(t.path().join("goals/markers.json")).unwrap();
    assert!(axiom::goal::interrupt(t.path(), "markers", "again")
        .unwrap()
        .is_none());
    assert_eq!(
        before,
        std::fs::read(t.path().join("goals/markers.json")).unwrap()
    );
    let g = axiom::goal::reopen(t.path(), "markers").unwrap();
    assert_eq!(g.status, "active");
    assert_eq!(g.amendments, ["amend"]);
    assert_eq!(g.project.as_deref(), Some("project"));
    assert_eq!(g.mode.as_deref(), Some("creative"));
    assert!(g.mode_locked && g.asked && g.dispatched);
    assert_eq!(
        g.other["unknown_key"],
        serde_json::json!({"retained": true})
    );
    assert!(g.note.is_none() && g.reason.is_none() && g.interjection.is_none());
    axiom::goal::set_status(t.path(), "markers", "done", None).unwrap();
    let done_before = std::fs::read(&file).unwrap();
    assert!(axiom::goal::interrupt(t.path(), "markers", "crash")
        .unwrap()
        .is_none());
    assert_eq!(std::fs::read(&file).unwrap(), done_before);
    assert_eq!(
        axiom::goal::reopen(t.path(), "markers").unwrap_err().kind,
        "invalid_argument"
    );
    assert_eq!(
        axiom::goal::reopen(t.path(), "missing").unwrap_err().kind,
        "not_found"
    );
}
