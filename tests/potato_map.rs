#[path = "../tools/pstack/map.rs"]
mod map;
#[path = "../tools/pstack/potato.rs"]
mod potato;

use serde_json::{Map, Value};
use std::{fs, path::Path};

const IGNORE_REGISTRY: &str = "engine/arch/ignored.toml";
const PO113_TEST: &str = "release_every_unit_has_mechanism_or_deviation";

fn rows(text: &str) -> Vec<Map<String, Value>> {
    let index = map::parse_map(text).expect("parse Potato machine index");
    assert!(
        index.metadata.is_empty()
            && index.units.is_empty()
            && index.external.is_empty()
            && index.ports.is_empty(),
        "Potato map contains only row entries"
    );
    index.entries
}

fn clean(findings: &[String], premise: &str) {
    assert!(findings.is_empty(), "{premise}:\n{}", findings.join("\n"));
}

fn finding(findings: &[String], text: &str) {
    assert!(
        findings.iter().any(|finding| finding.contains(text)),
        "expected {text:?}:\n{}",
        findings.join("\n")
    );
}

#[test]
fn adopted_rows_name_existing_tests() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    clean(
        &potato::check_adopted(repo, &release_rows(repo)),
        "adopt and adapt rows require an executable Rust test",
    );
}

#[test]
fn differ_and_reference_rows_have_reason() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    clean(
        &potato::check_rows(&release_rows(repo), potato::ROW_COUNT),
        "Potato rows must be complete and differences must have reasons",
    );
}

fn release_rows(repo: &Path) -> Vec<Map<String, Value>> {
    potato::read_rows(repo).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn fixture_potato_index_requires_a_valid_continuation() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path();
    let main = repo.join("engine/pstack-map/potato.toml");
    let tail = repo.join("engine/pstack-map/potato/continued.toml");
    fs::create_dir_all(tail.parent().unwrap()).unwrap();
    fs::write(main, "[[entry]]\nid = \"PO-01\"\n").unwrap();

    let missing = potato::read_rows(repo).expect_err("a missing Potato continuation must fail closed");
    assert!(missing.contains("potato/continued.toml"), "{missing}");
    fs::write(&tail, "[[entry]]\nid = ").unwrap();
    let malformed = potato::read_rows(repo).expect_err("a malformed Potato continuation must fail closed");
    assert!(malformed.contains("potato/continued.toml"), "{malformed}");

    fs::write(tail, "[[entry]]\nid = \"PO-02\"\n").unwrap();
    let rows = release_rows(repo);
    assert_eq!(rows.iter().map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(), ["PO-01", "PO-02"]);
}

#[test]
fn fixture_potato_adopted_rows_require_runnable_tests() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path();
    let fixture = rows(
        r#"
[[entry]]
id = "PO-01"
disposition = "adopt"
owner = "demo"
tests = ["src/demo.rs::checks::works", "tests/unknown.rs::missing"]

[[entry]]
id = "PO-113"
disposition = "adopt"
owner = "pstack-drift-guard"
mechanism = "F6 checks Pstack and Potato coverage"
tests = ["tests/pstack_drift.rs::release_every_unit_has_mechanism_or_deviation"]

[[entry]]
id = "PO-03"
disposition = "adopt"
owner = "upcoming"
state = "planned"
"#,
    );
    let write_case = |path: &str, source: &str| {
        let path = repo.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    };
    write_case("src/demo.rs", "mod checks { #[test] fn works() {} }");
    let test_file = "tests/pstack_drift.rs";
    let source = format!("#[test]\nfn {PO113_TEST}() {{}}");
    write_case(test_file, &source);
    clean(
        &potato::check_adopted(repo, &fixture),
        "adopted rows with reachable Rust tests pass",
    );

    write_case(test_file, &format!("#[ignore]\n{source}"));
    finding(&potato::check_adopted(repo, &fixture), "PO-113");

    let registry = r#"
# Fixture registry
version = 1

[[group_skip]]
file = "tests/desktop_architecture.rs"
group = "deps::mini"
test = "deps::mini::violations"
reason = "Migration in progress"
owner = "desk-gates"
resolution = "remove"

