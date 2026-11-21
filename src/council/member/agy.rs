use super::{
    checked, excerpt, json_in, launch_member, quota, run_process, spawn_failure, Answer, Ask, End,
    ARGV_LIMIT_UTF16,
};
use crate::{
    base::{self, schema, Failure, Res},
    council::{evidence::plain_path, Status, ARGON_MODEL},
    sandbox::provider::Provider,
    seams::model_call::{Error, Reply, Request},
};
use serde_json::{json, Value};
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

pub(super) fn named_call(request: &Request<'_>) -> Result<Reply, Error> {
    let command = base::resolve_command("AXIOM_AGY_CMD", "agy");
    let (scope, data_home) = super::super::member_paths(request.cwd).map_err(Error::Failed)?;
    let schema_path = plain_path(&request.cwd.join("schema.json"));
    let schema = serde_json::to_vec(request.schema)
        .map_err(|err| Error::Failed(Failure::new("agy_schema", err.to_string())))?;
    base::atomic_write(&schema_path, &schema)
        .map_err(|err| Error::Failed(Failure::new("io", err.to_string())))?;
    let answer = ask_agy(&command, Ask {
        prompt: request.prompt.into(),
        cwd: request.cwd,
        readable: &[],
        schema: request.schema,
        timeout: Duration::MAX,
        stop: &AtomicBool::new(false),
        raw_path: None,
        scope: &scope,
        data_home: &data_home,
    }, &schema_path, request.model);
    let envelope = answer.raw.as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok().or_else(|| stream_result(raw)));
    let error = envelope.as_ref().and_then(|value| value.get("error"));
    if let Some(error) = error {
        let code = &error["code"];
        let message = error["message"].as_str().unwrap_or("Gemini refused the call");
        if code == 403 || code == "403" || error["status"] == "PERMISSION_DENIED" {
            return Err(Error::Failed(Failure::new("security_denied", message)));
        }
        if matches!(code.as_str(), Some("model_not_found" | "unsupported_model" | "invalid_model")) {
            let replacements = error["available_models"].as_array().into_iter().flatten()
                .filter_map(Value::as_str).map(str::to_owned).collect();
            return Err(Error::Refused { message: message.into(), replacements });
        }
    }
    let output = answer.output.ok_or_else(|| Error::Failed(Failure::new(
        "agy_call", answer.detail.unwrap_or_else(|| "Gemini call did not complete".into()),
    )))?;
    let total_tokens = envelope.as_ref().and_then(reported_tokens);
    Ok(Reply { output, usage: json!({"model":request.model,"tokens":total_tokens,"usd":null}) })
}

fn reported_tokens(envelope: &Value) -> Option<u64> {
    let usage = envelope.get("usage").or_else(|| envelope.get("usageMetadata"))?;
    let find = |keys: &[&str]| keys.iter().find_map(|key| usage[*key].as_u64());
    find(&["totalTokenCount", "total_tokens", "totalTokens"]).or_else(|| {
        let input = find(&["promptTokenCount", "input_tokens", "inputTokens"])?;
        input.checked_add(find(&["candidatesTokenCount", "output_tokens", "outputTokens"])?)
    })
}

/// Windows' CreateProcess limit, less a margin for the executable path and quoting.
const COMMAND_LINE_LIMIT_UTF16: usize = 32_000;

fn token_count(value: &Value) -> Option<u64> {
    let find = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| value.get(*name).and_then(Value::as_u64))
    };
    if let Some(total) = find(&["totalTokenCount", "total_tokens", "totalTokens"]) {
        return Some(total);
    }
    let input = find(&["promptTokenCount", "input_tokens", "inputTokens"]);
    let output = find(&["candidatesTokenCount", "output_tokens", "outputTokens"]);
    if input.is_some() || output.is_some() {
        return input.unwrap_or(0).checked_add(output.unwrap_or(0));
    }
    match value {
        Value::Object(map) => map.values().find_map(token_count),
        Value::Array(list) => list.iter().find_map(token_count),
        _ => None,
    }
}

