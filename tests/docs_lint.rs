use axiom::prose::{lint, Profile};
use std::{fs, path::Path};

#[test]
fn release_draft_prose_passes_the_docs_profile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in [
        "README.md",
        "README.zh-TW.md",
        "docs/README.md",
        "docs/releases/3.0.0.md",
    ] {
        let document = fs::read_to_string(root.join(path)).unwrap();
        let hits = lint(&document, Profile::Docs);
        if let Some(hit) = hits.first() {
            panic!("{path}:{}: {}: {}", hit.line, hit.rule, hit.excerpt);
        }
    }
}

#[test]
fn responsive_picture_attributes_do_not_hide_prose_findings() {
    let document = r#"<!-- mode: reference -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/diagram-dark.svg">
  <img src="assets/diagram.svg" alt="Workflow diagram">
</picture>

The task was done by the reviewer.
"#;
    let hits = lint(document, Profile::Docs);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule, "29");
    assert_eq!(hits[0].line, 8);
}
