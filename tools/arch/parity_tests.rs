use crate::{common, copy_tree, git_init_and_commit, read};
use serde_json::Value;
use std::collections::BTreeSet;

fn ignored_rows(data: &Value) -> BTreeSet<(&str, &str, &str)> {
    let entries = data.as_array().expect("ignored array");
    let rows: BTreeSet<_> = entries
        .iter()
        .map(|row| {
            (
                row["file"].as_str().expect("ignored file"),
                row["test"].as_str().expect("ignored test"),
                row["reason"].as_str().expect("ignored reason"),
            )
        })
        .collect();
    assert_eq!(
        rows.len(),
        entries.len(),
        "Q4 ignored entries must be unique"
    );
    rows
}

pub fn assert_ignored_parity(rust: &Value, recorded: &Value) {
    let rust = ignored_rows(rust);
    let recorded = ignored_rows(recorded);
    let macro_templates = BTreeSet::from([
        (
            "tests/desktop-smoke/tests/fault_matrix.rs",
            "fault_matrix",
            "",
        ),
        (
            "tests/desktop-smoke/tests/layout_matrix.rs",
            "no_targets",
            "",
        ),
        ("tests/desktop_architecture.rs", "violations", ""),
    ]);
    let tex_unavailable = "no TeX engine: set AXIOM_TECTONIC_CMD or put tectonic on PATH";
    let mut conditional = BTreeSet::from([
        (
            "tests/paper_render.rs",
            "real_vector_figure_and_manuscript",
            tex_unavailable,
        ),
        (
            "tests/paper_templates.rs",
            "find_not_installed",
            "engine on PATH: not_installed path untestable",
        ),
    ]);
    for test in [
        "compile_blocks_missing_file",
        "compile_blocks_syntax_error",
        "compile_blocks_undefined_ref",
        "compile_blocks_unresolved_citation",
        "compile_detects_diagnostics_in_final_log",
        "compile_verified_classes_offline",
    ] {
        conditional.insert(("tests/paper_templates.rs", test, tex_unavailable));
    }
    assert_eq!(
        rust.difference(&recorded).copied().collect::<BTreeSet<_>>(),
        conditional,
        "Q4 ignored parity: Rust-only rows must be the eight conditional TeX ignores"
    );
    assert_eq!(
        recorded.difference(&rust).copied().collect::<BTreeSet<_>>(),
        macro_templates,
        "Q4 ignored parity: Python-only rows must be the three unexpanded macro templates"
    );
    assert_eq!(
        rust.intersection(&recorded).count(),
        31,
        "Q4 ignored parity: all 31 ordinary ignored rows must match, including their reasons"
    );
}

pub fn assert_background_parity(rust: &Value, recorded: &Value) {
    let mut expected = recorded
        .as_array()
        .expect("recorded private service background")
        .clone();
    let macro_use = Value::from("src/desktop/live/accept.rs:547");
    let position = expected.iter().position(|row| *row == macro_use).expect(
        "Q4 private ServiceBackground parity: snapshot must record the reference inside assert_eq!",
    );
    expected.remove(position);
    assert_eq!(
        rust,
        &Value::Array(expected),
        "Q4 private ServiceBackground parity: every non-macro reference must match"
    );
}

fn assert_metrics_fixture(fixture: &str, key: &str) {
    let repo = common::repo_root();
    let source = repo.join("tools/arch/fixtures").join(fixture);
    let expected: Value = serde_json::from_str(&read(&source.join("expected.json"), fixture))
        .expect("fixture oracle is valid JSON");
    let temp = common::temp();
    copy_tree(&source, temp.path());
    git_init_and_commit(temp.path(), fixture);
    let measured = axiom::slop::edges(temp.path()).expect("measure committed fixture");
    assert_eq!(
        measured[key], expected[key],
        "Q4 negative control: Rust measurement must detect {key} in {fixture}"
    );
}

#[test]
fn rust_metrics_detect_ignored_tests() {
    assert_metrics_fixture("ignored", "ignored");
}

#[test]
fn rust_metrics_detect_group_skips() {
    assert_metrics_fixture("group_skip", "group_skips");
}

#[test]
fn rust_metrics_detect_private_background() {
    assert_metrics_fixture("private_bg", "private_service_background");
}

#[test]
fn evidence_records_potato_forensic_baseline() {
    let doc = read(
        &common::repo_root().join("docs/architecture/a20-evidence.md"),
        "PO-108 forensic baseline",
    );
    assert!(
        doc.lines()
            .any(|line| line.contains("C27") && line.contains("177,706")),
        "PO-108: C27 must state the measured 177,706 Rust lines"
    );
    assert!(
        doc.lines()
            .any(|line| line.contains("C29") && line.contains("未驗證")),
        "PO-108: C29 must mark token totals unverified"
    );
}
