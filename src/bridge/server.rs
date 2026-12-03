use crate::base::{self, Failure, Res};
use crate::codex::AppServer;
use crate::{council, goal, provenance};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
};

mod jobs;

pub struct Config {
    pub data_home: Option<PathBuf>,
    pub codex: Res<Vec<String>>,
    pub wsl: Option<Vec<String>>,
    pub on_windows: bool,
}
impl Config {
    #[track_caller]
    pub fn from_env() -> Res<Self> {
        Ok(Self::from_home(Some(base::data_home()?)))
    }
    pub fn from_home(data_home: Option<PathBuf>) -> Self {
        let codex = if std::env::var_os("AXIOM_CODEX_CMD").is_some_and(|v| !v.is_empty()) {
            base::resolve_command("AXIOM_CODEX_CMD", "codex")
        } else {
            data_home.as_deref().map(crate::codex::slots::load_runtime).transpose()
                .map(|saved| saved.flatten())
                .and_then(|saved| match saved {
                    Some((runtime, _)) if !runtime.codex_command.is_empty() => Ok(runtime.codex_command),
                    _ => base::resolve_command("AXIOM_CODEX_CMD", "codex"),
                })
        };
        Self {
            data_home,
            codex,
            wsl: base::resolve_command("AXIOM_WSL_CMD", "wsl.exe").ok(),
            on_windows: cfg!(windows),
        }
    }
}
pub struct Bridge {
    pub config: Config,
    codex: Mutex<Option<Arc<AppServer>>>,
    client_version: OnceLock<String>,
    recorded: Mutex<HashSet<String>>,
    project_cwds: Mutex<HashMap<String, PathBuf>>,
    council: Option<council::Setup>,
    council_running: AtomicBool,
    council_stop: AtomicBool,
}
impl Bridge {
    pub fn new(config: Config) -> Self {
        crate::council::sandbox_guard::install_codex_launcher();
        Self {
            config,
            codex: Mutex::new(None),
            client_version: OnceLock::new(),
            recorded: Mutex::new(HashSet::new()),
            project_cwds: Mutex::new(HashMap::new()),
            council: None,
            council_running: AtomicBool::new(false),
            council_stop: AtomicBool::new(false),
        }
    }
    /// Offers the `council` tool. Only a session launched with the switch gets here.
    pub fn with_council(mut self, setup: council::Setup) -> Self {
        self.council = Some(setup);
        self
    }
    pub fn council_setup(&self) -> Option<&council::Setup> {
        self.council.as_ref()
    }
    pub fn council_flags(&self) -> (&AtomicBool, &AtomicBool) {
        (&self.council_running, &self.council_stop)
    }
    /// The tools this session is served: the fixed list, plus the council when opted in.
    pub fn tool_list(&self) -> Value {
        let mut list = tools();
        if self.council.is_some() {
            list.as_array_mut()
                .unwrap()
                .push(super::council_tool::descriptor());
        }
        if self.client_version.get().is_some() {
            jobs::describe(&mut list);
        }
        list
    }
    pub fn codex(&self) -> Res<Arc<AppServer>> {
        let mut lock = self.codex.lock().unwrap_or_else(|e| e.into_inner());
        if lock.is_none() {
            let command = self.config.codex.clone()?;
            let server = match &self.config.data_home {
                Some(home) => AppServer::in_home(command, home.clone()),
                None => AppServer::new(command),
            };
            *lock = Some(Arc::new(server));
        }
        Ok(lock.as_ref().unwrap().clone())
    }
    pub fn home(&self) -> Res<&Path> {
        self.config
            .data_home
            .as_deref()
            .ok_or_else(|| Failure::new("config", "data home is not configured"))
    }
    pub fn note_project_cwd(&self, project: &str, cwd: &str) {
        if !project.is_empty() && !cwd.is_empty() {
            self.project_cwds
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(project.into(), cwd.into());
        }
    }
    pub fn project_cwd(&self, project: &str) -> Option<PathBuf> {
        self.project_cwds
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(project)
            .cloned()
    }
    pub fn running(&self) -> bool {
        self.codex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(false, |c| c.alive())
    }
    /// The handshake names the Claude Code that started this process; a hook has no such source.
    pub fn note_client(&self, params: &Value) {
        if params.pointer("/clientInfo/name").and_then(Value::as_str) == Some("claude-code") {
            if let Some(version) = params
                .pointer("/clientInfo/version")
                .and_then(Value::as_str)
            {
                let _ = self.client_version.set(version.to_owned());
            }
        }
    }
    /// A wish must declare its mode with the goal tool before anything is dispatched, so the
    /// first goal call of a run sees the project as the workers will find it.
    pub fn record_provenance(&self, home: &Path, session: &str) -> Res<()> {
        let mut recorded = self.recorded.lock().unwrap_or_else(|e| e.into_inner());
        let Some(goal) = goal::load(home, session)? else {
            return Ok(());
        };
        if recorded.contains(session) && !goal.provenance.is_empty() {
            return Ok(());
        }
        let block = provenance::inherited().unwrap_or_else(|| {
            let plugin = std::env::var_os("CLAUDE_PLUGIN_ROOT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from);
            let binary = std::env::current_exe().ok();
            provenance::collect(provenance::Sources {
                binary: binary.as_deref(),
                plugin: plugin.as_deref(),
                claude: self.client_version.get().cloned(),
                codex: self.config.codex.as_deref().ok(),
                project: goal.cwd.as_deref().map(Path::new),
            })
            .to_value()
        });
        goal::add_provenance(home, session, block)?;
        recorded.insert(session.to_owned());
        Ok(())
    }
    pub fn cancel(&self) {
        self.council_stop.store(true, Ordering::SeqCst);
        if let Some(c) = self
            .codex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            c.cancel_all();
        }
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        if let Some(c) = self
            .codex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            c.close();
        }
    }
}
pub fn tools() -> Value {
    let mut v: Value = serde_json::from_str(DESCRIPTORS).unwrap();
    for tool in v.as_array_mut().unwrap() {
        match tool["name"].as_str().unwrap() {
            "codex_run" => {
                tool["inputSchema"]["required"] = json!(["cwd"]);
                for name in ["project", "unit", "save_to", "stage", "track", "brief_file"] {
                    tool["inputSchema"]["properties"][name] = json!({"type":"string"});
                }
                tool["inputSchema"]["properties"]["cycle"] = json!({"type":"boolean"});
            }
            "memory_record" => {
                let schema = &mut tool["inputSchema"];
                schema["properties"]["mode"] = json!({"type":"string","enum":["unit","source"],"default":"unit"});
                schema["properties"]["nodes"] = json!({"type":"array","items":{"type":"object","properties":{"key":{"type":"string"},"kind":{"type":"string"},"label":{"type":"string"},"summary":{"type":"string"},"attrs":{},"entry_id":{"type":["integer","null"]},"state":{"type":"string"}},"required":["key","kind","label","summary","attrs","state"]}});
                schema["properties"]["links"] = json!({"type":"array","items":{"type":"object","properties":{"from":{"type":["string","null"]},"kind":{"type":"string"},"to":{"type":"string"}},"required":["kind","to"]}});
                schema["properties"]["source"] = json!({"type":"object","properties":{"artifact":{"type":"string"},"links":{"type":"array","items":{"type":"object","properties":{"to":{"type":"string"},"quote":{"type":"string"},"line":{"type":["integer","null"]}},"required":["to","quote"]}}},"required":["artifact","links"]});
                schema["required"] = json!(["project_dir"]);
                schema["allOf"] = json!([{"if":{"properties":{"mode":{"const":"source"}},"required":["mode"]},"then":{"required":["source"]},"else":{"required":["project","unit","title","summary","body","wish"]}}]);
            }
            "goal" => {
                tool["description"] = json!(
                    "Manage a session goal: set status, classify an interjection, or set mode. Close inconclusive with a note when the work ran but its evidence settles nothing. With status waiting, pass progress_file, marker_file and pid together so Axiom can wait on the detached batch with no model running and resume this session when it ends. Record each step of the playbook the goal notice lists as it lands, alone or with status: steps [{id, done: <evidence pointer>} or {id, skip: <reason>}]; status done is refused while a step is unrecorded."
                );
                tool["inputSchema"]["properties"]["steps"] = json!({"type":"array","items":{"type":"object","properties":{"id":{"type":["string","integer"],"description":"The step id from the goal notice, or its 1-based number."},"done":{"type":"string","description":"Where the step's result is: a file, unit, commit or report line."},"skip":{"type":"string","description":"Why the step does not apply."}},"required":["id"]}});
                tool["inputSchema"]["properties"]["classify"] = json!({"type":"string"});
                tool["inputSchema"]["properties"]["mode"] = json!({"type":"string"});
                tool["inputSchema"]["properties"]["interjection"] = json!({"type":"object","properties":{"id":{"type":"string"},"applied":{"type":"object","properties":{"plan_revision":{"type":"string"},"units":{"type":"array","items":{"type":"string"}},"scope":{"type":"array","items":{"type":"string"}}}},"declined":{"type":"string"}},"required":["id"]});
                tool["inputSchema"]["properties"]["progress_file"] = json!({"type":"string","description":"Absolute path of the file the batch updates as it advances."});
                tool["inputSchema"]["properties"]["marker_file"] = json!({"type":"string","description":"Absolute path of a file the batch creates only after all its work has succeeded."});
                tool["inputSchema"]["properties"]["pid"] = json!({"type":"integer","minimum":1,"description":"Id of the process that lives until the batch ends."});
                tool["inputSchema"]["required"] = json!(["session"]);
            }
            _ => {}
        }
    }
    let list = v.as_array_mut().unwrap();
    let index = list.iter().position(|tool| tool["name"] == "memory_digest").unwrap() + 1;
    list.insert(index, json!({"name":"graph_explore","description":"Explore code and memory graph connections.","inputSchema":{"type":"object","properties":{"project_dir":{"type":"string"},"project":{"type":"string"},"query":{"type":"string"},"node":{"type":"string"},"view":{"type":"string","enum":["code","memory","mixed"]},"direction":{"type":"string","enum":["out","in","both"]},"hops":{"type":"integer","minimum":0,"maximum":2},"budget":{"type":"integer","minimum":256,"maximum":4096},"refresh":{"type":"boolean"}},"required":["project_dir"]}}));
    v.as_array_mut().unwrap().push(json!({"name":"approval","description":"Request, inspect, or execute a person-approved action. Only a person can approve or deny.","inputSchema":{"type":"object","properties":{"project":{"type":"string"},"op":{"type":"string","enum":["request","status","execute","approve","deny"]},"id":{"type":"string"},"action":{"type":"object","properties":{"command":{"type":"array","items":{"type":"string"}},"cwd":{"type":"string"}},"required":["command","cwd"]},"reason":{"type":"string"}},"required":["project","op"]}}));
    v
}
const DESCRIPTORS: &str = r###"[{"name": "codex_run", "description": "Run one Codex turn in a fresh ephemeral thread and return a structured report. Write `brief` per `${CLAUDE_PLUGIN_ROOT}/DISPATCH.md` (GOAL, SCOPE, VERIFY): the worker sees nothing else. Use role terra for modular units and role sol for integration as labels in unit mode; role astra is for research plans and scientific rulings. Status is completed, failed, interrupted, timeout, refused or bridge_error; anything but completed carries `error`. Unit mode: pass exactly `project`, `unit`, `role` (terra or sol) and `cwd`, plus `track` and `brief_file` (the brief's path in the store) to register a new unit in the same call; the bridge reads the registered brief, runs its VERIFY (cmd on Windows, sh on Linux) and, when every unit of the module has passed VERIFY, runs the module ACCEPT and returns it as `accept`. Brief mode is for role astra: pass `brief`, `cwd`, `project` and `save_to`. A registered brief can set EFFORT and TIER; unit mode takes no argument for them. In unit mode role is a label, not a model or effort choice. TIER is terra, sol or astra and EFFORT is low, medium, high, xhigh or max, both together in the brief; astra accepts only high, xhigh or max. Routing precedence: same-attempt snapshot, fix record, map unit line, map default line, brief TIER+EFFORT, brief RISK rubric, explicit model. With no source the unit is refused (routing_missing). terra is the floor; luna is refused (model_floor).", "inputSchema": {"type": "object", "properties": {"brief": {"type": "string", "description": "Full worker brief; sent as the only user message."}, "cwd": {"type": "string", "description": "Absolute working directory, ideally the unit's own worktree."}, "role": {"type": "string", "enum": ["terra", "sol", "astra"], "description": "Resolved to a model this Codex account lists; the report names it."}, "model": {"type": "string", "description": "Explicit model id; overrides role."}, "sandbox": {"type": "string", "enum": ["read-only", "workspace-write"], "default": "workspace-write"}, "effort": {"type": "string", "description": "Reasoning effort advertised by the model, e.g. low, medium, high. Brief mode only."}, "developer_instructions": {"type": "string", "description": "Role contract layered over the user's Codex AGENTS.md."}, "output_schema": {"type": "object", "description": "JSON Schema for the final message; parsed into structured_output."}, "timeout_s": {"type": "integer", "minimum": 10, "default": 1800}, "lean": {"type": "boolean", "default": true, "description": "For this thread only, disable every Codex plugin, configured MCP server, the apps connector, goals, the skills catalog, the personality section and (unless web_search) the web search tool."}, "web_search": {"type": "boolean", "default": false, "description": "Keep the web search tool in lean mode; costs ~2.5k input tokens per call."}, "keep_plugins": {"type": "array", "items": {"type": "string"}, "description": "Plugin ids such as name@marketplace that stay enabled in lean mode."}}, "required": ["brief", "cwd"]}}, {"name": "orch", "description": "Run Pstack's orch bookkeeping CLI (units, inbox, ledger, gates, standing orders, status, schedule, activity and setup) on the store for `project`. The store lives in the plugin data directory and survives plugin updates; its path is returned as `store`. `[\"selfcheck\", <unit>, \"--repo\", <dir>]` re-runs TEST_MATRIX and then a built unit's self-check for its current attempt, judged with the engine's recorded VERIFY, TEST_MATRIX and ACCEPT runs, when `selfcheck_required` blocks it without a real finding; once per attempt and files. With a passing current premise, append --waive-coverage to request dual judgment on remaining supplemental coverage only.", "inputSchema": {"type": "object", "properties": {"project": {"type": "string", "description": "Lowercase slug naming the program, e.g. todo-stats."}, "args": {"type": "array", "items": {"type": "string"}, "description": "orch arguments, e.g. [\"unit\", \"add\", \"u1\", \"--track\", \"build\"]."}}, "required": ["project", "args"]}}, {"name": "run_on_linux", "description": "Run `python <args>` in the project on Linux through WSL, with ~/.axiom/linux-venv. Windows runs skip or mask POSIX-only tests, so a full suite that passes here can still fail on Linux. Status unavailable means there is no Linux runner, which is not a pass.", "inputSchema": {"type": "object", "properties": {"project_dir": {"type": "string"}, "args": {"type": "array", "items": {"type": "string"}, "description": "Arguments to python, e.g. [\".axiom-experiment/check_baseline.py\"]."}, "timeout_s": {"type": "integer", "minimum": 60, "default": 1800}}, "required": ["project_dir", "args"]}}, {"name": "memory_record", "description": "Store one verified unit as long-run memory: what it built, its interface, and what a later worker reusing it must know. Files are hashed so later searches can flag the entry stale once they change.", "inputSchema": {"type": "object", "properties": {"project": {"type": "string", "description": "Program slug, the same one orch uses."}, "project_dir": {"type": "string", "description": "Absolute project directory; files are relative to it."}, "unit": {"type": "string"}, "title": {"type": "string", "description": "The module, function or feature, as a later brief would name it."}, "summary": {"type": "string", "description": "One or two lines: what it does and its interface."}, "body": {"type": "string", "description": "What a reuser needs: signatures, behaviour decisions, verify command, pitfalls met."}, "symbols": {"type": "array", "items": {"type": "string"}}, "files": {"type": "array", "items": {"type": "string"}}, "wish": {"type": "string", "description": "The wish verbatim, in the user's words; indexed so searches in their language find the entry."}}, "required": ["project", "project_dir", "unit", "title", "summary", "body", "wish"]}}, {"name": "memory_search", "description": "Find earlier units related to `query` (English words and Chinese both match). Returns titles and summaries only, with `stale` true when a recorded file has changed since; fetch a body with memory_get.", "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "project": {"type": "string", "description": "Limit to one program; omit to search every project."}, "limit": {"type": "integer", "minimum": 1, "maximum": 20, "default": 5}}, "required": ["query"]}}, {"name": "memory_get", "description": "Return one memory entry in full, with its files and whether it is stale.", "inputSchema": {"type": "object", "properties": {"id": {"type": "integer"}}, "required": ["id"]}}, {"name": "memory_digest", "description": "Read a project's short history of wishes and outcomes, one line each; pass `add` to append a line first.", "inputSchema": {"type": "object", "properties": {"project": {"type": "string"}, "add": {"type": "string", "description": "One line: the wish, the outcome, memory ids."}}, "required": ["project"]}}, {"name": "goal", "description": "Close the wish goal of this Claude session: status done once the wish is carried out and verified, blocked with a note when it cannot go on without something only the user has, inconclusive with a note when the work ran but its evidence settles nothing, or waiting with a note while a detached batch runs. The session id is the one in the goal notice.", "inputSchema": {"type": "object", "properties": {"session": {"type": "string"}, "status": {"type": "string", "enum": ["done", "blocked", "waiting", "inconclusive"]}, "note": {"type": "string"}}, "required": ["session", "status"]}}, {"name": "bridge_status", "description": "Report the Codex executable and app-server status.", "inputSchema": {"type": "object", "properties": {}}}]"###;
pub fn call(bridge: &Bridge, name: &str, args: &Value) -> Value {
    call_body_for(
        || super::tools::dispatch(bridge, name, args),
        name == "approval",
    )
}
#[doc(hidden)]
pub fn call_body(body: impl FnOnce() -> Res<Value>) -> Value {
    call_body_for(body, false)
}
fn call_body_for(body: impl FnOnce() -> Res<Value>, approval: bool) -> Value {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    let mut payload = match result {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => json!({"status":"bridge_error","error":e.to_json()}),
        Err(_) => {
            json!({"status":"bridge_error","error":{"kind":"panic","message":"tool panicked"}})
        }
    };
    let failed = payload
        .get("status")
        .and_then(Value::as_str)
        .map_or(false, |s| {
            s != "completed"
                && !(approval
                    && matches!(
                        s,
                        "requested" | "approved" | "denied" | "executing" | "executed"
                    ))
        });
    if failed && payload.get("error").map_or(true, Value::is_null) {
        payload["error"] = json!({"kind":"tool_failed","message":"tool did not complete"});
    }
    tool_result(payload, failed)
}

