//! One member's process: spawn it, meter it, and turn what it prints into an `Answer`.
use super::{Status, ARGON_MODEL, FABLE_MODEL};
use super::evidence::{deny_claude_siblings, plain_path};
use crate::{
    base::{proc, schema, Failure, Res},
    usage::{self, price},
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const STDERR_KEEP: usize = 64 * 1024;
pub(super) const ARGV_LIMIT_UTF16: usize = 30_000;
/// Windows' CreateProcess limit, less a margin for the executable path and quoting.
const COMMAND_LINE_LIMIT_UTF16: usize = 32_000;
/// Parent settings that would change a nested claude: the one-hour cache TTL bills cache
/// writes at a higher rate, and the rest mark it as a child of the wish.
const FABLE_ENV_CLEARED: [&str; 8] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_PROMPT_CACHE_TTL",
    "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
    super::ENV,
    "AXIOM_HEADLESS",
    "AXIOM_BIN",
    "AXIOM_PROVENANCE",
];

pub(super) struct Answer {
    pub status: Status,
    pub output: Option<Value>,
    pub raw: Option<String>,
    pub tokens: u64,
    pub detail: Option<String>,
}
impl Answer {
    fn bad(status: Status, tokens: u64, detail: impl Into<String>) -> Self {
        Self {
            status,
            output: None,
            raw: None,
            tokens,
            detail: Some(detail.into()),
        }
    }
}

