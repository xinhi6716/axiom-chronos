use crate::{common, copy_tree, git_init_and_commit, read};
use serde_json::Value;

#[test]
fn rust_metrics_detect_ignored_tests_and_private_background() {
    let repo = common::repo_root();
    for (fixture, key) in [
        ("ignored", "ignored"),
        ("private_bg", "private_service_background"),
    ] {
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
}

#[test]
fn evidence_records_potato_forensic_baseline() {
    let doc = read(
        &common::repo_root().join("docs/architecture/a20-evidence.md"),
        "PO-108 forensic baseline",
    );
    assert!(
        doc.lines().any(|line| line.contains("C27") && line.contains("177,706")),
        "PO-108: C27 must state the measured 177,706 Rust lines"
    );
    assert!(
        doc.lines().any(|line| line.contains("C29") && line.contains("未驗證")),
        "PO-108: C29 must mark token totals unverified"
    );
}
