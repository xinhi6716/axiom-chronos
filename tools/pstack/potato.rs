use std::path::Path;

use serde_json::{Map, Value};

pub(super) fn check_adopted(_repo: &Path, _rows: &[Map<String, Value>]) -> Vec<String> {
    vec!["not_implemented: check_adopted".into()]
}

pub(super) fn check_rows(_rows: &[Map<String, Value>], _row_count: u16) -> Vec<String> {
    vec!["not_implemented: check_rows".into()]
}
