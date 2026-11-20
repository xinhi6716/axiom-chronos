use super::*;
use crate::desktop::{
    data::TicketState,
    ux::seams::{FakeModes, PlazaAsk, QuickRequest, QuickTask, RouteDecision},
};
use std::prelude::v1::test;
use std::{
    sync::{atomic::{AtomicUsize, Ordering}, mpsc, Mutex},
    thread,
    time::Duration,
};

fn read(source: &mut ModeSource) -> View {
    let (delta, _) = source.poll(Cursor(0)).unwrap();
    match delta {
        Delta::Replace(value) => value,
        _ => panic!("expected a snapshot"),
    }
}

#[test]
fn mode_pages_use_the_background_adapter_and_feed() {
    for (name, source) in [
        ("chat", include_str!("../chat.rs")),
        ("quick", include_str!("../quick.rs")),
        ("plaza", include_str!("../plaza.rs")),
    ] {
        let source = source.split("#[cfg(test)]").next().unwrap();
        assert!(
            source.contains("self.adapter.submit(command)"),
            "{name} page must submit actions through the background adapter"
        );
        assert!(
            source.contains("Feed::spawn("),
            "{name} page must read snapshots through Feed"
        );
        assert!(
            source.contains("feed.observe(cx)"),
            "{name} page must observe later replies"
        );
        for direct in [
            ".chat_send(",
            ".quick_start(",
            ".plaza_send(",
            ".pin(",
            ".handoff(",
            ".quick(",
            ".plaza(",
            ".chat(",
            ".chat_recent(",
            ".plaza_recent(",
            ".chat_page(",
            ".plaza_page(",
        ] {
            assert!(
                !source.contains(direct),
                "{name} page must not call model work inline: {direct}"
            );
        }
    }
}

#[test]
fn mode_source_bounds_and_pages_chat_and_plaza() {
    let modes = Arc::new(FakeModes::new());
    for i in 0..150 {
        modes.chat_send("chat", &format!("turn {i}")).unwrap();
        modes
            .plaza_send(
                "plaza",
                &PlazaAsk::Say {
                    text: format!("turn {i}"),
                    mentions: vec![],
                },
            )
            .unwrap();
    }
    for record in [ModeRef::Chat("chat".into()), ModeRef::Plaza("plaza".into())] {
        let chat = matches!(record, ModeRef::Chat(_));
        let all = if chat {
            modes.chat("chat").messages
        } else {
            modes.plaza("plaza").messages
        };
        let adapter = Adapter::new(Some(modes.clone()), record);
        let mut source = adapter.source.clone();
        let view = read(&mut source);
        let (rows, older) = if chat {
            (view.chat.messages, view.chat.older)
        } else {
            (view.plaza.messages, view.plaza.older)
        };
        assert_eq!(
            rows.len(),
            200,
            "mode source must expose exactly the newest 200 turns"
        );
        assert_eq!(rows, all[all.len() - 200..]);
        assert!(older);
        adapter.earlier(rows[0].id);
        let view = read(&mut source);
        let (rows, older) = if chat {
            (view.chat.messages, view.chat.older)
        } else {
            (view.plaza.messages, view.plaza.older)
        };
        assert_eq!(
            rows,
            all[..all.len() - 200],
            "earlier loading must expose the preceding contiguous turns"
        );
        assert!(!older);
    }
}

#[test]
fn feed_reports_an_unreadable_transcript_for_chat_and_plaza() {
    use crate::{desktop::ux::real::wiring, modes::plaza};
    let home = tempfile::tempdir().unwrap();
    let slots = tempfile::tempdir().unwrap();
    let engine = wiring::production(home.path(), slots.path()).modes;
    let budgets = plaza::access::Budgets(Default::default());
    let room = plaza::open(home.path(), None, &[], budgets).unwrap();
    let session = room.session.id;
    let mut sources = [ModeRef::Chat(session.clone()), ModeRef::Plaza(session.clone())]
        .map(|record| Adapter::new(engine.clone(), record).source);
    for source in &mut sources {
        let view = read(source);
        assert!(view.chat.messages.is_empty() && view.plaza.messages.is_empty());
    }
    let transcript = home.path().join("modes/sessions").join(&session).join("transcript.jsonl");
    std::fs::create_dir(&transcript).unwrap();
    for source in &mut sources {
        let error = source.poll(Cursor(0)).err();
        assert!(error.as_ref().is_some_and(|e| e.kind == "io" && e.message.contains("transcript.jsonl")),
            "Feed must report the unreadable transcript for {:?}: {error:?}", source.record);
    }
}

