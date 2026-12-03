use super::Clock;
use crate::base::{self, Failure, Res};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const BRIDGE: &str = "mcp__plugin_chronos_bridge__";
pub const TOOLS: [&str; 14] = [
    "Agent",
    "Read",
    "Glob",
    "Grep",
    "mcp__plugin_chronos_bridge__codex_run",
    "mcp__plugin_chronos_bridge__run_on_linux",
    "mcp__plugin_chronos_bridge__orch",
    "mcp__plugin_chronos_bridge__memory_record",
    "mcp__plugin_chronos_bridge__memory_search",
    "mcp__plugin_chronos_bridge__memory_get",
    "mcp__plugin_chronos_bridge__graph_explore",
    "mcp__plugin_chronos_bridge__memory_digest",
    "mcp__plugin_chronos_bridge__goal",
    "mcp__plugin_chronos_bridge__bridge_status",
];

pub struct Config {
    pub claude: Res<Vec<String>>,
    pub home: PathBuf,
    pub bin: PathBuf,
    pub clock: Clock,
}
impl Config {
    #[track_caller]
    pub fn from_env() -> Res<Self> {
        Ok(Self::with_home(base::axiom_home()?))
    }

    pub fn with_home(home: PathBuf) -> Self {
        Self {
            claude: base::resolve_command("AXIOM_CLAUDE_CMD", "claude"),
            home,
            bin: std::env::current_exe().unwrap_or_default(),
            clock: Clock::system(),
        }
    }
}
pub fn command(
    config: &Config,
    plugin_dir: &Path,
    max_turns: Option<u32>,
    graph: bool,
) -> Res<Vec<String>> {
    command_with_model(config, plugin_dir, max_turns, graph, "opus")
}

