use super::*;
use dto::ResearchPort as _;
use std::{cell::RefCell, sync::Barrier};

thread_local! {
    static BEFORE_WRITE: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
}

pub(super) fn before_write() {
    BEFORE_WRITE.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
}

#[test]
fn worker_preference_errors_leave_page_feed_available() {
    let temp = tempfile::tempdir().unwrap();
    let settings = temp.path().join("session.json");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/research/rawonly");
    let adapter = ResearchAdapter::new(
        ResearchSeams {
            research_home: Some(temp.path().to_owned()),
            ..Default::default()
        },
        None,
    );
    std::fs::write(&settings, b"{not json").unwrap();
    adapter.open(fixture.clone(), None);
    adapter.flush();
    assert!(
        adapter.outputs.page.source().poll(Cursor(0)).is_ok(),
        "worker Remember failure must leave the page feed available"
    );
    let notices = adapter.outputs.preference_notices.snapshot().unwrap();
    assert_eq!(notices.len(), 1, "worker Remember failure must publish a notice");

    std::fs::write(&settings, b"{}").unwrap();
    adapter.open(fixture, None);
    adapter.flush();
    assert!(engine::session::load(temp.path()).last.is_some());
    assert!(adapter.outputs.preference_notices.snapshot().unwrap().is_empty());

    std::fs::write(&settings, b"{not json").unwrap();
    adapter.set_view(dto::Tab::Dataset, dto::TabView::default());
    adapter.flush();
    assert!(
        adapter.outputs.page.source().poll(Cursor(0)).is_ok(),
        "worker View failure must leave the page feed available"
    );
    assert_eq!(
        adapter.outputs.preference_notices.snapshot().unwrap(),
        notices,
        "worker View failure must publish the same malformed-settings notice"
    );
    assert_eq!(std::fs::read(settings).unwrap(), b"{not json");
}

#[test]
fn persistence_barrier_preserves_ui_tab_and_worker_view() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let queue = session_queue(&home);
    let loaded = Arc::new(Barrier::new(2));
    let resume = Arc::new(Barrier::new(2));
    let reached = loaded.clone();
    let release = resume.clone();
    let worker_home = home.clone();
    let worker = std::thread::spawn(move || {
        let located = Arc::new(
            locate(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/research/rawonly"),
                &LocateOptions::default(),
            )
            .unwrap(),
        );
        let mut worker = Worker::new(
            ResearchSeams {
                research_home: Some(worker_home),
                ..Default::default()
            },
            None,
            Arc::new(Outputs::default()),
        );
        worker.index = Some(Arc::new(
            Index::build(located, Limits::default(), &|_, _| {}).unwrap(),
        ));
        BEFORE_WRITE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                reached.wait();
                release.wait();
            }))
        });
        worker.set_view(
            dto::Tab::Dataset,
            dto::TabView {
                offset: 42,
                ..Default::default()
            },
        );
    });
    loaded.wait();
    let mut ui = dto::SessionPrefs::default();
    ui.views.entry("rawonly".into()).or_default().tab = "evidence".into();
    queue.send(SessionCommand::Save(ui)).unwrap();
    let (tx, rx) = mpsc::channel();
    queue.send(SessionCommand::Load(tx)).unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    resume.wait();
    worker.join().unwrap();
    let (tx, rx) = mpsc::channel();
    queue.send(SessionCommand::Load(tx)).unwrap();
    let saved = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        saved.views["rawonly"].tab, "evidence",
        "UI tab must survive a worker write based on an earlier EngineLoad"
    );
    assert_eq!(
        saved.views["rawonly"].tabs["dataset"].offset, 42,
        "worker view must survive the interleaved UI save"
    );
}

#[test]
fn session_update_preserves_unreadable_preferences() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("session.json");
    let original = br#"{"views":{"rawonly":{"tab":"evidence"}}"#;
    std::fs::write(&file, original).unwrap();
    let source = Arc::new(
        locate(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/research/rawonly"),
            &LocateOptions::default(),
        )
        .unwrap(),
    );

    let update = || {
        session_update(
            home.path(),
            source.clone(),
            SessionUpdate::Tab("rawonly".into(), "dataset".into()),
        )
    };
    assert!(
        update().is_err(),
        "a preference update must report that the existing settings could not be parsed"
    );
    assert_eq!(
        std::fs::read(&file).unwrap(),
        original.as_slice(),
        "a failed update must preserve the existing preference bytes"
    );

    std::fs::write(&file, b"{}").unwrap();
    let repaired = update().unwrap();
    assert_eq!(repaired.views["rawonly"].tab, "dataset");
    assert_eq!(engine::session::load(home.path()), repaired);
}