struct Gate {
    fake: FakeModes,
    reads: AtomicUsize,
    entered: mpsc::Sender<thread::ThreadId>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl ModeEngine for Gate {
    fn chat_send(&self, id: &str, text: &str) -> Res<()> {
        self.entered.send(thread::current().id()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        self.fake.chat_send(id, text)
    }
    fn chat(&self, id: &str) -> ChatThread {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.fake.chat(id)
    }
    fn quick_start(&self, request: &QuickRequest) -> Res<String> {
        self.fake.quick_start(request)
    }
    fn quick(&self, id: &str) -> Option<QuickTask> {
        self.fake.quick(id)
    }
    fn plaza_send(&self, id: &str, ask: &PlazaAsk) -> Res<RouteDecision> {
        self.fake.plaza_send(id, ask)
    }
    fn plaza(&self, id: &str) -> PlazaRoom {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.fake.plaza(id)
    }
    fn pin(&self, id: &str, message: u64) -> Res<()> {
        self.fake.pin(id, message)
    }
    fn handoff(&self, record: &ModeRef) -> Res<String> {
        self.fake.handoff(record)
    }
}

#[test]
fn earlier_page_reads_the_engine_once_per_poll() {
    let (entered, _) = mpsc::channel();
    let (_, release) = mpsc::channel();
    let engine = Arc::new(Gate {
        fake: FakeModes::new(),
        reads: AtomicUsize::new(0),
        entered,
        release: Mutex::new(release),
    });
    let ask = PlazaAsk::Say { text: "hello".into(), mentions: vec![] };
    for _ in 0..TRANSCRIPT_CAP + 1 {
        engine.fake.chat_send("chat", "hello").unwrap();
        engine.fake.plaza_send("plaza", &ask).unwrap();
    }
    for record in [ModeRef::Chat("chat".into()), ModeRef::Plaza("plaza".into())] {
        let chat = matches!(record, ModeRef::Chat(_));
        let all = if chat { engine.fake.chat("chat").messages } else { engine.fake.plaza("plaza").messages };
        let mut adapter = Adapter::new(Some(engine.clone()), record);
        adapter.earlier(all[10].id);
        let before = engine.reads.load(Ordering::SeqCst);
        let view = read(&mut adapter.source);
        let rows = if chat { view.chat.messages } else { view.plaza.messages };
        assert_eq!(rows, all[..10]);
        assert_eq!(engine.reads.load(Ordering::SeqCst) - before, 1,
            "one earlier-page poll must not repeatedly reload growing transcript prefixes");
    }
}

#[test]
fn outbox_dispatch_returns_and_feed_reads_while_model_is_blocked() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let modes = Arc::new(Gate {
        fake: FakeModes::new(),
        reads: AtomicUsize::new(0),
        entered: entered_tx,
        release: Mutex::new(release_rx),
    });
    let adapter = Adapter::new(Some(modes.clone()), ModeRef::Chat("chat".into()));
    let ticket = adapter.submit(Command::Chat("hello".into()));
    let entered = entered_rx.recv_timeout(Duration::from_secs(3));
    if entered.is_err() {
        let _ = release_tx.send(());
    }
    assert!(
        entered.is_ok(),
        "mode command must reach the engine through the Outbox worker: {entered:?}"
    );
    let worker = entered.unwrap();
    let mut source = adapter.source.clone();
    let before = read(&mut source);
    let _ = release_tx.send(());
    assert_ne!(
        worker,
        thread::current().id(),
        "model work must run off the caller thread"
    );
    assert!(
        before.chat.messages.is_empty(),
        "a pending call must not block source reads or invent replies"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while ticket.state() == TicketState::Pending && std::time::Instant::now() < deadline {
        thread::yield_now();
    }
    assert_eq!(ticket.state(), TicketState::Applied);
    assert_eq!(read(&mut source).chat.messages.len(), 2);
    assert_eq!(modes.fake.calls(), 1, "one submit must execute once");
}
