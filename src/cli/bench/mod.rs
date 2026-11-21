use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct MeasureOptions {
    pub axiom: Vec<String>,
    pub out: PathBuf,
    pub repeats: usize,
    pub workers: usize,
    pub method: Value,
    pub scorer_path: Option<PathBuf>,
    pub tariff_path: Option<PathBuf>,
    pub claim: Option<Value>,
    pub repo_root: Option<PathBuf>,
}

pub fn command(_args: &[String]) -> i32 {
    eprintln!("axiom: bench: not implemented");
    2
}

pub fn summarize(_samples: &[f64], _unit: &str) -> Result<Value, String> {
    Err("not_implemented".into())
}

pub fn measured_fractions(_runs: &[Value]) -> (Option<f64>, Option<f64>) {
    (None, None)
}

pub fn host_record() -> Value {
    json!({"error": "not_implemented"})
}

pub fn host_record_with<F>(_is_windows: bool, _cores: Option<usize>, _sample: F) -> Value
where
    F: FnMut() -> Result<(u64, u64, u64, u64, u64, u64, f64), String>,
{
    json!({"error": "not_implemented"})
}

pub fn validate(_data: &Value) -> Vec<String> {
    vec!["not_implemented".into()]
}

pub fn compare(_base: &Value, _change: &Value, _limits: &Value, _require_faster: bool) -> Value {
    json!({"verdict": "not_implemented", "passed": false, "reasons": ["not_implemented"]})
}

pub fn combine(_parts: &[Value], _order: &[String]) -> Result<Value, String> {
    Err("not_implemented".into())
}

pub fn run_gate_with<F>(
    _base: &[String],
    _change: &[String],
    _base_tree: &Path,
    _out: &Path,
    _repeats: usize,
    _method: &Value,
    _measure_fn: F,
) -> Result<Value, String>
where
    F: FnMut(&[String], &Path, usize, &Value, &Value) -> Result<Value, String>,
{
    Err("not_implemented".into())
}

pub fn performance_unit(_unit: &Value, _root: &Path, _base_tree: Option<&Path>) -> Value {
    json!({"verdict": "not_implemented", "passed": false, "reasons": ["not_implemented"]})
}

pub fn measure(_opts: &MeasureOptions) -> Result<Value, String> {
    Err("not_implemented".into())
}

pub fn validate_cargo_build_command(_build_command: &[String]) -> Result<(), String> {
    Ok(())
}

pub fn parallel_builds(
    _build_command: &[String],
    _out: &Path,
    _workers: usize,
    _wrapper_exe: &Path,
    _repo_root: Option<&Path>,
) -> Result<Value, String> {
    Err("not_implemented".into())
}