pub fn command_with_model(config: &Config, plugin_dir: &Path, max_turns: Option<u32>, _graph: bool, model: &str) -> Res<Vec<String>> {
    let mut cmd = config.claude.clone().map_err(|e| {
        if e.kind == "not_installed" {
            Failure::new(
                "not_installed",
                "claude is not on PATH; install Claude Code and sign in with `claude`",
            )
        } else {
            e
        }
    })?;
    cmd.extend([
        "-p".into(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--plugin-dir".into(),
        plugin_dir.to_string_lossy().into_owned(),
        "--setting-sources".into(),
        "local".into(),
        "--add-dir".into(),
        config.home.to_string_lossy().into_owned(),
        // File edits are scoped to the project and --add-dir; the plugin hook still vets writes.
        "--permission-mode".into(),
        "acceptEdits".into(),
        "--permission-prompts".into(),
        "none".into(),
        "--allowedTools".into(),
        TOOLS.join(","),
        "--disallowedTools".into(),
        "Bash,PowerShell,ScheduleWakeup,CronCreate".into(),
        "--model".into(),
        model.into(),
    ]);
    if let Some(n) = max_turns {
        cmd.extend(["--max-turns".into(), n.to_string()]);
    }
    Ok(cmd)
}
pub fn user_message(text: &str) -> String {
    format!(
        "{}\n",
        json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":text}]}})
    )
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn short(s: &str) -> String {
    s.chars().take(100).collect()
}
fn line(out: &mut dyn Write, depth: usize, text: &str) {
    let _ = writeln!(out, "{}{text}", "  ".repeat(depth));
    let _ = out.flush();
}
fn agent_name(args: &Value) -> &str {
    args["subagent_type"].as_str().unwrap_or("agent")
}
fn codex_role(args: &Value) -> &str {
    args["role"]
        .as_str()
        .filter(|x| !x.is_empty())
        .or_else(|| args["model"].as_str())
        .unwrap_or("None")
}
fn brief_file_goal(args: &Value) -> Option<String> {
    let file = s(&args["brief_file"]);
    if file.is_empty() {
        return None;
    }
    let path = Path::new(s(&args["cwd"])).join(file);
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(16 << 10)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("GOAL") {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                let goal = rest.trim();
                return if goal.is_empty() {
                    lines
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .map(str::to_owned)
                } else {
                    Some(goal.to_owned())
                };
            }
        }
    }
    None
}
/// The one-line progress label for a tool call, or None for tools that are not shown.
pub fn tool_label(name: &str, args: &Value) -> Option<String> {
    if name == "Agent" {
        Some(format!(
            "> {}: {}",
            agent_name(args),
            s(&args["description"])
        ))
    } else if let Some(tool) = name.strip_prefix(BRIDGE) {
        if tool == "codex_run" {
            let brief = s(&args["brief"]);
            let file_goal = if brief.is_empty() {
                brief_file_goal(args)
            } else {
                None
            };
            let label = brief
                .lines()
                .find_map(|l| {
                    l.strip_prefix("GOAL")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| {
                    brief
                        .lines()
                        .map(str::trim)
                        .find(|l| !l.is_empty() && *l != "GOAL")
                })
                .or(file_goal.as_deref())
                .unwrap_or("(no brief)");
            Some(format!("- codex {}: {}", codex_role(args), short(label)))
        } else if tool == "orch" {
            let args = args["args"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            Some(format!("- orch {}", short(&args)))
        } else {
            Some(format!("- {tool}"))
        }
    } else if name == "Bash" {
        Some(format!("- $ {}", short(s(&args["command"]))))
    } else {
        None
    }
}
/// The text of a tool_result content field, which is a string or a list of text blocks.
pub fn content_text(content: &Value) -> Option<String> {
    if let Some(text) = content.as_str() {
        Some(text.to_string())
    } else {
        content.as_array().map(|a| {
            a.iter()
                .filter(|x| s(&x["type"]) == "text")
                .map(|x| s(&x["text"]))
                .collect::<String>()
        })
    }
}

pub(super) fn permission_denial(event: &Value) -> Option<String> {
    if event["type"] == "system" && event["subtype"] == "permission_denied" {
        let tool = event["tool_name"].as_str().unwrap_or("tool");
        let message = event["message"].as_str().unwrap_or("permission denied");
        let message = message.split_once("What required approval: ").map_or(message, |(_, detail)| detail);
        return Some(format!("{tool}: {message}").chars().take(300).collect());
    }
    // Older or nested streams may report a denial only on the result. Omit tool inputs.
    if event["type"] == "result" {
        let tool = event["permission_denials"].as_array()?.last()?["tool_name"]
            .as_str().unwrap_or("tool");
        return Some(format!("{tool}: permission denied").chars().take(300).collect());
    }
    None
}
pub(crate) use crate::base::comma;
#[derive(Default)]
pub struct Renderer {
    result: Option<Value>,
    agents: BTreeMap<String, String>,
    calls: BTreeMap<String, (String, usize)>,
    usage: BTreeMap<String, [Option<u64>; 3]>,
    missing_usage: usize,
}
impl Renderer {
    pub(super) fn is_error(&self) -> bool {
        self.result
            .as_ref()
            .and_then(|v| v["is_error"].as_bool())
            .unwrap_or(false)
    }
    pub fn new() -> Self {
        Self::default()
    }
    pub fn event(&mut self, event: &Value, out: &mut dyn Write) {
        self.event_with_owner(event, out, |_, _| Ok(())).expect("plain renderer has no fallible callback");
    }
    pub(super) fn event_with_owner(
        &mut self,
        event: &Value,
        out: &mut dyn Write,
        mut before_owner: impl FnMut(&str, &mut dyn Write) -> Res<()>,
    ) -> Res<()> {
        match s(&event["type"]) {
            "system" if s(&event["subtype"]) == "init" => {
                let bridge = event["mcp_servers"]
                    .as_array()
                    .and_then(|a| a.iter().find(|v| s(&v["name"]) == "plugin:chronos:bridge"));
                let status = bridge.map(|v| s(&v["status"])).unwrap_or("missing");
                if status != "connected" {
                    line(out, 0, &format!("! the plugin:chronos:bridge MCP server is {status}; run `axiom doctor`"));
                }
            }
            "assistant" => {
                let depth = usize::from(!event["parent_tool_use_id"].is_null());
                if let Some(blocks) = event["message"]["content"].as_array() {
                    for b in blocks {
                        if s(&b["type"]) != "tool_use" {
                            continue;
                        }
                        let name = s(&b["name"]);
                        let args = &b["input"];
                        let id = s(&b["id"]).to_string();
                        if name == "Agent" {
                            self.agents.insert(id, agent_name(args).into());
                        } else if name == format!("{BRIDGE}codex_run") {
                            self.calls.insert(id, (codex_role(args).into(), depth));
                        }
                        if let Some(text) = tool_label(name, args) {
                            line(out, depth, &text);
                        }
                    }
                }
            }
            "user" => {
                if let Some(blocks) = event["message"]["content"].as_array() {
                    for b in blocks {
                        if s(&b["type"]) != "tool_result" {
                            continue;
                        }
                        let id = s(&b["tool_use_id"]);
                        if let Some(agent) = self.agents.remove(id) {
                            line(out, 0, &format!("< {agent} finished"));
                            if agent == "chronos:narrator" {
                                if let Some(text) = content_text(&b["content"]) {
                                    before_owner(&text, out)?;
                                    let _ = write!(out, "\n{text}\n\n");
                                    let _ = out.flush();
                                }
                            }
                        }
                        if let Some((role, depth)) = self.calls.get(id).cloned() {
                            self.codex_result(b, &role, depth, out);
                        }
                    }
                }
            }
            "result" => {
                self.result = Some(event.clone());
                before_owner(s(&event["result"]), out)?;
                let _ = write!(out, "\n{}\n", s(&event["result"]));
            }
            _ => {}
        }
        Ok(())
    }
    fn codex_result(&mut self, block: &Value, role: &str, depth: usize, out: &mut dyn Write) {
        let Some(text) = content_text(&block["content"]) else {
            return;
        };
        let Ok(report) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        let cov = report["structured_output"]
            .get("coverage")
            .filter(|v| v.is_object())
            .or_else(|| report.get("coverage"));
        if let Some(c) = cov {
            if let (Some(read), Some(not)) = (c["read"].as_array(), c["not_read"].as_array()) {
                let fmt = |v: &Vec<Value>| {
                    let t = v
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ");
                    if t.is_empty() {
                        "(none)".to_string()
                    } else {
                        t
                    }
                };
                line(out, depth + 1, &format!("astra read: {}", fmt(read)));
                line(out, depth + 1, &format!("astra did not read: {}", fmt(not)));
            }
        }
        if let Some(u) = report["usage"].as_object() {
            let model = report["model"]
                .as_str()
                .filter(|x| !x.is_empty())
                .unwrap_or(role);
            let totals = self.usage.entry(model.into()).or_insert([Some(0); 3]);
            for (total, key) in totals.iter_mut().zip(["inputTokens", "cachedInputTokens", "outputTokens"]) {
                *total = total.and_then(|n| n.checked_add(u.get(key)?.as_u64()?));
            }
        } else {
            self.missing_usage += 1;
        }
    }
    pub fn summary(&self, out: &mut dyn Write) {
        if let Some(result) = &self.result {
            let duration = result["duration_ms"].as_f64().map_or_else(
                || "duration unknown".into(), |ms| format!("{:.0}s", ms / 1000.0));
            let cost = |value: &Value| value.as_f64().filter(|n| *n >= 0.0)
                .map_or_else(|| "cost unknown".into(), |n| format!("${n:.2}"));
            let models = result["modelUsage"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| format!("{k} {}", cost(&v["costUSD"])))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "\n{duration} · {}{}",
                cost(&result["total_cost_usd"]),
                if models.is_empty() {
                    String::new()
                } else {
                    format!(" ({models})")
                }
            );
        }
        if !self.usage.is_empty() || self.missing_usage > 0 {
            let totals = self
                .usage
                .iter()
                .map(|(m, fields)| {
                    let [i, c, o] = fields.map(|n| n.map_or_else(|| "unknown".into(), comma));
                    format!(
                        "{m} {i} in ({c} cached) / {o} out"
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let totals = if totals.is_empty() {
                "none reported"
            } else {
                &totals
            };
            let note = if self.missing_usage == 0 {
                String::new()
            } else {
                let plural = if self.missing_usage == 1 { "" } else { "s" };
                format!(" ({} run{plural} reported no usage)", self.missing_usage)
            };
            let _ = writeln!(out, "codex tokens: {totals}{note}");
        }
    }
}
