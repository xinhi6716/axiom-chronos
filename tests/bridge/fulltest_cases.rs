use super::*;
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
