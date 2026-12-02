use crate::{
    base::{self, Failure, Res},
    codex::{self, AppServer, RunRequest},
    council,
    engine::budgets::{self, Role},
    modes::{
        context::{truncate_utf8, DEFAULT_CONTEXT_BYTES},
        plaza::router::{self, Router, Routing},
        providers::{Ask, Member, Provider, Reply},
        readonly::{ToolRequest, READ_TOOLS},
    },
    usage::pools,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub struct MemberCommands {
    pub claude: Res<Vec<String>>,
    pub agy: Res<Vec<String>>,
    pub codex: Res<Vec<String>>,
}
impl MemberCommands {
    pub fn from_env(home: &Path) -> Self {
        let codex = match codex::slots::load_runtime(home) {
            Ok(Some((runtime, _))) if !runtime.codex_command.is_empty() => {
                Ok(runtime.codex_command)
            }
            Ok(_) => base::resolve_command("AXIOM_CODEX_CMD", "codex"),
            Err(e) => Err(e),
        };
        Self {
            claude: base::resolve_command("AXIOM_CLAUDE_CMD", "claude"),
            agy: base::resolve_command("AXIOM_AGY_CMD", "agy"),
            codex,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationContext {
    pub config_home: PathBuf,
    pub cwd: PathBuf,
    pub slots_root: PathBuf,
    pub meter_root: PathBuf,
}

impl From<PathBuf> for InvocationContext {
    fn from(home: PathBuf) -> Self {
        Self {
            cwd: home.clone(),
            slots_root: home.clone(),
            meter_root: home.clone(),
            config_home: home,
        }
    }
}

pub struct ModelProvider {
    context: InvocationContext,
    cmds: MemberCommands,
}
impl ModelProvider {
    pub fn new(home: PathBuf) -> Self {
        Self::with_context(home.into())
    }
    pub fn with_context(context: InvocationContext) -> Self {
        let cmds = MemberCommands::from_env(&context.config_home);
        Self::with_context_and_commands(context, cmds)
    }
    pub fn with_commands(home: PathBuf, cmds: MemberCommands) -> Self {
        Self::with_context_and_commands(home.into(), cmds)
    }
    pub fn with_context_and_commands(context: InvocationContext, cmds: MemberCommands) -> Self {
        Self { context, cmds }
    }
    fn invoke(
        &self,
        member: Member,
        prompt: String,
        schema: Value,
        role: Role,
        store: &Path,
    ) -> Res<Value> {
        if self.context.meter_root != self.context.config_home {
            return Err(Failure::new(
                "unsupported",
                "split invocation metering requires the ledger-root budget interface",
            ));
        }
        let command = match member {
            Member::Opus | Member::Fable => &self.cmds.claude,
            Member::Argon => &self.cmds.agy,
            Member::Astra => &self.cmds.codex,
        };
        let command = command.as_ref().map_err(|e| {
            Failure::new("model_missing", format!("{}: {}", member.name(), e.message))
        })?;
        if command.is_empty() || command[0].is_empty() {
            return Err(Failure::new(
                "model_missing",
                format!("{} command is empty", member.name()),
            ));
        }
        let executable = Path::new(&command[0]);
        let found = if executable.is_absolute() || executable.components().count() > 1 {
            let path = if executable.is_absolute() {
                executable.to_path_buf()
            } else {
                self.context.cwd.join(executable)
            };
            path.is_file()
        } else {
            base::on_path(&command[0]).is_some()
        };
        if !found {
            return Err(Failure::new(
                "model_missing",
                format!("{} command not found: {}", member.name(), command[0]),
            ));
        }
        let model = match member {
            Member::Opus => "opus",
            Member::Fable => council::FABLE_MODEL,
            Member::Argon => council::ARGON_MODEL,
            Member::Astra => crate::base::models::ASTRA,
        };
        budgets::check_model(store, &self.context.meter_root, role, "modes", model)
            .map_err(map_error)?;
        let timeout = Duration::from_secs(180);
        let scope = base::proc::ReadScope::new(&self.context.config_home, &self.context.cwd);
        let (result, usd, input, output, tokens) = match member {
            Member::Opus | Member::Fable => {
                let (value, usage) = council::claude_call_scoped(
                    &Ok(command.clone()),
                    model,
                    prompt,
                    &scope,
                    &json!({"type":"object"}),
                    timeout,
                    &self.context.slots_root,
                )
                .map_err(map_error)?;
                let count = usage.input_tokens.saturating_add(usage.output_tokens);
                (
                    value,
                    usage.usd,
                    usage.input_tokens,
                    usage.output_tokens,
                    (count > 0 || usage.usd.is_some()).then_some(count),
                )
            }
            Member::Argon => {
                let path =
                    std::env::temp_dir().join(format!("axiom-modes-{}.json", base::unique()));
                std::fs::write(&path, schema.to_string())
                    .map_err(|e| Failure::new("io", e.to_string()))?;
                let reply = council::ask_agy_scoped(
                    &Ok(command.clone()),
                    &prompt,
                    &scope,
                    &schema,
                    &path,
                    timeout,
                    &AtomicBool::new(false),
                    &self.context.slots_root,
                );
                let _ = std::fs::remove_file(path);
                let tokens = (reply.tokens > 0
                    || reply.raw.as_deref().is_some_and(has_token_usage))
                .then_some(reply.tokens);
                if reply.status != council::Status::Ok {
                    if tokens.is_some() {
                        self.charge(store, role, model, None, 0, reply.tokens, tokens)?;
                    }
                    if let Some(pool) = pools::pool_for_model(model)
                        .filter(|_| reply.status == council::Status::Quota)
                    {
                        let now = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis()
                            .min(i64::MAX as u128) as i64;
                        let until = reply
                            .raw
                            .as_deref()
                            .and_then(reset_time)
                            .unwrap_or_else(|| now.saturating_add(3_600_000));
                        pools::mark_exhausted(
                            &self.context.meter_root,
                            pool,
                            until,
                            reply.detail.as_deref().unwrap_or("quota"),
                        )?;
                    }
                    return Err(status_error(
                        reply.status,
                        format!("{}: {}", member.name(), reply.detail.unwrap_or_default()),
                    ));
                }
                (
                    reply
                        .output
                        .ok_or_else(|| Failure::new("malformed_reply", "missing output"))?,
                    None,
                    0,
                    reply.tokens,
                    tokens,
                )
            }
            Member::Astra => {
                let scope = base::proc::ReadScope::new(&self.context.slots_root, &self.context.cwd);
                let server = AppServer::in_home(command.clone(), self.context.slots_root.clone())
                    .confined(Box::new(move |argv, args| council::sandbox_guard::launch_codex(argv, args, &scope)));
                let report = server
                    .run(&RunRequest {
                        brief: prompt,
                        cwd: self.context.cwd.to_string_lossy().into_owned(),
                        model: model.into(),
                        sandbox: "read-only".into(),
                        effort: None,
                        output_schema: Some(schema.clone()),
                        developer_instructions: Some(
                            "Use no tools; return the requested JSON only.".into(),
                        ),
                        timeout_s: timeout.as_secs(),
                        lean: true,
                        keep_plugins: vec![],
                        web_search: false,
                    })
                    .map_err(map_error)?;
                let usage = &report["usage"];
                let input = usage["inputTokens"].as_u64().unwrap_or(0);
                let mut output = usage["outputTokens"].as_u64().unwrap_or(0);
                let tokens = usage["totalTokens"]
                    .as_u64()
                    .or_else(|| (input + output > 0).then_some(input + output));
                if input == 0 && output == 0 {
                    output = tokens.unwrap_or(0);
                }
                if report["status"] != "completed" {
                    if tokens.is_some() {
                        self.charge(store, role, model, None, input, output, tokens)?;
                    }
                    return Err(map_error(Failure::new(
                        report["error"]["kind"].as_str().unwrap_or("model_failed"),
                        report["error"]["message"]
                            .as_str()
                            .unwrap_or("model failed"),
                    )));
                }
                (
                    report["structured_output"].clone(),
                    None,
                    input,
                    output,
                    tokens,
                )
            }
        };
        self.charge(store, role, model, usd, input, output, tokens)?;
        base::schema::validate(&schema, &result).map_err(|e| Failure::new("malformed_reply", e))?;
        Ok(json!({"value":result,"usd":usd,"tokens":tokens}))
    }
    fn charge(
        &self,
        store: &Path,
        role: Role,
        model: &str,
        usd: Option<f64>,
        input: u64,
        output: u64,
        tokens: Option<u64>,
    ) -> Res<()> {
        if tokens.is_some() {
            budgets::record_model(
                store, &self.context.meter_root, role, model, usd, input, output, "modes",
            )?;
        } else {
            let receipt = json!({"model": model, "usd": usd, "usage_unknown": true,
                "input_tokens": null, "cached_input_tokens": null, "uncached_input_tokens": null,
                "output_tokens": null, "unpriced_tokens": null});
            budgets::record_receipt(store, role, &receipt, "modes")?;
            pools::charge(&self.context.meter_root, model, None, usd, "modes")?;
        }
        Ok(())
    }
}
fn reset_time(raw: &str) -> Option<i64> {
    fn find(value: &Value) -> Option<i64> {
        match value {
            Value::Object(map) => {
                for key in [
                    "until_ms",
                    "reset_at_ms",
                    "resetAtMs",
                    "reset_at",
                    "resetAt",
                ] {
                    if let Some(n) = map.get(key).and_then(Value::as_i64) {
                        return Some(if key.ends_with("_ms") || key.ends_with("Ms") {
                            n
                        } else {
                            n.saturating_mul(1000)
                        });
                    }
                }
                map.values().find_map(find)
            }
            Value::Array(values) => values.iter().find_map(find),
            _ => None,
        }
    }
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| find(&v))
}
fn has_token_usage(raw: &str) -> bool {
    fn found(value: &Value) -> bool {
        match value {
            Value::Object(map) => map.iter().any(|(k, v)| {
                ([
                    "totalTokenCount",
                    "total_tokens",
                    "totalTokens",
                    "promptTokenCount",
                    "input_tokens",
                    "inputTokens",
                    "candidatesTokenCount",
                    "output_tokens",
                    "outputTokens",
                ]
                .contains(&k.as_str())
                    && v.as_u64().is_some())
                    || found(v)
            }),
            Value::Array(values) => values.iter().any(found),
            _ => false,
        }
    }
    serde_json::from_str::<Value>(raw).is_ok_and(|value| found(&value))
}
fn status_error(status: council::Status, detail: String) -> Failure {
    let kind = match status {
        council::Status::Missing => "model_missing",
        council::Status::Quota => "quota_exhausted",
        council::Status::BudgetCut => "budget_exceeded",
        council::Status::Malformed => "malformed_reply",
        _ => "model_failed",
    };
    Failure::new(kind, detail)
}
fn map_error(e: Failure) -> Failure {
    let msg = format!("{} {}", e.kind, e.message).to_lowercase();
    let kind = if e.kind == "pool_exhausted"
        || msg.contains("quota")
        || msg.contains("rate limit")
        || msg.contains("rate-limit")
        || msg.contains("usage limit")
        || msg.contains("session limit")
        || msg.contains("credit balance")
        || msg.contains("resource exhausted")
        || msg.contains("resource_exhausted")
        || msg.contains("429")
    {
        "quota_exhausted"
    } else if e.kind == "budget_exceeded" || e.kind == "token_cap" {
        "budget_exceeded"
    } else if msg.contains("malformed")
        || msg.contains("schema")
        || msg.contains("json")
        || msg.contains("structured_output")
        || (e.kind == "claude_call"
            && (msg.contains("required")
                || msg.contains("expected")
                || msg.contains("additional property")))
    {
        "malformed_reply"
    } else if e.kind == "unavailable" {
        "model_failed"
    } else {
        return e;
    };
    Failure::new(kind, e.message)
}
pub(crate) fn reply_schema() -> Value {
    json!({"type":"object","required":["text","tool_requests"],"additionalProperties":false,
        "properties":{
            "text":{"type":"string"},
            "tool_requests":{"type":"array","items":{
                "type":"object","required":["tool","args"],"additionalProperties":false,
                "properties":{
                    "tool":{"type":"string"},
                    "args":{"type":"object","properties":{
                        "path":{"type":"string"},"query":{"type":"string"},"project":{"type":"string"},
                        "limit":{"type":"integer"},"id":{"type":"integer"}
                    }}
                }
            }}
        }
    })
}
impl Provider for ModelProvider {
    fn ask(&self, ask: &Ask) -> Res<Reply> {
        let allowed: Vec<_> = ask
            .tools
            .iter()
            .filter(|t| READ_TOOLS.contains(&t.as_str()))
            .cloned()
            .collect();
        let prompt = format!("Reply as {}. Return JSON with text and tool_requests. Request only these read-only tools: {}. Never execute tools yourself.\nContext:\n{}\nUser:\n{}", ask.member.name(), allowed.join(", "), truncate_utf8(&ask.context, DEFAULT_CONTEXT_BYTES), ask.prompt);
        let config_home = &self.context.config_home;
        let store = match crate::modes::runs::load_session(config_home, &ask.session) {
            Ok(session) => match session.project {
                Some(project) => crate::orch::store_for(config_home, &base::slug_for_dir(&project))?,
                None => config_home.join("modes"),
            },
            Err(e) if e.kind == "not_found" => config_home.join("modes"),
            Err(e) => return Err(e),
        };
        let role = if ask.member == Member::Opus {
            Role::Core
        } else {
            Role::CouncilMember
        };
        let result = self.invoke(ask.member, prompt, reply_schema(), role, &store)?;
        let value = &result["value"];
        let requests: Vec<ToolRequest> = serde_json::from_value(value["tool_requests"].clone())
            .map_err(|e| Failure::new("malformed_reply", e.to_string()))?;
        if requests.len() > crate::modes::providers::MAX_CALLS_PER_TURN
            || requests.iter().any(|r| !allowed.contains(&r.tool))
        {
            return Err(Failure::new(
                "malformed_reply",
                "invalid or excessive tool requests",
            ));
        }
        Ok(Reply {
            text: value["text"].as_str().unwrap_or_default().into(),
            tool_requests: requests,
            cost_usd: result["usd"].as_f64(),
            tokens: result["tokens"].as_u64(),
        })
    }
}
pub struct ModelRouter {
    provider: ModelProvider,
}
impl ModelRouter {
    pub fn new(home: PathBuf) -> Self {
        Self::with_context(home.into())
    }
    pub fn with_context(context: InvocationContext) -> Self {
        Self {
            provider: ModelProvider::with_context(context),
        }
    }
    pub fn with_commands(home: PathBuf, cmds: MemberCommands) -> Self {
        Self::with_context_and_commands(home.into(), cmds)
    }
    pub fn with_context_and_commands(context: InvocationContext, cmds: MemberCommands) -> Self {
        Self {
            provider: ModelProvider::with_context_and_commands(context, cmds),
        }
    }
}
impl Router for ModelRouter {
    fn route(&self, text: &str, context: &str) -> Res<Routing> {
        let schema = json!({"type":"object","required":["picks"],"additionalProperties":false,"properties":{"picks":{"type":"array","items":{"type":"object","required":["member","reason"],"additionalProperties":false,"properties":{"member":{"type":"string","enum":["opus","astra","fable","argon"]},"reason":{"type":"string"}}}},"note":{"type":"string"}}});
        let prompt = format!("Route the request to at most three distinct members (opus, astra, fable, argon). Return JSON with picks (member and reason) and optional note.\nContext:\n{}\nRequest:\n{}", truncate_utf8(context, DEFAULT_CONTEXT_BYTES), text);
        let value = self.provider.invoke(
            Member::Opus,
            prompt,
            schema,
            Role::Dispatcher,
            &self.provider.context.config_home.join("modes"),
        )?;
        router::parse_routing(&value["value"])
            .map_err(|e| Failure::new("malformed_reply", e.message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modes::Mode;

    fn test_python() -> String {
        std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| {
            let names = if cfg!(windows) {
                ["python", "python3"]
            } else {
                ["python3", "python"]
            };
            names
                .into_iter()
                .find(|p| {
                    crate::base::proc::cmd(p)
                        .arg("--version")
                        .output()
                        .is_ok_and(|o| o.status.success())
                })
                .unwrap()
                .into()
        })
    }

    fn fake_commands(script: &Path) -> MemberCommands {
        let cmd = Ok(vec![
            test_python(),
            "-I".into(),
            script.to_string_lossy().into_owned(),
        ]);
        MemberCommands {
            claude: cmd.clone(),
            agy: cmd.clone(),
            codex: cmd,
        }
    }

    fn sample_ask(member: Member) -> Ask {
        Ask {
            member,
            mode: Mode::Chat,
            session: "a2a-test".into(),
            prompt: "hello".into(),
            context: "context".into(),
            tools: vec![],
        }
    }

    #[test]
    fn provider_and_router_accept_independent_invocation_paths() {
        let home = tempfile::tempdir().unwrap();
        let ctx = InvocationContext {
            config_home: home.path().join("config"),
            cwd: home.path().join("cwd"),
            slots_root: home.path().join("slots"),
            meter_root: home.path().join("meter"),
        };
        let commands = || MemberCommands {
            claude: Ok(vec![]),
            agy: Ok(vec![]),
            codex: Ok(vec![]),
        };
        let provider = ModelProvider::with_context_and_commands(ctx.clone(), commands());
        let router = ModelRouter::with_context_and_commands(ctx.clone(), commands());
        assert_eq!(
            provider.context, ctx, "A2a: provider retains distinct invocation paths"
        );
        assert_eq!(
            router.provider.context, ctx, "A2a: router forwards distinct invocation paths"
        );
        assert_eq!(
            ModelProvider::new(home.path().to_owned()).context,
            InvocationContext::from(home.path().to_owned())
        );
    }

    #[test]
    fn split_meter_root_invocation_fails_with_unsupported_without_writing_home() {
        let dir = tempfile::tempdir().unwrap();
        let config_home = dir.path().join("config");
        let cwd = dir.path().join("cwd");
        let slots_root = dir.path().join("slots");
        let meter_root = dir.path().join("meter");
        std::fs::create_dir_all(&config_home).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let marker = dir.path().join("ran.txt");
        let script = dir.path().join("fake.py");
        std::fs::write(
            &script,
            format!(
                "import json, pathlib\npathlib.Path({:?}).write_text('ran')\nprint(json.dumps({{'type':'result','result':json.dumps({{'text':'ok','tool_requests':[]}})}}))\n",
                marker.to_string_lossy()
            ),
        )
        .unwrap();
        let ctx = InvocationContext {
            config_home: config_home.clone(),
            cwd,
            slots_root,
            meter_root: meter_root.clone(),
        };
        let provider = ModelProvider::with_context_and_commands(ctx.clone(), fake_commands(&script));
        let err = provider.ask(&sample_ask(Member::Opus)).unwrap_err();
        assert_eq!(
            err.kind, "unsupported",
            "A2a: split meter_root must fail with unsupported until ledger-root budgets land, got {err:?}"
        );
        let router = ModelRouter::with_context_and_commands(ctx, fake_commands(&script));
        let route_err = router.route("hello", "").unwrap_err();
        assert_eq!(
            route_err.kind, "unsupported",
            "A2a: router with split meter_root must fail with unsupported, got {route_err:?}"
        );
        assert!(!marker.exists(), "A2a: split meter_root must refuse before spawning CLI");
        assert!(!config_home.join("modes").exists(), "A2a: split meter_root must not write to config_home");
        assert!(!meter_root.exists(), "A2a: split meter_root must not write partial state to meter_root");
    }

    #[test]
    fn default_and_split_cwd_contexts_invoke_fake_cli_normally() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let ask_script = dir.path().join("ask.py");
        std::fs::write(
            &ask_script,
            "import json, os\nprint(json.dumps({'type':'result','result':json.dumps({'text':os.getcwd(),'tool_requests':[]}),'usage':{'input_tokens':11,'output_tokens':4}}))\n",
        )
        .unwrap();
        let assert_staged_cwd = |reported: &str, expected: &Path| {
            let cwd = Path::new(reported);
            assert!(
                cwd.starts_with(home.join("sandbox")) && cwd.file_name() == expected.file_name(),
                "A2a: expected a staged copy of {}, got {reported}", expected.display()
            );
            assert!(!cwd.exists(), "the sandbox must release its staging directory");
        };
        let default_reply = ModelProvider::with_commands(home.clone(), fake_commands(&ask_script))
            .ask(&sample_ask(Member::Opus))
            .unwrap();
        assert_eq!(default_reply.tokens, Some(15));
        assert_staged_cwd(&default_reply.text, &home);
        let split_ctx = InvocationContext {
            config_home: home.clone(),
            cwd: work.clone(),
            slots_root: dir.path().join("slots"),
            meter_root: home.clone(),
        };
        let split_reply = ModelProvider::with_context_and_commands(split_ctx, fake_commands(&ask_script))
            .ask(&sample_ask(Member::Opus))
            .unwrap();
        assert_eq!(split_reply.tokens, Some(15));
        assert_staged_cwd(&split_reply.text, &work);
        let route_script = dir.path().join("route.py");
        std::fs::write(
            &route_script,
            "import json\nprint(json.dumps({'type':'result','result':json.dumps({'picks':[{'member':'opus','reason':'default'}]})}))\n",
        )
        .unwrap();
        let routing = ModelRouter::with_commands(home, fake_commands(&route_script))
            .route("hello", "")
            .unwrap();
        assert_eq!(routing.picks.len(), 1);
        assert_eq!(routing.picks[0].member, Member::Opus);
    }
}
