use axiom::orch::{anchor_text, brief_gate, parse, Anchor};
use axiom::seams::contracts::RowKind;
use std::fs;

const MAP: &str = "## component
PURPOSE a component
PATHS src/ tests/
DEPENDS none
CONTRACT `fn run()`
ACCEPT tests/smoke.rs `cargo test --test smoke`
SERVES A01
";

const BASIC: &str = "GOAL implement component
SCOPE tests/smoke.rs
VERIFY cargo test --test smoke
";

#[test]
fn unit_add_without_contract_refused() {
    let store = tempfile::tempdir().unwrap();
    fs::write(store.path().join("modules.md"), MAP).unwrap();
    let failure = axiom::orch::hooks::on_unit_add(store.path(), "component", BASIC).err();
    assert!(
        failure.is_some_and(|f| f.kind == "brief_incomplete" && f.message.contains("CONTRACT")),
        "mapped units without CONTRACT must be refused at registration"
    );
}

#[test]
fn nine_kb_contract_kept_by_reference() {
    let store = tempfile::tempdir().unwrap();
    let map = format!(
        "{}AMENDMENT First\n  keep first\nAMENDMENT Second\n  {}\nAMENDMENT Third\n  keep third\n",
        MAP,
        "α".repeat(4608)
    );
    fs::write(store.path().join("modules.md"), &map).unwrap();
    let anchor = anchor_text(
        store.path(),
        &Anchor {
            rules: false,
            wish: None,
            wish_file: None,
            module: Some("component"),
        },
    );
    assert!(
        anchor.contains("CONTRACT_BUDGET"),
        "oversized CONTRACT needs a reference marker"
    );
    assert!(
        anchor.contains(&axiom::seams::sha256_hex(map.as_bytes())),
        "reference must digest the file bytes"
    );
    for heading in ["AMENDMENT First", "AMENDMENT Second", "AMENDMENT Third"] {
        assert!(
            anchor.contains(heading),
            "missing amendment heading: {heading}"
        );
    }
    assert!(
        !anchor.contains("αα"),
        "a reference replaces rather than truncates a section"
    );
}

#[test]
fn test_matrix_preserves_scaffold_row_kinds() {
    let text = format!("{BASIC}CONTRACT `fn run()`\nTEST_MATRIX\n  legacy | behaviour | tests/smoke.rs::smoke | expected | cargo test --test smoke\n{}",
        RowKind::ALL.iter().map(|kind| {
            format!("  {} | {} | tests/smoke.rs::smoke | expected | cargo test --test smoke\n", kind.as_str(), kind.as_str())
        }).collect::<String>());
    let parsed = parse::parse_brief(&text);
    assert!(
        parsed.is_ok(),
        "brief parser must accept all six scaffold row kinds: {parsed:?}"
    );
    let rows = brief_gate::matrix_rows(&parsed.unwrap());
    assert_eq!(rows[0].class, "behaviour");
    assert_eq!(rows[0].kind, RowKind::New);
    assert_eq!(
        rows.iter().skip(1).map(|row| row.kind).collect::<Vec<_>>(),
        RowKind::ALL
    );
}

#[test]
fn accept_and_full_test_require_portable_commands() {
    for windows in [false, true] {
        for cmd in [
            "CARGO_HOME=x cargo test --test smoke",
            "cargo test | tee log",
            "cd tests && cargo test",
            "cargo test $NAME",
            "cargo test %NAME%",
            "export NAME=x",
            "set NAME=x",
            "cargo test > log",
            "cargo test; echo ok",
            "cargo test &",
        ] {
            let map = MAP.replace("cargo test --test smoke", cmd) + &format!("FULL TEST `{cmd}`\n");
            for module in [Some("component"), None] {
                assert!(
                    parse::lint_map_for_os(&map, None, None, windows)
                        .iter()
                        .any(|problem| problem.kind == "accept_shell"
                            && problem.module.as_deref() == module),
                    "nonportable command must be refused on either platform: {cmd}, {module:?}"
                );
            }
        }
        let cmd =
            "cargo test --test smoke && python -m unittest discover -s tools/ab -p \"test_*.py\"";
        let map = MAP.replace("cargo test --test smoke", cmd) + &format!("FULL TEST `{cmd}`\n");
        assert!(
            !parse::lint_map_for_os(&map, None, None, windows)
                .iter()
                .any(|problem| problem.kind == "accept_shell"),
            "portable command chain must pass"
        );
    }
}
