use super::{
    proc_exec::{python_exe, strip_verbatim_prefix},
    stats::{exact_u64, finite_number},
};
use crate::base::proc::cmd;
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, fs, path::Path, sync::Mutex};

const SCORER_BRIDGE: &str = r#"import importlib.util, json, sys
from pathlib import Path
scorer_path, store_dir, tariff_path = sys.argv[1], sys.argv[2], sys.argv[3]
spec = importlib.util.spec_from_file_location("axiom_bench_ab_score", scorer_path)
if spec is None or spec.loader is None:
    raise ImportError(f"cannot load scorer: {scorer_path}")
mod = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = mod
spec.loader.exec_module(mod)
run = mod.load_run(Path(store_dir), Path(store_dir) / "logs")
tariff = json.loads(Path(tariff_path).read_text(encoding="utf-8"))
scored = mod.score(run, tariff)
out = {
    "scored": scored,
    "events": getattr(run, "events", None),
    "receipts": getattr(run, "receipts", None),
    "messages": list(getattr(run, "messages", {}).values()) if isinstance(getattr(run, "messages", None), dict) else None,
}
print(json.dumps(out, allow_nan=False))
"#;

fn run_scorer(scorer_file: &Path, tariff_file: &Path, store: &Path) -> Result<Value, String> {
    if !scorer_file.is_file() {
        return Err(format!("missing scorer: {}", scorer_file.display()));
    }
    if !tariff_file.is_file() {
        return Err(format!("missing tariff: {}", tariff_file.display()));
    }
    let output = cmd(python_exe())
        .args([
            "-I",
            "-c",
            SCORER_BRIDGE,
            &strip_verbatim_prefix(scorer_file),
            &strip_verbatim_prefix(store),
            &strip_verbatim_prefix(tariff_file),
        ])
        .output()
        .map_err(|e| format!("spawn scorer: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "scorer exited {:?}: {}",
            output.status.code(),
            stderr.trim()
        ));
    }
    serde_json::from_slice::<Value>(&output.stdout)
        .map_err(|e| format!("invalid scorer JSON: {e}"))
}

fn count_verified_units(store: &Path) -> Result<u64, String> {
    let text = fs::read_to_string(store.join("units.tsv"))
        .map_err(|e| format!("read units.tsv: {e}"))?;
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Ok(0);
    };
    let state_col = header
        .split('\t')
        .position(|col| col.trim() == "state")
        .ok_or_else(|| "units.tsv missing state column".to_owned())?;
    let mut verified: u64 = 0;
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        if line.split('\t').nth(state_col).map(str::trim) == Some("verified") {
            verified = verified
                .checked_add(1)
                .ok_or_else(|| "verified unit count overflow".to_owned())?;
        }
    }
    Ok(verified)
}

fn checked_sum_object(map: &Map<String, Value>) -> Option<u64> {
    let mut total: u64 = 0;
    for value in map.values() {
        let n = exact_u64(Some(value))?;
        total = total.checked_add(n)?;
    }
    Some(total)
}