[[ignore]]
file = "tests/pstack_drift.rs"
test = "release_every_unit_has_mechanism_or_deviation"
reason = "Runs in release"
owner = "release"
resolution = "manual_runner"
runner = 'release CI'
"#;
    write_case(IGNORE_REGISTRY, registry);
    clean(
        &potato::check_adopted(repo, &fixture),
        "the registered F6 test counts as a PO-113 manual runner",
    );

    write_case(
        IGNORE_REGISTRY,
        &registry.replace("version = 1", "version = 1 # release"),
    );
    finding(&potato::check_adopted(repo, &fixture), IGNORE_REGISTRY);

    for invalid in [
        registry.replace("manual_runner", "remove"),
        registry.replace("version = 1", "version = 2"),
        registry.replace("version = 1\n", ""),
        registry.replace("[[ignore]]", "[[entry]]"),
        registry.replace(PO113_TEST, &format!("{PO113_TEST}_old")),
        registry.replace(&format!("test = \"{PO113_TEST}\""), "group = \"release\""),
        registry.replace("runner = 'release CI'", "runner = '   '"),
        format!("{registry}\n[[ignore]]\nfile = \"tests/incomplete.rs\"\n"),
    ] {
        write_case(IGNORE_REGISTRY, &invalid);
        let findings = potato::check_adopted(repo, &fixture);
        assert!(
            !findings.is_empty(),
            "a malformed or stale registry cannot authorize the PO-113 runner"
        );
    }
}

#[test]
fn fixture_potato_fails_closed_on_present_invalid_ignore_registry() {
    let temp = tempfile::tempdir().unwrap();
    let registry = temp.path().join(IGNORE_REGISTRY);
    fs::create_dir_all(&registry).unwrap();
    finding(&potato::check_adopted(temp.path(), &[]), IGNORE_REGISTRY);
    fs::remove_dir(&registry).unwrap();
    fs::write(&registry, "version = 1\n[[ignore]]\n").unwrap();
    finding(&potato::check_adopted(temp.path(), &[]), IGNORE_REGISTRY);
    fs::write(&registry, [0xff]).unwrap();
    finding(&potato::check_adopted(temp.path(), &[]), IGNORE_REGISTRY);
}

#[test]
fn fixture_potato_rejects_registry_statements_on_the_same_line() {
    let temp = tempfile::tempdir().unwrap();
    let registry = temp.path().join(IGNORE_REGISTRY);
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::write(
        registry,
        r#"version = 1 [[ignore]] file = "tests/sample.rs" test = "sample" owner = "sample" reason = "sample" resolution = "remove""#,
    )
    .unwrap();
    finding(&potato::check_adopted(temp.path(), &[]), IGNORE_REGISTRY);
}

#[test]
fn fixture_potato_rows_require_coverage_and_reasons() {
    let mut fixture = rows(
        r#"
[[entry]]
id = "PO-01"
disposition = "differ"
owner = "demo"
reason = "A tracked change in integration"

[[entry]]
id = "PO-02"
disposition = "reference"
owner = "demo"
reason = "Heading introduces mapped rules"

[[entry]]
id = "PO-03"
disposition = "adopt"
owner = "upcoming"
state = "planned"

[[entry]]
id = "PO-04"
disposition = "adapt"
owner = "demo"
mechanism = "Rejects entries without evidence"
"#,
    );
    clean(
        &potato::check_rows(&fixture, 4),
        "every Potato row is accounted for",
    );

    fixture[0].insert("reason".into(), " ".into());
    fixture[1].insert("id".into(), "PO-01".into());
    fixture[1].insert("source_text".into(), "Private source text".into());
    fixture[2].insert("tests".into(), serde_json::json!(["tests/demo.rs::works"]));
    fixture[3].remove("mechanism");
    fixture[3].insert("state".into(), "done".into());
    let findings = potato::check_rows(&fixture, 4);
    for message in [
        "PO-01: missing reason",
        "duplicate Potato row PO-01",
        "missing Potato row PO-02",
        "unknown field source_text",
        "PO-03: planned row claims implementation evidence",
        "PO-04: missing mechanism",
        "PO-04: invalid state",
    ] {
        finding(&findings, message);
    }
}
