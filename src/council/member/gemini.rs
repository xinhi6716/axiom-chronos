use super::{ask_agy, checked, Answer, Ask};
use crate::{
    base::{Failure, Res},
    council::{Setup, Status, ARGON_MODEL},
};
use serde_json::{json, Value};
use std::{
    path::Path,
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
    let payload = json!({
        "contents": [{"role":"user", "parts":[{"text":request.prompt}]}],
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
        Err(error) => {
            let status = match error.kind.as_str() {
                "gemini_credentials" | "not_installed" => Status::Missing,
                "timeout" => Status::Timeout,
                "quota" => Status::Quota,
                "forbidden" => {
                    request.stop.store(true, Ordering::SeqCst);
                    Status::Failed
                },
                _ => Status::Failed,
            };
            return Answer::bad(status, 0, error.message);
        }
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

fn optional_count(usage: &Value, field: &str) -> Option<u64> {
    usage.get(field).map_or(Some(0), Value::as_u64)
}
