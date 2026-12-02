use super::{ask_agy, checked, Answer, Ask};
use crate::{
    base::{Failure, Res},
    council::{Setup, Status, ARGON_MODEL},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Component, Path},
    sync::{atomic::{AtomicBool, Ordering}, OnceLock},
    time::Duration,
};

pub(in crate::council) const TRANSPORT_ENV: &str = "AXIOM_COUNCIL_GEMINI_TRANSPORT";
pub(in crate::council) const MODEL_ENV: &str = "AXIOM_COUNCIL_ARGON_MODEL";
pub(in crate::council) const AGY_WARNING: &str = "Personal Antigravity CLI is opt-in. Google's Antigravity FAQ says third-party app wrappers are unsupported under consumer plans and may lead to account suspension or termination. See https://antigravity.google/docs/faq.";

pub type Transport = fn(&str, &Value, Duration, &AtomicBool) -> Res<Value>;
static API: OnceLock<Transport> = OnceLock::new();

pub fn install(transport: Transport) {
    API.get_or_init(|| transport);
}

pub(crate) fn quota_tokens(raw: Option<&str>) -> Option<u64> {
    raw?.lines().rev().filter_map(|line| serde_json::from_str(line).ok())
        .find_map(|row| super::agy::token_count(&row))
}

pub(crate) fn turn_usage(raw: Option<&str>, model: &str) -> crate::usage::receipt::UsageReceipt {
    use crate::usage::receipt::UsageReceipt;
    let counts = raw.into_iter().flat_map(|raw| raw.lines().rev())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|row| {
            let envelope = row.get("result").filter(|result| result.is_object()).unwrap_or(&row);
            let usage = envelope.get("usage").or_else(|| envelope.get("usageMetadata"))?;
            let count = |names: &[&str]| names.iter().find_map(|name| usage[*name].as_u64());
            let input = count(&["input_tokens", "inputTokens", "promptTokenCount"])?;
            let output = count(&["output_tokens", "outputTokens", "candidatesTokenCount"])?;
            let cached = [
                "cached_input_tokens", "cachedInputTokens", "cachedContentTokenCount",
                "cache_read_input_tokens", "cache_read_tokens",
            ].into_iter().find_map(|name| usage.get(name)).map_or(Some(0), Value::as_u64)?;
            let output = output.checked_add(optional_count(usage, "thoughtsTokenCount")?)?;
            let total = input.checked_add(output)?;
            (cached <= input && count(&["total_tokens", "totalTokens", "totalTokenCount"])
                .is_none_or(|reported| reported == total)).then_some((input, cached, output))
        });
    if let Some((input, cached, output)) = counts {
        return UsageReceipt::new(model, input, cached, output);
    }
    let mut missing = UsageReceipt::new(model, 0, 0, 0);
    missing.usage_unknown = true;
    missing.usd = None;
    missing
}

pub(in crate::council) fn model_from_env() -> Res<String> {
    match std::env::var(MODEL_ENV) {
        Ok(model) if model_parts(&model).is_some() => Ok(model),
        Ok(_) | Err(std::env::VarError::NotUnicode(_)) =>
            Err(Failure::new("config", "invalid council Gemini model or thinking level")),
        Err(std::env::VarError::NotPresent) => Ok(ARGON_MODEL.into()),
    }
}