/// Lock-safe usage ledger across dialogue turns; legacy caps are display-only.
pub(super) struct Meter {
    cap_usd: f64,
    ledger: Option<PathBuf>,
    key: String,
    spent_usd: f64,
    unpriced_tokens: u64,
    unpriced_calls: u64,
    tokens: u64,
    observed: bool,
    broken: bool,
    calls: HashMap<String, Call>,
    instance: String,
    model: String,
    anonymous: u64,
    runs: u64,
}
#[derive(Default, Clone, Copy)]
struct Call {
    usage: price::CallUsage,
    usd: f64,
    unpriced: u64,
    tokens: u64,
    priced: bool,
    observed: bool,
    usage_unknown: bool,
}
impl Meter {
    pub fn open(ledger: &Path, key: &str, cap_usd: f64) -> Res<Self> {
        let failure = |e: &dyn std::fmt::Display| {
            Failure::new("council_ledger", format!("{}: {e}", ledger.display()))
        };
        let (spent_usd, unpriced_tokens, unpriced_calls) = match std::fs::read(ledger) {
            Ok(bytes) => {
                let v: Value = serde_json::from_slice(&bytes).map_err(|e| failure(&e))?;
                if v["key"] == key {
                    (
                        v["priced_usd"]
                            .as_f64()
                            .or_else(|| v["usd"].as_f64())
                            .unwrap_or(0.0),
                        v["unpriced_tokens"].as_u64().unwrap_or(0),
                        v["unpriced_calls"].as_u64().unwrap_or_else(|| {
                            u64::from(v["unpriced_tokens"].as_u64().unwrap_or(0) > 0)
                        }),
                    )
                } else {
                    (0.0, 0, 0)
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (0.0, 0, 0),
            Err(e) => return Err(failure(&e)),
        };
        Ok(Self {
            cap_usd,
            ledger: Some(ledger.to_path_buf()),
            key: key.to_owned(),
            spent_usd,
            unpriced_tokens,
            unpriced_calls,
            tokens: 0,
            observed: false,
            broken: false,
            calls: HashMap::new(),
            instance: crate::base::unique(),
            model: String::new(),
            anonymous: 0,
            runs: 0,
        })
    }
    pub(super) fn single_call() -> Self {
        Self {
            cap_usd: f64::INFINITY,
            ledger: None,
            key: String::new(),
            spent_usd: 0.0,
            unpriced_tokens: 0,
            unpriced_calls: 0,
            tokens: 0,
            observed: false,
            broken: false,
            calls: HashMap::new(),
            instance: crate::base::unique(),
            model: String::new(),
            anonymous: 0,
            runs: 0,
        }
    }
    fn observe(&mut self, id: Option<&str>, model: &str, usage: price::CallUsage) {
        self.observe_usage(id, model, Some(usage));
    }
    fn observe_usage(&mut self, id: Option<&str>, model: &str, usage: Option<price::CallUsage>) {
        self.observed = true;
        self.model = model.to_owned();
        let id = id.map(str::to_owned).unwrap_or_else(|| {
            self.anonymous += 1;
            format!("{}:anonymous-{}", self.runs, self.anonymous)
        });
        let call = self.calls.entry(id.clone()).or_default();
        let old = *call;
        call.usage_unknown = usage.is_none();
        call.usage.merge(&usage.unwrap_or_default());
        call.tokens = call.usage.context() + call.usage.output;
        let outcome = if call.usage_unknown {
            price::PriceOutcome::Unknown { unpriced_tokens: 0 }
        } else if model.starts_with("claude-") {
            price::usd(model, &call.usage)
                .map(price::PriceOutcome::Usd)
                .unwrap_or(price::PriceOutcome::Unknown {
                    unpriced_tokens: call.tokens,
                })
        } else {
            price::price_or_unknown(
                model,
                call.usage.context(),
                call.usage.cache_read,
                call.usage.output,
            )
        };
        match outcome {
            price::PriceOutcome::Usd(usd) => {
                (call.usd, call.unpriced, call.priced) = (usd, 0, true)
            }
            price::PriceOutcome::Unknown { unpriced_tokens } => {
                (call.usd, call.unpriced, call.priced) = (0.0, unpriced_tokens, false)
            }
        }
        call.observed = true;
        let new = *call;
        let old_unknown = u64::from(old.observed && !old.priced);
        let new_unknown = u64::from(!new.priced);
        self.unpriced_calls = self.unpriced_calls + new_unknown - old_unknown;
        self.spent_usd += new.usd - old.usd;
        self.unpriced_tokens += new.unpriced;
        self.unpriced_tokens -= old.unpriced;
        self.tokens += new.tokens;
        self.tokens -= old.tokens;
        if let Some(ledger) = &self.ledger {
            let saved = (|| -> std::io::Result<()> {
                let lock = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(ledger.with_extension("lock"))?;
                lock.lock()?;
                let mut record = match std::fs::read(ledger) {
                    Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
                    Err(e) => return Err(e),
                };
                if record["key"] != self.key {
                    record = json!({"key":self.key});
                }
                let usd = record["priced_usd"]
                    .as_f64()
                    .or_else(|| record["usd"].as_f64())
                    .unwrap_or(0.0)
                    + new.usd
                    - old.usd;
                let unknown =
                    record["unpriced_tokens"].as_u64().unwrap_or(0) + new.unpriced - old.unpriced;
                let unknown_calls = record["unpriced_calls"].as_u64().unwrap_or_else(|| {
                    u64::from(record["unpriced_tokens"].as_u64().unwrap_or(0) > 0)
                }) + new_unknown
                    - old_unknown;
                record["unpriced_calls"] = json!(unknown_calls);
                record["priced_usd"] = json!(usd);
                record["usd"] = json!((unknown_calls == 0).then_some(usd));
                record["price"] = json!(if unknown_calls == 0 { "known" } else { "unknown" });
                record["unpriced_tokens"] = json!(unknown);
                for (field, before, after) in [
                    ("tokens", old.tokens, new.tokens),
                    ("input_tokens", old.usage.context(), new.usage.context()),
                    (
                        "cached_input_tokens",
                        old.usage.cache_read,
                        new.usage.cache_read,
                    ),
                    (
                        "uncached_input_tokens",
                        old.usage.input + old.usage.cache_write,
                        new.usage.input + new.usage.cache_write,
                    ),
                    ("output_tokens", old.usage.output, new.usage.output),
                ] {
                    record[field] = json!(record[field].as_u64().unwrap_or(0) + after - before);
                }
                if !record["receipts"].is_object() {
                    record["receipts"] = json!({});
                }
                record["receipts"][format!("{}:{id}", self.instance)] = json!({
                    "model":model, "input_tokens":new.usage.context(),
                    "cached_input_tokens":new.usage.cache_read,
                    "uncached_input_tokens":new.usage.input + new.usage.cache_write,
                    "output_tokens":new.usage.output, "usd":new.priced.then_some(new.usd),
                    "unpriced_tokens":new.unpriced,
                });
                if new.usage_unknown {
                    for field in ["input_tokens", "cached_input_tokens", "uncached_input_tokens", "output_tokens"] {
                        record["receipts"][format!("{}:{id}", self.instance)][field] = Value::Null;
                    }
                    record["receipts"][format!("{}:{id}", self.instance)]["usage_unknown"] = json!(true);
                }
                crate::base::atomic_write(ledger, record.to_string().as_bytes())
            })();
            if let Err(e) = saved {
                self.broken = true;
                eprintln!("council ledger broken ({}): {e}", ledger.display());
            }
        }
    }
    fn output_tokens(&self) -> u64 {
        self.calls.values().map(|c| c.usage.output).sum()
    }
    /// Adds whatever output the run's closing total shows beyond what was already metered.
    fn settle_output(&mut self, output_before: u64, run_total: u64, model: &str) {
        let metered = self.output_tokens().saturating_sub(output_before);
        if run_total > metered {
            let hidden = price::CallUsage {
                output: run_total - metered,
                ..Default::default()
            };
            self.observe(None, model, hidden);
        }
    }
    pub fn observed(&self) -> bool {
        self.observed
    }
    pub fn priced(&self) -> bool {
        self.observed() && self.unpriced_calls == 0
    }
    pub fn spent_usd(&self) -> f64 {
        self.spent_usd
    }
    pub fn cap_usd(&self) -> f64 {
        self.cap_usd
    }
    pub fn unpriced_tokens(&self) -> u64 {
        self.unpriced_tokens
    }
    pub fn tokens(&self) -> u64 {
        self.tokens
    }
    pub(super) fn charge_answer(&mut self, answer: &mut Answer, model: &str) {
        self.model = model.to_owned();
        let r = answer_receipt(answer, model);
        if answer.tokens == 0
            && r.get("input_tokens").and_then(Value::as_u64) == Some(0)
            && r.get("output_tokens").and_then(Value::as_u64) == Some(0)
        {
            return;
        }
        self.runs += 1;
        let input = r["input_tokens"].as_u64().unwrap_or(0);
        let cached = r["cached_input_tokens"].as_u64().unwrap_or(0).min(input);
        self.observe_usage(
            Some(&format!("{}:result", self.runs)),
            model,
            (r.get("usage_unknown") != Some(&json!(true))).then_some(price::CallUsage {
                input: input - cached,
                cache_read: cached,
                output: r["output_tokens"].as_u64().unwrap_or(0),
                ..Default::default()
            }),
        );
        if self.broken {
            answer.status = Status::Failed;
            answer.output = None;
            answer.detail = Some("council ledger broken: usage could not be persisted".into());
        }
    }
    pub(super) fn run_receipt(&self) -> std::collections::BTreeMap<String, Value> {
        self.receipt_since(self.runs)
    }
    pub(super) fn next_run(&self) -> u64 {
        self.runs + 1
    }
    pub(super) fn receipt_since(&self, run: u64) -> std::collections::BTreeMap<String, Value> {
        let mut u = price::CallUsage::default();
        let mut cost = 0.0;
        let mut unknown = 0;
        let mut observed = false;
        let mut priced = true;
        let mut usage_unknown = false;
        for (id, c) in &self.calls {
            if !id
                .split_once(':')
                .and_then(|(n, _)| n.parse::<u64>().ok())
                .is_some_and(|n| n >= run)
            {
                continue;
            }
            observed = true;
            priced &= c.priced;
            usage_unknown |= c.usage_unknown;
            u.input += c.usage.input;
            u.cache_read += c.usage.cache_read;
            u.cache_write += c.usage.cache_write;
            u.output += c.usage.output;
            cost += c.usd;
            unknown += c.unpriced;
        }
        let mut r = receipt(
            &self.model,
            u.context(),
            u.cache_read,
            u.output,
            (observed && priced).then_some(cost),
            unknown,
        );
        if usage_unknown || !observed {
            r.insert("usage_unknown".into(), json!(true));
            for key in ["input_tokens", "cached_input_tokens", "uncached_input_tokens", "output_tokens", "usd"] {
                r.insert(key.into(), Value::Null);
            }
        }
        r
    }
}

fn receipt(
    model: &str,
    input: u64,
    cached: u64,
    output: u64,
    usd: Option<f64>,
    unknown: u64,
) -> std::collections::BTreeMap<String, Value> {
    let cached = cached.min(input);
    serde_json::from_value(json!({"model":model, "input_tokens":input,
        "cached_input_tokens":cached, "uncached_input_tokens":input-cached,
        "output_tokens":output, "usd":usd, "unpriced_tokens":unknown}))
    .unwrap()
}

pub(super) fn answer_receipt(
    answer: &Answer,
    model: &str,
) -> std::collections::BTreeMap<String, Value> {
    let r = crate::research_program::budget::UsageReceipt::from_raw(answer.raw.as_deref(), model, answer.tokens);
    let mut r = serde_json::to_value(r).unwrap();
    r.as_object_mut().unwrap().remove("detail");
    serde_json::from_value(r).unwrap()
}

enum End {
    Exited(Option<i32>),
    Timeout,
    Stopped,
    MeterBroken,
}
struct Finished {
    end: End,
    stdout: Vec<u8>,
    stderr: String,
}

fn run_process(
    mut command: Command,
    stdin: Option<String>,
    timeout: Duration,
    stop: &AtomicBool,
    member: &str,
    raw_path: Option<&Path>,
    on_line: &mut dyn FnMut(&[u8]) -> bool,
) -> std::io::Result<Finished> {
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!(
                "spawn in {}: {e}",
                command.get_current_dir().unwrap_or(Path::new(".")).display()
            ),
        )
    })?;
    // Reporting failure must not abort a paid call or invent an occupancy.
    let _running = super::running::Member::start(&crate::codex::slots::home(), member).ok();
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let stdout = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line) {
                Ok(n) if n > 0 && tx.send(line).is_ok() => {}
                _ => break,
            }
        }
    });
    let kept = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&kept);
    let errors = std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(n) = stderr_pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let mut kept = sink.lock().unwrap_or_else(|e| e.into_inner());
            kept.extend_from_slice(&chunk[..n]);
            let excess = kept.len().saturating_sub(STDERR_KEEP);
            kept.drain(..excess);
        }
    });
    let start = Instant::now();
    let mut stdout = Vec::new();
    let mut raw_file: Option<std::fs::File> = None;
    let mut exited_at = None;
    let end = loop {
        if stop.load(Ordering::SeqCst) {
            proc::kill_tree(&mut child);
            break End::Stopped;
        }
        if start.elapsed() >= timeout {
            proc::kill_tree(&mut child);
            break End::Timeout;
        }
        match lines.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                if let Some(path) = raw_path {
                    let write = (|| -> std::io::Result<()> {
                        if raw_file.is_none() {
                            raw_file = Some(std::fs::File::create(path)?);
                        }
                        raw_file.as_mut().unwrap().write_all(&line)
                    })();
                    if let Err(e) = write {
                        proc::kill_tree(&mut child);
                        return Err(e);
                    }
                }
                stdout.extend_from_slice(&line);
                if !on_line(&line) {
                    proc::kill_tree(&mut child);
                    break End::MeterBroken;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // A grandchild can hold the pipe open after the member itself has ended.
                if let Ok(Some(status)) = child.try_wait() {
                    let at = *exited_at.get_or_insert_with(Instant::now);
                    if at.elapsed() > Duration::from_secs(2) {
                        break End::Exited(status.code());
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => match child.try_wait() {
                Ok(Some(status)) => break End::Exited(status.code()),
                _ => std::thread::sleep(Duration::from_millis(20)),
            },
        }
    };
    let waited = Instant::now();
    while !errors.is_finished() && waited.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let stderr =
        String::from_utf8_lossy(&kept.lock().unwrap_or_else(|e| e.into_inner())).replace('\0', "");
    Ok(Finished {
        end,
        stdout,
        stderr,
    })
}

fn quota(text: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)usage limit|session limit|rate.?limit|quota|resource.?exhausted|credit balance|\b429\b|limit.*resets",
        )
        .unwrap()
    })
    .is_match(text)
}

