//! Tests for modes; owned by module modes-seam.
use super::modes::{parse_brief, LazyQuick, ModesEngine};
use crate::{
    base::Res,
    desktop::ux::seams::modes::{ModeEngine, ModeRef, PlazaAsk, QuickRequest, QuickStep, Speaker},
    modes::{
        launch::{start_child, LaunchRequest, Launched, Launcher},
        plaza::router::{Pick, Router, Routing},
        providers::{Ask, Member, Provider, Reply},
        Mode,
    },
    service::{
        launcher::{ServiceLauncher, StartPath, Unavailable},
        StartRequest,
    },
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct FakeProvider(AtomicUsize);
impl Provider for FakeProvider {
    fn ask(&self, ask: &Ask) -> Res<Reply> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Reply {
            text: format!("{} says hi", ask.member.name()),
            tool_requests: vec![],
            cost_usd: Some(0.01),
            tokens: None,
        })
    }
}
struct FakeRouter;
impl Router for FakeRouter {
    fn route(&self, _: &str, _: &str) -> Res<Routing> {
        Ok(Routing {
            picks: vec![Pick {
                member: Member::Astra,
                reason: "risk".into(),
            }],
            note: "risk topic".into(),
        })
    }
}
#[derive(Default)]
struct FakeStart(Mutex<Vec<StartRequest>>);
impl StartPath for FakeStart {
    fn start(&self, req: StartRequest) -> Res<String> {
        self.0.lock().unwrap().push(req);
        Ok("h1".into())
    }
}
struct FakeQuick(Mutex<Vec<LaunchRequest>>, std::path::PathBuf);
impl Launcher for FakeQuick {
    fn launch(&self, req: &LaunchRequest) -> Res<Launched> {
        self.0.lock().unwrap().push(req.clone());
        Ok(Launched {
            run: start_child(&self.1, req)?,
            detail: serde_json::json!({"passed": true, "state": "verified"}),
        })
    }
}

struct Rig {
    _home: tempfile::TempDir,
    plaza: tempfile::TempDir,
    engine: ModesEngine,
    provider: Arc<FakeProvider>,
    start: Arc<FakeStart>,
    quick: Arc<FakeQuick>,
}
fn rig() -> Rig {
    let home = tempfile::tempdir().unwrap();
    let provider = Arc::new(FakeProvider::default());
    let start = Arc::new(FakeStart::default());
    let quick = Arc::new(FakeQuick(Mutex::default(), home.path().into()));
    let wish = Arc::new(ServiceLauncher {
        home: home.path().into(),
        start: start.clone(),
    });
    let plaza = tempfile::tempdir().unwrap();
    let engine = ModesEngine::new(
        home.path(),
        provider.clone(),
        Arc::new(FakeRouter),
        wish,
        quick.clone(),
    )
    .with_plaza_root(plaza.path().join("plaza"));
    Rig {
        _home: home,
        plaza,
        engine,
        provider,
        start,
        quick,
    }
}

#[test]
fn chat_replies_are_persisted_and_handed_off() {
    let r = rig();
    r.engine.chat_send("t1", "Explain the reader").unwrap();
    let thread = r.engine.chat("t1");
    assert_eq!(thread.messages.len(), 2);
    assert_eq!(thread.messages[0].from, Speaker::You);
    assert_eq!(thread.messages[1].from, Speaker::Core);
    let again = ModesEngine::new(
        r.engine.home.as_path(),
        r.provider.clone(),
        Arc::new(FakeRouter),
        r.engine.wish.clone(),
        r.quick.clone(),
    );
    assert_eq!(again.chat("t1").messages.len(), 2);
    let text = r.engine.handoff(&ModeRef::Chat("t1".into())).unwrap();
    assert!(text.contains("Explain the reader") && text.contains("opus says hi"));
}

