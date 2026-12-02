use super::{
    checked, excerpt, json_in, launch_member, quota, run_process, spawn_failure, Answer, Ask, End,
    Meter, Tools, READ_ONLY_TOOLS,
};
use crate::{
    base::{self, proc::ReadScope, Failure, Res},
    council::{evidence::{deny_claude_siblings, plain_path}, Status, FABLE_MODEL},
    sandbox::provider::Provider,
    seams::model_call::{self, Error, ModelCall, Reply, Request},
    usage::{self, price},
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, sync::atomic::AtomicBool, time::Duration};

/// The prompt goes on stdin.
pub(in crate::council) fn ask_fable(
    command: &Res<Vec<String>>,
    ask: Ask,
    tools: Tools,
    meter: &mut Meter,
) -> Answer {
    ask_fable_model(command, ask, tools, meter, FABLE_MODEL)
}

pub(crate) fn ask_fable_model(
    command: &Res<Vec<String>>,
    ask: Ask,
    tools: Tools,
    meter: &mut Meter,
    model: &str,
) -> Answer {
    ask_claude(command, ask, tools, meter, model)
}

/// The reads Claude refused, from the result's `permission_denials`.
fn claude_denials(result: &Value) -> Vec<String> {
    result["permission_denials"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            let tool = d["tool_name"].as_str().unwrap_or("tool");
            let input = &d["tool_input"];
            let target = ["file_path", "path", "pattern"]
                .iter()
                .find_map(|k| input[*k].as_str())
                .unwrap_or("");
            format!("{tool} {target}").trim().to_owned()
        })
        .collect()
}

/// Usage observed for a single Claude invocation. Input includes cache reads and writes.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberUsage {
    pub model: String,
    pub usd: Option<f64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl MemberUsage {
    pub(crate) fn install_claude_call() -> Res<()> {
        crate::seams::install_claude_call(Box::new(CouncilClaudeCall))?;
        model_call::install_adapter(Box::new(CouncilModelCall))
    }
}

struct CouncilModelCall;