/// The JSON object in a model's reply, which may be wrapped in a code fence or prose.
fn json_in(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return v.is_object().then_some(v);
    }
    let (start, end) = (trimmed.find('{')?, trimmed.rfind('}')?);
    serde_json::from_str::<Value>(trimmed.get(start..=end)?)
        .ok()
        .filter(Value::is_object)
}

fn checked(candidate: Option<Value>, shape: &Value, tokens: u64, what: &str) -> Answer {
    let Some(value) = candidate else {
        return Answer::bad(Status::Malformed, tokens, format!("{what}: no JSON object"));
    };
    match schema::validate(shape, &value) {
        Ok(()) => Answer {
            status: Status::Ok,
            output: Some(value),
            raw: None,
            tokens,
            detail: None,
        },
        Err(e) => Answer::bad(Status::Malformed, tokens, format!("{what}: {e}")),
    }
}

fn spawn_failure(error: std::io::Error) -> Answer {
    let status = if error.kind() == std::io::ErrorKind::NotFound {
        Status::Missing
    } else {
        Status::Failed
    };
    Answer::bad(status, 0, error.to_string())
}

pub(super) struct Ask<'a> {
    pub prompt: String,
    pub cwd: &'a Path,
    /// Directories the member may read besides `cwd`; each becomes an `--add-dir`.
    pub readable: &'a [PathBuf],
    pub schema: &'a Value,
    pub timeout: Duration,
    pub stop: &'a AtomicBool,
    pub raw_path: Option<&'a Path>,
}

