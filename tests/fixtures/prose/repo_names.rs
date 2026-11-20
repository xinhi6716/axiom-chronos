use std::{fs, process::Command};

#[test]
fn missing_ripgrep_names_the_symbol_check_prerequisite() {
    let project = tempfile::tempdir().unwrap();
    let input = project.path().join("note.md");
    fs::write(&input, "The file exports `check_input`.").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args(["lint", "--prose"])
        .arg(input)
        .current_dir(project.path())
        .env("AXIOM_HOME", project.path().join("home"))
        .env("PATH", project.path())
        .output()
        .unwrap();
    let message = super::diagnostic(&output);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert!(
        message.contains("code-name-search") && message.contains("ripgrep (rg) on PATH"),
        "unavailable repo symbol search must name its ripgrep (rg) on PATH prerequisite: {message}"
    );
}