fn tool_result(payload: Value, failed: bool) -> Value {
    json!({"content":[{"type":"text","text":serde_json::to_string_pretty(&payload).unwrap()}],"structuredContent":payload,"isError":failed})
}
pub fn serve(config: Config, input: impl BufRead, output: impl Write + Send + 'static) -> i32 {
    let mut bridge = Bridge::new(config);
    match council::Setup::from_env() {
        Ok(Some(setup)) => bridge = bridge.with_council(setup),
        Ok(None) => (),
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            return 2;
        }
    }
    let bridge = Arc::new(bridge);
    let out = Arc::new(Mutex::new(output));
    let mut workers = Vec::new();
    let mut jobs = HashMap::new();
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write_msg(
                    &out,
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {e}")}}),
                );
                continue;
            }
        };
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let method = msg["method"].as_str().unwrap_or("").to_owned();
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        if method == "tools/call" {
            let name = params["name"].as_str().unwrap_or("");
            let args = &params["arguments"];
            if bridge.client_version.get().is_some() {
                if name == "bridge_status" {
                    if let Some(job_id) = args["job_id"].as_str() {
                        workers.push(jobs::query(&out, &jobs, id, job_id));
                        continue;
                    }
                }
                if jobs::should_run_in_background(name, args) {
                    let (job_id, job) = jobs::start(&mut jobs);
                    let b = bridge.clone();
                    let name = name.to_owned();
                    let args = args.clone();
                    workers.push(thread::spawn(move || job.finish(call(&b, &name, &args))));
                    write_result(&out, id, jobs::pending(&job_id));
                    continue;
                }
            }
            let b = bridge.clone();
            let o = out.clone();
            workers.push(thread::spawn(move || {
                let progress = params
                    .pointer("/_meta/progressToken")
                    .filter(|v| v.is_string() || v.is_i64() || v.is_u64())
                    .cloned()
                    .map(|token| {
                        let writer = o.clone();
                        base::progress::Progress::new(token, move |msg| write_msg(&writer, msg))
                    });
                let result = base::progress::scope(progress, || {
                    let name = params["name"].as_str().unwrap_or("");
                    let args = params.get("arguments").unwrap_or(&Value::Null);
                    let run = || call(&b, name, args);
                    if name == "orch" && args["args"].as_array().is_some_and(|args| {
                        args.iter().find(|arg| *arg != "--json").is_some_and(|arg| arg == "fulltest")
                    }) {
                        fulltest_progress(run)
                    } else {
                        run()
                    }
                });
                write_result(&o, id, result);
            }));
            continue;
        }
        let result = match method.as_str() {
            "initialize" => {
                bridge.note_client(&params);
                json!({"protocolVersion":params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),"capabilities":{"tools":{}},"serverInfo":{"name":"chronos-bridge","version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools":bridge.tool_list()}),
            _ => {
                write_msg(
                    &out,
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}}),
                );
                continue;
            }
        };
        write_msg(&out, json!({"jsonrpc":"2.0","id":id,"result":result}));
    }
    for job in workers {
        let _ = job.join();
    }
    drop(bridge);
    0
}

fn write_result<W: Write>(out: &Mutex<W>, id: Value, result: Value) {
    write_msg(out, json!({"jsonrpc":"2.0","id":id,"result":result}));
}
fn fulltest_progress(run: impl FnOnce() -> Value) -> Value {
    use std::{sync::mpsc, time::Duration};
    let Some(progress) = base::progress::current() else { return run() };
    thread::scope(|scope| {
        let (done, running) = mpsc::channel::<()>();
        scope.spawn(move || {
            progress.emit("FULL TEST started");
            while running.recv_timeout(Duration::from_secs(5)) == Err(mpsc::RecvTimeoutError::Timeout) {
                progress.emit("FULL TEST is running");
            }
        });
        let result = run();
        drop(done);
        result
    })
}

fn write_msg<W: Write>(out: &Mutex<W>, msg: Value) {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = serde_json::to_writer(&mut *o, &msg);
    let _ = o.write_all(b"\n");
    let _ = o.flush();
}
