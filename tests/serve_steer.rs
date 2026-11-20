mod common;
use axiom::{
    goal,
    service::{
        login,
        protocol::{SteerMessage, SteerRequest},
        steer::{self, Steering},
        tray, Client, Server, ServerOptions,
    },
    session,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const WISH: &str = "session-test";

fn attach(client: &str) -> SteerMessage {
    SteerMessage {
        request: SteerRequest::AttachSteer { wish: WISH.into() },
        client: client.into(),
    }
}

fn inject(client: &str) -> SteerMessage {
    SteerMessage {
        request: SteerRequest::InjectInterjection {
            wish: WISH.into(),
            text: "Review the assumptions first.".into(),
        },
        client: client.into(),
    }
}

fn release(client: &str) -> SteerMessage {
    SteerMessage {
        request: SteerRequest::ReleaseToDaemon { wish: WISH.into() },
        client: client.into(),
    }
}

#[test]
fn second_attach_refused() {
    let home = tempfile::tempdir().unwrap();
    let mut steering = Steering::default();
    let send = |steering: &mut Steering, msg| steering.handle(home.path(), Some(WISH), &msg);
    assert!(
        send(&mut steering, attach("first")).is_ok(),
        "running wish accepts its first client"
    );
    assert!(
        send(&mut steering, attach("first")).is_ok(),
        "the same client can replay attach"
    );
    assert!(
        matches!(send(&mut steering, attach("second")), Err(e) if e.kind == "attached_elsewhere")
    );
    assert!(
        matches!(send(&mut steering, inject("second")), Err(e) if e.kind == "attached_elsewhere")
    );
    assert!(
        matches!(send(&mut steering, release("second")), Err(e) if e.kind == "attached_elsewhere")
    );
}

#[test]
fn inject_read_by_core_at_next_decision() {
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().to_str().unwrap();
    let _ = goal::open(home.path(), WISH, "Original wish", Some(cwd)).unwrap();
    let next_decision = || {
        goal::load(home.path(), WISH)
            .unwrap()
            .and_then(|g| g.interjection)
    };
    let mut steering = Steering::default();
    let _ = steering.handle(home.path(), Some(WISH), &attach("owner"));
    assert!(
        next_decision().is_none(),
        "attachment itself does not change the core's input"
    );
    let result = steering.handle(home.path(), Some(WISH), &inject("owner"));
    let pending = next_decision();
    assert_eq!(
        pending.as_ref().map(|i| i.prompt.as_str()),
        Some("Review the assumptions first."),
        "fake core finds injected text in its next goal read"
    );
    assert_eq!(result.unwrap().interjection, pending.unwrap().id);
}

#[test]
fn release_returns_control_to_daemon() {
    let home = tempfile::tempdir().unwrap();
    let mut steering = Steering::default();
    let _ = steering.handle(home.path(), Some(WISH), &attach("owner"));
    for _ in 0..2 {
        assert!(
            steering
                .handle(home.path(), Some(WISH), &release("owner"))
                .is_ok(),
            "release and replay hand back control without error"
        );
    }
    assert!(
        matches!(steering.handle(home.path(), Some(WISH), &inject("owner")), Err(e) if e.kind == "not_attached")
    );
    assert!(steering
        .handle(home.path(), Some(WISH), &attach("another"))
        .is_ok());
}

#[test]
fn rejects_attach_without_a_running_wish() {
    let home = tempfile::tempdir().unwrap();
    let result = Steering::default().handle(home.path(), None, &attach("owner"));
    assert_eq!(
        result.err().map(|e| e.kind),
        Some("not_running".into()),
        "non-running wish rejects attach"
    );
}

#[test]
fn daemon_dispatches_new_operations_and_preserves_legacy_replies() {
    let home = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions {
        home: home.path().into(),
        config: std::sync::Arc::new(|| panic!("no model should be launched")),
        tray: Box::new(tray::Recording::default()),
        desktop: Box::new(tray::Recording::default()),
        login: Box::new(login::Recording::default()),
        login_launch: false,
    })
    .unwrap();
    let old_status = Client::connect(home.path()).and_then(|client| client.status());
    let new_result = steer::request(home.path(), &attach("owner"));
    let old_unknown = {
        use axiom::base::ipc::{self, Conn};
        let mut conn = Conn::connect(&server.endpoint, std::time::Duration::from_secs(2)).unwrap();
        ipc::write_json(
            &mut conn,
            &serde_json::json!({"op":"future_unknown_operation"}),
        )
        .unwrap();
        ipc::read_json(&mut std::io::BufReader::new(conn), 4096)
            .unwrap()
            .unwrap()
    };
    server.quit(false).unwrap();
    assert_eq!(server.wait(), 0);
    assert!(
        old_status.is_ok(),
        "version-1 client still connects and reads status"
    );
    assert_eq!(old_unknown["error"]["kind"], "invalid_argument");
    assert_eq!(old_unknown["error"]["message"], "unknown operation");
    assert_eq!(
        new_result.err().map(|e| e.kind),
        Some("not_found".into()),
        "live daemon dispatches attach and reports the missing wish, not an unknown operation"
    );
}

