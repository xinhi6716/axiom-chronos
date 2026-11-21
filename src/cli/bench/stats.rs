use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const FRACTION_FIELDS: [&str; 2] = ["serial_fraction", "end_to_end_share"];
pub const TIMING_METRICS: [(&str, &str); 2] = [
    ("component_ms", "orch_accept_ms"),
    ("end_to_end_ms", "end_to_end_ms"),
];

pub fn now_unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn write_json(path: &Path, data: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    text.push('\n');
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn finite_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

pub fn exact_u64(value: Option<&Value>) -> Option<u64> {
    let v = value?;
    if let Some(u) = v.as_u64() {
        return Some(u);
    }
    if let Some(f) = v.as_f64() {
        if f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f <= (u64::MAX as f64) {
            let candidate = f as u64;
            if (candidate as f64) == f {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn is_close(a: f64, b: f64) -> bool {
    if !a.is_finite() || !b.is_finite() {
        return false;
    }
    let tol = (1e-12 * a.abs().max(b.abs())).max(1e-12);
    (a - b).abs() <= tol
}

pub fn summarize(samples: &[f64], unit: &str) -> Result<Value, String> {
    if samples.is_empty() || samples.iter().any(|x| !x.is_finite()) {
        return Err("nonempty finite samples required".into());
    }
    let mut values = samples.to_vec();
    values.sort_by(f64::total_cmp);
    let pick = |p: usize| -> f64 {
        let idx = ((p as f64 / 100.0 * values.len() as f64).ceil() as usize).saturating_sub(1);
        values[idx]
    };
    let spread = values[values.len() - 1] - values[0];
    if !spread.is_finite() {
        return Err("nonempty finite samples required".into());
    }
    Ok(json!({
        "samples": samples,
        "unit": unit,
        "p50": pick(50),
        "p95": pick(95),
        "p99": pick(99),
        "spread": spread,
    }))
}

pub fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() || values.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let mid = ordered.len() / 2;
    if ordered.len() % 2 == 1 {
        Some(ordered[mid])
    } else {
        Some((ordered[mid - 1] + ordered[mid]) / 2.0)
    }
}

pub fn measured_fractions(runs: &[Value]) -> (Option<f64>, Option<f64>) {
    if runs.is_empty() {
        return (None, None);
    }
    let mut serials = Vec::with_capacity(runs.len());
    let mut shares = Vec::with_capacity(runs.len());
    for run in runs {
        let Some(obj) = run.as_object() else {
            return (None, None);
        };
        let (Some(serial), Some(component), Some(total)) = (
            finite_number(obj.get("serial_ms")),
            finite_number(obj.get("component_ms")),
            finite_number(obj.get("end_to_end_ms")),
        ) else {
            return (None, None);
        };
        if !(0.0 < component && component <= serial && serial <= total) {
            return (None, None);
        }
        serials.push(serial / total);
        shares.push(component / total);
    }
    (median(&serials), median(&shares))
}

pub fn json_pointer<'a>(mut data: &'a Value, path: &str) -> Option<&'a Value> {
    for key in path.split('.') {
        data = data.as_object()?.get(key)?;
    }
    Some(data)
}

pub fn path_anchor(path: &Path) -> String {
    let mut out = String::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(p) => out.push_str(&p.as_os_str().to_string_lossy()),
            std::path::Component::RootDir => {
                out.push(std::path::MAIN_SEPARATOR);
                break;
            }
            _ => break,
        }
    }
    if out.is_empty() {
        std::path::MAIN_SEPARATOR.to_string()
    } else {
        out
    }
}

pub fn to_posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
