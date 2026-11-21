use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub rule: String,
    pub modules: Vec<String>,
    pub files: Vec<String>,
    pub why: String,
    pub fix: String,
}

pub fn validate_bypass_classes(_baseline: &Value) -> Result<(), String> {
    Err("not_implemented: bypass class validation".into())
}

pub fn check_bypasses(
    _repo: &std::path::Path,
    _metrics: &Value,
    _baseline: &Value,
    _final_check: bool,
) -> Result<Vec<Diagnostic>, String> {
    Err("not_implemented: bypass class check".into())
}
