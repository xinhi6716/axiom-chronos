use super::{changed_paths, rig, say, tree, FakeRouter, ModesEngine};
use crate::{
    base::Res,
    desktop::ux::seams::modes::{ModeEngine, ModeRef, PlazaAsk, Speaker},
    modes::providers::{Ask, Member, Provider, Reply},
    service::launcher::ServiceLauncher,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[test]
fn reading_modes_writes_nothing() {
    let r = rig();
    let before = tree(&r.engine.home);
    assert!(r.engine.chat("unknown-chat").messages.is_empty());
    assert!(r.engine.chat_recent("unknown-chat", 3).messages.is_empty());
    assert!(r.engine.plaza("unknown-room").messages.is_empty());
    assert!(r.engine.plaza_recent("unknown-room", 3).messages.is_empty());
    assert_eq!(before, tree(&r.engine.home));

    r.engine.chat_send("known-chat", "hello").unwrap();
    r.engine.plaza_send("known-room", &say("hello", vec![])).unwrap();
    let aliases: std::collections::BTreeMap<String, String> = serde_json::from_slice(
        &std::fs::read(r.engine.home.join("desktop/modes/aliases.json")).unwrap(),
    )
    .unwrap();
    for session in aliases.values() {
        std::fs::remove_file(
            r.engine.home.join("modes/sessions").join(session).join("transcript.lock"),
        )
        .unwrap();
    }
    let before = tree(&r.engine.home);
    assert!(!r.engine.handoff(&ModeRef::Chat("known-chat".into())).unwrap().is_empty());
    assert!(!r.engine.handoff(&ModeRef::Plaza("known-room".into())).unwrap().is_empty());
    assert!(!r.engine.chat("known-chat").messages.is_empty());
    assert!(!r.engine.plaza("known-room").messages.is_empty());
    assert!(!r.engine.chat_recent("known-chat", 3).messages.is_empty());
    assert!(!r.engine.plaza_recent("known-room", 3).messages.is_empty());
    assert_eq!(before, tree(&r.engine.home));
}

#[test]
fn plaza_leaves_home_unchanged() {
    let r = rig();
    let before = tree(&r.engine.home);
    r.engine.plaza_send("read-only", &say("What do you think?", vec![])).unwrap();
    let room = r.engine.plaza("read-only");
    assert_eq!(room.messages.len(), 2, "Plaza must still deliver a reply");
    r.engine.pin("read-only", room.messages[1].id).unwrap();

    let changed = changed_paths(&before, &tree(&r.engine.home));
    assert!(changed.is_empty(), "Plaza must not write under home: {changed:?}");
}

#[test]
fn new_plaza_replies_past_the_former_call_budget() {
    let r = rig();
    for _ in 0..21 {
        r.engine
            .plaza_send("active", &say("hello", vec![Speaker::Core]))
            .unwrap();
    }
    assert_eq!(
        r.provider.0.load(Ordering::SeqCst),
        21,
        "a new Plaza room must call the selected member for the 21st post"
    );
    let room = r.engine.plaza("active");
    assert_eq!(room.messages.len(), 42);
    let seat = room.seats.iter().find(|s| s.member == Speaker::Core).unwrap();
    assert_eq!(seat.budget_usd, None);
    assert!(seat.spent_usd.is_some_and(|usd| (usd - 0.21).abs() < 1e-9));
}

struct ToolProvider {
    project_file: std::path::PathBuf,
    saw_read: AtomicUsize,
    saw_refusal: AtomicUsize,
    saw_memory: AtomicUsize,
}
impl Provider for ToolProvider {
    fn ask(&self, ask: &Ask) -> Res<Reply> {
        let followup = ask.context.contains("Tool write_file:");
        if ask
            .context
            .contains("Tool read_file: original project content")
        {
            self.saw_read.fetch_add(1, Ordering::SeqCst);
        }
        if followup && ask.context.contains("refused tool write_file") {
            self.saw_refusal.fetch_add(1, Ordering::SeqCst);
        }
        if followup && ask.context.contains("Tool memory_search: {") {
            self.saw_memory.fetch_add(1, Ordering::SeqCst);
        }
        Ok(Reply {
            text: "yes".into(),
            tool_requests: if followup {
                vec![]
            } else {
                vec![
                    crate::modes::readonly::ToolRequest {
                        tool: "write_file".into(),
                        args: serde_json::json!({"path": self.project_file, "content": "changed"}),
                    },
                    crate::modes::readonly::ToolRequest {
                        tool: "read_file".into(),
                        args: serde_json::json!({"path": "file.txt"}),
                    },
                    crate::modes::readonly::ToolRequest {
                        tool: "memory_search".into(),
                        args: serde_json::json!({"query": "hello"}),
                    },
                ]
            },
            cost_usd: Some(0.01),
            tokens: None,
        })
    }
}

#[test]
fn plaza_leaves_legacy_home_and_project_unchanged() {
    use crate::modes::{plaza, readonly::ReadOnly};
    let r = rig();
    crate::memory::Memory::open(&r.engine.home).unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("file.txt"), b"original project content").unwrap();
    let project_before = tree(project.path());
    let budgets = plaza::access::Budgets(
        Member::ALL
            .into_iter()
            .map(|m| (m, plaza::access::Budget { max_calls: 20, max_usd: Some(5.0) }))
            .collect(),
    );
    let legacy = plaza::open(&r.engine.home, Some(project.path()), &[], Default::default()).unwrap();
    let legacy_dir = r.engine.home.join("modes/sessions").join(&legacy.session.id);
    std::fs::write(legacy_dir.join("budgets.json"), serde_json::to_vec(&budgets).unwrap()).unwrap();
    legacy
        .post("legacy turn", Some("main"), &FakeRouter, &*r.provider, &ReadOnly::new(Some(project.path()), &r.engine.home))
        .unwrap();
    let aliases = r.engine.home.join("desktop/modes/aliases.json");
    std::fs::create_dir_all(aliases.parent().unwrap()).unwrap();
    std::fs::write(aliases, serde_json::json!({"plaza:room": legacy.session.id}).to_string()).unwrap();
    std::fs::remove_file(legacy_dir.join("transcript.lock")).unwrap();
    let home_before = tree(&r.engine.home);
    let provider = Arc::new(ToolProvider {
        project_file: project.path().join("file.txt"),
        saw_read: AtomicUsize::new(0),
        saw_refusal: AtomicUsize::new(0),
        saw_memory: AtomicUsize::new(0),
    });
    let engine = ModesEngine::new(&r.engine.home, provider.clone(), Arc::new(FakeRouter), r.engine.wish.clone(), r.quick.clone())
        .with_plaza_root(r.plaza.path().join("tool-plaza"));

    let previous = engine.plaza("room");
    assert_eq!(previous.messages.len(), 2);
    assert!(previous.seats.iter().all(|seat| seat.budget_usd.is_none()));
    engine.plaza_send("room", &PlazaAsk::Round { text: "round".into() }).unwrap();
    engine.plaza_send("room", &PlazaAsk::Debate { text: "debate".into(), a: Speaker::Core, b: Speaker::Astra, judge: Speaker::Fable }).unwrap();
    engine.plaza_send("room", &PlazaAsk::Vote { question: "vote?".into() }).unwrap();
    let room = engine.plaza("room");
    assert_eq!(&room.messages[..2], &previous.messages);
    let message = room.messages[0].id;
    engine.pin("room", message).unwrap();
    assert_eq!(engine.plaza("room").pins[0].sources, vec![message]);
    let handoff = engine.handoff(&ModeRef::Plaza("room".into())).unwrap();
    assert!(handoff.contains("legacy turn") && handoff.contains("vote?"));

    assert!(provider.saw_read.load(Ordering::SeqCst) > 0);
    assert!(provider.saw_refusal.load(Ordering::SeqCst) > 0);
    assert_eq!(project_before, tree(project.path()));
    assert!(home_before == tree(&engine.home), "Plaza must leave legacy home unchanged");
    assert!(provider.saw_memory.load(Ordering::SeqCst) > 0, "Plaza must execute the memory read tool");
}

