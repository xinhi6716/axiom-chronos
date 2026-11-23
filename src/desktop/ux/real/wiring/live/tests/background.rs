use super::*;

#[test]
fn service_background_reattaches_hosted_session_keys() {
    use crate::service::{login, tray, Server, ServerOptions};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    allow_test_wish_storage(&home);
    let config_home = home.clone();
    let fake = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fakes/fake_claude.py");
    let record = home.join("fake-record.json");
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| {
        let names = if cfg!(windows) {
            ["python", "python3"]
        } else {
            ["python3", "python"]
        };
        names
            .into_iter()
            .find(|name| {
                crate::base::proc::cmd(name)
                    .arg("--version")
                    .output()
                    .is_ok_and(|out| out.status.success())
            })
            .expect("Python not found")
            .into()
    });
    let calls = || Arc::new(Mutex::new(Vec::new()));
    let server = Server::start(ServerOptions {
        home: home.clone(),
        config: Arc::new(move || Config {
            claude: Ok(vec![python.clone(), "-I".into(), "-c".into(),
                "import os,runpy,sys; os.environ['FAKE_CLAUDE_SCENARIO']='tick'; os.environ['FAKE_CLAUDE_RECORD']=sys.argv[2]; sys.argv=[sys.argv[1]]+sys.argv[3:]; runpy.run_path(sys.argv[0],run_name='__main__')".into(),
                fake.to_string_lossy().into_owned(), record.to_string_lossy().into_owned()]),
            home: config_home.clone(), bin: config_home.join("bin"), clock: session::Clock::system(),
        }),
        tray: Box::new(tray::Recording::new(calls())),
        desktop: Box::new(tray::Recording::new(calls())),
        login: Box::new(login::Recording::new(calls())), login_launch: false,
    }).unwrap();
    let client = Client::connect(&home).unwrap();
    let background = super::super::super::production_background(&home);
    assert!(background.reattach().unwrap().is_empty());
    let handle = client
        .start(service::StartRequest {
            wish: "test wish".into(),
            cwd: home.to_string_lossy().into_owned(),
            ..Default::default()
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let session = loop {
        let snapshot = client.snapshot().unwrap();
        if let Some(session) = snapshot
            .wishes
            .iter()
            .find(|w| w.handle == handle)
            .and_then(|w| w.session.clone())
        {
            break session;
        }
        assert!(
            Instant::now() < deadline,
            "service did not report a session"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_ne!(session, handle);
    assert_eq!(background.reattach().unwrap(), vec![session]);
    server.quit(true).unwrap();
    server.wait();
}
