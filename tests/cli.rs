#[path = "cli/command_cases.rs"]
mod command_cases;
mod common;
#[path = "cli/doctor_cases.rs"]
mod doctor_cases;

#[test]
fn data_home_falls_back_to_axiom_home() {
    const PROBE: &str = "AXIOM_TEST_DATA_HOME_PROBE";
    if let Some(home) = std::env::var_os(PROBE) {
        assert_eq!(axiom::base::data_home().ok(), Some(home.into()), "data home must resolve from AXIOM_HOME alone");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "data_home_falls_back_to_axiom_home"])
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA")
        .env(PROBE, home.path())
        .env("AXIOM_HOME", home.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "data home must resolve from AXIOM_HOME alone: {}", String::from_utf8_lossy(&out.stdout));
}