#[test]
fn chat_recent_returns_the_newest_turns_and_flags_older() {
    fn files(
        root: &std::path::Path,
    ) -> std::collections::BTreeMap<std::path::PathBuf, (Vec<u8>, std::time::SystemTime)> {
        fn visit(
            root: &std::path::Path,
            dir: &std::path::Path,
            out: &mut std::collections::BTreeMap<
                std::path::PathBuf,
                (Vec<u8>, std::time::SystemTime),
            >,
        ) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    visit(root, &path, out);
                } else {
                    out.insert(
                        path.strip_prefix(root).unwrap().to_owned(),
                        (
                            std::fs::read(&path).unwrap(),
                            entry.metadata().unwrap().modified().unwrap(),
                        ),
                    );
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        visit(root, root, &mut out);
        out
    }

    let r = rig();
    for i in 0..4 {
        r.engine.chat_send("eight", &format!("turn-{i}")).unwrap();
    }
    r.engine.chat_send("two", "short thread").unwrap();
    let all = r.engine.chat("eight").messages;
    let short = r.engine.chat("two").messages;
    assert_eq!(all.len(), 8, "fixture must contain eight distinct turns");
    assert_eq!(short.len(), 2);
    for path in files(r._home.path()).keys() {
        if matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("transcript.lock" | "aliases.lock")
        ) {
            std::fs::remove_file(r._home.path().join(path)).unwrap();
        }
    }
    let before = files(r._home.path());
    let calls = r.provider.0.load(Ordering::SeqCst);

    let engine: &dyn ModeEngine = &r.engine;
    let two = engine.chat_recent("two", 3);
    let three = engine.chat_recent("eight", 3);
    let full = engine.chat_recent("eight", 8);
    let zero = engine.chat_recent("eight", 0);
    let missing = engine.chat_recent("missing", 3);

    assert_eq!(
        crate::desktop::ux::seams::modes::TRANSCRIPT_CAP,
        200,
        "all mode pages share the contracted transcript cap"
    );
    assert_eq!(
        files(r._home.path()),
        before,
        "reading must not write files"
    );
    assert_eq!(r.provider.0.load(Ordering::SeqCst), calls);
    assert_eq!(two.id, "two", "recent reads must preserve thread identity");
    assert_eq!(two.messages, short);
    assert!(!two.older, "a two-turn thread has no earlier turns");
    assert_eq!(three.id, "eight");
    assert_eq!(three.messages.len(), 3);
    assert_eq!(
        three.messages,
        all[5..],
        "return only the newest three, in order"
    );
    assert!(three.older, "five earlier turns remain available");
    assert_eq!(
        full.messages, all,
        "an exact-size read must keep every turn"
    );
    assert!(!full.older, "an exact-size read has no omitted turns");
    assert!(zero.messages.is_empty() && zero.older);
    assert_eq!(missing.id, "missing");
    assert!(missing.messages.is_empty() && !missing.older);
    assert_eq!(
        three
            .messages
            .iter()
            .map(|turn| turn.text.as_str())
            .collect::<Vec<_>>(),
        ["opus says hi", "turn-3", "opus says hi"],
        "recent must keep the tail, not the oldest turns or a reversed tail"
    );
}

#[test]
fn damaged_alias_storage_is_not_overwritten() {
    let r = rig();
    r.engine.chat_send("old", "hello").unwrap();
    let aliases = r.engine.home.join("desktop/modes/aliases.json");
    std::fs::write(&aliases, b"invalid json").unwrap();
    assert!(r.engine.chat_send("new", "hello").is_err());
    assert_eq!(std::fs::read(&aliases).unwrap(), b"invalid json");
}

