use super::{
    proc_exec::{python_exe, strip_verbatim_prefix},
    stats::{exact_u64, finite_number},
    workload::UNIT_COUNT,
};
use crate::base::proc::cmd;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Mutex,
};

pub const SCORE_METRICS: [(&str, &str); 7] = [
    ("accept_throughput", "accepts/s"),
    ("claude_tokens_per_verified_unit", "tokens/unit"),
    ("codex_busy_share", "ratio"),
    ("codex_mean_concurrency", "workers"),
    ("codex_tokens_per_verified_unit", "tokens/unit"),
    ("ready_to_start_p95_s", "s"),
    ("ready_to_start_s", "s"),
];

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

fn run_scorer(
    scorer_file: &Path,
    tariff_file: &Path,
    store: &Path,
    env: &BTreeMap<String, String>,
) -> Result<Value, String> {
    if !scorer_file.is_file() {
        return Err(format!("missing scorer: {}", scorer_file.display()));
    }
    if !tariff_file.is_file() {
        return Err(format!("missing tariff: {}", tariff_file.display()));
    }
    let output = cmd(python_exe())
        .args([
            "-IB",
            "-c",
            SCORER_BRIDGE,
            &strip_verbatim_prefix(scorer_file),
            &strip_verbatim_prefix(store),
            &strip_verbatim_prefix(tariff_file),
        ])
        .current_dir(store)
        .env_clear()
        .envs(env)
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
    serde_json::from_slice::<Value>(&output.stdout).map_err(|e| format!("invalid scorer JSON: {e}"))
}

pub fn verified_units(path: &Path) -> Result<BTreeSet<String>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Err(format!("empty {}", path.display()));
    };
    let col = |name| {
        header
            .split('\t')
            .position(|col| col.trim() == name)
            .ok_or_else(|| format!("{} missing {name} column", path.display()))
    };
    let (id_col, state_col) = (col("id")?, col("state")?);
    let mut verified = BTreeSet::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        if line.split('\t').nth(state_col).map(str::trim) == Some("verified") {
            let id = line
                .split('\t')
                .nth(id_col)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| format!("{} has verified row without an ID", path.display()))?;
            if !verified.insert(id.to_owned()) {
                return Err(format!("{}: duplicate verified unit {id}", path.display()));
            }
        }
    }
    Ok(verified)
}

fn checked_sum_object(map: &Map<String, Value>) -> Option<u64> {
    if map.is_empty() {
        return None;
    }
    let mut total: u64 = 0;
    for value in map.values() {
        let n = exact_u64(Some(value))?;
        total = total.checked_add(n)?;
    }
    Some(total)
}

fn claude_tokens(payload: &Value, scored: &Value, store: &Path) -> Option<u64> {
    if payload["messages"].is_null() {
        return checked_sum_object(scored.get("claude_tokens")?.as_object()?);
    }
    let messages = payload["messages"].as_array()?;
    let mut any_claude = false;
    let mut total = 0u64;
    for message in messages {
        if !message.get("model")?.as_str()?.starts_with("claude-") {
            continue;
        }
        any_claude = true;
        if message
            .get("usage_known")
            .is_some_and(|known| known.as_bool() != Some(true))
        {
            return None;
        }
        let usage = message.get("usage")?.as_object()?;
        let cache_writes = match usage.get("cache_creation") {
            None | Some(Value::Null) => exact_u64(usage.get("cache_creation_input_tokens"))?,
            Some(breakdown) => {
                let amount = exact_u64(breakdown.get("ephemeral_5m_input_tokens"))?
                    .checked_add(exact_u64(breakdown.get("ephemeral_1h_input_tokens"))?)?;
                if let Some(reported) = usage.get("cache_creation_input_tokens") {
                    if exact_u64(Some(reported))? != amount {
                        return None;
                    }
                }
                amount
            }
        };
        total = total.checked_add(cache_writes)?;
        for key in ["input_tokens", "cache_read_input_tokens", "output_tokens"] {
            total = total.checked_add(exact_u64(usage.get(key))?)?;
        }
    }
    if any_claude {
        return Some(total);
    }
    let marker: Value =
        serde_json::from_slice(&fs::read(store.join("scripted-review.json")).ok()?).ok()?;
    (marker["units"].as_u64() == Some(UNIT_COUNT as u64)
        && marker["model_calls"].as_u64() == Some(0))
    .then_some(0)
}

pub fn score_metrics(
    scorer_file: &Path,
    tariff_file: &Path,
    store: &Path,
    env: &BTreeMap<String, String>,
    errors: &Mutex<Vec<Value>>,
) -> Result<
    (
        BTreeMap<String, (Vec<f64>, String)>,
        Value,
        BTreeSet<String>,
    ),
    String,
> {
    let payload = run_scorer(scorer_file, tariff_file, store, env)?;
    let mut scored = payload
        .get("scored")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "scorer missing scored object".to_owned())?;
    let verified_ids = verified_units(&store.join("units.tsv"))?;
    let verified = verified_ids.len();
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
                    if let (Some(u), Some(m)) = (event.get("unit").and_then(Value::as_str), module)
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
                match start.checked_sub(r) {
                    Some(wait) if r > 0 && wait >= 0 => waits.push(wait as f64 / 1000.0),
                    _ => {
                        super::workload::report_error(
                            errors,
                            "score",
                            "invalid ready-to-start timestamps".into(),
                        );
                    }
                }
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
            .is_some_and(Vec::is_empty);
        if unknown_empty {
            if let Some(codex_map) = scored.get("codex_tokens").and_then(Value::as_object) {
                if let Some(total) = ["cached", "uncached", "output"]
                    .into_iter()
                    .try_fold(0u64, |total, key| {
                        total.checked_add(exact_u64(codex_map.get(key))?)
                    })
                {
                    metrics.insert(
                        "codex_tokens_per_verified_unit".into(),
                        (vec![total as f64 / verified as f64], "tokens/unit".into()),
                    );
                }
            }
        }
        if let Some(total) = claude_tokens(&payload, &scored, store) {
            metrics.insert(
                "claude_tokens_per_verified_unit".into(),
                (vec![total as f64 / verified as f64], "tokens/unit".into()),
            );
        }
        if let (Some(accept_runs), Some(wall_clock_s)) = (
            finite_number(scored.get("accept_runs")),
            finite_number(scored.get("wall_clock_s")),
        ) {
            if accept_runs > 0.0 && accept_runs.fract() == 0.0 && wall_clock_s > 0.0 {
                metrics.insert(
                    "accept_throughput".into(),
                    (vec![accept_runs / wall_clock_s], "accepts/s".into()),
                );
            }
        }
    }

    if scored.get("finished") != Some(&Value::Bool(true)) || verified != UNIT_COUNT {
        errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(json!({
                "command": "score",
                "error": "synthetic workload did not finish all 150 units"
            }));
    }
    for (name, _) in SCORE_METRICS {
        if !metrics.contains_key(name) {
            errors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(json!({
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
    Ok((metrics, scored, verified_ids))
}
