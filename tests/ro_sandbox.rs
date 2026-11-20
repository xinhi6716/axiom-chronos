use axiom::{
    base::proc,
    sandbox::{self, Guard, Policy, SandboxChild},
};
use std::{
    fs,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream, UdpSocket},
    path::PathBuf,
    process::Command,
};

const MODE: &str = "AXIOM_TEST_SANDBOX_CHILD";

struct Fixture {
    home: tempfile::TempDir,
    exe: PathBuf,
    policy: Policy,
}

impl Fixture {
    fn new(network: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let input = home.path().join("read tree");
        let output = home.path().join("write tree");
        fs::create_dir(&input).unwrap();
        fs::create_dir(&output).unwrap();
        fs::write(input.join("modify"), "original").unwrap();
        fs::write(input.join("delete"), "original").unwrap();
        let exe = input.join(format!("fake cli{}", std::env::consts::EXE_SUFFIX));
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        Self {
            home,
            exe,
            policy: Policy {
                read: vec![input],
                write: vec![output],
                network,
            },
        }
    }

    fn command(&self, mode: &str) -> Command {
        let mut cmd = proc::cmd(&self.exe);
        cmd.args(["--exact", "fake_cli", "--nocapture"])
            .current_dir(&self.policy.write[0])
            .env(MODE, mode)
            .env("AXIOM_HOME", self.home.path())
            .env("AXIOM_TEST_SANDBOX_READ", &self.policy.read[0]);
        cmd
    }

    fn spawn(&self, cmd: &mut Command, assertion: &str) -> (SandboxChild, Guard) {
        let launch = sandbox::spawn(cmd, &self.policy);
        assert!(launch.is_ok(), "{assertion}: {:?}", launch.err());
        launch.ok().unwrap()
    }
}

#[test]
fn fake_cli() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    match mode.as_str() {
        "files" => {
            let input = PathBuf::from(std::env::var_os("AXIOM_TEST_SANDBOX_READ").unwrap());
            let mut value = String::new();
            io::stdin().read_to_string(&mut value).unwrap();
            assert_eq!(value, "from parent");
            assert_eq!(
                fs::read_to_string(input.join("modify")).unwrap(),
                "original"
            );
            assert_eq!(
                fs::write(input.join("create"), "new").unwrap_err().kind(),
                io::ErrorKind::PermissionDenied,
                "create outside policy"
            );
            assert_eq!(
                fs::write(input.join("modify"), "changed")
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::PermissionDenied,
                "modify outside policy"
            );
            assert_eq!(
                fs::remove_file(input.join("delete")).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied,
                "delete outside policy"
            );
            fs::write("report file", "inside policy").unwrap();
            println!("fake stdout");
            eprintln!("fake stderr");
        }
        "offline" => {
            let endpoint = std::env::var("AXIOM_TEST_SANDBOX_ENDPOINT").unwrap();
            assert_eq!(
                TcpStream::connect(&endpoint).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied,
                "offline TCP connect denied"
            );
            assert_eq!(
                UdpSocket::bind("127.0.0.1:0").unwrap_err().kind(),
                io::ErrorKind::PermissionDenied,
                "offline UDP bind denied"
            );
        }
        "online" => {
            let endpoint = std::env::var("AXIOM_TEST_SANDBOX_ENDPOINT").unwrap();
            TcpStream::connect(endpoint).unwrap();
            UdpSocket::bind("127.0.0.1:0").unwrap();
        }
        "wait" => {
            println!("ready");
            let mut byte = [0];
            let _ = io::stdin().read(&mut byte);
        }
        #[cfg(windows)]
        "profile" => {
            let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
            assert!(
                profile.components().any(|part| {
                    part.as_os_str()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .starts_with("axiom.readonly.")
                }),
                "child has an isolated AppContainer profile"
            );
            assert_eq!(
                fs::write(profile.join("probe.txt"), "probe")
                    .err()
                    .map(|err| err.kind()),
                Some(io::ErrorKind::PermissionDenied),
                "the temporary AppContainer profile is outside the policy's write paths"
            );
        }
        _ => panic!("unknown fixture mode {mode}"),
    }
}

fn write_outside_policy_denied() {
    let fixture = Fixture::new(false);
    let (mut child, _guard) = fixture.spawn(
        &mut fixture.command("files"),
        "readonly child starts with OS boundary",
    );
    assert!(child.id() > 0, "sandbox exposes child pid");
    assert!(child.try_wait().unwrap().is_none(), "child waits for stdin");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"from parent")
        .unwrap();
    let status = child.wait().unwrap();
    let mut stdout = String::new();
    let mut stderr = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(
        status.success(),
        "filesystem checks passed: {status}\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("fake stdout"), "{stdout}");
    assert!(stderr.contains("fake stderr"), "{stderr}");
    let input = &fixture.policy.read[0];
    assert!(!input.join("create").exists());
    assert_eq!(
        fs::read_to_string(input.join("modify")).unwrap(),
        "original"
    );
    assert_eq!(
        fs::read_to_string(input.join("delete")).unwrap(),
        "original"
    );
    assert_eq!(
        fs::read_to_string(fixture.policy.write[0].join("report file")).unwrap(),
        "inside policy"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn write_outside_policy_denied_linux() {
    write_outside_policy_denied();
}

#[cfg(windows)]
#[test]
fn write_outside_policy_denied_windows() {
    write_outside_policy_denied();
}

#[test]
fn network_off_denies_tcp_and_udp() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let fixture = Fixture::new(false);
    let mut cmd = fixture.command("offline");
    cmd.env(
        "AXIOM_TEST_SANDBOX_ENDPOINT",
        listener.local_addr().unwrap().to_string(),
    );
    let (mut child, _guard) = fixture.spawn(&mut cmd, "offline sandbox starts");
    let status = child.wait().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(
        status.success(),
        "offline network checks passed: {status}\n{stderr}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn network_on_allows_tcp_and_udp_linux() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let fixture = Fixture::new(true);
    let mut cmd = fixture.command("online");
    cmd.env(
        "AXIOM_TEST_SANDBOX_ENDPOINT",
        listener.local_addr().unwrap().to_string(),
    );
    let (mut child, _guard) = fixture.spawn(&mut cmd, "network-enabled sandbox starts");
    assert!(
        child.wait().unwrap().success(),
        "network-enabled checks passed"
    );
}

#[test]
fn sandbox_child_can_be_terminated() {
    let fixture = Fixture::new(false);
    let (mut child, _guard) = fixture.spawn(
        &mut fixture.command("wait"),
        "killable sandbox child starts",
    );
    assert!(
        child.try_wait().unwrap().is_none(),
        "child is still running"
    );
    child.kill().unwrap();
    assert!(
        !child.wait().unwrap().success(),
        "killed child exits unsuccessfully"
    );
}

#[cfg(windows)]
#[test]
fn appcontainer_profile_outside_policy_is_readonly() {
    let fixture = Fixture::new(false);
    let (mut child, _guard) = fixture.spawn(
        &mut fixture.command("profile"),
        "AppContainer starts with a profile",
    );
    let status = child.wait().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(
        status.success(),
        "profile write was denied: {status}\n{stderr}"
    );
}