#[test]
fn concurrent_engines_preserve_all_aliases() {
    let r = rig();
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let mut threads = Vec::new();
    for i in 0..8 {
        let engine = ModesEngine::new(
            &r.engine.home,
            r.provider.clone(),
            Arc::new(FakeRouter),
            r.engine.wish.clone(),
            r.quick.clone(),
        );
        let barrier = barrier.clone();
        threads.push(std::thread::spawn(move || {
            barrier.wait();
            engine.chat_send(&format!("thread-{i}"), "hello").unwrap();
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    for i in 0..8 {
        assert_eq!(r.engine.chat(&format!("thread-{i}")).messages.len(), 2);
    }
}

#[test]
fn promotion_of_unknown_chat_or_plaza_does_not_create_a_mode() {
    let r = rig();
    for from in [
        ModeRef::Chat("unknown-chat".into()),
        ModeRef::Plaza("unknown-plaza".into()),
    ] {
        assert_eq!(
            r.engine.promote_wish(&from, "Ship it").unwrap_err().kind,
            "not_found"
        );
    }
    assert!(r.start.0.lock().unwrap().is_empty());
    assert!(!r.engine.home.join("desktop/modes/aliases.json").exists());
}

#[test]
fn plaza_mentions_routing_and_pins() {
    let r = rig();
    let said = r.engine.plaza_send("plaza", &say("Check this", vec![Speaker::Argon])).unwrap();
    assert_eq!(said.picked, vec![Speaker::Argon]);
    let routed = r.engine.plaza_send("plaza", &say("Any risk?", vec![])).unwrap();
    assert_eq!(routed.picked, vec![Speaker::Astra]);
    assert_eq!(routed.reason, "risk topic");
    let room = r.engine.plaza("plaza");
    assert_eq!(room.seats.len(), 4);
    assert_eq!(room.last_route.as_ref().unwrap().picked, vec![Speaker::Astra]);
    assert_eq!(room.messages.len(), 4);
    assert!(room.seats.iter().any(|s| s.spent_usd.unwrap_or(0.0) > 0.0));
    let target = room.messages[1].id;
    r.engine.pin("plaza", target).unwrap();
    assert_eq!(r.engine.plaza("plaza").pins[0].sources, vec![target]);
    let handoff = r.engine.handoff(&ModeRef::Plaza("plaza".into())).unwrap();
    assert!(handoff.contains("Check this"));
}

fn wait_done(e: &ModesEngine, id: &str) -> QuickStep {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let step = e.quick(id).unwrap().step;
        if matches!(step, QuickStep::Done { .. } | QuickStep::Failed { .. }) || Instant::now() > end
        {
            return step;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn quick_requires_scope_and_verify_before_any_call() {
    let r = rig();
    for text in ["Fix it", "Fix it\nSCOPE src", "Fix it\nVERIFY true"] {
        let err = r
            .engine
            .quick_start(&QuickRequest {
                cwd: None,
                text: text.into(),
                review: false,
                context: None,
            })
            .unwrap_err();
        assert_eq!(err.kind, "invalid_argument", "{text}");
    }
    assert_eq!(r.provider.0.load(Ordering::SeqCst), 0);
    assert!(r.quick.0.lock().unwrap().is_empty());
}

#[test]
fn quick_runs_with_brief_and_promotes_through_service() {
    let r = rig();
    let project = tempfile::tempdir().unwrap();
    let id = r
        .engine
        .quick_start(&QuickRequest {
            cwd: Some(project.path().into()),
            text: "Fix it\nSCOPE src tests\nVERIFY cargo test".into(),
            review: true,
            context: Some("earlier talk".into()),
        })
        .unwrap();
    assert!(matches!(wait_done(&r.engine, &id), QuickStep::Done { .. }));
    let sent = r.quick.0.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].scope, vec!["src".to_owned(), "tests".to_owned()]);
    assert_eq!(sent[0].verify.as_deref(), Some("cargo test"));
    assert!(sent[0].review);
    drop(sent);
    let handle = r
        .engine
        .promote_wish(&ModeRef::Quick(id.clone()), "Ship the fix")
        .unwrap();
    assert_eq!(handle, "h1");
    let started = r.start.0.lock().unwrap();
    assert_eq!(started.len(), 1);
    assert!(started[0].wish.starts_with("Ship the fix"));
    assert_eq!(started[0].cwd, project.path().to_string_lossy());
    assert!(started[0].wish.contains("earlier talk"));
    assert!(started[0].wish.contains("Fix it"));
}

#[test]
fn quick_promotion_is_child_of_the_quick_run() {
    let r = rig();
    let project = tempfile::tempdir().unwrap();
    let id = r
        .engine
        .quick_start(&QuickRequest {
            cwd: Some(project.path().into()),
            text: "Fix it\nSCOPE src\nVERIFY cargo test".into(),
            review: false,
            context: None,
        })
        .unwrap();
    assert!(matches!(wait_done(&r.engine, &id), QuickStep::Done { .. }));
    r.engine
        .promote_wish(&ModeRef::Quick(id), "Ship it")
        .unwrap();
    let sent = r.quick.0.lock().unwrap();
    let runs = crate::modes::runs::session_runs(&r.engine.home, &sent[0].session).unwrap();
    let quick = runs.iter().find(|run| run.mode == Mode::Quick).unwrap();
    let wish = runs.iter().find(|run| run.mode == Mode::Wish).unwrap();
    assert_eq!(wish.parent.as_deref(), Some(quick.id.as_str()));
}

#[test]
fn unavailable_provider_refuses_chat() {
    let home = tempfile::tempdir().unwrap();
    let plaza = tempfile::tempdir().unwrap();
    let engine = ModesEngine::new(
        home.path(),
        Arc::new(Unavailable),
        Arc::new(Unavailable),
        Arc::new(ServiceLauncher {
            home: home.path().into(),
            start: Arc::new(FakeStart::default()),
        }),
        Arc::new(FakeQuick(Mutex::default(), home.path().into())),
    )
    .with_plaza_root(plaza.path().join("plaza"));
    assert_eq!(engine.chat_send("t", "hi").unwrap_err().kind, "unavailable");
    let err = engine.plaza_send("plaza", &say("hi", vec![])).unwrap_err();
    assert_eq!(err.kind, "unavailable");
}

#[test]
fn brief_parsing_splits_goal_scope_and_verify() {
    let b = parse_brief("Do x\nmore\nSCOPE a b\nVERIFY make test", false);
    assert_eq!(b.goal, "Do x\nmore");
    assert_eq!(b.scope, vec!["a", "b"]);
    assert_eq!(b.verify, "make test");
}

#[test]
fn lazy_quick_uses_engine_home_even_when_environment_home_differs() {
    if let Some(root) = std::env::var_os("AXIOM_TEST_LAZY_QUICK_ROOT") {
        let root = std::path::PathBuf::from(root);
        let home = root.join("engine");
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let session =
            crate::modes::runs::create_session(&home, Some(&project), &["src".into()]).unwrap();
        let parent =
            crate::modes::runs::start_run(&home, &session.id, Mode::Chat, None, None).unwrap();
        let req = LaunchRequest {
            kind: crate::modes::launch::LaunchKind::Quick,
            session: session.id.clone(),
            parent_run: parent.id,
            goal: "Fix it".into(),
            scope: vec!["src".into()],
            verify: Some("exit 0".into()),
            review: false,
            context: None,
            sources: vec![],
        };
        let _ = LazyQuick { home: home.clone() }.launch(&req);
        assert!(crate::modes::runs::session_runs(&home, &session.id)
            .unwrap()
            .iter()
            .any(|r| r.mode == Mode::Quick));
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let fake = serde_json::to_string(&vec![
        std::env::var("AXIOM_TEST_PYTHON")
            .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into()),
        "-I".to_owned(),
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fakes/fake_codex.py")
            .to_string_lossy()
            .into_owned(),
    ])
    .unwrap();
    let output = crate::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", "desktop::ux::real::modes_accept::lazy_quick_uses_engine_home_even_when_environment_home_differs", "--nocapture"])
        .env("AXIOM_TEST_LAZY_QUICK_ROOT", root.path())
        .env("AXIOM_HOME", root.path().join("other"))
        .env("AXIOM_CODEX_CMD", fake)
        .env("FAKE_CODEX_LOG", root.path().join("codex.log"))
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

type Tree = std::collections::BTreeMap<std::path::PathBuf, Option<Vec<u8>>>;

fn tree(root: &std::path::Path) -> Tree {
    fn visit(root: &std::path::Path, dir: &std::path::Path, out: &mut Tree) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            let ty = entry.file_type().unwrap();
            if ty.is_dir() {
                out.insert(relative, None);
                visit(root, &path, out);
            } else {
                assert!(ty.is_file());
                out.insert(relative, Some(std::fs::read(path).unwrap()));
            }
        }
    }
    let mut out = Tree::new();
    visit(root, root, &mut out);
    out
}

fn changed_paths(before: &Tree, after: &Tree) -> std::collections::BTreeSet<std::path::PathBuf> {
    before
        .keys()
        .chain(after.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .cloned()
        .collect()
}

fn say(text: &str, mentions: Vec<Speaker>) -> PlazaAsk {
    PlazaAsk::Say {
        text: text.into(),
        mentions,
    }
}

fn fake_python() -> String {
    std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into())
}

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
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("file.txt"), b"original project content").unwrap();
    let project_before = tree(project.path());
    let budgets = plaza::access::Budgets(
        Member::ALL
            .into_iter()
            .map(|m| (m, plaza::access::Budget { max_calls: 20, max_usd: Some(5.0) }))
            .collect(),
    );
    let legacy = plaza::open(&r.engine.home, Some(project.path()), &[], budgets).unwrap();
    legacy
        .post("legacy turn", Some("main"), &FakeRouter, &*r.provider, &ReadOnly::new(Some(project.path()), &r.engine.home))
        .unwrap();
    let aliases = r.engine.home.join("desktop/modes/aliases.json");
    std::fs::create_dir_all(aliases.parent().unwrap()).unwrap();
    std::fs::write(aliases, serde_json::json!({"plaza:room": legacy.session.id}).to_string()).unwrap();
    std::fs::remove_file(r.engine.home.join("modes/sessions").join(&legacy.session.id).join("transcript.lock")).unwrap();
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

fn files_named(root: &std::path::Path, name: &str) -> Vec<std::path::PathBuf> {
    tree(root)
        .into_iter()
        .filter(|(p, v)| v.is_some() && p.file_name().is_some_and(|f| f == name))
        .map(|(p, _)| root.join(p))
        .collect()
}

fn production_engine(r: &Rig, plaza_root: std::path::PathBuf) -> ModesEngine {
    let claude = r.plaza.path().join("fake-claude.py");
    std::fs::write(
        &claude,
        "import json\nprint(json.dumps({'type':'result','result':json.dumps({'text':'real reply','tool_requests':[]}),'usage':{'input_tokens':10,'output_tokens':5},'total_cost_usd':0.02}))\n",
    )
    .unwrap();
    let replies = r.plaza.path().join("fake-replies.json");
    std::fs::write(
        &replies,
        r#"[{"match":"Reply as","reply":{"text":"real reply","tool_requests":[]}}]"#,
    )
    .unwrap();
    let python = fake_python();
    let fakes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes");
    let script_arg = format!("--fake-script={}", replies.display());
    let commands = crate::modes::runners::MemberCommands {
        claude: Ok(vec![python.clone(), "-I".into(), claude.to_string_lossy().into_owned()]),
        agy: Ok(vec![python.clone(), "-I".into(), fakes.join("fake_member.py").to_string_lossy().into_owned(), script_arg.clone()]),
        codex: Ok(vec![python, "-I".into(), fakes.join("fake_codex.py").to_string_lossy().into_owned(), script_arg]),
    };
    ModesEngine::new(
        r._home.path(),
        Arc::new(crate::modes::runners::ModelProvider::with_commands(r._home.path().into(), commands)),
        Arc::new(FakeRouter),
        Arc::new(ServiceLauncher { home: r._home.path().into(), start: r.start.clone() }),
        r.quick.clone(),
    )
    .with_plaza_root(plaza_root)
}

#[test]
fn plaza_spend_through_the_production_provider_is_kept_in_the_durable_store() {
    let r = rig();
    let root = r.plaza.path().join("production");
    let engine = production_engine(&r, root.clone());
    engine.plaza_send("metered", &say("hello", vec![Speaker::Fable])).unwrap();
    let room = engine.plaza("metered");
    assert_eq!(room.messages.len(), 2, "the production provider must answer");
    let spent = room.seats.iter().find(|s| s.member == Speaker::Fable).unwrap().spent_usd;
    assert!(spent.is_some_and(|usd| usd > 0.0), "Plaza spend must be recorded in the durable store: {spent:?}");
    drop(engine);
    let again = production_engine(&r, root.clone());
    let seat = again.plaza("metered").seats.into_iter().find(|s| s.member == Speaker::Fable).unwrap();
    assert_eq!(seat.spent_usd, spent, "Plaza spend must survive an engine restart");
    assert!(!files_named(&root, "spend.json").is_empty());
}

#[test]
fn default_plaza_root_honours_axiom_data_home_and_isolates_temp_homes() {
    if let Ok(mode) = std::env::var("AXIOM_TEST_PLAZA_ROOT_MODE") {
        let root = std::path::PathBuf::from(std::env::var_os("AXIOM_TEST_PLAZA_ROOT_DIR").unwrap());
        let home = if mode == "temp_home" { root.join("tmp/home") } else { root.join("non-temp-home") };
        std::fs::create_dir_all(&home).unwrap();
        let engine = ModesEngine::new(
            &home,
            Arc::new(FakeProvider::default()),
            Arc::new(FakeRouter),
            Arc::new(ServiceLauncher { home: home.clone(), start: Arc::new(FakeStart::default()) }),
            Arc::new(FakeQuick(Mutex::default(), home.clone())),
        );
        match mode.as_str() {
            "temp_home" => {
                engine.plaza_send("room", &say("hi", vec![])).unwrap();
                assert!(tree(&root.join("host-data")).is_empty(), "default Plaza root for a temp home must stay under temp_dir, not host OS data dir");
                assert!(!files_named(&root.join("tmp"), "aliases.json").is_empty(), "default Plaza root for a temp home must write under temp_dir");
                assert!(tree(&home).is_empty(), "default Plaza root for a temp home must stay outside home");
                drop(engine);
                assert!(files_named(&root.join("tmp"), "aliases.json").is_empty(), "temp-home fallback Plaza root must clean up on drop and leave no unattended temp-dir files");
            }
            "axiom_data_home" => {
                engine.plaza_send("room", &say("hi", vec![])).unwrap();
                assert!(tree(&root.join("host-data")).is_empty(), "default Plaza root must honour AXIOM_DATA_HOME instead of host OS data dir");
                assert!(!files_named(&root.join("custom-data"), "aliases.json").is_empty(), "default Plaza root must write under AXIOM_DATA_HOME when set outside home");
                assert!(tree(&home).is_empty(), "default Plaza root under AXIOM_DATA_HOME must stay outside home");
            }
            "axiom_data_inside_home" => {
                engine.plaza_send("room", &say("hi", vec![])).unwrap();
                assert!(tree(&home).is_empty(), "AXIOM_DATA_HOME equal to home must not cause Plaza to write under home");
                assert!(!files_named(&root.join("host-data"), "aliases.json").is_empty(), "non-temp home with AXIOM_DATA_HOME inside home must fall back to OS data dir");
            }
            "missing_base" => {
                let err = engine.plaza_send("room", &say("hi", vec![])).unwrap_err();
                assert_eq!(err.kind, "config", "missing Plaza base env vars must fail explicitly with config");
                assert!(tree(&home).is_empty(), "failed Plaza config lookup must not write under home");
            }
            other => panic!("unexpected mode: {other}"),
        }
        return;
    }
    let test = "desktop::ux::real::modes_accept::default_plaza_root_honours_axiom_data_home_and_isolates_temp_homes";
    for mode in ["temp_home", "axiom_data_home", "axiom_data_inside_home", "missing_base"] {
        let root = tempfile::tempdir().unwrap();
        let tmp = root.path().join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let mut cmd = crate::base::proc::cmd(std::env::current_exe().unwrap());
        cmd.args(["--exact", test, "--nocapture"])
            .env("AXIOM_TEST_PLAZA_ROOT_MODE", mode)
            .env("AXIOM_TEST_PLAZA_ROOT_DIR", root.path())
            .env("TMP", &tmp)
            .env("TEMP", &tmp)
            .env("TMPDIR", &tmp)
            .env_remove("AXIOM_DATA_HOME")
            .env_remove("LOCALAPPDATA")
            .env_remove("XDG_DATA_HOME")
            .env_remove("HOME");
        if mode != "missing_base" {
            let host = root.path().join("host-data");
            cmd.env("LOCALAPPDATA", &host)
                .env("XDG_DATA_HOME", &host)
                .env("HOME", root.path().join("host-home"));
        }
        if mode == "axiom_data_home" {
            cmd.env("AXIOM_DATA_HOME", root.path().join("custom-data"));
        } else if mode == "axiom_data_inside_home" {
            cmd.env("AXIOM_DATA_HOME", root.path().join("non-temp-home"));
        }
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "mode={mode}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn damaged_plaza_index_fails_explicitly_without_overwriting() {
    let r = rig();
    r.engine.plaza_send("room", &say("hello", vec![])).unwrap();
    let root = r.plaza.path().join("plaza");
    let aliases = root.join("aliases.json");
    std::fs::write(&aliases, b"invalid json").unwrap();
    let again = ModesEngine::new(
        r._home.path(),
        r.provider.clone(),
        Arc::new(FakeRouter),
        r.engine.wish.clone(),
        r.quick.clone(),
    )
    .with_plaza_root(root);
    assert_eq!(
        again.handoff(&ModeRef::Plaza("room".into())).unwrap_err().kind,
        "io",
        "damaged Plaza aliases.json must fail handoff explicitly instead of reporting not_found"
    );
    assert_eq!(again.plaza_send("room", &say("next", vec![])).unwrap_err().kind, "io");
    assert_eq!(again.pin("room", 1).unwrap_err().kind, "io");
    assert_eq!(std::fs::read(&aliases).unwrap(), b"invalid json");
}

#[test]
#[ignore = "A2a/A2b: needs src/modes/runners.rs and src/engine/budgets.rs owners (desk-gates follow-up) to route metering outside home"]
fn plaza_production_provider_leaves_home_unchanged_while_metering() {
    let r = rig();
    let engine = production_engine(&r, r.plaza.path().join("production"));
    let before = tree(r._home.path());
    engine.plaza_send("metered", &say("hello", vec![Speaker::Fable])).unwrap();
    let changed = changed_paths(&before, &tree(r._home.path()));
    assert!(changed.is_empty(), "A2a/A2b open: production ModelProvider writes under home: {changed:?}");
}

#[test]
#[ignore = "A2c: needs src/codex/slots.rs and council::claude_call owners (desk-gates follow-up) to keep slot and work-dir state outside home"]
fn plaza_astra_and_argon_calls_leave_home_unchanged() {
    if std::env::var_os("AXIOM_TEST_A2C_CHILD").is_none() {
        let data = tempfile::tempdir().unwrap();
        let output = crate::base::proc::cmd(std::env::current_exe().unwrap())
            .args(["--exact", "desktop::ux::real::modes_accept::plaza_astra_and_argon_calls_leave_home_unchanged", "--include-ignored", "--nocapture"])
            .env("AXIOM_TEST_A2C_CHILD", "1")
            .env("AXIOM_DATA_HOME", data.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let r = rig();
    let engine = production_engine(&r, r.plaza.path().join("production"));
    let before = tree(r._home.path());
    engine.plaza_send("members", &say("hello", vec![Speaker::Astra])).unwrap();
    engine.plaza_send("members", &say("hello", vec![Speaker::Argon])).unwrap();
    assert_eq!(engine.plaza("members").messages.len(), 4, "Astra and Argon must both answer");
    let changed = changed_paths(&before, &tree(r._home.path()));
    assert!(changed.is_empty(), "A2c open: Astra/Argon production calls write under home: {changed:?}");
}

#[test]
fn plaza_memory_tools_read_existing_memory_without_writing_home() {
    struct MemoryToolProvider {
        found_search: std::sync::atomic::AtomicBool,
        found_get: std::sync::atomic::AtomicBool,
    }
    impl Provider for MemoryToolProvider {
        fn ask(&self, ask: &Ask) -> Res<Reply> {
            if ask.context.contains("Tool memory_get:") {
                if ask.context.contains("Existing memory") && ask.context.contains("UNIQUE_MEMORY_TOKEN_A2D") {
                    self.found_get.store(true, Ordering::SeqCst);
                }
                return Ok(Reply { text: "checked".into(), tool_requests: vec![], cost_usd: Some(0.01), tokens: None });
            }
            if ask.context.contains("Tool memory_search:") {
                if ask.context.contains("Seeded UNIQUE_MEMORY_TOKEN_A2D") {
                    self.found_search.store(true, Ordering::SeqCst);
                }
                return Ok(Reply {
                    text: "fetching".into(),
                    tool_requests: vec![crate::modes::readonly::ToolRequest {
                        tool: "memory_get".into(),
                        args: serde_json::json!({"id": 1}),
                    }],
                    cost_usd: Some(0.01),
                    tokens: None,
                });
            }
            Ok(Reply {
                text: "searching".into(),
                tool_requests: vec![crate::modes::readonly::ToolRequest {
                    tool: "memory_search".into(),
                    args: serde_json::json!({"query": "UNIQUE_MEMORY_TOKEN_A2D"}),
                }],
                cost_usd: Some(0.01),
                tokens: None,
            })
        }
    }
    let r = rig();
    crate::memory::Memory::open(r._home.path()).unwrap();
    let db = rusqlite::Connection::open(r._home.path().join("memory/memory.db")).unwrap();
    db.execute(
        "INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('demo', 'u1', 'Existing memory', 'Seeded UNIQUE_MEMORY_TOKEN_A2D', 'UNIQUE_MEMORY_TOKEN_A2D', '', 'w1', '[]', ?1, 1762000000.0)",
        rusqlite::params![r._home.path().to_string_lossy().as_ref()],
    )
    .unwrap();
    drop(db);
    assert!(crate::memory::Memory::open(r._home.path()).unwrap().search("UNIQUE_MEMORY_TOKEN_A2D", None, 5).unwrap().to_string().contains("Seeded UNIQUE_MEMORY_TOKEN_A2D"));
    let before = tree(r._home.path());
    let provider = Arc::new(MemoryToolProvider {
        found_search: std::sync::atomic::AtomicBool::new(false),
        found_get: std::sync::atomic::AtomicBool::new(false),
    });
    let plaza_root = r.plaza.path().join("memory-plaza");
    let engine = ModesEngine::new(r._home.path(), provider.clone(), Arc::new(FakeRouter), r.engine.wish.clone(), r.quick.clone())
        .with_plaza_root(plaza_root.clone());
    engine.plaza_send("memory", &say("find memory", vec![Speaker::Core])).unwrap();
    let changed = changed_paths(&before, &tree(r._home.path()));
    assert!(provider.found_search.load(Ordering::SeqCst), "Plaza memory_search must find existing memory under home");
    assert!(provider.found_get.load(Ordering::SeqCst), "Plaza memory_get must read existing memory under home");
    assert!(changed.is_empty(), "Plaza memory tools must not write under home: {changed:?}");
    assert!(files_named(&plaza_root, "memory.db").is_empty(), "Plaza memory snapshot must be cleaned up after send");
}