/// `agy --output-format json` is not documented, so accept the object at the top level or
/// under the keys such envelopes use, and let the schema decide which one is the answer.
fn envelope_candidates(value: &Value) -> Vec<Value> {
    let mut found = vec![value.clone()];
    for key in [
        "structured_output",
        "structuredOutput",
        "result",
        "response",
        "output",
        "text",
    ] {
        match value.get(key) {
            Some(Value::String(text)) => found.extend(json_in(text)),
            Some(v) if v.is_object() => found.push(v.clone()),
            _ => {}
        }
    }
    found
}

/// What agy says it refused, from the envelope's `denied_actions`.
fn agy_denials(envelope: &Value) -> Vec<String> {
    envelope["denied_actions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(
            |d| match (d["action"].as_str(), d["display_name"].as_str()) {
                (Some(action), Some(name)) => format!("{action} ({name})"),
                (Some(action), None) => action.to_owned(),
                _ => d.to_string(),
            },
        )
        .collect()
}

/// True when the envelope has answer fields and none of them holds anything: agy finished but
/// said nothing. An object without those fields may be the answer itself, so it is not empty.
fn agy_said_nothing(envelope: &Value) -> bool {
    let fields: Vec<&Value> = [
        "structured_output",
        "structuredOutput",
        "result",
        "response",
        "output",
        "text",
    ]
    .iter()
    .filter_map(|key| envelope.get(*key))
    .collect();
    !fields.is_empty()
        && fields.iter().all(|field| match field {
            Value::Null => true,
            Value::String(text) => text.trim().is_empty(),
            Value::Object(map) => map.is_empty(),
            _ => false,
        })
}

/// Turns a parsed agy envelope into an answer. An empty reply is reported as empty, with the
/// actions agy refused, rather than as the schema error the empty envelope would produce.
pub(super) fn agy_answer(envelope: &Value, shape: &Value) -> Answer {
    let tokens = token_count(envelope).unwrap_or(0);
    let denied = agy_denials(envelope);
    let refused = (!denied.is_empty()).then(|| format!("agy refused {}", denied.join(", ")));
    let candidates = envelope_candidates(envelope);
    let valid = candidates
        .iter()
        .find(|c| schema::validate(shape, c).is_ok())
        .cloned();
    let with_refused = |reason: String| match &refused {
        Some(refused) => format!("{reason}; {refused}"),
        None => reason,
    };
    if valid.is_none() && agy_said_nothing(envelope) {
        return Answer::bad(
            Status::Malformed,
            tokens,
            with_refused("argon: empty response".into()),
        );
    }
    let prose = ["result", "response", "output", "text"]
        .iter()
        .find_map(|key| envelope.get(*key).and_then(Value::as_str))
        .filter(|text| !text.trim().is_empty() && json_in(text).is_none());
    if let (None, Some(text)) = (&valid, prose) {
        let reason = with_refused("argon: no JSON object".into());
        return Answer::bad(
            Status::Malformed,
            tokens,
            format!("{reason}; it replied: {}", excerpt(text)),
        );
    }
    let mut answer = checked(
        valid.or_else(|| candidates.into_iter().last()),
        shape,
        tokens,
        "argon",
    );
    if refused.is_some() && answer.status == Status::Ok {
        answer.status = Status::Failed;
        answer.output = None;
    }
    answer.detail = match (answer.detail.take(), refused) {
        (Some(detail), Some(refused)) => Some(format!("{detail}; {refused}")),
        (detail, refused) => detail.or(refused),
    };
    answer
}

/// The prompt goes last, after `--print`, so it reads correctly whether `--print` takes the
/// prompt as its value or is a switch followed by the prompt.
pub(in crate::council) fn ask_argon(command: &Res<Vec<String>>, ask: Ask, schema_path: &Path) -> Answer {
    ask_agy(command, ask, schema_path, ARGON_MODEL)
}