/// What a Claude member may use. There is no variant that writes or runs commands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tools {
    None,
    /// Read, Glob and Grep, confined by `--restricted` to `cwd` and the `--add-dir` list.
    ReadOnly,
}
pub(super) const READ_ONLY_TOOLS: &str = "Read,Glob,Grep";

fn add_dirs(argv: &mut Vec<String>, readable: &[PathBuf]) {
    for dir in readable {
        argv.extend(["--add-dir".to_owned(), plain_path(dir).to_string_lossy().into_owned()]);
    }
}

/// The prompt goes on stdin.
pub(super) fn ask_fable(
    command: &Res<Vec<String>>,
    ask: Ask,
    tools: Tools,
    meter: &mut Meter,
) -> Answer {
    ask_fable_model(command, ask, tools, meter, FABLE_MODEL)
}

pub(super) fn ask_fable_model(
    command: &Res<Vec<String>>,
    ask: Ask,
    tools: Tools,
    meter: &mut Meter,
    model: &str,
) -> Answer {
    ask_claude(command, ask, tools, meter, model)
}

/// The start of a reply, on one line, so a failure says what the member answered instead.
fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = flat.chars().take(240).collect();
    if cut.len() < flat.len() {
        cut.push('…');
    }
    cut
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
#[allow(dead_code)]
pub struct MemberUsage {
    pub model: String,
    pub usd: Option<f64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// Run one Claude invocation with tools disabled and validate its structured answer.
#[allow(dead_code)]
pub fn claude_call(
    command: &Res<Vec<String>>,
    model: &str,
    prompt: String,
    cwd: &Path,
    schema: &Value,
    timeout: Duration,
) -> Res<(Value, MemberUsage)> {
    let (output, meter, _) = invoke_claude(command, model, prompt, cwd, schema, timeout)?;
    Ok((output, MemberUsage {
        model: model.to_owned(),
        usd: claude_usd(&meter, model),
        input_tokens: meter.calls.values().map(|call| call.usage.context()).sum(),
        output_tokens: meter.output_tokens(),
    }))
}

fn claude_usd(meter: &Meter, model: &str) -> Option<f64> {
    (meter.observed
        && meter.calls.values().all(|call| call.priced)
        && price::usd(model, &price::CallUsage::default()).is_some())
    .then_some(meter.spent_usd)
}

fn invoke_claude(
    command: &Res<Vec<String>>,
    model: &str,
    prompt: String,
    cwd: &Path,
    schema: &Value,
    timeout: Duration,
) -> Res<(Value, Meter, Option<String>)> {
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
            cwd,
            readable: &[],
            schema,
            timeout,
            stop: &stop,
            raw_path: None,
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
    Ok((output, meter, answer.raw))
}

fn ask_claude(
    command: &Res<Vec<String>>,
    ask: Ask,
    tools: Tools,
    meter: &mut Meter,
    model: &str,
) -> Answer {
    meter.model = model.to_owned();
    meter.runs += 1;
    // Each run's closing report is its own call, so separate runs add up.
    let result_id = format!("{}:result", meter.runs);
    let tokens_before = meter.tokens();
    let output_before = meter.output_tokens();
    let mut argv = match command {
        Ok(argv) => argv.clone(),
        Err(e) => return Answer::bad(Status::Missing, 0, e.message.clone()),
    };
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
            // Allowing the tools by bare name would let them read any path; --restricted
            // confines the file tools to cwd and the --add-dir list instead.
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
            add_dirs(&mut argv, ask.readable);
            let local = ask.cwd.join(".claude/settings.local.json");
            if local.is_file() {
                argv.extend(["--settings".into(), local.to_string_lossy().into_owned()]);
            }
            deny_claude_siblings(&mut argv, &ask, "fable");
        }
    }
    let mut child = proc::command(&argv);
    child.current_dir(plain_path(ask.cwd));
    for name in FABLE_ENV_CLEARED {
        child.env_remove(name);
    }
    let mut result: Option<Value> = None;
    let mut usage_in_this_run = false;
    let finished = run_process(
        child,
        Some(ask.prompt),
        ask.timeout,
        ask.stop,
        "fable",
        ask.raw_path,
        &mut |line| {
            let Ok(event) = serde_json::from_slice::<Value>(line) else {
                return true;
            };
            match event["type"].as_str() {
                Some("assistant") => {
                    let message = &event["message"];
                    if let Some(u) = usage::call_usage(&message["usage"]) {
                        usage_in_this_run = true;
                        let reported_model = message["model"].as_str().unwrap_or(model);
                        let id = message["id"]
                            .as_str()
                            .map(|id| format!("{}:{id}", meter.runs));
                        meter.observe(id.as_deref(), reported_model, u);
                    }
                }
                Some("result") => {
                    if let Some(total) = usage::call_usage(&event["usage"]) {
                        if usage_in_this_run {
                            // The result carries the true output total: bill what the stream hid.
                            meter.settle_output(output_before, total.output, &meter.model.clone());
                        } else {
                            usage_in_this_run = true;
                            meter.observe(Some(&result_id), model, total);
                        }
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
                let text = reply["result"].as_str().unwrap_or("");
                let mut answer = checked(json_in(text), ask.schema, tokens, "fable");
                let denied = claude_denials(reply);
                if !denied.is_empty() && answer.status == Status::Ok {
                    answer.status = Status::Failed;
                    answer.output = None;
                }
                let denied =
                    (!denied.is_empty()).then(|| format!("refused: {}", denied.join("; ")));
                answer.detail = match (answer.status, answer.detail.take()) {
                    // A usable answer keeps its status; the refused reads stay on record.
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
                "exited without a result".to_owned()
            } else {
                text
            };
            Answer::bad(status, tokens, detail)
        }
    };
    answer.raw = raw;
    answer
}


mod agy;
pub(super) use agy::{ask_agy, ask_agy_stdin, ask_argon};
mod claude_adapter;

#[cfg(test)]
mod claude_call_tests;
#[cfg(test)]
mod reading_tests;