const SESSION: &str = "12345678-1234-1234-1234-123456789abc";
static ENV: Mutex<()> = Mutex::new(());

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !ready() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

struct Quit(std::path::PathBuf);

impl Drop for Quit {
    fn drop(&mut self) {
        if let Ok(client) = Client::connect(&self.0) {
            let _ = client.quit(true);
        }
    }
}

fn kind(result: axiom::base::Res<axiom::service::protocol::SteerReply>) -> String {
    result.err().map_or_else(|| "ok".into(), |e| e.kind)
}

#[test]
fn live_daemon_item_owns_steering_until_it_stops_or_resumes() {
    let _env = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let temp = common::temp();
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join("storage")).unwrap();
    std::fs::write(
        home.join("storage/policy.json"),
        r#"{"reserve_bytes": 0, "estimates": {"wish": 1}}"#,
    )
    .unwrap();
    std::env::set_var("FAKE_CLAUDE_SCENARIO", "tick");
    std::env::set_var("FAKE_CLAUDE_RECORD", temp.path().join("record"));
    std::env::remove_var("FAKE_CLAUDE_SESSION");
    let (cfg_home, bin) = (home.clone(), temp.path().join("axiom"));
    let server = Server::start(ServerOptions {
        home: home.clone(),
        config: Arc::new(move || session::Config {
            claude: Ok(common::fake("fake_claude")),
            home: cfg_home.clone(),
            bin: bin.clone(),
            clock: session::Clock::system(),
        }),
        tray: Box::new(tray::Recording::default()),
        desktop: Box::new(tray::Recording::default()),
        login: Box::new(login::Recording::default()),
        login_launch: false,
    })
    .unwrap();
    let _quit = Quit(home.clone());
    let client = Client::connect(&home).unwrap();
    let handle = client
        .start(axiom::service::protocol::StartRequest {
            wish: "steer wish".into(),
            cwd: temp.path().to_string_lossy().into(),
            ..Default::default()
        })
        .unwrap();
    until("a running wish with a session", || {
        client.snapshot().unwrap().wishes.first().is_some_and(|w| {
            w.state == "running" && w.session.as_deref() == Some(SESSION) && !w.log.is_empty()
        })
    });
    let msg = |request: SteerRequest, who: &str| SteerMessage {
        request,
        client: who.into(),
    };
    let attach = |wish: &str, who: &str| {
        steer::request(
            &home,
            &msg(SteerRequest::AttachSteer { wish: wish.into() }, who),
        )
    };

    assert_eq!(
        kind(attach(&handle, "first")),
        "ok",
        "first client attaches by handle"
    );
    assert_eq!(
        kind(attach(SESSION, "first")),
        "ok",
        "the session alias resolves to the same live wish"
    );
    assert_eq!(
        kind(attach(&handle, "second")),
        "attached_elsewhere",
        "a second IPC client is refused while the first owns the live wish"
    );
    let text = SteerRequest::InjectInterjection {
        wish: handle.clone(),
        text: "Check the units.".into(),
    };
    if goal::load(&home, SESSION).unwrap().is_none() {
        goal::open(&home, SESSION, "steer wish", temp.path().to_str()).unwrap();
    }
    let reply = steer::request(&home, &msg(text.clone(), "first")).unwrap();
    let pending = goal::load(&home, SESSION)
        .unwrap()
        .and_then(|g| g.interjection);
    assert_eq!(
        pending.as_ref().map(|i| i.prompt.as_str()),
        Some("Check the units."),
        "the daemon route writes the interjection into the session's goal store"
    );
    assert_eq!(reply.interjection, pending.and_then(|i| i.id));
    assert_eq!(
        kind(steer::request(&home, &msg(text, "second"))),
        "attached_elsewhere",
        "a non-owner cannot inject through the daemon"
    );

    client.stop(&handle).unwrap();
    until("the stopped wish to end", || {
        client.snapshot().unwrap().wishes[0].state == "ended"
    });
    assert_eq!(
        kind(attach(&handle, "first")),
        "not_running",
        "the daemon reports not_running for the ended wish"
    );

    client.resume(&handle, None).unwrap();
    until("the resumed wish to run", || {
        client.snapshot().unwrap().wishes[0].state == "running"
    });
    let new_owner = kind(attach(&handle, "second"));
    let previous_owner = kind(attach(&handle, "first"));
    client.quit(true).unwrap();
    assert_eq!(server.wait(), 0);
    std::env::remove_var("FAKE_CLAUDE_SCENARIO");
    std::env::remove_var("FAKE_CLAUDE_RECORD");
    assert_eq!(
        new_owner,
        "ok",
        "a resumed wish starts with fresh steering ownership"
    );
    assert_eq!(
        previous_owner,
        "attached_elsewhere",
        "the previous owner no longer holds the resumed wish"
    );
}