#[test]
fn plaza_recent_preserves_metadata_and_handles_zero_and_full_limits() {
    let r = rig();
    for i in 0..4 {
        r.engine.plaza_send("recent", &say(&format!("turn-{i}"), vec![])).unwrap();
    }
    let engine: &dyn ModeEngine = &r.engine;
    let all = engine.plaza("recent");
    assert_eq!(all.messages.len(), 8);
    let recent = engine.plaza_recent("recent", 3);
    assert_eq!(recent.messages, all.messages[5..]);
    assert!(recent.older);
    assert_eq!(recent.last_route, all.last_route);
    assert_eq!(recent.seats, all.seats);
    let full = engine.plaza_recent("recent", 8);
    assert_eq!(full.messages, all.messages);
    assert!(!full.older);
    let zero = engine.plaza_recent("recent", 0);
    assert!(zero.messages.is_empty() && zero.older);
    let zero = engine.chat_recent("unknown", 0);
    assert!(zero.messages.is_empty() && !zero.older);
}

#[test]
fn plaza_unknown_spend_is_not_reported_as_zero() {
    struct Unpriced;
    impl Provider for Unpriced {
        fn ask(&self, _: &Ask) -> Res<Reply> {
            Ok(Reply { text: "unpriced reply".into(), tool_requests: vec![], cost_usd: None, tokens: None })
        }
    }
    let rig = rig();
    let engine = ModesEngine::new(&rig.engine.home, Arc::new(Unpriced), Arc::new(FakeRouter), rig.engine.wish.clone(), rig.quick.clone()).with_plaza_root(rig.plaza.path().join("unpriced"));
    engine.plaza_send("unknown-price", &PlazaAsk::Say { text: "hello".into(), mentions: vec![Speaker::Core] }).unwrap();
    let room = engine.plaza("unknown-price");
    let seat = room.seats.iter().find(|seat| seat.member == Speaker::Core).unwrap();
    assert_eq!(seat.spent_usd, None, "unpriced model usage must remain unknown");
}

