#![allow(dead_code)]
use std::{path::{Path, PathBuf}, process::Command};
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
pub fn python() -> String {
    if let Ok(p) = std::env::var("AXIOM_TEST_PYTHON") {
        return p;
    }
    let names = if cfg!(windows) {
        ["python", "python3"]
    } else {
        ["python3", "python"]
    };
    names
        .into_iter()
        .find(|p| {
            std::process::Command::new(p)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })
        .expect("Python not found")
        .into()
}
pub fn fake(name: &str) -> Vec<String> {
    fake_with_python(name, &python())
}

pub fn fake_with_python(name: &str, python: &str) -> Vec<String> {
    vec![
        python.to_owned(),
        "-I".into(),
        repo_root()
            .join("tests/fakes")
            .join(format!("{name}.py"))
            .to_string_lossy()
            .into_owned(),
    ]
}

pub fn compact_python(root: &Path) -> String {
    if !cfg!(windows) {
        return python();
    }
    let output = Command::new(python())
        .args(["-I", "-B"])
        .arg(repo_root().join("tests/fakes/stage_python.py"))
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "fixture Python staging: {}",
        String::from_utf8_lossy(&output.stderr));
    root.join("python.exe").to_string_lossy().into_owned()
}
pub fn fake_codex(flags: &[&str]) -> Vec<String> {
    let mut command = fake("fake_codex");
    command.extend(flags.iter().map(|flag| flag.to_string()));
    command
}

pub fn tiered_usage_script(path: &Path) {
    use serde_json::json;
    let half = json!({"inputTokens":150000,"cachedInputTokens":25000,"outputTokens":400});
    let total = json!({"inputTokens":300000,"cachedInputTokens":50000,"outputTokens":800});
    let cases = [
        ("meter-split", vec![json!({"total":half,"last":half}), json!({"total":total,"last":half})]),
        ("meter-single", vec![json!({"total":total,"last":total})]),
        ("meter-aggregate", vec![json!({"total":total})]),
    ];
    let rows = cases.iter().map(|(name, updates)| {
        json!({"match":name,"reply":{"answer":"done"},"usage_updates":updates})
    }).collect::<Vec<_>>();
    std::fs::write(path, serde_json::to_vec(&rows).unwrap()).unwrap();
}
pub fn tested_codex_flag() -> String {
    format!(
        "--fake-version=codex-cli {}",
        axiom::codex::TESTED_CODEX.last_tested
    )
}
pub fn temp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

pub fn brief_with_current_receipts(store: &Path, mut brief: String) -> String {
    for path in ["evidence/proof.jsonl", "receipts/runs.jsonl", "receipts/routing.jsonl"] {
        let bytes = match std::fs::read(store.join(path)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => panic!("read {path}: {e}"),
        };
        for (index, row) in bytes.split_inclusive(|byte| *byte == b'\n').enumerate() {
            assert!(row.ends_with(b"\n"), "unfinished receipt in {path}");
            let line = index + 1;
            let hash = axiom::seams::sha256_hex(row);
            let reference = format!("EVIDENCE {path}#L{line} {hash}");
            if !brief.lines().any(|line| line == reference) {
                brief.push_str(&format!("\n{reference}\n"));
            }
        }
    }
    brief
}

pub fn refresh_brief_receipts(store: &Path, path: &Path) {
    let brief = std::fs::read_to_string(path).unwrap();
    std::fs::write(path, brief_with_current_receipts(store, brief)).unwrap();
}

pub fn set_home<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command.env("AXIOM_HOME", home).env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
}

pub fn enable_sandbox_fixtures() {
    static ENABLE: std::sync::Once = std::sync::Once::new();
    ENABLE.call_once(|| std::env::set_var("AXIOM_TEST_FORBID_DEFAULT_HOME", "1"));
}

pub fn in_isolated_member_home() -> bool {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("AXIOM_MEMBER_TEST_CHILD").as_deref() == Ok(name) { return true; }
    let home = temp();
    axiom::council::sandbox_guard::set_opt_out(home.path(), true).unwrap();
    let mut command = axiom::base::proc::cmd(std::env::current_exe().unwrap());
    let output = set_home(&mut command, home.path())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_MEMBER_TEST_CHILD", name)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&fake("fake_claude")).unwrap())
        .env("AXIOM_AGY_CMD", serde_json::to_string(&fake("fake_member")).unwrap())
        .env("AXIOM_CODEX_CMD", serde_json::to_string(&fake("fake_codex")).unwrap())
        .output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && stdout.contains("1 passed"), "{name}: {stdout}{}", String::from_utf8_lossy(&output.stderr));
    false
}
