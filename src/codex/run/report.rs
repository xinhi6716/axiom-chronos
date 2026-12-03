use serde_json::{json, Value};

pub(super) fn turn_error(error: &Value) -> Value {
    let info = &error["codexErrorInfo"];
    let mut kind = info
        .as_str()
        .or_else(|| {
            info.as_object()
                .and_then(|o| o.keys().next().map(String::as_str))
        })
        .unwrap_or("codex_error")
        .to_owned();
    let message = error["message"].as_str().unwrap_or("");
    if kind == "other" {
        if let Ok(v) = serde_json::from_str::<Value>(message) {
            if let Some(code) = v
                .pointer("/error/code")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                kind = code.to_owned();
            }
        }
    }
    let lower = kind.to_lowercase();
    let mut result = json!({"kind":kind,"message":message});
    if lower.contains("usagelimit") || lower.contains("auth") {
        result["user_action"] = json!(true);
    }
    result
}

pub(super) fn record_item(report: &mut Value, item: &Value) {
    match item["type"].as_str() {
        Some("agentMessage") => report["final_message"] = item["text"].clone(),
        Some("commandExecution") => report["commands"].as_array_mut().unwrap().push(
            json!({"command":item["command"],"status":item["status"],"exit_code":item["exitCode"]}),
        ),
        Some("fileChange") => {
            for change in item["changes"].as_array().into_iter().flatten() {
                report["file_changes"].as_array_mut().unwrap().push(json!({"path":change["path"],"kind":change["kind"]["type"],"status":item["status"]}));
            }
        }
        _ => {}
    }
}
