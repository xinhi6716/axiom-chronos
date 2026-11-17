use super::{claude_usd, invoke_claude};
use crate::{base::Res, seams::{self, CallUsage, ClaudeCall, ClaudeRequest}};
use serde_json::Value;

struct CouncilClaude;

impl super::super::Setup {
    pub(crate) fn install_claude_adapter() -> Res<()> {
        seams::install_claude_call(Box::new(CouncilClaude))
    }
}

impl ClaudeCall for CouncilClaude {
    fn call(&self, request: &ClaudeRequest) -> Res<(Value, CallUsage)> {
        let (output, meter, raw) = invoke_claude(
            &Ok(request.command.clone()),
            &request.model,
            request.prompt.clone(),
            &request.cwd,
            &request.schema,
            request.timeout,
        )?;
        let (input, output_count) = reported_counts(raw.as_deref().unwrap_or_default());
        Ok((output, CallUsage {
            model: request.model.clone(),
            usd: if input && output_count { claude_usd(&meter, &request.model) } else { None },
            input_tokens: input.then(|| meter.calls.values().map(|call| call.usage.context()).sum()),
            output_tokens: output_count.then(|| meter.output_tokens()),
        }))
    }
}

fn reported_counts(raw: &str) -> (bool, bool) {
    let mut calls = Vec::new();
    let mut result = None;
    for event in raw.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        let usage = match event["type"].as_str() {
            Some("assistant") => &event["message"]["usage"],
            Some("result") => &event["usage"],
            _ => continue,
        };
        if crate::usage::call_usage(usage).is_none() {
            continue;
        }
        let counts = (usage["input_tokens"].is_u64(), usage["output_tokens"].is_u64());
        if event["type"] == "result" {
            result = Some(counts);
        } else {
            calls.push(counts);
        }
    }
    if calls.is_empty() {
        result.unwrap_or_default()
    } else {
        (calls.iter().all(|c| c.0), result.is_some_and(|c| c.1) || calls.iter().all(|c| c.1))
    }
}
