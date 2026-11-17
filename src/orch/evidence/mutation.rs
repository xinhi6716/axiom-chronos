use crate::{base::{Failure, Res}, orch::MatrixRow};
use serde_json::Value;
use std::path::Path;

pub fn probe(_store: &Path, _unit: &str, _repo: &Path, _before: &str, _after: &str, _rows: &[MatrixRow]) -> Res<Vec<Value>> {
    Err(Failure::new("not_implemented", "mutation probe"))
}