impl ModelCall for CouncilModelCall {
    fn call(&self, request: &Request<'_>) -> Result<Reply, Error> {
        match base::family_of(request.model) {
            base::Family::Google => return super::agy::named_call(request),
            base::Family::Anthropic => {}
            _ => return Err(Failure::new("model_unavailable", "unsupported named-model vendor").into()),
        }
        let mut command = base::resolve_command("AXIOM_CLAUDE_CMD", "claude")?;
        command.extend(["--json-schema".into(), request.schema.to_string()]);
        let call = crate::seams::ClaudeRequest {
            command,
            model: request.model.into(),
            prompt: request.prompt.into(),
            cwd: request.cwd.to_owned(),
            config_home: base::axiom_home()?,
            data_home: base::data_home()?,
            schema: request.schema.clone(),
            timeout: Duration::MAX,
        };
        let mut scope = ReadScope::new(&call.config_home, request.cwd);
        scope.files.push(request.packet.to_owned());
        let (output, usage) = crate::council::sandbox_guard::with_required_claude_review(&scope, || {
            crate::seams::claude_call()?.call(&call)
        })?;
        Ok(Reply { output, usage: json!({"model":usage.model,"usd":usage.usd,
            "input_tokens":usage.input_tokens,"output_tokens":usage.output_tokens}) })
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct ReportedTokens {
    input: bool,
    output: bool,
}

impl ReportedTokens {
    const BOTH: Self = Self {
        input: true,
        output: true,
    };

    fn from_usage(raw: &Value) -> Self {
        let input = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .any(|key| raw[key].as_u64().is_some());
        Self {
            input,
            output: raw["output_tokens"].as_u64().is_some(),
        }
    }

    fn include(&mut self, other: Self) {
        self.input |= other.input;
        self.output |= other.output;
    }
}

impl Meter {
    fn observe_assistant(&mut self, message: &Value, model: &str) -> bool {
        let id = message["id"].as_str().map(|id| format!("{}:{id}", self.runs));
        let raw = &message["usage"];
        let Some(usage) = usage::call_usage(raw) else {
            let id = self.call_id(id.as_deref());
            self.calls.entry(id).or_default();
            return false;
        };
        let model = message["model"].as_str().unwrap_or(model);
        let call = self.observe(id.as_deref(), model, usage);
        call.reported.include(ReportedTokens::from_usage(raw));
        true
    }

    fn run_totals(&self) -> (price::CallUsage, ReportedTokens) {
        let prefix = format!("{}:", self.runs);
        let mut totals = price::CallUsage::default();
        let mut fields = ReportedTokens::BOTH;
        let mut any = false;
        for (_, call) in self.calls.iter().filter(|(id, _)| id.starts_with(&prefix)) {
            any = true;
            totals.input += call.usage.input;
            totals.cache_read += call.usage.cache_read;
            totals.cache_write += call.usage.cache_write;
            totals.cache_write_1h += call.usage.cache_write_1h;
            totals.output += call.usage.output;
            fields.input &= call.reported.input;
            fields.output &= call.reported.output;
        }
        (totals, if any { fields } else { ReportedTokens::default() })
    }

    fn settle_result(&mut self, total: price::CallUsage, fields: ReportedTokens) {
        let (metered, reported) = self.run_totals();
        let mut delta = price::CallUsage::default();
        if fields.input && !reported.input {
            delta.input = total.input.saturating_sub(metered.input);
            delta.cache_read = total.cache_read.saturating_sub(metered.cache_read);
            delta.cache_write = total.cache_write.saturating_sub(metered.cache_write);
            delta.cache_write_1h = total.cache_write_1h
                .saturating_sub(metered.cache_write_1h)
                .min(delta.cache_write);
            if !delta.is_zero() {
                delta.fast = total.fast;
                delta.us_only = total.us_only;
                delta.non_standard_tier = total.non_standard_tier;
            }
        }
        delta.output = total.output.saturating_sub(metered.output);
        if !delta.is_zero() {
            self.observe(None, &self.model.clone(), delta).reported = ReportedTokens::BOTH;
        }
    }
}

struct CouncilClaudeCall;

impl crate::seams::ClaudeCall for CouncilClaudeCall {
    fn call(
        &self,
        request: &crate::seams::ClaudeRequest,
    ) -> Res<(serde_json::Value, crate::seams::CallUsage)> {
        let scope = ReadScope::new(&request.config_home, &request.cwd);
        let (value, usage, fields) = metered_claude_call(
            &Ok(request.command.clone()),
            &request.model,
            request.prompt.clone(),
            &scope,
            &request.schema,
            request.timeout,
            &request.data_home,
        )?;
        Ok((
            value,
            crate::seams::CallUsage {
                model: usage.model,
                usd: usage.usd.filter(|_| fields.input && fields.output),
                input_tokens: fields.input.then_some(usage.input_tokens),
                output_tokens: fields.output.then_some(usage.output_tokens),
            },
        ))
    }
}

/// Run one Claude invocation with tools disabled and validate its structured answer.
pub fn claude_call(
    command: &Res<Vec<String>>,
    model: &str,
    prompt: String,
    cwd: &Path,
    schema: &Value,
    timeout: Duration,
) -> Res<(Value, MemberUsage)> {
    let (scope, data_home) = crate::council::member_paths(cwd)?;
    claude_call_scoped(command, model, prompt, &scope, schema, timeout, &data_home)
}

pub(crate) fn claude_call_scoped(
    command: &Res<Vec<String>>,
    model: &str,
    prompt: String,
    scope: &ReadScope,
    schema: &Value,
    timeout: Duration,
    data_home: &Path,
) -> Res<(Value, MemberUsage)> {
    let (answer, usage, _) =
        metered_claude_call(command, model, prompt, scope, schema, timeout, data_home)?;
    Ok((answer, usage))
}

fn metered_claude_call(
    command: &Res<Vec<String>>,
    model: &str,
    prompt: String,
    scope: &ReadScope,
    schema: &Value,
    timeout: Duration,
    data_home: &Path,
) -> Res<(Value, MemberUsage, ReportedTokens)> {
    if let Err(error) = command {
        return Err(error.clone());
    }
    if command
        .as_ref()
        .is_ok_and(|argv| argv.is_empty() || argv[0].is_empty())
    {
        return Err(Failure::new("not_installed", "Claude command is empty"));
    }
    let mut meter = Meter::single_call();
    let stop = AtomicBool::new(false);
    let answer = ask_claude(
        command,
        Ask {
            prompt,
            cwd: &scope.cwd,
            readable: &[],
            schema,
            timeout,
            stop: &stop,
            raw_path: None,
            scope,
            data_home,
        },
        Tools::None,
        &mut meter,
        model,
    );
    let output = answer.output.ok_or_else(|| {
        Failure::new(
            "claude_call",
            answer.detail.unwrap_or_else(|| answer.status.word().into()),
        )
    })?;
    let (totals, mut fields) = meter.run_totals();
    fields.include(meter.closing_fields);
    let usd = (meter.priced()
        && price::usd(model, &price::CallUsage::default()).is_some())
    .then_some(meter.spent_usd);
    let usage = MemberUsage {
        model: model.to_owned(),
        usd,
        input_tokens: totals.context(),
        output_tokens: totals.output,
    };
    Ok((output, usage, fields))
}

fn ask_claude(
    command: &Res<Vec<String>>,
    mut ask: Ask,
    tools: Tools,
    meter: &mut Meter,
    model: &str,
) -> Answer {
    meter.model = model.to_owned();
    meter.runs += 1;
    meter.closing_fields = ReportedTokens::default();
    let result_id = format!("{}:result", meter.runs);
    let tokens_before = meter.tokens();
    let mut argv = match command {
        Ok(argv) => argv.clone(),
        Err(e) => return Answer::bad(Status::Missing, 0, e.message.clone()),
    };
    let configured = argv.len();
    let required_review = crate::council::sandbox_guard::claude_review_required();
    let tools = if required_review { Tools::ReadOnly } else { tools };
    let local = ask.cwd.join(".claude/settings.local.json");
    let local = (tools == Tools::ReadOnly && !required_review && local.is_file()).then_some(local);
    argv.extend(
        [
            "-p",
            "--model",
            model,
            "--output-format",
            "stream-json",
            "--verbose",
            "--strict-mcp-config",
            "--setting-sources",
            "local",
        ]
        .map(String::from),
    );
    match tools {
        Tools::None => argv.extend(["--tools".to_owned(), String::new()]),
        Tools::ReadOnly => {
            argv.extend(
                [
                    "--tools",
                    READ_ONLY_TOOLS,
                    "--allowedTools",
                    READ_ONLY_TOOLS,
                    "--restricted",
                ]
                .map(String::from),
            );
            if let Some(local) = &local {
                argv.extend(["--settings".into(), plain_path(local).to_string_lossy().into_owned()]);
            }
            if !required_review {
                deny_claude_siblings(&mut argv, &ask, "fable");
            }
        }
    }
    let child = match launch_member(Provider::Claude, &argv, configured, &ask, local.as_deref()) {
        Ok(child) => child,
        Err(e) => return Answer::bad(if e.kind == "not_installed" { Status::Missing } else { Status::Failed }, 0, e.to_string()),
    };
    let mut result: Option<Value> = None;
    let mut usage_in_this_run = false;
    let mut tool_results = ToolResults::default();
    let finished = run_process(
        child,
        Some(std::mem::take(&mut ask.prompt)),
        ask.timeout,
        "fable",
        &ask,
        &mut |line| {
            let Ok(event) = serde_json::from_slice::<Value>(line) else {
                return true;
            };
            if required_review {
                tool_results.observe(&event);
            }
            match event["type"].as_str() {
                Some("assistant") => {
                    usage_in_this_run |= meter.observe_assistant(&event["message"], model);
                }
                Some("result") => {
                    if let Some(total) = usage::call_usage(&event["usage"]) {
                        let fields = ReportedTokens::from_usage(&event["usage"]);
                        if usage_in_this_run {
                            meter.settle_result(total, fields);
                        } else {
                            usage_in_this_run = true;
                            meter.observe(Some(&result_id), model, total).reported = fields;
                        }
                        meter.closing_fields.include(fields);
                    }
                    result = Some(event);
                }
                _ => {}
            }
            !meter.broken
        },
    );
    let finished = match finished {
        Ok(f) => f,
        Err(e) => return spawn_failure(e),
    };
    if !usage_in_this_run {
        meter.observe_usage(Some(&result_id), model, None);
    }
    let raw = (!finished.stdout.is_empty())
        .then(|| String::from_utf8_lossy(&finished.stdout).into_owned());
    let tokens = meter.tokens() - tokens_before;
    let reply = result.as_ref().filter(|r| r["is_error"] != true);
    let mut answer = match finished.end {
        End::MeterBroken => Answer::bad(
            Status::Failed,
            tokens,
            "council ledger broken: usage could not be persisted",
        ),
        End::Timeout => Answer::bad(Status::Timeout, tokens, "timed out"),
        End::Stopped => Answer::bad(Status::Failed, tokens, "stopped"),
        End::Exited(_) => {
            if let Some(reply) = reply {
                let denied = claude_denials(reply);
                if let Some(detail) = tool_results.failure().filter(|_| denied.is_empty()) {
                    let mut answer = Answer::bad(Status::Failed, tokens, detail);
                    answer.raw = raw;
                    return answer;
                }
                let text = reply["result"].as_str().unwrap_or("");
                let value = reply.get("structured_output").filter(|value| !value.is_null()).cloned()
                    .or_else(|| json_in(text));
                let mut answer = checked(value, ask.schema, tokens, "fable");
                if !denied.is_empty() && answer.status == Status::Ok {
                    answer.status = Status::Failed;
                    answer.output = None;
                }
                let denied =
                    (!denied.is_empty()).then(|| format!("refused: {}", denied.join("; ")));
                answer.detail = match (answer.status, answer.detail.take()) {
                    (Status::Ok, _) => denied,
                    (_, detail) => {
                        let replied = if text.trim().is_empty() {
                            "it returned an empty reply".to_owned()
                        } else {
                            format!("it replied: {}", excerpt(text))
                        };
                        Some(
                            [detail, denied, Some(replied)]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                                .join("; "),
                        )
                    }
                };
                answer.raw = raw;
                return answer;
            }
            let text = match &result {
                Some(r) => r["result"].as_str().unwrap_or("").to_owned(),
                None => finished.stderr.clone(),
            };
            let status = if quota(&text) {
                Status::Quota
            } else {
                Status::Failed
            };
            let detail = if text.trim().is_empty() {
                tool_results.failure().unwrap_or("exited without a result").to_owned()
            } else {
                text
            };
            Answer::bad(status, tokens, detail)
        }
    };
    answer.raw = raw;
    answer
}

#[derive(Default)]
struct ToolResults {
    requests: HashSet<String>,
    empty: bool,
    errored: bool,
    usable: bool,
}

impl ToolResults {
    fn observe(&mut self, event: &Value) {
        let event_type = event["type"].as_str();
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            match (event_type, block["type"].as_str()) {
                (Some("assistant"), Some("tool_use")) => {
                    if READ_ONLY_TOOLS.split(',').any(|tool| block["name"] == tool) {
                        if let Some(id) = block["id"].as_str() {
                            self.requests.insert(id.into());
                        }
                    }
                }
                (Some("user"), Some("tool_result")) if block["tool_use_id"].as_str()
                    .is_some_and(|id| self.requests.contains(id)) => {
                    if block["is_error"] == true {
                        self.errored = true;
                        continue;
                    }
                    match &block["content"] {
                        Value::String(text) if !text.trim().is_empty() => self.usable = true,
                        Value::Array(parts) if parts.iter().any(|part| {
                            part["type"] == "image" || part["text"].as_str().is_some_and(|text| !text.trim().is_empty())
                        }) => self.usable = true,
                        _ => self.empty = true,
                    }
                }
                _ => {}
            }
        }
    }

    fn failure(&self) -> Option<&'static str> {
        if self.usable {
            None
        } else if self.errored {
            Some("Claude read tools returned errors or empty results for every request")
        } else if self.empty {
            Some("Claude read tools returned empty results for every request")
        } else if !self.requests.is_empty() {
            Some("Claude requested read tools but the CLI emitted no tool results")
        } else {
            None
        }
    }
}
