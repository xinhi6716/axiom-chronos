use super::*;

#[test]
fn claude_collects_fulltest_by_job_id() {
    use std::{io::{BufRead, BufReader}, process::{Command, Stdio}, sync::mpsc, time::Duration};

    let root = common::temp();
    let repo = root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
    fs::write(repo.join("check.py"), r#"
import pathlib, time
for _ in range(500):
    if pathlib.Path('.git/release').exists():
        print('job result')
        break
    time.sleep(.02)
else:
    raise SystemExit('fixture gate was not released')
"#).unwrap();

    let mut child = common::set_home(&mut Command::new(env!("CARGO_BIN_EXE_axiom")), root.path())
        .arg("bridge").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            tx.send(serde_json::from_str::<Value>(&line).unwrap()).unwrap();
        }
    });
    let mut send = |id, method, params| {
        writeln!(stdin, "{}", json!({"id":id,"method":method,"params":params})).unwrap();
    };
    let receive = |id| {
        let reply = rx.recv_timeout(Duration::from_secs(8)).expect("bridge did not answer");
        assert_eq!(reply["id"], id, "{reply}");
        reply["result"].clone()
    };
    send(1, "initialize", json!({"clientInfo":{"name":"claude-code","version":"2.1.329"}}));
    receive(1);
    send(2, "tools/call", json!({"name":"orch","arguments":{"project":"demo","args":["--json","fulltest","--repo",repo,"--command","python check.py"]}}));
    let queued = receive(2);
    assert_eq!(queued["isError"], false, "{queued}");
    assert_eq!(queued["structuredContent"]["status"], "running", "{queued}");
    let job = queued["structuredContent"]["job_id"].as_str().unwrap();

    send(3, "tools/call", json!({"name":"bridge_status","arguments":{"job_id":job}}));
    send(4, "ping", json!({}));
    receive(4);
    fs::write(repo.join(".git/release"), "").unwrap();
    let result = receive(3);
    check(&result, "completed");
    assert!(result["structuredContent"]["stdout"].as_str().unwrap().contains("job result"), "{result}");

    send(5, "tools/call", json!({"name":"bridge_status","arguments":{"job_id":job}}));
    assert_eq!(receive(5), result);
    drop(stdin);
    assert!(child.wait().unwrap().success());
    reader.join().unwrap();
}

#[test]
fn f0_fulltest_keeps_the_bridge_alive_and_reclaims_a_dead_holder() {
    use std::{sync::mpsc, time::Duration};

    struct Client(Vec<u8>, mpsc::Sender<Value>);
    impl Write for Client {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            for byte in bytes {
                if *byte == b'\n' {
                    self.1.send(serde_json::from_slice(&self.0).unwrap()).ok();
                    self.0.clear();
                } else {
                    self.0.push(*byte);
                }
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }

    let root = common::temp();
    let repo = root.path().join("repo");
    let store = root.path().join("orchestrate/demo");
    for dir in ["tools", "engine/registry", "tests/desktop-smoke/src", "src"] {
        fs::create_dir_all(repo.join(dir)).unwrap();
    }
    let git = axiom::base::proc::cmd("git").args(["init", "-q"]).current_dir(&repo).status().unwrap();
    assert!(git.success());
    fs::write(repo.join("tools/render_readme_workflow.py"), "import time\ntime.sleep(12)\n").unwrap();
    fs::write(repo.join(".gitignore"), "__pycache__/\n").unwrap();
    for name in ["test_readme_workflow_assets.py", "test_package_release.py"] {
        fs::write(repo.join("tests").join(name),
            "import unittest\nclass Fixture(unittest.TestCase):\n    def test_suite(self):\n        self.assertTrue(True)\n").unwrap();
    }
    fs::write(repo.join("engine/registry/gates.json"),
        r#"{"version":1,"ci_suites":["cargo build --locked --offline"]}"#).unwrap();
    let manifest = "[package]\nname='fulltest-fixture'\nversion='0.1.0'\nedition='2021'\n[features]\napp=[]\n";
    for dir in [repo.clone(), repo.join("tests/desktop-smoke")] {
        fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        fs::write(dir.join("Cargo.lock"), "version = 4\n\n[[package]]\nname = \"fulltest-fixture\"\nversion = \"0.1.0\"\n").unwrap();
        fs::write(dir.join("src/lib.rs"), "#[test] fn desktop() {}\n").unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    }
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("modules.md"), "FULL TEST `cargo build --locked --offline`\n").unwrap();
    let cfg = config(root.path());
    let bridge = Bridge::new(config(root.path()));
    for holder in [std::process::id().to_string(), "unknown".into()] {
        fs::write(store.join("full.lock"), &holder).unwrap();
        let reply = call(&bridge, "orch", &json!({"project":"demo","args":["fulltest","--repo",repo]}));
        assert!(reply["structuredContent"]["error"]["message"].as_str().unwrap().contains("holder is active or unknown"));
        assert_eq!(fs::read_to_string(store.join("full.lock")).unwrap(), holder);
    }
    let mut child = axiom::base::proc::cmd("git").arg("--version").stdout(std::process::Stdio::null()).spawn().unwrap();
    let pid = child.id();
    assert!(child.wait().unwrap().success());
    fs::write(store.join("full.lock"), format!("{pid}\n")).unwrap();

    let input = json!({"id":1,"method":"tools/call","params":{"name":"orch",
        "_meta":{"progressToken":"full"},"arguments":{"project":"demo","args":["fulltest","--repo",repo]}}});
    let (tx, rx) = mpsc::channel();
    let server = std::thread::spawn(move || serve(cfg, Cursor::new(input.to_string()), Client(Vec::new(), tx)));
    let mut progress = 0;
    let reply = loop {
        let message = rx.recv_timeout(Duration::from_secs(8)).expect("FULL TEST exceeded the client's idle timeout");
        if message["id"] == 1 { break message; }
        assert_eq!(message["method"], "notifications/progress");
        assert_eq!(message["params"]["progressToken"], "full");
        assert!(message["params"]["progress"].as_u64().unwrap() > progress);
        progress = message["params"]["progress"].as_u64().unwrap();
    };
    assert!(progress >= 2, "the quiet suite needs periodic progress");
    assert_eq!(reply["result"]["structuredContent"]["status"], "completed", "{reply}");
    assert_eq!(server.join().unwrap(), 0);
    let row: Value = serde_json::from_str(&fs::read_to_string(store.join("evidence/full.jsonl")).unwrap()).unwrap();
    assert_eq!(row["status"], "pass", "{row}");
    assert_eq!(row["exit"], 0);
    assert!(!store.join("full.lock").exists());
}