pub fn score_metrics(
    scorer_file: &Path,
    tariff_file: &Path,
    store: &Path,
    errors: &Mutex<Vec<Value>>,
) -> Result<(BTreeMap<String, (Vec<f64>, String)>, Value, u64), String> {
    let payload = run_scorer(scorer_file, tariff_file, store)?;
    let mut scored = payload
        .get("scored")
        .cloned()
        .ok_or_else(|| "scorer missing scored object".to_owned())?;
    let verified = count_verified_units(store)?;
    let mut metrics: BTreeMap<String, (Vec<f64>, String)> = BTreeMap::new();

    for key in [
        "codex_busy_share",
        "codex_mean_concurrency",
        "ready_to_start_p95_s",
    ] {
        if let Some(val) = finite_number(scored.get(key)) {
            let unit = if key.ends_with("_s") {
                "s"
            } else if key.ends_with("share") {
                "ratio"
            } else {
                "workers"
            };
            metrics.insert(key.into(), (vec![val], unit.into()));
        }
    }

    if let (Some(events), Some(receipts)) = (
        payload.get("events").and_then(Value::as_array),
        payload.get("receipts").and_then(Value::as_array),
    ) {
        let mut claims: BTreeMap<String, i64> = BTreeMap::new();
        let mut briefs: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        let mut modules: BTreeMap<String, String> = BTreeMap::new();
        for event in events {
            let kind = event.get("kind").and_then(Value::as_str).unwrap_or("");
            let module = event.get("module").and_then(Value::as_str);
            let ts = event.get("ts_ms").and_then(Value::as_i64);
            match kind {
                "module_claimed" => {
                    if let (Some(m), Some(t)) = (module, ts) {
                        claims.entry(m.to_owned()).or_insert(t);
                    }
                }
                "unit_state" => {
                    if let (Some(u), Some(m)) =
                        (event.get("unit").and_then(Value::as_str), module)
                    {
                        modules.insert(u.to_owned(), m.to_owned());
                    }
                }
                "activity_finish" => {
                    let phase = event
                        .get("data")
                        .and_then(|d| d.get("phase"))
                        .and_then(Value::as_str);
                    if phase == Some("brief") {
                        if let (Some(m), Some(t)) = (module, ts) {
                            briefs.entry(m.to_owned()).or_default().push(t);
                        }
                    }
                }
                _ => {}
            }
        }
        for list in briefs.values_mut() {
            list.sort_unstable();
        }
        let mut waits = Vec::new();
        for receipt in receipts {
            let Some(unit) = receipt.get("unit").and_then(Value::as_str) else {
                continue;
            };
            let Some(start) = receipt.get("started_ms").and_then(Value::as_i64) else {
                continue;
            };
            let Some(module) = modules.get(unit) else {
                continue;
            };
            let ready = briefs
                .get(module)
                .and_then(|comp| {
                    let idx = comp.partition_point(|&t| t <= start);
                    if idx > 0 {
                        Some(comp[idx - 1])
                    } else {
                        None
                    }
                })
                .or_else(|| claims.get(module).copied());
            if let Some(r) = ready {
                waits.push(start.saturating_sub(r).max(0) as f64 / 1000.0);
            }
        }
        if !waits.is_empty() {
            metrics.insert("ready_to_start_s".into(), (waits, "s".into()));
        }
    }

    if verified > 0 {
        let unknown_empty = scored
            .get("unknown_usage")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        if unknown_empty {
            if let Some(codex_map) = scored.get("codex_tokens").and_then(Value::as_object) {
                if let Some(total) = checked_sum_object(codex_map) {
                    metrics.insert(
                        "codex_tokens_per_verified_unit".into(),
                        (vec![total as f64 / verified as f64], "tokens/unit".into()),
                    );
                }
            }
        }
        if let Some(claude_map) = scored.get("claude_tokens").and_then(Value::as_object) {
            if let Some(total) = checked_sum_object(claude_map) {
                metrics.insert(
                    "claude_tokens_per_verified_unit".into(),
                    (vec![total as f64 / verified as f64], "tokens/unit".into()),
                );
            }
        } else if let Some(messages) = payload.get("messages").and_then(Value::as_array) {
            let claude_msgs: Vec<&Value> = messages
                .iter()
                .filter(|m| {
                    m.get("model")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.starts_with("claude-"))
                })
                .collect();
            let mut total: Option<u64> = Some(0);
            for msg in &claude_msgs {
                let Some(usage) = msg.get("usage").and_then(Value::as_object) else {
                    total = None;
                    break;
                };
                let writes =
                    if let Some(creation) = usage.get("cache_creation").and_then(Value::as_object) {
                        checked_sum_object(creation)
                    } else {
                        Some(exact_u64(usage.get("cache_creation_input_tokens")).unwrap_or(0))
                    };
                let Some(w) = writes else {
                    total = None;
                    break;
                };
                let mut msg_sum = w;
                for key in ["input_tokens", "cache_read_input_tokens", "output_tokens"] {
                    let add = exact_u64(usage.get(key)).unwrap_or(0);
                    msg_sum = match msg_sum.checked_add(add) {
                        Some(v) => v,
                        None => {
                            total = None;
                            break;
                        }
                    };
                }
                total = total.and_then(|acc| acc.checked_add(msg_sum));
                if total.is_none() {
                    break;
                }
            }
            if let Some(sum) = total {
                if !claude_msgs.is_empty() || store.join("scripted-review.json").is_file() {
                    metrics.insert(
                        "claude_tokens_per_verified_unit".into(),
                        (vec![sum as f64 / verified as f64], "tokens/unit".into()),
                    );
                }
            }
        }
        if let (Some(accept_runs), Some(wall_clock_s)) = (
            finite_number(scored.get("accept_runs")),
            finite_number(scored.get("wall_clock_s")),
        ) {
            if wall_clock_s > 0.0 {
                metrics.insert(
                    "accept_throughput".into(),
                    (vec![accept_runs / wall_clock_s], "accepts/s".into()),
                );
            }
        }
    }

    if scored.get("finished") != Some(&Value::Bool(true)) || verified != 150 {
        errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
            "command": "score",
            "error": "synthetic workload did not finish all 150 units"
        }));
    }
    let required = [
        "accept_throughput",
        "claude_tokens_per_verified_unit",
        "codex_busy_share",
        "codex_mean_concurrency",
        "codex_tokens_per_verified_unit",
        "ready_to_start_p95_s",
        "ready_to_start_s",
    ];
    for name in required {
        if !metrics.contains_key(name) {
            errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
                "command": "score",
                "error": format!("missing measurement: {name}")
            }));
            if name.contains("tokens") {
                if let Some(obj) = scored.as_object_mut() {
                    let arr = obj
                        .entry("unknown_usage")
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let Some(list) = arr.as_array_mut() {
                        list.push(json!({
                            "source": name,
                            "reason": "no complete token evidence"
                        }));
                    }
                }
            }
        }
    }
    Ok((metrics, scored, verified))
}