fn model_parts(model: &str) -> Option<(&str, &str)> {
    let (model, level) = model.rsplit_once('-')?;
    let level = match level {
        "low" => "LOW",
        "medium" => "MEDIUM",
        "high" => "HIGH",
        "xhigh" => "XHIGH",
        _ => return None,
    };
    (model.starts_with("gemini-") &&
        model.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-')))
        .then_some((model, level))
}

pub(in crate::council) fn ask(setup: &Setup, mut request: Ask<'_>, schema_path: &Path, leaves: &str) -> Answer {
    request.prompt.push_str(leaves);
    if !setup.gemini_api {
        return ask_agy(&setup.argon, request, schema_path, setup.gemini_model());
    }
    if request.stop.load(Ordering::SeqCst) {
        return Answer::bad(Status::Failed, 0, "council cancelled");
    }
    let Some((model, level)) = model_parts(setup.gemini_model()) else {
        return Answer::bad(Status::Missing, 0, "invalid council Gemini model or thinking level");
    };
    let Some(transport) = API.get() else {
        return Answer::bad(Status::Missing, 0, "Gemini API transport is unavailable");
    };
    let parts = match evidence_parts(&request) {
        Ok(parts) => parts,
        Err(error) => return Answer::bad(Status::Failed, 0, error.message),
    };
    let payload = json!({
        "contents": [{"role":"user", "parts":parts}],
        "generationConfig": {
            "responseMimeType":"application/json",
            "responseJsonSchema":request.schema,
            "thinkingConfig":{"thinkingLevel": level}
        }
    });
    let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");
    let _running = crate::council::running::Member::start(request.data_home, "argon").ok();
    let reply = match transport(&url, &payload, request.timeout, request.stop) {
        Ok(reply) => reply,
        Err(error) => return transport_failure(error, request.stop),
    };
    let usage = &reply["usageMetadata"];
    let observed = usage["promptTokenCount"].as_u64()
        .zip(usage["candidatesTokenCount"].as_u64())
        .and_then(|(input, output)| {
            let cached = optional_count(usage, "cachedContentTokenCount")?;
            let thinking = optional_count(usage, "thoughtsTokenCount")?;
            let output = output.checked_add(thinking)?;
            let total = input.checked_add(output)?;
            (cached <= input).then_some((input, cached, output, total))
        });
    let contents = reply.pointer("/candidates/0/content/parts").and_then(Value::as_array);
    let answer_text = contents.into_iter().flatten()
        .filter(|part| part["thought"] != true)
        .filter_map(|part| part["text"].as_str())
        .collect::<String>();
    let output = serde_json::from_str(&answer_text).ok()
        .filter(|_| reply.pointer("/candidates/0/finishReason").and_then(Value::as_str) == Some("STOP"));
    let mut answer = checked(output, request.schema, observed.map_or(0, |counts| counts.3), "Gemini API");
    let usage = observed.map(|(input, cached, output, _)| json!({
        "input_tokens":input, "cached_input_tokens":cached, "output_tokens":output,
    }));
    let raw = json!({"model":setup.gemini_model(),"response":answer_text,"usage":usage}).to_string();
    if let Some(path) = request.raw_path {
        if let Err(error) = crate::base::atomic_write(path, raw.as_bytes()) {
            answer.status = Status::Failed;
            answer.output = None;
            answer.detail = Some(format!("write Gemini reply: {error}"));
        }
    }
    answer.raw = Some(raw);
    answer
}

fn transport_failure(error: Failure, stop: &AtomicBool) -> Answer {
    let status = match error.kind.as_str() {
        "argon_credentials" | "gemini_credentials" | "not_installed" => Status::Missing,
        "timeout" => Status::Timeout,
        "quota" => Status::Quota,
        "forbidden" => {
            stop.store(true, Ordering::SeqCst);
            Status::Failed
        }
        _ => Status::Failed,
    };
    Answer::bad(status, 0, error.message)
}

#[cfg(test)]
mod tests {
    use super::{transport_failure, AtomicBool, Failure, Status};

    #[test]
    fn missing_argon_credentials_accept_legacy_failure_kind() {
        for kind in ["gemini_credentials", "argon_credentials"] {
            let error = Failure { kind: kind.into(), message: "credential missing".into() };
            let answer = transport_failure(error, &AtomicBool::new(false));
            assert_eq!(answer.status, Status::Missing, "credential failure {kind} must mark Argon unavailable");
        }
    }
}

fn evidence_parts(request: &Ask<'_>) -> Res<Vec<Value>> {
    let mut parts = vec![json!({"text":request.prompt})];
    if request.readable.is_empty() {
        return Ok(parts);
    }
    let unavailable = |path: &Path, reason: &dyn std::fmt::Display| {
        Failure::new("provider_inputs", format!("Gemini evidence {}: {reason}", path.display()))
    };
    let root = request.cwd.canonicalize().map_err(|e| unavailable(request.cwd, &e))?;
    let mut seen = std::collections::HashSet::new();
    for input in request.readable {
        let relative = input.strip_prefix(request.cwd)
            .map_err(|_| unavailable(input, &"outside the project"))?;
        let mut path = root.clone();
        for component in relative.components() {
            match component {
                Component::CurDir => continue,
                Component::Normal(name) => path.push(name),
                _ => return Err(unavailable(relative, &"outside the project")),
            }
            let metadata = fs::symlink_metadata(&path).map_err(|e| unavailable(relative, &e))?;
            if metadata.file_type().is_symlink() {
                return Err(unavailable(relative, &"links are not declared files"));
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(unavailable(relative, &"reparse points are not declared files"));
                }
            }
        }
        let actual = path.canonicalize().map_err(|e| unavailable(relative, &e))?;
        if !actual.starts_with(&root) || !actual.is_file() {
            return Err(unavailable(relative, &"expected a regular file inside the project"));
        }
        if seen.insert(actual.clone()) {
            let text = fs::read_to_string(actual).map_err(|e| unavailable(relative, &e))?;
            parts.push(json!({"text":format!("Declared evidence {}:\n{text}", relative.display())}));
        }
    }
    Ok(parts)
}

fn optional_count(usage: &Value, field: &str) -> Option<u64> {
    usage.get(field).map_or(Some(0), Value::as_u64)
}