/// `--sandbox --mode plan` keeps agy read-only; `--add-dir` widens only what it may read.
pub(in crate::council) fn ask_agy(
    command: &Res<Vec<String>>,
    ask: Ask,
    schema_path: &Path,
    model: &str,
) -> Answer {
    ask_with_leaves(command, ask, schema_path, model, "")
}

pub(in crate::council) fn ask_argon_with_leaves(command: &Res<Vec<String>>, ask: Ask, schema_path: &Path, leaves: &str) -> Answer {
    ask_with_leaves(command, ask, schema_path, ARGON_MODEL, leaves)
}

fn ask_with_leaves(command: &Res<Vec<String>>, mut ask: Ask, schema_path: &Path, model: &str, leaves: &str) -> Answer {
    ask.prompt.push_str(leaves);
    ask_agy_direct(command, ask, schema_path, model)
}
fn append_print_timeout(argv: &mut Vec<String>, timeout: Duration) {
    if timeout != Duration::MAX {
        argv.extend(["--print-timeout".into(), format!("{}s", timeout.as_secs().max(1))]);
    }
}

fn ask_agy_direct(command: &Res<Vec<String>>, ask: Ask, schema_path: &Path, model: &str) -> Answer {
    let mut argv = match command {
        Ok(argv) => argv.clone(),
        Err(e) => return Answer::bad(Status::Missing, 0, e.message.clone()),
    };
    let configured = argv.len();
    if ask.prompt.encode_utf16().count() > ARGV_LIMIT_UTF16 {
        return ask_agy_stdin(command, ask, schema_path, model);
    }
    argv.extend([
        "--model".to_string(),
        model.to_string(),
        "--output-format".to_string(),
        "json".to_string(),
        "--json-schema".to_string(),
        plain_path(schema_path).to_string_lossy().into_owned(),
        "--sandbox".to_string(),
        "--mode".to_string(),
        "plan".to_string(),
    ]);
    append_print_timeout(&mut argv, ask.timeout);
    if argv
        .iter()
        .map(|a| a.encode_utf16().count() + 3)
        .sum::<usize>()
        + ask.prompt.encode_utf16().count()
        > COMMAND_LINE_LIMIT_UTF16
    {
        return ask_agy_stdin(command, ask, schema_path, model);
    }
    argv.extend(["--print".to_string(), ask.prompt.clone()]);
    let child = match launch_member(Provider::Agy, &argv, configured, &ask, Some(schema_path)) {
        Ok(child) => child,
        Err(e) => return Answer::bad(if e.kind == "not_installed" { Status::Missing } else { Status::Failed }, 0, e.to_string()),
    };
    let limit = ask.timeout.saturating_add(Duration::from_secs(30));
    let finished = match run_process(
        child,
        None,
        limit,
        "argon",
        &ask,
        &mut |_| true,
    ) {
        Ok(f) => f,
        Err(e) => return spawn_failure(e),
    };
    let stdout = String::from_utf8_lossy(&finished.stdout).into_owned();
    let raw = (!finished.stdout.is_empty()).then(|| stdout.clone());
    let mut answer = match finished.end {
        End::Timeout => Answer::bad(Status::Timeout, 0, "timed out"),
        End::Stopped | End::MeterBroken => Answer::bad(Status::Failed, 0, "stopped"),
        End::Exited(Some(0)) => {
            let Ok(parsed) = serde_json::from_str::<Value>(stdout.trim()) else {
                let detail = if stdout.trim().is_empty() {
                    "argon: empty response (no stdout)"
                } else {
                    "argon: stdout is not JSON"
                };
                let mut answer = Answer::bad(Status::Malformed, 0, detail);
                answer.raw = raw;
                return answer;
            };
            agy_answer(&parsed, ask.schema)
        }
        End::Exited(code) => {
            let text = format!("{}\n{stdout}", finished.stderr);
            let status = if quota(&text) {
                Status::Quota
            } else {
                Status::Failed
            };
            Answer::bad(status, 0, format!("exit {code:?}: {text}"))
        }
    };
    answer.raw = raw;
    answer
}

