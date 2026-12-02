use super::version::{
    mismatch_failure, note_untested_version, suggests_mismatch, PROTOCOL_MISMATCH,
};
use crate::base::{proc, Failure, Res};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

pub const SANDBOXES: [&str; 2] = ["read-only", "workspace-write"];
type Launcher = dyn Fn(&[String], &[String]) -> Res<proc::ManagedLaunch> + Send + Sync;

impl proc::ManagedChild for Child {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> { self.try_wait() }
    fn stop(&mut self) { proc::kill_tree(self); }
}

struct Connection {
    // extreme-mode begin
    stderr: Mutex<(u64, std::collections::VecDeque<(u64, String)>)>,
    // extreme-mode end
    child: Mutex<Box<dyn proc::ManagedChild>>,
    input: Mutex<Box<dyn Write + Send>>,
    cwd: Option<PathBuf>,
    native_read_scope: bool,
    alive: AtomicBool,
    pending: Mutex<HashMap<u64, Sender<Value>>>,
    events: Mutex<HashMap<String, (Sender<Value>, Option<Receiver<Value>>)>>,
    account_events: Arc<Mutex<Option<Sender<Value>>>>,
}
pub struct AppServer {
    command: Vec<String>,
    launcher: Option<Box<Launcher>>,
    slots_home: Res<PathBuf>,
    connection: Mutex<Option<Arc<Connection>>>,
    start: Mutex<()>,
    ids: AtomicU64,
    generation: AtomicU64,
    pub(super) cancellation: AtomicU64,
    account_events: Arc<Mutex<Option<Sender<Value>>>>,
    turns: Mutex<HashSet<(String, String)>>,
    request_timeout: Option<Duration>,
}
impl AppServer {
    // extreme-mode begin
    pub fn stderr_mark(&self) -> u64 {
        self.connection
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |c| c.stderr.lock().unwrap().0)
    }
    pub fn stderr_since(&self, mark: u64) -> Vec<String> {
        self.connection
            .lock()
            .unwrap()
            .as_ref()
            .map_or_else(Vec::new, |c| {
                c.stderr
                    .lock()
                    .unwrap()
                    .1
                    .iter()
                    .filter(|(n, _)| *n > mark)
                    .map(|(_, line)| line.clone())
                    .collect()
            })
    }
    // extreme-mode end
    #[track_caller]
    pub fn new(command: Vec<String>) -> Self {
        Self::with_request_timeout(command, None)
    }
    #[doc(hidden)]
    #[track_caller]
    pub fn with_request_timeout(command: Vec<String>, timeout: Option<Duration>) -> Self {
        Self::configured(command, timeout, super::slots::home())
    }
    pub(crate) fn in_home(command: Vec<String>, home: PathBuf) -> Self {
        Self::configured(command, None, Ok(home))
    }
    fn configured(command: Vec<String>, timeout: Option<Duration>, slots_home: Res<PathBuf>) -> Self {
        Self {
            command,
            launcher: None,
            slots_home,
            connection: Mutex::new(None),
            start: Mutex::new(()),
            ids: AtomicU64::new(1),
            generation: AtomicU64::new(0),
            cancellation: AtomicU64::new(0),
            account_events: Arc::new(Mutex::new(None)),
            turns: Mutex::new(HashSet::new()),
            request_timeout: timeout,
        }
    }
    pub fn alive(&self) -> bool {
        self.connection.lock().unwrap().as_ref().is_some_and(|c| {
            c.alive.load(Ordering::Acquire)
                && matches!(c.child.lock().unwrap().try_wait(), Ok(None))
        })
    }
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
    pub fn account_events(&self) -> Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        *self.account_events.lock().unwrap() = Some(tx);
        rx
    }
    pub fn read_rate_limits(&self) -> Res<Value> {
        self.request("account/rateLimits/read", Value::Null)
    }
    pub fn close(&self) {
        self.cancellation.fetch_add(1, Ordering::AcqRel);
        self.close_connection();
    }
    pub fn with_slots_home(mut self, home: std::path::PathBuf) -> Self {
        self.slots_home = Ok(home);
        self
    }
    pub(crate) fn confined(&self, launcher: Box<Launcher>) -> Self {
        let mut server = Self::configured(self.command.clone(), self.request_timeout, self.slots_home.clone());
        server.launcher = Some(launcher);
        server
    }
    pub(crate) fn slot_home(&self) -> Res<&Path> {
        self.slots_home.as_deref().map_err(Clone::clone)
    }
    pub(super) fn confined_cwd(&self) -> Res<(Option<PathBuf>, bool)> {
        if self.launcher.is_none() {
            return Ok((None, false));
        }
        let connection = self.ensure_started()?;
        Ok((connection.cwd.clone(), connection.native_read_scope))
    }
    fn close_connection(&self) {
        if let Some(c) = self.connection.lock().unwrap().take() {
            c.alive.store(false, Ordering::Release);
            c.child.lock().unwrap().stop();
            c.pending.lock().unwrap().clear();
            c.events.lock().unwrap().clear();
        }
        self.turns.lock().unwrap().clear();
    }
    fn ensure_started(&self) -> Res<Arc<Connection>> {
        self.slots_home.as_ref().map_err(Clone::clone)?;
        let _guard = self.start.lock().unwrap();
        if self.alive() {
            return self
                .connection
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| Failure::new("codex_exited", "codex app-server closed"));
        }
        self.close_connection();
        if self.command.is_empty() {
            return Err(Failure::new("not_installed", "empty codex command"));
        }
        let args = ["app-server", "--listen", "stdio://"].map(String::from);
        let child: Box<dyn proc::ManagedChild>;
        let input: Box<dyn Write + Send>;
        let output: Box<dyn Read + Send>;
        let stderr: Box<dyn Read + Send>;
        let fixture_log;
        let native_read_scope;
        let cwd = if let Some(launch) = &self.launcher {
            let run = launch(&self.command, &args)?;
            fixture_log = run.fixture_log;
            native_read_scope = run.native_read_scope;
            child = run.child;
            input = run.stdin;
            output = run.stdout;
            stderr = run.stderr;
            Some(run.cwd)
        } else {
            fixture_log = None;
            native_read_scope = false;
            let mut run = proc::command(&self.command).args(&args)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
                .spawn().map_err(|e| Failure::new("codex_exited", e.to_string()))?;
            input = Box::new(run.stdin.take().unwrap());
            output = Box::new(run.stdout.take().unwrap());
            stderr = Box::new(run.stderr.take().unwrap());
            child = Box::new(run);
            None
        };
        let c = Arc::new(Connection {
            // extreme-mode begin
            stderr: Mutex::new((0, std::collections::VecDeque::new())),
            // extreme-mode end
            child: Mutex::new(child),
            input: Mutex::new(input),
            cwd,
            native_read_scope,
            alive: AtomicBool::new(true),
            pending: Mutex::new(HashMap::new()),
            events: Mutex::new(HashMap::new()),
            account_events: self.account_events.clone(),
        });
        *self.connection.lock().unwrap() = Some(c.clone());
        let reader = c.clone();
        thread::spawn(move || {
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            loop {
                line.clear();
                if !matches!(output.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                    break;
                }
                let text = String::from_utf8_lossy(&line);
                let Ok(msg) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    if let Some(id) = msg.get("id") {
                        let _ = Self::send(
                            &reader,
                            json!({"id":id,"error":{"code":-32601,"message":"axiom bridge grants no interactive approvals"}}),
                        );
                    }
                    if let Some(id) = msg
                        .pointer("/params/threadId")
                        .and_then(Value::as_str)
                        .or_else(|| msg.pointer("/params/thread/id").and_then(Value::as_str))
                    {
                        if let Some(entry) = reader.events.lock().unwrap().get(id) {
                            let _ = entry.0.send(msg.clone());
                        }
                    }
                    if method.starts_with("account/") {
                        if let Some(tx) = reader.account_events.lock().unwrap().as_ref() {
                            let _ = tx.send(msg.clone());
                        }
                    }
                } else if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                    if let Some(thread_id) =
                        msg.pointer("/result/thread/id").and_then(Value::as_str)
                    {
                        reader
                            .events
                            .lock()
                            .unwrap()
                            .entry(thread_id.to_owned())
                            .or_insert_with(|| {
                                let (tx, rx) = mpsc::channel();
                                (tx, Some(rx))
                            });
                    }
                    if let Some(tx) = reader.pending.lock().unwrap().remove(&id) {
                        let _ = tx.send(msg);
                    }
                }
            }
            reader.alive.store(false, Ordering::Release);
            reader.pending.lock().unwrap().clear();
            reader.events.lock().unwrap().clear();
        });
        // extreme-mode begin
        let stderr_connection = c.clone();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                if fixture_log.as_ref().is_some_and(|log| log.record(&line)) { continue; }
                if stderr_connection.cwd.is_some() { continue; }
                let mut ring = stderr_connection.stderr.lock().unwrap();
                ring.0 += 1;
                let seq = ring.0;
                ring.1.push_back((seq, line));
                if ring.1.len() > 200 {
                    ring.1.pop_front();
                }
            }
        });
        // extreme-mode end
        if let Err(e) = self.request_on(&c, "initialize", json!({"clientInfo":{"name":"axiom-chronos","title":"Axiom Chronos","version":"0.1.0"},"capabilities":{"experimentalApi":true}})).and_then(|_| Self::send(&c, json!({"method":"initialized"}))) { self.close(); return Err(self.protocol_failure(&format!("handshake: {}", e.message))); }
        self.generation.fetch_add(1, Ordering::Release);
        Ok(c)
    }
    fn send(c: &Connection, message: Value) -> Res<()> {
        let mut input = c.input.lock().unwrap();
        writeln!(input, "{message}")
            .and_then(|_| input.flush())
            .map_err(|e| Failure::new("codex_exited", e.to_string()))
    }
    fn request_on(&self, c: &Connection, method: &str, params: Value) -> Res<Value> {
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            let mut pending = c.pending.lock().unwrap();
            if !c.alive.load(Ordering::Acquire) {
                return Err(Failure::new("codex_exited", "codex app-server exited"));
            }
            pending.insert(id, tx);
        }
        if let Err(e) = Self::send(c, json!({"id":id,"method":method,"params":params})) {
            c.pending.lock().unwrap().remove(&id);
            return Err(e);
        }
        let timeout = self.request_timeout.unwrap_or_else(|| {
            Duration::from_secs(match method {
                "initialize" => 60,
                "turn/interrupt" => 30,
                _ => 120,
            })
        });
        let msg = match rx.recv_timeout(timeout) {
            Ok(msg) => msg,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                c.pending.lock().unwrap().remove(&id);
                return Err(Failure::new("timeout", format!("{method} timed out")));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(Failure::new(
                    "codex_exited",
                    format!("codex app-server exited during {method}"),
                ))
            }
        };
        if let Some(error) = msg.get("error") {
            let code = error.get("code").unwrap_or(&Value::Null);
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            let kind = if suggests_mismatch(code.as_i64(), text) {
                PROTOCOL_MISMATCH
            } else {
                "codex_rpc"
            };
            return Err(Failure::new(kind, format!("{method}: {code}: {text}")));
        }
        msg.get("result")
            .cloned()
            .ok_or_else(|| Failure::new(PROTOCOL_MISMATCH, format!("{method}: missing result")))
    }
    pub(crate) fn request(&self, method: &str, params: Value) -> Res<Value> {
        self.request_with_read_scope(method, params, false)
    }
    pub(super) fn request_with_read_scope(&self, method: &str, params: Value, required: bool) -> Res<Value> {
        let c = self.ensure_started()?;
        if required && !c.native_read_scope {
            return Err(Failure::new("sandbox_unavailable", "Codex app-server lost its native read scope"));
        }
        self.request_on(&c, method, params)
            .map_err(|e| match e.kind.as_str() {
                PROTOCOL_MISMATCH => self.protocol_failure(&e.message),
                "timeout" => Failure::new("timeout", self.note_untested_version(&e.message)),
                _ => e,
            })
    }
    pub(crate) fn protocol_failure(&self, detail: &str) -> Failure {
        if self.launcher.is_some() {
            return Failure::new(PROTOCOL_MISMATCH, format!("sandboxed Codex app-server protocol error: {detail:.200}"));
        }
        mismatch_failure(&self.command, detail)
    }
    pub(crate) fn note_untested_version(&self, message: &str) -> String {
        if self.launcher.is_some() {
            return message.to_owned();
        }
        note_untested_version(&self.command, message)
    }
    pub(crate) fn subscribe(&self, thread_id: &str) -> Receiver<Value> {
        let Some(c) = self.connection.lock().unwrap().clone() else {
            let (tx, rx) = mpsc::channel();
            drop(tx);
            return rx;
        };
        let mut events = c.events.lock().unwrap();
        let entry = events.entry(thread_id.to_owned()).or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            (tx, Some(rx))
        });
        if !c.alive.load(Ordering::Acquire) {
            events.remove(thread_id);
            let (tx, rx) = mpsc::channel();
            drop(tx);
            return rx;
        }
        entry.1.take().unwrap_or_else(|| {
            let (tx, rx) = mpsc::channel();
            drop(tx);
            rx
        })
    }
    pub(crate) fn unsubscribe(&self, thread_id: &str) {
        if let Some(c) = self.connection.lock().unwrap().as_ref() {
            c.events.lock().unwrap().remove(thread_id);
        }
    }
    pub(crate) fn interrupt(&self, thread_id: &str, turn_id: &str) {
        if let Some(c) = self.connection.lock().unwrap().clone() {
            let _ = self.request_on(
                &c,
                "turn/interrupt",
                json!({"threadId":thread_id,"turnId":turn_id}),
            );
        }
    }
    pub(crate) fn register_turn(&self, thread_id: &str, turn_id: &str) {
        self.turns
            .lock()
            .unwrap()
            .insert((thread_id.into(), turn_id.into()));
    }
    pub(crate) fn unregister_turn(&self, thread_id: &str, turn_id: &str) {
        self.turns
            .lock()
            .unwrap()
            .remove(&(thread_id.into(), turn_id.into()));
    }
    pub fn cancel_all(&self) {
        self.cancellation.fetch_add(1, Ordering::AcqRel);
        let turns: Vec<_> = self.turns.lock().unwrap().iter().cloned().collect();
        let Some(c) = self.connection.lock().unwrap().clone() else {
            return;
        };
        for (thread_id, turn_id) in turns {
            let _ = self.request_on(
                &c,
                "turn/interrupt",
                json!({"threadId":thread_id,"turnId":turn_id}),
            );
        }
    }
    pub fn list_models(&self) -> Res<Vec<String>> {
        let mut result = Vec::new();
        let mut cursor = None;
        let mut seen = HashSet::new();
        loop {
            let params = cursor
                .as_ref()
                .map_or_else(|| json!({}), |c| json!({"cursor":c}));
            let page = self.request("model/list", params)?;
            let data = page
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| self.protocol_failure("model/list: missing data"))?;
            for model in data {
                if let Some(id) = model
                    .get("id")
                    .and_then(Value::as_str)
                    .or_else(|| model.get("model").and_then(Value::as_str))
                {
                    result.push(id.to_owned());
                }
            }
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            match &cursor {
                Some(c) if seen.insert(c.clone()) => {}
                Some(_) => return Err(Failure::new("codex_rpc", "model/list: repeated cursor")),
                None => break,
            }
        }
        Ok(result)
    }
    pub fn resolve_default_model(&self, role: &str) -> Res<String> {
        let expected = match role {
            "sol" => crate::base::models::SOL,
            "astra" => crate::base::models::ASTRA,
            _ => return self.resolve_model(role),
        };
        if self.list_models()?.iter().any(|model| model == expected) {
            return Ok(expected.into());
        }
        Err(Failure::new(
            "model_not_found",
            format!("default model {expected} for {role} is unavailable in model/list"),
        ))
    }

    pub fn resolve_model(&self, role: &str) -> Res<String> {
        for _ in 0..2 {
            if let Some(model) = self
                .list_models()?
                .into_iter()
                .filter(|m| role_matches(role, m))
                .max_by(|a, b| compare_versions(a, b, role))
            {
                return Ok(model);
            }
        }
        Err(Failure::new(
            "model_not_found",
            format!("no model for role {role:?} in model/list"),
        ))
    }
}
impl Drop for AppServer {
    fn drop(&mut self) {
        self.close();
    }
}
fn version<'a>(role: &str, model: &'a str) -> Option<&'a str> {
    let v = model
        .strip_prefix("gpt-")?
        .strip_suffix(&format!("-{role}"))?;
    if !role.is_empty()
        && v.split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
    {
        Some(v)
    } else {
        None
    }
}
pub fn role_matches(role: &str, model: &str) -> bool {
    version(role, model).is_some()
}
fn compare_versions(a: &str, b: &str, role: &str) -> std::cmp::Ordering {
    let a: Vec<_> = version(role, a).unwrap().split('.').collect();
    let b: Vec<_> = version(role, b).unwrap().split('.').collect();
    for (x, y) in a.iter().zip(&b) {
        let x = x.trim_start_matches('0');
        let y = y.trim_start_matches('0');
        let cmp = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
        if cmp != std::cmp::Ordering::Equal {
            return cmp;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn notifications_and_cancel_reach_the_registered_turn() {
        let python = std::env::var("AXIOM_TEST_PYTHON")
            .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
        let fake =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes/fake_codex.py");
        let server = AppServer::new(vec![
            python.into(),
            "-I".into(),
            fake.to_string_lossy().into_owned(),
        ]);
        let thread = server
            .request("thread/start", json!({"model":"m"}))
            .unwrap();
        let id = thread["thread"]["id"].as_str().unwrap();
        let events = server.subscribe(id);
        let turn = server
            .request(
                "turn/start",
                json!({"threadId":id,"input":[{"type":"text","text":"HANG"}]}),
            )
            .unwrap();
        let turn_id = turn["turn"]["id"].as_str().unwrap();
        server.register_turn(id, turn_id);
        server.cancel_all();
        loop {
            let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
            if event["method"] == "turn/completed" {
                assert_eq!(event["params"]["turn"]["status"], "interrupted");
                break;
            }
        }
        server.unregister_turn(id, turn_id);
        server.unsubscribe(id);
    }
}
