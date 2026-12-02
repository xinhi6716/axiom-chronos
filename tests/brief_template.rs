use axiom::orch::{self, brief_gate::check_brief};
use std::fs;

fn store() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("modules.md"),
        "\
## component
PURPOSE test a component
PATHS src/component.rs tests/smoke.rs
DEPENDS none
CONTRACT fn run()
ACCEPT tests/smoke.rs `cargo test --test smoke`
SERVES A01
",
    )
    .unwrap();
    fs::create_dir(dir.path().join("astra")).unwrap();
    fs::write(
        dir.path().join("astra/plan.json"),
        r#"{"restated_goal":"Test the component"}"#,
    )
    .unwrap();
    dir
}

#[test]
fn bridge_template_example_passes_the_brief_gate() {
    let dir = store();
    let out = orch::run(
        dir.path(),
        &["brief".into(), "--template".into()],
        true,
        false,
    );
    assert_eq!(
        out.exit_code, 0,
        "brief template must be available: {}",
        out.stderr
    );
    let json: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    let example = json["template"]
        .as_str()
        .unwrap()
        .split("~~~text\n")
        .nth(1)
        .unwrap()
        .split("\n~~~")
        .next()
        .unwrap();
    check_brief(dir.path(), "component", example).unwrap();
}

fn brief(file: &str, verify: &str, row: &str) -> String {
    format!("RESTATED_GOAL Test the component\nGOAL implement component\n\
SCOPE src/component.rs tests/smoke.rs\nVERIFY {verify}\nSERVES A01\n\
CONTRACT\nfn run()\nTEST_MATRIX\n\
r1 | behaviour | {file}::reports_status | reports status | {row}\n\
CONTEXT\n  PATHS src/component.rs tests/smoke.rs\n  FILE_MAP src/component.rs tests/smoke.rs\n  GRAPH_PACKET run\n")
}

#[test]
fn cargo_lib_filter_must_cover_the_matrix_case_in_its_source_module() {
    let dir = store();
    let check = |command: &str| {
        check_brief(
            dir.path(),
            "component",
            &brief("src/component.rs", command, command),
        )
    };
    for command in [
        "cargo test --locked --features app --lib component",
        "cargo test --lib component::tests::reports_status -- --exact",
    ] {
        assert!(
            check(command).is_ok(),
            "library VERIFY must select the row: {command}"
        );
    }
    for command in [
        "cargo test --lib",
        "cargo test --lib other::tests::reports_status",
        "cargo test --lib --features component",
        "cargo test --lib --no-run component",
        "cargo test --lib component -- --exact",
        "cargo test --lib component -- --skip reports_status",
        "cargo test --lib component -- --list",
    ] {
        assert!(
            check(command).is_err(),
            "library VERIFY does not run the row: {command}"
        );
    }
}

#[test]
fn the_same_verify_step_must_match_the_matrix_file_and_command() {
    let dir = store();
    let cargo = "cargo test --test smoke";
    let other = "cargo test --test other";
    let check = |verify: &str, row: &str| {
        check_brief(
            dir.path(),
            "component",
            &brief("tests/smoke.rs", verify, row),
        )
    };
    assert!(
        check(&format!("{other} && {cargo}"), other).is_err(),
        "a different VERIFY step cannot establish the matrix file match"
    );
    assert!(check(cargo, cargo).is_ok());
}
