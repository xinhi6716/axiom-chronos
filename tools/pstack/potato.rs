use super::map::{parse_manual_runners, parse_map};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, fs, io::ErrorKind, path::Path};

#[path = "test_ref.rs"]
mod test_ref;
use test_ref::rust_test;

type Row = Map<String, Value>;
const INDEX_PARTS: [&str; 2] = [
    "engine/pstack-map/potato.toml",
    "engine/pstack-map/potato/continued.toml",
];
const IGNORE_REGISTRY: &str = "engine/arch/ignored.toml";
pub(super) const ROW_COUNT: u16 = 146;

pub(super) fn read_rows(repo: &Path) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for path in INDEX_PARTS {
        let source = fs::read_to_string(repo.join(path)).map_err(|error| format!("{path}: {error}"))?;
        let index = parse_map(&source).map_err(|error| format!("{path}: {error}"))?;
        if !index.metadata.is_empty()
            || !index.units.is_empty()
            || !index.external.is_empty()
            || !index.ports.is_empty()
        {
            return Err(format!("{path}: Potato map contains only row entries"));
        }
        rows.extend(index.entries);
    }
    Ok(rows)
}

fn text<'a>(row: &'a Row, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

fn has_text(row: &Row, key: &str) -> bool {
    !text(row, key).trim().is_empty()
}

fn adoption(row: &Row) -> bool {
    matches!(text(row, "disposition"), "adopt" | "adapt")
}

pub(super) fn check_adopted(repo: &Path, rows: &[Row]) -> Vec<String> {
    let path = repo.join(IGNORE_REGISTRY);
    let registry = match fs::read_to_string(&path) {
        Ok(source) => parse_manual_runners(&source),
        Err(error)
            if error.kind() == ErrorKind::NotFound
                && fs::symlink_metadata(&path)
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound) =>
        {
            Ok(BTreeSet::new())
        }
        Err(error) => Err(error.to_string()),
    };
    let registry = match registry {
        Ok(registry) => registry,
        Err(error) => return vec![format!("{IGNORE_REGISTRY}: {error}")],
    };

    let is_runnable = |reference: &str| match rust_test(repo, reference) {
        Some((_, false)) => true,
        Some((_, true)) => registry.contains(reference),
        None => false,
    };

    rows.iter()
        .filter(|row| adoption(row) && text(row, "state") != "planned")
        .filter(|row| {
            !row.get("tests")
                .and_then(Value::as_array)
                .is_some_and(|tests| tests.iter().filter_map(Value::as_str).any(&is_runnable))
        })
        .map(|row| {
            let id = text(row, "id");
            let owner = text(row, "owner");
            format!("{id} ({owner}): needs an existing Rust test or registered manual runner")
        })
        .collect()
}

pub(super) fn check_rows(rows: &[Row], row_count: u16) -> Vec<String> {
    let expected: BTreeSet<_> = (1..=row_count).map(|i| format!("PO-{i:02}")).collect();
    let mut seen = BTreeSet::new();
    let mut findings = Vec::new();
    for row in rows {
        let id = text(row, "id");
        if !expected.contains(id) {
            findings.push(format!("unknown Potato row {id:?}"));
        }
        if !seen.insert(id.to_owned()) {
            findings.push(format!("duplicate Potato row {id}"));
        }
        if !has_text(row, "owner") {
            findings.push(format!("{id}: missing owner"));
        }
        match text(row, "disposition") {
            "adopt" | "adapt" if text(row, "state") == "planned" => {
                if row.contains_key("mechanism") || row.contains_key("tests") {
                    findings.push(format!("{id}: planned row claims implementation evidence"));
                }
            }
            "adopt" | "adapt" if !has_text(row, "mechanism") => {
                findings.push(format!("{id}: missing mechanism"));
            }
            "adopt" | "adapt" => (),
            "differ" | "reference" if has_text(row, "reason") => (),
            "differ" | "reference" => findings.push(format!("{id}: missing reason")),
            value => findings.push(format!("{id}: invalid disposition {value:?}")),
        }
        if row.contains_key("state") && (!adoption(row) || text(row, "state") != "planned") {
            findings.push(format!("{id}: invalid state"));
        }
        for key in row.keys() {
            if !["id", "disposition", "owner", "tests", "reason", "mechanism", "state", "release", "ruling"]
                .contains(&key.as_str())
            {
                findings.push(format!("{id}: unknown field {key}"));
            }
        }
    }

    findings.extend(
        expected
            .difference(&seen)
            .map(|id| format!("missing Potato row {id}")),
    );
    findings
}
