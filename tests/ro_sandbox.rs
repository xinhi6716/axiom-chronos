use axiom::{
    base::proc,
    sandbox::{self, Guard, Policy, SandboxChild},
};
use std::{
    fs,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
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
        fs::create_dir_all(input.join("nested")).unwrap();
        fs::create_dir(&output).unwrap();
        fs::write(input.join("nested/modify"), "original").unwrap();
        fs::write(input.join("nested/delete"), "original").unwrap();
        #[cfg(target_os = "linux")]
        {
            use std::{ffi::CString, os::unix::ffi::OsStrExt};
            let file = input.join("nested/modify");
            let file = CString::new(file.as_os_str().as_bytes()).unwrap();
            let value = b"source metadata";
            assert_eq!(
                unsafe {
                    libc::setxattr(
                        file.as_ptr(),
                        c"user.axiom-test".as_ptr(),
                        value.as_ptr().cast(),
                        value.len(),
                        0,
                    )
                },
                0,
                "seed a source xattr"
            );
        }
        let executable = std::env::current_exe().unwrap();
        #[cfg(windows)]
        let (exe, read) = {
            let exe = input.join("fake cli.exe");
            fs::copy(executable, &exe).unwrap();
            (exe, vec![input])
        };
        #[cfg(not(windows))]
        let (exe, read) = (executable.clone(), vec![input, executable]);
        Self {
            home,
            exe,
            policy: Policy {
                read,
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

    fn spawn(&self, cmd: Command, assertion: &str) -> (SandboxChild, Guard) {
        let launch = sandbox::spawn_in(cmd, &self.policy, self.home.path());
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
            let input = input.join("nested");
            let mut value = String::new();
            io::stdin().read_to_string(&mut value).unwrap();
            assert_eq!(value, "from parent");
            assert_eq!(
                fs::read_to_string(input.join("modify")).unwrap(),
                "original"
            );
            assert_eq!(
                fs::write(input.join("create"), "new")
                    .expect_err("create outside policy must fail")
                    .kind(),
                io::ErrorKind::PermissionDenied,
                "create outside policy"
            );
            assert_eq!(
                fs::write(input.join("modify"), "changed")
                    .expect_err("modify outside policy must fail")
                    .kind(),
                io::ErrorKind::PermissionDenied,
                "modify outside policy"
            );
            assert_eq!(
                fs::remove_file(input.join("delete"))
                    .expect_err("delete outside policy must fail")
                    .kind(),
                io::ErrorKind::PermissionDenied,
                "delete outside policy"
            );
            fs::write("report file", "inside policy").unwrap();
            fs::write("report file", "updated inside policy").unwrap();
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
            let endpoint = endpoint.parse::<SocketAddr>().unwrap();
            TcpStream::connect_timeout(&endpoint, std::time::Duration::from_secs(5)).unwrap();
            #[cfg(not(windows))]
            UdpSocket::bind("127.0.0.1:0").unwrap();
        }
        #[cfg(windows)]
        "tcp_denied" => {
            let endpoint = std::env::var("AXIOM_TEST_SANDBOX_ENDPOINT").unwrap();
            let endpoint = endpoint.parse::<SocketAddr>().unwrap();
            let err = TcpStream::connect_timeout(&endpoint, std::time::Duration::from_secs(5))
                .expect_err("TCP connection must be denied");
            assert!(
                err.kind() == io::ErrorKind::PermissionDenied
                    || (endpoint.ip().is_loopback() && err.kind() == io::ErrorKind::TimedOut),
                "TCP connection denied by the AppContainer policy: {err}"
            );
        }
        "wait" => {
            println!("ready");
            let mut byte = [0];
            let _ = io::stdin().read(&mut byte);
        }
        #[cfg(target_os = "linux")]
        "signal_exit" => {
            unsafe { libc::raise(libc::SIGTERM) };
            panic!("SIGTERM must terminate the fake CLI");
        }
        #[cfg(windows)]
        "packet" => {
            let declared = std::env::var_os("AXIOM_TEST_SANDBOX_PACKET").unwrap();
            assert_eq!(fs::read(declared).unwrap(), b"individually small");
            let home = PathBuf::from(std::env::var_os("AXIOM_HOME").unwrap());
            assert_eq!(
                fs::read(home.join("undeclared.txt"))
                    .expect_err("an undeclared sibling is not readable")
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        #[cfg(target_os = "linux")]
        "signals_by_pid" => {
            use std::{os::unix::process::ExitStatusExt, process::Stdio};

            let outside: libc::pid_t = std::env::var("AXIOM_TEST_SANDBOX_OUTSIDE_PID")
                .unwrap()
                .parse()
                .unwrap();
            let namespaced = std::env::var_os("AXIOM_TEST_SANDBOX_NAMESPACED").is_some();
            if namespaced {
                assert_eq!(
                    unsafe { libc::getppid() },
                    1,
                    "the role is a child of the PID namespace init"
                );
            }
            let mut subprocess = proc::cmd(std::env::args_os().next().unwrap())
                .args(["--exact", "fake_cli", "--nocapture"])
                .env(MODE, "wait")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let own = subprocess.id() as libc::pid_t;
            assert_ne!(own, outside);
            let result = unsafe { libc::kill(own, libc::SIGKILL) };
            let error = io::Error::last_os_error();
            if result != 0 {
                subprocess.stdin.take();
            }
            let status = subprocess.wait().unwrap();
            if namespaced {
                assert_eq!(
                    result, 0,
                    "a namespaced role can signal its subprocess by PID: {error}"
                );
                assert_eq!(status.signal(), Some(libc::SIGKILL));
            } else {
                assert_eq!(result, -1, "legacy mode restricts positive PIDs");
                assert_eq!(error.raw_os_error(), Some(libc::EACCES));
            }
            let outside_error = if namespaced {
                libc::ESRCH
            } else {
                libc::EACCES
            };
            assert_eq!(unsafe { libc::kill(outside, 0) }, -1);
            assert_eq!(
                io::Error::last_os_error().raw_os_error(),
                Some(outside_error),
                "the sandbox cannot signal a live outside process by PID"
            );
            assert_eq!(
                unsafe { libc::syscall(libc::SYS_tgkill, outside, outside, 0) },
                -1,
                "the thread-directed syscall must refuse the live outside process"
            );
            assert_eq!(
                io::Error::last_os_error().raw_os_error(),
                Some(outside_error),
                "the thread-directed syscall cannot target the live outside process"
            );
        }
        #[cfg(target_os = "linux")]
        "signals" => {
            let group = unsafe { libc::getpgrp() };
            let other: libc::pid_t = std::env::var("AXIOM_TEST_SANDBOX_PARENT_GROUP")
                .unwrap()
                .parse()
                .unwrap();
            assert_ne!(group, other);
            assert_eq!(
                unsafe { libc::kill(-group, 0) },
                0,
                "the sandbox can signal its own process group"
            );
            assert_eq!(
                unsafe { libc::kill(0, 0) },
                0,
                "the current group shorthand works"
            );
            assert_eq!(unsafe { libc::kill(-other, 0) }, -1);
            assert_eq!(
                io::Error::last_os_error().kind(),
                io::ErrorKind::PermissionDenied
            );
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
            for path in [profile, PathBuf::from(std::env::var_os("TEMP").unwrap())] {
                assert_eq!(
                    fs::write(path.join("probe.txt"), "probe")
                        .err()
                        .map(|err| err.kind()),
                    Some(io::ErrorKind::PermissionDenied),
                    "the temporary AppContainer profile is outside the policy's write paths"
                );
            }
        }
        _ => panic!("unknown fixture mode {mode}"),
    }
}

fn write_outside_policy_denied(network: bool) {
    let fixture = Fixture::new(network);
    let input = &fixture.policy.read[0];
    let snapshot = source_security(input);
    let (mut child, _guard) = fixture.spawn(
        fixture.command("files"),
        "readonly child starts with OS boundary",
    );
    assert_eq!(
        source_security(input),
        snapshot,
        "launch leaves source security unchanged"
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
        "filesystem checks passed (network={network}): {status}\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("fake stdout"), "{stdout}");
    assert!(stderr.contains("fake stderr"), "{stderr}");
    assert_eq!(
        source_security(input),
        snapshot,
        "exit leaves source security unchanged"
    );
    let input = input.join("nested");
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
        "updated inside policy"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn write_outside_policy_denied_linux() {
    write_outside_policy_denied(false);
    write_outside_policy_denied(true);
}

#[cfg(windows)]
#[test]
fn write_outside_policy_denied_windows() {
    write_outside_policy_denied(false);
}

#[cfg(windows)]
#[test]
fn write_outside_policy_denied_online_windows() {
    write_outside_policy_denied(true);
}

fn network_listener() -> TcpListener {
    let route = UdpSocket::bind("0.0.0.0:0").unwrap();
    route.connect("192.0.2.1:9").unwrap();
    let ip = route.local_addr().unwrap().ip();
    assert!(
        !ip.is_loopback() && !ip.is_unspecified(),
        "test needs a non-loopback route"
    );
    TcpListener::bind((ip, 0)).unwrap()
}

fn network_command(fixture: &Fixture, mode: &str, endpoint: SocketAddr) -> Command {
    let mut cmd = fixture.command(mode);
    cmd.env("AXIOM_TEST_SANDBOX_ENDPOINT", endpoint.to_string());
    cmd
}

#[test]
fn network_off_denies_tcp_and_udp() {
    let listener = network_listener();
    let endpoint = listener.local_addr().unwrap();
    let fixture = Fixture::new(false);
    let control = network_command(&fixture, "online", endpoint)
        .output()
        .unwrap();
    assert!(
        control.status.success(),
        "unrestricted fake can reach the same non-loopback listener: {}",
        String::from_utf8_lossy(&control.stderr)
    );
    let cmd = network_command(&fixture, "offline", endpoint);
    let (mut child, _guard) = fixture.spawn(cmd, "offline sandbox starts");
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

#[cfg(windows)]
#[test]
fn windows_internet_client_allows_only_the_online_connection() {
    let endpoint = "1.1.1.1:443".parse().unwrap();
    let online = Fixture::new(true);
    let control = network_command(&online, "online", endpoint)
        .output()
        .unwrap();
    assert!(
        control.status.success(),
        "unrestricted fake can reach the public TCP endpoint: {}",
        String::from_utf8_lossy(&control.stderr)
    );
    let (mut child, _guard) = online.spawn(
        network_command(&online, "online", endpoint),
        "online AppContainer starts for the public TCP connection",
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
        "online AppContainer connects: {status}\n{stderr}"
    );

    let offline = Fixture::new(false);
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let local = loopback.local_addr().unwrap();
    let control = network_command(&online, "online", local).output().unwrap();
    assert!(
        control.status.success(),
        "unrestricted fake can reach the loopback listener"
    );
    loopback.accept().unwrap();
    for (fixture, address) in [(&offline, endpoint), (&online, local)] {
        let (mut child, _guard) = fixture.spawn(
            network_command(fixture, "tcp_denied", address),
            "AppContainer starts for the denied connection",
        );
        let status = child.wait().unwrap();
        stderr.clear();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert!(
            status.success(),
            "AppContainer denies TCP to {address}: {status}\n{stderr}"
        );
    }
    loopback.set_nonblocking(true).unwrap();
    assert_eq!(
        loopback.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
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
    let (mut child, _guard) = fixture.spawn(cmd, "network-enabled sandbox starts");
    assert!(
        child.wait().unwrap().success(),
        "network-enabled checks passed"
    );
}

#[test]
fn sandbox_child_can_be_terminated() {
    let mut fixture = Fixture::new(false);
    let input = &fixture.policy.read[0];
    let snapshot = source_security(input);
    for attempt in 0..2 {
        if attempt != 0 {
            fixture.policy.write[0] = fixture.home.path().join("later output");
            fs::create_dir(&fixture.policy.write[0]).unwrap();
        }
        let (mut child, _guard) =
            fixture.spawn(fixture.command("wait"), "killable sandbox child starts");
        assert!(
            child.try_wait().unwrap().is_none(),
            "child is still running"
        );
        child.kill().unwrap();
        assert!(
            !child.wait().unwrap().success(),
            "killed child exits unsuccessfully"
        );
        assert_eq!(
            source_security(input),
            snapshot,
            "killed launch leaves source security unchanged"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_child_can_signal_its_process_group() {
    let fixture = Fixture::new(false);
    let mut cmd = fixture.command("signals");
    cmd.env(
        "AXIOM_TEST_SANDBOX_PARENT_GROUP",
        unsafe { libc::getpgrp() }.to_string(),
    );
    let (mut child, _guard) = fixture.spawn(cmd, "signal test sandbox starts");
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
        "own-group signalling works: {status}\n{stderr}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_process_signals_respect_pid_boundary() {
    check_pid_boundary(false);
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_preserves_exec_failure_and_role_signal_status() {
    use std::os::unix::process::ExitStatusExt;

    let fixture = Fixture::new(false);
    let mut missing = proc::cmd(fixture.policy.read[0].join("missing fake cli"));
    missing.env("AXIOM_HOME", fixture.home.path());
    let failed = sandbox::spawn_in(missing, &fixture.policy, fixture.home.path());
    assert_eq!(
        failed.err().map(|err| err.kind).as_deref(),
        Some("sandbox_unavailable"),
        "the exec failure reaches the caller"
    );
    let (mut child, _guard) =
        fixture.spawn(fixture.command("signal_exit"), "signal status sandbox starts");
    let status = child.wait().unwrap();
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "the managed child preserves the role's terminating signal: {status}"
    );
    assert_eq!(child.try_wait().unwrap(), Some(status));
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_reports_and_restricts_signals_when_pid_namespaces_are_blocked() {
    use libc::*;

    let instruction = |code: u32, k, jt, jf| sock_filter {
        code: code as u16,
        k,
        jt,
        jf,
    };
    let mut filters = [
        instruction(BPF_LD | BPF_W | BPF_ABS, 0, 0, 0),
        instruction(BPF_JMP | BPF_JEQ | BPF_K, SYS_clone as u32, 0, 3),
        instruction(BPF_LD | BPF_W | BPF_ABS, 16, 0, 0),
        instruction(BPF_JMP | BPF_JSET | BPF_K, CLONE_NEWPID as u32, 0, 1),
        instruction(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM as u32, 0, 0),
        instruction(BPF_RET | BPF_K, SECCOMP_RET_ALLOW, 0, 0),
    ];
    let program = sock_fprog {
        len: filters.len() as u16,
        filter: filters.as_mut_ptr(),
    };
    assert_eq!(unsafe { prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) }, 0);
    assert_eq!(
        unsafe { syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0, &program) },
        0
    );
    check_pid_boundary(true);
    sandbox_child_can_signal_its_process_group();
}

#[cfg(target_os = "linux")]
fn check_pid_boundary(expect_groups_only: bool) {
    use std::process::Stdio;

    let mechanism = sandbox::available().unwrap();
    println!("{mechanism}");
    let groups_only = mechanism.contains("process-group signals only (PID namespaces unavailable");
    if expect_groups_only {
        assert!(
            groups_only,
            "availability reports the restricted signal mode when the kernel refuses PID namespaces: {mechanism}"
        );
    }
    let fixture = Fixture::new(false);
    let mut outside = fixture
        .command("wait")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    assert_eq!(unsafe { libc::kill(outside.id() as libc::pid_t, 0) }, 0);
    let mut cmd = fixture.command("signals_by_pid");
    cmd.env("AXIOM_TEST_SANDBOX_OUTSIDE_PID", outside.id().to_string());
    if !groups_only {
        cmd.env("AXIOM_TEST_SANDBOX_NAMESPACED", "1");
    } else {
        cmd.env_remove("AXIOM_TEST_SANDBOX_NAMESPACED");
    }
    let (mut child, _guard) = fixture.spawn(cmd, "PID boundary test sandbox starts");
    let status = child.wait().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(
        outside.try_wait().unwrap().is_none(),
        "outside control remains alive during the signal checks"
    );
    assert!(outside.wait().unwrap().success());
    assert!(
        status.success(),
        "PID boundary holds ({mechanism}): {status}\n{stderr}"
    );
}

#[cfg(windows)]
#[test]
fn windows_staging_refuses_a_write_root_aliased_into_inputs() {
    let mut fixture = Fixture::new(true);
    let alias = fixture.home.path().join("READ TREE");
    assert!(
        alias.is_dir(),
        "test needs the Windows case-insensitive path alias"
    );
    fixture.policy.write[0] = alias.join("new output");
    let launched = sandbox::spawn_in(
        fixture.command("wait"),
        &fixture.policy,
        fixture.home.path(),
    );
    assert_eq!(
        launched.err().map(|err| err.kind).as_deref(),
        Some("sandbox_unavailable"),
        "staging refuses a write root inside a case-aliased input tree"
    );
}

#[cfg(windows)]
#[test]
fn windows_staging_budget_counts_all_declared_files_and_refuses_opt_out() {
    let mut fixture = Fixture::new(true);
    let extra = fixture.home.path().join("other packet.txt");
    fs::write(&extra, b"individually small").unwrap();
    fs::write(fixture.home.path().join("undeclared.txt"), b"not in policy").unwrap();
    fixture.policy.read.push(extra.clone());
    let bytes = fs::metadata(&fixture.exe).unwrap().len()
        + 2 * b"original".len() as u64
        + fs::metadata(&extra).unwrap().len();
    let config = fixture.home.path().join("config.toml");
    fs::write(
        &config,
        format!(
            "[sandbox]\nallow_unsandboxed = true\nmax_input_bytes = {}\n",
            bytes - 1
        ),
    )
    .unwrap();
    let result = sandbox::spawn_in(
        fixture.command("wait"),
        &fixture.policy,
        fixture.home.path(),
    );
    assert_eq!(
        result.err().map(|err| err.kind).as_deref(),
        Some("sandbox_input_limit_exceeded"),
        "declared inputs are counted together and over-limit launches refuse opt-out"
    );
    assert!(!fixture.home.path().join("sandbox/events.jsonl").exists());
    let stages = fixture.home.path().join("sandbox/windows-staging");
    assert!(
        fs::read_dir(stages).map_or_else(
            |err| err.kind() == io::ErrorKind::NotFound,
            |mut entries| entries.next().is_none(),
        ),
        "a refused launch removes its partial staging"
    );
    fs::write(&config, format!("[sandbox]\nmax_input_bytes = {bytes}\n")).unwrap();
    let mut cmd = fixture.command("packet");
    cmd.env("AXIOM_TEST_SANDBOX_PACKET", extra);
    let (mut child, guard) = fixture.spawn(cmd, "the exact byte limit permits launch");
    assert!(guard.opted_out_reason().is_none());
    assert!(
        child.wait().unwrap().success(),
        "only declared inputs are readable"
    );
}

#[cfg(windows)]
#[test]
fn windows_staging_has_a_default_input_limit() {
    let fixture = Fixture::new(false);
    let input = fixture.policy.read[0].join("large input");
    fs::File::create(&input)
        .unwrap()
        .set_len(256 * 1024 * 1024 + 1)
        .unwrap();
    let result = sandbox::spawn_in(
        fixture.command("wait"),
        &fixture.policy,
        fixture.home.path(),
    );
    assert_eq!(
        result.err().map(|err| err.kind).as_deref(),
        Some("sandbox_input_limit_exceeded"),
        "Windows staging defaults to a 256 MiB total input limit"
    );
}

#[cfg(windows)]
#[test]
fn reports_each_windows_mechanism() {
    let mechanisms = sandbox::available().unwrap();
    assert!(
        mechanisms.contains("network on: staged AppContainer")
            && mechanisms.contains("internetClient")
            && mechanisms.contains("network off: staged AppContainer"),
        "availability reports staged AppContainer in both modes: {mechanisms}"
    );
}

#[cfg(windows)]
#[test]
fn crash_coordinator() {
    let Some(home) = std::env::var_os("AXIOM_TEST_SANDBOX_CRASH_HOME").map(PathBuf::from) else {
        return;
    };
    use std::io::BufRead;
    let input = home.join("read tree");
    let output = home.join("write tree");
    let mut cmd = proc::cmd(input.join("fake cli.exe"));
    cmd.args(["--exact", "fake_cli", "--nocapture"])
        .current_dir(&output)
        .env(MODE, "wait");
    let policy = Policy {
        read: vec![input],
        write: vec![output],
        network: false,
    };
    let (mut child, _guard) = sandbox::spawn(cmd, &policy).unwrap();
    let stdout = io::BufReader::new(child.stdout.take().unwrap());
    assert!(stdout.lines().any(|line| line.unwrap() == "ready"));
    println!("sandbox coordinator ready");
    let _ = io::stdin().read(&mut [0]).unwrap();
}

#[cfg(windows)]
#[test]
fn next_launch_recovers_crashed_staging_without_editing_source() {
    use std::{io::BufRead, process::Stdio};
    let fixture = Fixture::new(false);
    let input = &fixture.policy.read[0];
    let snapshot = source_security(input);
    let stage = fixture.home.path().join("sandbox/windows-staging");
    let mut broker = proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", "crash_coordinator", "--nocapture"])
        .env("AXIOM_HOME", fixture.home.path())
        .env("AXIOM_TEST_SANDBOX_CRASH_HOME", fixture.home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = io::BufReader::new(broker.stdout.take().unwrap());
    let started = output
        .lines()
        .any(|line| line.unwrap() == "sandbox coordinator ready");
    if started {
        broker.kill().unwrap();
    }
    broker.wait().unwrap();
    assert!(started, "coordinator started a real sandboxed job");
    let abandoned = fs::read_dir(&stage)
        .ok()
        .and_then(|mut entries| entries.next());
    assert!(
        abandoned.is_some(),
        "sandbox writes staging under the explicit temporary home"
    );
    assert_eq!(
        source_security(input),
        snapshot,
        "crash leaves source security unchanged"
    );
    let (mut child, _guard) = fixture.spawn(fixture.command("wait"), "launch after crash starts");
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(
        fs::read_dir(stage).unwrap().count(),
        0,
        "recovery removes crashed and killed staging"
    );
    assert_eq!(
        source_security(input),
        snapshot,
        "recovery leaves source security unchanged"
    );
}

#[cfg(windows)]
#[test]
fn appcontainer_profile_outside_policy_is_readonly() {
    let fixture = Fixture::new(false);
    let (mut child, _guard) = fixture.spawn(
        fixture.command("profile"),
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

fn source_security(root: &Path) -> Vec<Vec<u8>> {
    [
        root.to_owned(),
        root.join("nested"),
        root.join("nested/modify"),
        root.join("nested/delete"),
    ]
    .iter()
    .map(|path| file_security(path))
    .collect()
}

#[cfg(windows)]
fn file_security(path: &Path) -> Vec<u8> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
                SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION,
        },
    };
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut descriptor, mut dacl, mut text) = (null_mut(), null_mut(), null_mut());
    assert_eq!(
        unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            )
        },
        0,
        "read source DACL"
    );
    assert_ne!(
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                null_mut(),
            )
        },
        0,
        "serialize source SDDL"
    );
    let mut len = 0;
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    let mut bytes: Vec<_> = unsafe { std::slice::from_raw_parts(text, len) }
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    assert!(!dacl.is_null(), "source fixture has a DACL");
    bytes.extend_from_slice(unsafe {
        std::slice::from_raw_parts(dacl.cast::<u8>(), usize::from((*dacl).AclSize))
    });
    unsafe {
        LocalFree(descriptor);
        LocalFree(text.cast());
    }
    bytes
}

#[cfg(target_os = "linux")]
fn file_security(path: &Path) -> Vec<u8> {
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, fs::MetadataExt},
    };
    let mut bytes = fs::metadata(path).unwrap().mode().to_le_bytes().to_vec();
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let count = unsafe { libc::listxattr(path.as_ptr(), std::ptr::null_mut(), 0) };
    assert!(count >= 0, "read source xattr names");
    let mut names = vec![0; count as usize];
    assert_eq!(
        unsafe { libc::listxattr(path.as_ptr(), names.as_mut_ptr().cast(), names.len()) },
        count
    );
    let mut names: Vec<_> = names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_unstable();
    for name in names {
        bytes.extend(name);
        bytes.push(0);
        let name = CString::new(name).unwrap();
        let count =
            unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        assert!(count >= 0, "read source xattr value");
        let mut value = vec![0; count as usize];
        assert_eq!(
            unsafe {
                libc::getxattr(
                    path.as_ptr(),
                    name.as_ptr(),
                    value.as_mut_ptr().cast(),
                    value.len(),
                )
            },
            count
        );
        bytes.extend(value);
    }
    bytes
}