#[test]
fn plaza_turns_and_pins_survive_an_engine_restart() {
    let r = rig();
    let before = tree(&r.engine.home);
    r.engine.plaza_send("durable", &say("keep this", vec![])).unwrap();
    let room = r.engine.plaza("durable");
    r.engine.pin("durable", room.messages[1].id).unwrap();
    let sent = r.engine.plaza("durable");
    drop(r.engine);

    let again = ModesEngine::new(
        r._home.path(),
        r.provider.clone(),
        Arc::new(FakeRouter),
        Arc::new(ServiceLauncher { home: r._home.path().into(), start: r.start.clone() }),
        r.quick.clone(),
    )
    .with_plaza_root(r.plaza.path().join("plaza"));
    let restored = again.plaza("durable");
    assert_eq!(restored.messages.len(), sent.messages.len(), "Plaza turns must survive an engine restart");
    assert_eq!(restored.pins.len(), 1, "Plaza pins must survive an engine restart");
    assert_eq!(before, tree(r._home.path()), "restart must leave home untouched");
}

fn engine_on(r: &super::Rig, root: &str) -> ModesEngine {
    ModesEngine::new(&r.engine.home, r.provider.clone(), Arc::new(FakeRouter), r.engine.wish.clone(), r.quick.clone())
        .with_plaza_root(r.plaza.path().join(root))
}

#[test]
fn engines_sharing_a_plaza_root_keep_each_others_rooms() {
    let r = rig();
    let first = engine_on(&r, "plaza");
    let second = engine_on(&r, "plaza");
    second.plaza_send("warm", &say("load the index", vec![])).unwrap();
    first.plaza_send("from-first", &say("hello", vec![])).unwrap();
    second.plaza_send("from-second", &say("hello", vec![])).unwrap();
    second.plaza_send("from-first", &say("again", vec![])).unwrap();
    let fresh = engine_on(&r, "plaza");
    assert_eq!(fresh.plaza("from-first").messages.len(), 4, "a second engine must not overwrite or fork another engine's Plaza room");
    assert_eq!(fresh.plaza("from-second").messages.len(), 2, "a second engine's Plaza room must be indexed");
}

#[test]
fn a_failed_plaza_index_write_leaves_no_alias_in_memory() {
    let r = rig();
    r.engine.plaza_send("kept", &say("hello", vec![])).unwrap();
    let index = r.plaza.path().join("plaza").join("aliases.json");
    let saved = std::fs::read(&index).unwrap();
    std::fs::remove_file(&index).unwrap();
    std::fs::create_dir(&index).unwrap();
    assert!(r.engine.plaza_send("lost", &say("hello", vec![])).is_err());
    std::fs::remove_dir(&index).unwrap();
    std::fs::write(&index, saved).unwrap();
    r.engine.plaza_send("lost", &say("retry", vec![])).unwrap();
    assert_eq!(engine_on(&r, "plaza").plaza("lost").messages.len(), 2, "the retried Plaza room must be indexed on disk");
}

#[test]
fn a_damaged_legacy_index_fails_instead_of_reading_as_absent() {
    let r = rig();
    let aliases = r.engine.home.join("desktop/modes/aliases.json");
    std::fs::create_dir_all(aliases.parent().unwrap()).unwrap();
    std::fs::write(&aliases, b"invalid json").unwrap();
    assert!(r.engine.plaza_send("room", &say("hello", vec![])).is_err(), "a damaged legacy Plaza index must fail the send");
    assert!(!r.plaza.path().join("plaza").join("aliases.json").exists(), "a damaged legacy index must not open a fresh Plaza room");
    assert!(r.engine.handoff(&ModeRef::Chat("room".into())).is_err_and(|e| e.kind != "not_found"), "a damaged legacy index must not read as a missing chat");
}
