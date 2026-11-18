#![allow(dead_code)]
use std::path::PathBuf;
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
    vec![
        python(),
        "-I".into(),
        repo_root()
            .join("tests/fakes")
            .join(format!("{name}.py"))
            .to_string_lossy()
            .into_owned(),
    ]
}
pub fn fake_codex(flags: &[&str]) -> Vec<String> {
    let mut command = fake("fake_codex");
    command.extend(flags.iter().map(|flag| flag.to_string()));
    command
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

pub fn in_isolated_member_home() -> bool {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("AXIOM_MEMBER_TEST_CHILD").as_deref() == Ok(name) { return true; }
    let home = temp();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_MEMBER_TEST_CHILD", name)
        .env("AXIOM_HOME", home.path()).env("AXIOM_DATA_HOME", home.path())
        .output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && stdout.contains("1 passed"), "{name}: {stdout}{}", String::from_utf8_lossy(&output.stderr));
    false
}
