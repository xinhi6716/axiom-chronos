use axiom::{
    engine::interjections::{self, Links},
    goal,
    orch::{self, events, lifecycle::scheduler},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

fn setup() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let g = goal::open(home.path(), "s", "wish", Some("project")).unwrap();
    let store = orch::store_for_goal(home.path(), &g).unwrap();
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("modules.md"),
        "## m\nPURPOSE x\nPATHS x\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    )
    .unwrap();
    (home, store)
}
fn links() -> Links {
    Links {
        plan_revision: None,
        units: vec!["u1".into()],
        scope: vec!["src/x".into()],
    }
}

#[test]
fn new_task_opens_separate_goal_and_store() {
    let (home, old_store) = setup();
    let old = goal::load(home.path(), "s").unwrap().unwrap();
    submit(home.path(), "investigate a different problem");
    let fresh = interjections::classify(home.path(), "s", "new_task");
    assert!(
        fresh.is_ok(),
        "new_task parks the original wish and opens a separate goal"
    );
    let fresh = fresh.unwrap();
    let next = orch::store_for_goal(home.path(), &fresh).unwrap();
    assert_ne!(next, old_store);
    assert!(next.is_dir() && !next.join("units.tsv").exists());
    assert_eq!(fresh.wish, "investigate a different problem");
    assert!(fresh.other.get("playbook").is_some());
    let parked = goal::load(home.path(), old.wish_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(parked.wish_id, old.wish_id);
    assert_eq!(parked.status, "waiting");
    assert!(parked
        .note
        .unwrap()
        .contains(fresh.wish_id.as_deref().unwrap()));
    assert_eq!(
        interjections::receipts(&old_store).unwrap()[0]
            .states
            .last()
            .unwrap()
            .0,
        "interjection_applied"
    );
}

#[test]
fn new_task_retries_receipt_io_and_concurrent_requests_without_a_second_wish() {
    let (home, old_store) = setup();
    let old = goal::load(home.path(), "s").unwrap().unwrap();
    let id = submit(home.path(), "open a separate wish");
    let journal = old_store.join("events.jsonl");
    let backup = old_store.join("events.backup");
    fs::rename(&journal, &backup).unwrap();
    fs::create_dir(&journal).unwrap();
    let failed = interjections::classify(home.path(), "s", "new_task");
    assert!(failed.is_err(), "failed journaling refuses to publish the switch");
    let current = goal::load(home.path(), "s").unwrap().unwrap();
    assert_eq!(
        current.wish_id, old.wish_id,
        "new_task leaves its original session available until both receipts are durable"
    );
    fs::remove_dir(&journal).unwrap();
    fs::rename(&backup, &journal).unwrap();
    let ids = std::thread::scope(|scope| {
        let finish = || interjections::classify(home.path(), "s", "new_task");
        let first = scope.spawn(finish);
        let second = scope.spawn(finish);
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert!(
        ids.iter().all(Result::is_ok),
        "concurrent new_task retries both succeed with the committed switch"
    );
    let [first, second] = ids.map(Result::unwrap);
    assert_eq!(first.wish_id, second.wish_id, "all attempts use one new wish id");
    assert_eq!(fs::read_dir(old_store.parent().unwrap()).unwrap().count(), 2);
    let receipt = interjections::receipts(&old_store).unwrap();
    assert_eq!(receipt.len(), 1);
    assert_eq!(receipt[0].id, id);
    assert_eq!(
        receipt[0].states.iter().map(|row| row.0.as_str()).collect::<Vec<_>>(),
        ["interjection_sent", "interjection_received", "interjection_classified", "interjection_applied"],
        "retry leaves exactly one classified and applied receipt"
    );
}

#[cfg(windows)]
#[test]
fn new_task_replays_each_persisted_prefix_before_publishing() {
    use std::os::windows::fs::OpenOptionsExt;

    let (home, old_store) = setup();
    let pending = submit(home.path(), "another wish");
    let dir = home.path().join("goals");
    let session = dir.join("s.json");
    let handoff = dir.join("s.new-task");
    let progress = dir.join("s.progress");
    let old = goal::load(home.path(), "s").unwrap().unwrap();
    let parked = dir.join(format!("{}.json", old.wish_id.as_deref().unwrap()));
    let classify = || interjections::classify(home.path(), "s", "new_task");
    let still_original = || {
        assert_eq!(
            goal::load(home.path(), "s").unwrap().unwrap().wish_id, old.wish_id,
            "an interrupted prefix leaves the original session in place"
        );
    };

    fs::create_dir(&handoff).unwrap();
    assert!(classify().is_err(), "a failed handoff write leaves the original intact");
    still_original();
    assert!(!parked.exists());
    fs::remove_dir(&handoff).unwrap();

    fs::create_dir(&progress).unwrap();
    assert!(classify().is_err(), "a progress IO failure leaves a replayable handoff");
    still_original();
    assert_eq!(
        interjections::submit(home.path(), "s", "a later interjection").unwrap_err().kind,
        "held",
        "an incomplete handoff cannot be overtaken by a later interjection"
    );
    let record = fs::read(&handoff).unwrap();
    let row: serde_json::Value = serde_json::from_slice(&record).unwrap();
    let wish_id = row["next"]["wish_id"].as_str().unwrap();
    let next_store = old_store.with_file_name(wish_id);
    assert!(next_store.is_dir(), "the staged store is reserved before progress cleanup");
    fs::remove_dir(&next_store).unwrap();
    fs::write(&next_store, "").unwrap();
    assert!(classify().is_err(), "a failed store reservation leaves the same handoff");
    assert_eq!(fs::read(&handoff).unwrap(), record);
    still_original();
    fs::remove_file(&next_store).unwrap();
    fs::remove_dir(&progress).unwrap();

    events::append_event(
        &old_store, "interjection_classified", None, None,
        json!({"id": pending, "kind": "new_task", "principles": [], "output_lint": null}),
    ).unwrap();
    assert_eq!(
        interjections::apply(home.path(), "s", &pending, links()).unwrap_err().kind,
        "held",
        "generic apply cannot publish a staged new_task receipt"
    );
    assert_eq!(
        interjections::decline(home.path(), "s", &pending, "fixture").unwrap_err().kind,
        "held",
        "generic decline cannot resolve a staged new_task receipt"
    );
    fs::create_dir(&parked).unwrap();
    assert!(classify().is_err(), "parking failure follows a durable applied receipt");
    still_original();
    let rows = events::read_events(&old_store, 0).unwrap();
    assert_eq!(rows.len(), 4, "replay does not repeat the staged classified receipt");
    assert_eq!(rows[3].data["links"]["wish"], wish_id);
    fs::remove_dir(&parked).unwrap();

    let held = fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&session).unwrap();
    assert!(classify().is_err(), "a failed final replace leaves the staged wish recoverable");
    still_original();
    assert!(parked.is_file());
    drop(held);
    for id in ["s", old.wish_id.as_deref().unwrap()] {
        let update = goal::set_status(home.path(), id, "inconclusive", Some("later result"));
        assert_eq!(
            update.err().map(|e| e.kind),
            Some("held".into()),
            "neither address accepts a status update that handoff replay would erase ({id})"
        );
    }
    assert_eq!(classify().unwrap().wish_id.as_deref(), Some(wish_id));
    assert_eq!(classify().unwrap().wish_id.as_deref(), Some(wish_id));
    assert_eq!(events::read_events(&old_store, 0).unwrap().len(), 4);
    assert_eq!(fs::read_dir(old_store.parent().unwrap()).unwrap().count(), 2);
    fs::create_dir_all(old_store.join("reports")).unwrap();
    fs::write(old_store.join("reports/attempt.txt"), "after commit").unwrap();
    let later = "Tried: after commit\nEvidence: reports/attempt.txt";
    goal::set_status(home.path(), old.wish_id.as_deref().unwrap(), "inconclusive", Some(later)).unwrap();
    assert_eq!(classify().unwrap().wish_id.as_deref(), Some(wish_id));
    assert_eq!(
        goal::load(home.path(), old.wish_id.as_deref().unwrap()).unwrap().unwrap().note.as_deref(),
        Some(later),
        "a replay after publication preserves later updates to the parked wish"
    );
}

fn submit(home: &Path, text: &str) -> String {
    interjections::submit(home, "s", text).unwrap().unwrap().0
}

#[test]
fn ordered_receipt_with_links_and_digest() {
    let (home, store) = setup();
    let id = submit(home.path(), "變更 abc");
    assert_eq!(id, "ij-1");
    interjections::classify(home.path(), "s", "amend").unwrap();
    let before = interjections::receipts(&store).unwrap();
    assert_eq!(
        before[0]
            .states
            .iter()
            .map(|s| s.0.as_str())
            .collect::<Vec<_>>(),
        [
            "interjection_sent",
            "interjection_received",
            "interjection_classified"
        ]
    );
    let event = interjections::apply(home.path(), "s", &id, links()).unwrap();
    assert_eq!(event.data["links"]["units"], json!(["u1"]));
    assert_eq!(event.data["links"]["scope"], json!(["src/x"]));
    let rows = events::read_events(&store, 0).unwrap();
    assert_eq!(rows[1].data["chars"], 6);
    assert_eq!(
        rows[1].data["digest"],
        format!("{:x}", Sha256::digest("變更 abc".as_bytes()))
    );
    let receipt = &interjections::receipts(&store).unwrap()[0];
    assert_eq!(
        receipt
            .states
            .iter()
            .map(|s| s.0.as_str())
            .collect::<Vec<_>>(),
        [
            "interjection_sent",
            "interjection_received",
            "interjection_classified",
            "interjection_applied"
        ]
    );
    assert!(receipt.states.windows(2).all(|w| w[0].1 < w[1].1));
    assert_eq!(
        interjections::apply(home.path(), "s", &id, links())
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
    assert_eq!(
        interjections::decline(home.path(), "s", &id, "late")
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
    assert_eq!(
        interjections::apply(home.path(), "s", "ij-99", links())
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
}

#[test]
fn decline_and_replan_requirements() {
    let (home, store) = setup();
    let id = submit(home.path(), "replan");
    interjections::classify(home.path(), "s", "replan").unwrap();
    assert_eq!(
        interjections::apply(home.path(), "s", &id, links())
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
    assert_eq!(
        interjections::decline(home.path(), "s", &id, "  ")
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
    let e = interjections::decline(home.path(), "s", &id, "not needed").unwrap();
    assert_eq!(e.data["reason"], "not needed");
    assert_eq!(
        interjections::receipts(&store).unwrap()[0]
            .states
            .last()
            .unwrap()
            .0,
        "interjection_declined"
    );
    assert_eq!(
        interjections::decline(home.path(), "s", &id, "again")
            .unwrap_err()
            .kind,
        "invalid_argument"
    );
    let next = submit(home.path(), "replan again");
    interjections::classify(home.path(), "s", "replan").unwrap();
    let mut revision = links();
    revision.plan_revision = Some("rev-2".into());
    fs::create_dir_all(store.join("revisions")).unwrap();
    fs::write(
        store.join("revisions/rev-2.json"),
        r#"{"affected_references":["src/x"]}"#,
    )
    .unwrap();
    interjections::apply(home.path(), "s", &next, revision).unwrap();
}

#[test]
fn replan_apply_without_revision_refused() {
    let (home, store) = setup();
    let id = submit(home.path(), "replan");
    interjections::classify(home.path(), "s", "replan").unwrap();
    let mut revision = links();
    revision.plan_revision = Some("missing".into());
    assert!(
        interjections::apply(home.path(), "s", &id, revision.clone()).is_err(),
        "a revision name without affected-reference evidence is insufficient"
    );
    fs::create_dir_all(store.join("revisions")).unwrap();
    fs::write(
        store.join("revisions/missing.json"),
        r#"{"affected_references":[]}"#,
    )
    .unwrap();
    assert!(interjections::apply(home.path(), "s", &id, revision).is_err());
}

#[test]
fn principle_name_interjection_requires_changed_decision() {
    let (home, store) = setup();
    let id = submit(home.path(), "apply prove it works");
    events::append_event(
        &store,
        "interjection_classified",
        None,
        None,
        json!({"id":id,"kind":"amend","principles":["principle-prove-it-works"]}),
    )
    .unwrap();
    assert!(
        interjections::apply(home.path(), "s", &id, links()).is_err(),
        "steering by principle requires a recorded decision that changed"
    );
    fs::create_dir_all(store.join("revisions")).unwrap();
    fs::write(
        store.join("revisions/rev-1.json"),
        r#"{"decision_changed":"require the test artifact"}"#,
    )
    .unwrap();
    let mut link = links();
    link.plan_revision = Some("rev-1".into());
    let result = interjections::apply(home.path(), "s", &id, link).unwrap();
    assert_eq!(
        result.data["principles"],
        json!(["principle-prove-it-works"])
    );
    assert_eq!(result.data["decision_changed"], "require the test artifact");
}

#[test]
fn applied_named_principle_attests_the_vendored_leaf() {
    use axiom::{engine::pstack, seams::contracts::PacketManifest, session::decision::prepare_packet};
    let (home, store) = setup();
    let id = submit(home.path(), "apply prove it works");
    interjections::classify(home.path(), "s", "amend").unwrap();
    fs::create_dir_all(store.join("revisions")).unwrap();
    fs::write(store.join("revisions/real.json"), r#"{"decision_changed":"check the recorded artifact"}"#).unwrap();
    let mut link = links();
    link.plan_revision = Some("real".into());
    interjections::apply(home.path(), "s", &id, link).unwrap();
    let repo = home.path().join("project");
    fs::create_dir(&repo).unwrap();
    let packet = prepare_packet(&store, &repo, "after-steer", pstack::select, pstack::skill).unwrap();
    let path = "skills/principle-prove-it-works/SKILL.md";
    let leaf = include_str!("../third_party/pstack/skills/principle-prove-it-works/SKILL.md");
    let manifest: PacketManifest = serde_json::from_slice(&fs::read(store.join("packets/after-steer.json")).unwrap()).unwrap();
    assert!(manifest.leaves.iter().any(|row| row.path == path && row.sha256 == axiom::seams::sha256_hex(leaf.as_bytes())),
        "steering attests the actual vendored principle path and bytes");
    assert!(packet.contains(leaf), "the attested leaf must be readable in this session");
}

#[test]
fn queued_promotes_in_submission_order_and_persists_counter() {
    let (home, store) = setup();
    for (n, prompt) in ["one", "two", "three"].iter().enumerate() {
        assert_eq!(submit(home.path(), prompt), format!("ij-{}", n + 1));
    }
    let g = goal::load(home.path(), "s").unwrap().unwrap();
    assert_eq!(g.interjection.as_ref().unwrap().prompt, "three");
    assert_eq!(
        g.queued
            .iter()
            .map(|p| p.prompt.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert_eq!(g.amendments, ["one", "two", "three"]);
    for (n, prompt) in ["three", "two", "one"].iter().enumerate() {
        let g = goal::load(home.path(), "s").unwrap().unwrap();
        assert_eq!(g.interjection.unwrap().prompt, *prompt);
        interjections::classify(home.path(), "s", "amend").unwrap();
        assert_eq!(
            interjections::receipts(&store).unwrap()[2 - n]
                .states
                .last()
                .unwrap()
                .0,
            "interjection_classified"
        );
    }
    assert!(goal::load(home.path(), "s")
        .unwrap()
        .unwrap()
        .interjection
        .is_none());
    assert_eq!(submit(home.path(), "four"), "ij-4");
}

#[test]
fn pause_blocks_dispatch_until_applied_or_declined() {
    axiom::cli::compose::compose();
    let (home, store) = setup();
    let id = submit(home.path(), "pause");
    interjections::classify(home.path(), "s", "pause_batch").unwrap();
    assert_eq!(
        interjections::paused(&store).unwrap().as_deref(),
        Some(id.as_str())
    );
    assert_eq!(scheduler::claim(&store, "m").unwrap_err().kind, "held");
    let reply = scheduler::next(&store, None, Duration::ZERO).unwrap();
    assert_eq!(reply.held.as_deref(), Some("interjection ij-1 paused"));
    assert!(reply.start.is_empty());
    interjections::apply(home.path(), "s", &id, links()).unwrap();
    assert_eq!(interjections::paused(&store).unwrap(), None);
    let id2 = submit(home.path(), "pause again");
    interjections::classify(home.path(), "s", "pause_batch").unwrap();
    assert_eq!(scheduler::claim(&store, "m").unwrap_err().kind, "held");
    interjections::decline(home.path(), "s", &id2, "skip").unwrap();
    assert_eq!(
        scheduler::next(&store, None, Duration::ZERO).unwrap().start,
        ["m"]
    );
}

#[test]
fn answer_and_stop_apply_when_classified() {
    let (home, store) = setup();
    for (kind, status) in [("answer", "active"), ("stop", "blocked")] {
        let id = submit(home.path(), kind);
        let goal = interjections::classify(home.path(), "s", kind).unwrap();
        assert_eq!(goal.status, status);
        let e = events::read_events(&store, 0)
            .unwrap()
            .into_iter()
            .find(|e| e.kind == "interjection_applied" && e.data["id"] == id)
            .unwrap();
        assert_eq!(e.data["links"]["status"], status);
    }
}

#[test]
fn legacy_goal_without_fields_loads() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("goals")).unwrap();
    fs::write(home.path().join("goals/s.json"), r#"{"wish":"old","status":"active","interjection":{"prompt":"old prompt","prior_status":"active","prior_note":null},"extra":42}"#).unwrap();
    let g = goal::load(home.path(), "s").unwrap().unwrap();
    assert_eq!(g.interjection.unwrap().id, None);
    assert!(g.queued.is_empty());
    assert_eq!(g.interjection_counter, 0);
    assert_eq!(g.other["extra"], 42);
}

#[test]
fn answering_duplicate_prompt_preserves_previous_amendments() {
    let (home, _) = setup();
    submit(home.path(), "same");
    interjections::classify(home.path(), "s", "amend").unwrap();
    submit(home.path(), "other");
    interjections::classify(home.path(), "s", "amend").unwrap();
    submit(home.path(), "same");
    submit(home.path(), "same");
    let g = interjections::classify(home.path(), "s", "answer").unwrap();
    assert_eq!(g.amendments, ["same", "other", "same"]);
    assert_eq!(g.interjection.unwrap().prompt, "same");
}

#[test]
fn answering_older_duplicate_preserves_newer_classified_amendment() {
    let (home, _) = setup();
    submit(home.path(), "same");
    submit(home.path(), "middle");
    submit(home.path(), "same");
    interjections::classify(home.path(), "s", "amend").unwrap();
    interjections::classify(home.path(), "s", "amend").unwrap();
    let g = interjections::classify(home.path(), "s", "answer").unwrap();
    assert_eq!(g.amendments, ["middle", "same"]);
}

#[test]
fn new_interjection_inherits_oldest_outstanding_prior_state() {
    let (home, _) = setup();
    let original = "Reason: credential required\nTried: read units\nEvidence: units.tsv";
    goal::set_status(home.path(), "s", "blocked", Some(original)).unwrap();
    for prompt in ["one", "two", "three"] {
        submit(home.path(), prompt);
    }
    interjections::classify(home.path(), "s", "stop").unwrap();
    submit(home.path(), "four");
    let g = goal::load(home.path(), "s").unwrap().unwrap();
    let pending = g.interjection.unwrap();
    assert_eq!(pending.prior_status, "blocked");
    assert_eq!(pending.prior_note.as_deref(), Some(original));
    let g = interjections::classify(home.path(), "s", "answer").unwrap();
    assert_eq!(g.note.as_deref(), Some(original));
    let next = g.interjection.unwrap();
    assert_eq!(next.prompt, "two");
    assert_eq!(next.prior_note.as_deref(), Some(original));
}

#[test]
fn pause_does_not_replay_an_earlier_claim_as_a_start() {
    axiom::cli::compose::compose();
    let (home, store) = setup();
    scheduler::claim(&store, "m").unwrap();
    let id = submit(home.path(), "pause");
    interjections::classify(home.path(), "s", "pause_batch").unwrap();
    let reply = scheduler::next(&store, None, Duration::ZERO).unwrap();
    assert_eq!(reply.running, ["m"]);
    assert!(reply.start.is_empty());
    interjections::apply(home.path(), "s", &id, links()).unwrap();
    assert_eq!(
        scheduler::next(&store, None, Duration::ZERO).unwrap().start,
        ["m"]
    );
}

#[test]
fn interrupted_submission_replays_both_receipt_prefixes() {
    for sent in [false, true] {
        let (home, store) = setup();
        let prompt = "retry this amendment";
        let journal = store.join("events.jsonl");
        let event = json!({"hook_event_name":"UserPromptSubmit","session_id":"s","prompt":prompt});
        let hook = || axiom::hook::handle(&event, Some(home.path()), false).unwrap();
        let context = |reply: &serde_json::Value, id: &str| {
            reply["hookSpecificOutput"]["additionalContext"].as_str()
                .is_some_and(|text| text.contains(&format!("interjection {id} ")))
        };
        if sent {
            assert!(context(&hook(), "ij-1"));
            let original = fs::read_to_string(&journal).unwrap();
            let first = original.lines().next().unwrap();
            assert!(first.contains("interjection_sent"));
            fs::write(&journal, format!("{first}\n")).unwrap();
        } else {
            fs::create_dir(&journal).unwrap();
            assert_eq!(hook()["decision"], "block");
            fs::remove_dir(&journal).unwrap();
        }
        assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().amendments, [prompt]);
        assert!(
            context(&hook(), "ij-1"),
            "resending after a cut (sent={sent}) must recover the original ID"
        );
        let g = goal::load(home.path(), "s").unwrap().unwrap();
        assert_eq!(g.amendments, [prompt]);
        let rows = interjections::receipts(&store).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].states.iter().map(|row| row.0.as_str()).collect::<Vec<_>>(),
            ["interjection_sent", "interjection_received"]
        );
        assert!(context(&hook(), "ij-2"), "a new identical prompt is distinct");
        assert_eq!(goal::load(home.path(), "s").unwrap().unwrap().amendments, [prompt, prompt]);
    }
}
