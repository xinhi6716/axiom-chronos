use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path, process::Command};

#[test]
fn contributions_cover_the_shared_pstack_rows_and_potato() {
    let project = tempfile::tempdir().unwrap();
    let fragment = include_str!("../../../engine/pstack-map/pstack-drift-guard.toml");
    fs::write(
        project.path().join("Cargo.toml"),
        format!("[workspace]\n[workspace.metadata]\n{fragment}"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .current_dir(project.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = manifest["metadata"]["contributions"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let owners: BTreeMap<_, _> = rows
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row["owner"].as_str().unwrap()))
        .collect();
    let expected = BTreeMap::from([
        ("PM-41", "playbook-router"),
        ("PO-84", "prose-lint"),
        ("SK-13", "pstack-gates"),
        ("SK-27", "watch"),
        ("SK-57", "pstack-gates"),
    ]);
    assert_eq!(
        owners, expected,
        "prose-lint must map its four shared Pstack rows and PO-84"
    );
    assert_eq!(rows.len(), owners.len(), "duplicate contribution IDs");
    for row in rows {
        let id = row["id"].as_str().unwrap();
        assert_eq!(row["module"], "prose-lint", "{id} contributor");
        for field in ["code", "tests"] {
            let links = row[field].as_array().unwrap();
            assert!(!links.is_empty(), "{id} requires {field}");
            for link in links {
                let name = if field == "tests" { &link["fn"] } else { link };
                let (file, symbol) = name.as_str().unwrap().split_once("::").unwrap();
                let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
                let source =
                    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{id} {file}: {e}"));
                assert!(
                    source.contains(&format!("fn {symbol}(")),
                    "{id}: unresolved {file}::{symbol}"
                );
            }
        }
    }
}