/// The prompt goes on stdin as one stream-json message. agy's protocol (checked against the
/// real CLI on 2026-11-15): input `{"event":"user","message":{"role":"user","content":[...]}}`;
/// output NDJSON events ending in `{"event":"result","result":{status,response,usage,...}}`,
/// where `result` is the same envelope `--output-format json` prints. Same read-only sandbox
/// and readable directories as the command-line transport.
pub(in crate::council) fn ask_agy_stdin(
    command: &Res<Vec<String>>,
    ask: Ask,
    schema_path: &Path,
    model: &str,
) -> Answer {
    let mut argv = match command {
        Ok(argv) => argv.clone(),
        Err(e) => return Answer::bad(Status::Missing, 0, e.message.clone()),
    };
    let configured = argv.len();
    argv.extend([
        "--model".to_owned(),
        model.to_owned(),
        "--input-format".to_owned(),
        "stream-json".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--json-schema".to_owned(),
        plain_path(schema_path).to_string_lossy().into_owned(),
        "--sandbox".to_owned(),
        "--mode".to_owned(),
        "plan".to_owned(),
    ]);
    append_print_timeout(&mut argv, ask.timeout);
    let input = format!(
        "{}\n",
        json!({"event":"user","message":{"role":"user","content":[{"type":"text","text":ask.prompt}]}})
    );
    let child = match launch_member(Provider::Agy, &argv, configured, &ask, Some(schema_path)) {
        Ok(child) => child,
        Err(e) => return Answer::bad(if e.kind == "not_installed" { Status::Missing } else { Status::Failed }, 0, e.to_string()),
    };
    let limit = ask.timeout.saturating_add(Duration::from_secs(30));
    let finished = match run_process(
        child,
        Some(input),
        limit,
        "argon",
        &ask,
        &mut |_| true,
    ) {
        Ok(f) => f,
        Err(e) => return spawn_failure(e),
    };
    let stdout = String::from_utf8_lossy(&finished.stdout).into_owned();
    let raw = (!finished.stdout.is_empty()).then(|| stdout.clone());
    let mut answer = match finished.end {
        End::Timeout => Answer::bad(Status::Timeout, 0, "timed out"),
        End::Stopped | End::MeterBroken => Answer::bad(Status::Failed, 0, "stopped"),
        End::Exited(Some(0)) => match stream_result(&stdout) {
            Some(envelope) if envelope["status"] == "ERROR" => {
                let error = envelope["error"].as_str().unwrap_or("no error text");
                Answer::bad(
                    Status::Failed,
                    token_count(&envelope).unwrap_or(0),
                    format!("argon: agy stream error: {error}"),
                )
            }
            Some(envelope) => agy_answer(&envelope, ask.schema),
            None => Answer::bad(Status::Malformed, 0, "argon: no stream result"),
        },
        End::Exited(code) => {
            let text = format!("{}\n{stdout}", finished.stderr);
            let status = if quota(&text) {
                Status::Quota
            } else {
                Status::Failed
            };
            Answer::bad(status, 0, format!("exit {code:?}: {text}"))
        }
    };
    answer.raw = raw;
    answer
}

/// The last `result` event of an agy stream, unwrapped to the envelope `--output-format json`
/// prints. Events are tagged `event` by agy; `type` is accepted for older stand-ins.
pub(super) fn stream_result(stdout: &str) -> Option<Value> {
    let line = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["event"] == "result" || event["type"] == "result")
        .last()?;
    match line.get("result") {
        Some(inner) if inner.is_object() => Some(inner.clone()),
        _ => Some(line),
    }
}
