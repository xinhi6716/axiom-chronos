//! One member's process: spawn it, meter it, and turn what it prints into an `Answer`.
use super::{Status, ARGON_MODEL, FABLE_MODEL};
use super::evidence::{agy_evidence, deny_claude_siblings, plain_path, PlanTemp};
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
    let r = crate::usage::receipt::UsageReceipt::from_raw(answer.raw.as_deref(), model, answer.tokens);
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
    let _running = super::running::Member::start(&crate::base::data_home().unwrap_or_else(|_| crate::base::axiom_home()), member).ok();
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
    let usd = (meter.observed
        && meter.calls.values().all(|call| call.priced)
        && price::usd(model, &price::CallUsage::default()).is_some())
    .then_some(meter.spent_usd);
    let usage = MemberUsage {
        model: model.to_owned(),
        usd,
        input_tokens: meter.calls.values().map(|call| call.usage.context()).sum(),
        output_tokens: meter.output_tokens(),
    };
    Ok((output, usage))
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
        return Some(input.unwrap_or(0) + output.unwrap_or(0));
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
fn agy_answer(envelope: &Value, shape: &Value) -> Answer {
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
    // Prose where the answer should be: say what agy answered, not that the envelope lacks fields.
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
pub(super) fn ask_argon(command: &Res<Vec<String>>, ask: Ask, schema_path: &Path) -> Answer {
    ask_agy(command, ask, schema_path, ARGON_MODEL)
}

/// `--sandbox --mode plan` keeps agy read-only; `--add-dir` widens only what it may read.
pub(super) fn ask_agy(
    command: &Res<Vec<String>>,
    ask: Ask,
    schema_path: &Path,
    model: &str,
) -> Answer {
    match agy_evidence(&ask, schema_path) {
        Err(e) => Answer::bad(Status::Failed, 0, format!("agy evidence isolation: {e}")),
        Ok(None) => ask_agy_direct(command, ask.cwd, ask, schema_path, model),
        Ok(Some(view)) => ask_agy_direct(
            command,
            ask.cwd,
            Ask {
                prompt: view.prompt.clone(),
                cwd: &view.cwd,
                readable: &view.readable,
                schema: ask.schema,
                timeout: ask.timeout,
                stop: ask.stop,
                raw_path: ask.raw_path,
            },
            schema_path,
            model,
        ),
    }
}
fn ask_agy_direct(command: &Res<Vec<String>>, project: &Path, ask: Ask, schema_path: &Path, model: &str) -> Answer {
    let mut argv = match command {
        Ok(argv) => argv.clone(),
        Err(e) => return Answer::bad(Status::Missing, 0, e.message.clone()),
    };
    // A prompt too long for a command line goes on stdin (agy's stream-json input) instead.
    if ask.prompt.encode_utf16().count() > ARGV_LIMIT_UTF16 {
        return ask_agy_stdin_direct(command, project, ask, schema_path, model);
    }
    argv.extend([
        "--model".to_string(),
        model.to_string(),
        "--output-format".to_string(),
        "json".to_string(),
        "--json-schema".to_string(),
        plain_path(schema_path).to_string_lossy().into_owned(),
        "--print-timeout".to_string(),
        format!("{}s", ask.timeout.as_secs().max(1)),
        "--sandbox".to_string(),
        "--mode".to_string(),
        "plan".to_string(),
    ]);
    add_dirs(&mut argv, ask.readable);
    if argv
        .iter()
        .map(|a| a.encode_utf16().count() + 3)
        .sum::<usize>()
        + ask.prompt.encode_utf16().count()
        > COMMAND_LINE_LIMIT_UTF16
    {
        return ask_agy_stdin_direct(command, project, ask, schema_path, model);
    }
    argv.extend(["--print".to_string(), ask.prompt.clone()]);
    let mut child = proc::command(&argv);
    child.current_dir(plain_path(ask.cwd));
    child.env_remove(super::ENV);
    let _temp = match PlanTemp::open(&mut child, project, schema_path) {
        Ok(temp) => temp,
        Err(e) => return spawn_failure(e),
    };
    // A margin past --print-timeout, so agy can report its own timeout first.
    let limit = ask.timeout + Duration::from_secs(30);
    let finished = match run_process(
        child,
        None,
        limit,
        ask.stop,
        "argon",
        ask.raw_path,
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

#[cfg(test)]
mod claude_call_tests {
    use super::*;

    pub(super) fn fake(extra: &[String]) -> Res<Vec<String>> {
        let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| {
            let names = if cfg!(windows) {
                ["python", "python3"]
            } else {
                ["python3", "python"]
            };
            names
                .into_iter()
                .find(|name| {
                    crate::base::proc::cmd(name)
                        .arg("--version")
                        .output()
                        .is_ok_and(|o| o.status.success())
                })
                .expect("Python not found")
                .to_owned()
        });
        let mut argv = vec![
            python,
            "-I".into(),
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fakes/fake_member.py")
                .to_string_lossy()
                .into_owned(),
        ];
        argv.extend_from_slice(extra);
        Ok(argv)
    }

    #[test]
    fn single_call_returns_scripted_answer_and_usage() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::single_call_returns_scripted_answer_and_usage")) { return; }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("script.json");
        let log = dir.path().join("log.jsonl");
        std::fs::write(
            &script,
            json!([{"match":"hello", "reply":{"answer":"world"}}]).to_string(),
        )
        .unwrap();
        let command = fake(&[
            format!("--fake-script={}", script.display()),
            format!("--fake-log={}", log.display()),
        ]);
        let shape = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
        let (answer, usage) = claude_call(
            &command,
            FABLE_MODEL,
            "hello".into(),
            dir.path(),
            &shape,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(answer, json!({"answer":"world"}));
        assert_eq!(usage.model, FABLE_MODEL);
        assert_eq!((usage.input_tokens, usage.output_tokens), (7000, 500));
        assert!((usage.usd.unwrap() - 0.0684).abs() < 1e-10);
        let logged: Value =
            serde_json::from_str(std::fs::read_to_string(log).unwrap().trim()).unwrap();
        assert!(logged["argv"]
            .as_array()
            .unwrap()
            .windows(2)
            .any(|v| v[0] == "--model" && v[1] == FABLE_MODEL));
        assert_eq!(logged["prompt"], "hello");
    }

    #[test]
    fn missing_command_and_timeout_are_errors() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::missing_command_and_timeout_are_errors")) { return; }
        let dir = tempfile::tempdir().unwrap();
        let shape = json!({"type":"object"});
        let missing = Err(Failure::new("not_installed", "missing"));
        assert!(claude_call(
            &missing,
            FABLE_MODEL,
            String::new(),
            dir.path(),
            &shape,
            Duration::from_secs(5)
        )
        .is_err());
        let absent = Ok(vec![dir
            .path()
            .join("no-such-command")
            .to_string_lossy()
            .into_owned()]);
        assert!(claude_call(
            &absent,
            FABLE_MODEL,
            String::new(),
            dir.path(),
            &shape,
            Duration::from_secs(5)
        )
        .is_err());
        let hanging = fake(&["--fake-scenario=hang".into()]);
        assert!(claude_call(
            &hanging,
            FABLE_MODEL,
            String::new(),
            dir.path(),
            &shape,
            Duration::from_millis(250)
        )
        .is_err());
    }

    #[test]
    fn unpriced_usage_has_no_usd() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::unpriced_usage_has_no_usd")) { return; }
        let dir = tempfile::tempdir().unwrap();
        let shape = json!({"type":"object"});
        let command = fake(&["--fake-scenario=unpriced".into()]);
        let (_, usage) = claude_call(
            &command,
            "claude-experimental-x",
            String::new(),
            dir.path(),
            &shape,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(usage.usd, None);
        assert_eq!((usage.input_tokens, usage.output_tokens), (7000, 500));
        let ledger = dir.path().join("unknown-zero.json");
        let mut meter = Meter::open(&ledger, "zero", 0.0).unwrap();
        meter.runs = 1;
        meter.observe(Some("1:zero"), "no-such-model", price::CallUsage::default());
        assert!(meter.run_receipt()["usd"].is_null());
        let saved: Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
        assert!(saved["usd"].is_null());
        assert_eq!(saved["unpriced_calls"], 1);
        assert_eq!(Meter::open(&ledger, "zero", 0.0).unwrap().unpriced_calls, 1);
    }
}

/// Members read evidence outside their cwd only through the CLIs' own confinement, and a
/// member that could not read says so instead of answering with nothing.
#[cfg(test)]
mod reading_tests {
    use super::claude_call_tests::fake;
    use super::*;

    const EVIDENCE: &str = "P1 is confirmed by units.tsv line 12";

    struct Dirs {
        _root: tempfile::TempDir,
        cwd: PathBuf,
        refs: PathBuf,
        store: PathBuf,
        file: PathBuf,
        log: PathBuf,
        schema_path: PathBuf,
        shape: Value,
    }
    fn dirs() -> Dirs {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("project");
        let refs = root.path().join("home").join("refs");
        let store = root.path().join("home").join("orchestrate").join("proj");
        for dir in [&cwd, &refs, &store] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let file = refs.join("brief.md");
        std::fs::write(&file, EVIDENCE).unwrap();
        assert!(!file.starts_with(&cwd), "the evidence must lie outside cwd");
        let shape = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
        let schema_path = root.path().join("schema.json");
        std::fs::write(&schema_path, shape.to_string()).unwrap();
        Dirs {
            log: root.path().join("log.jsonl"),
            _root: root,
            cwd,
            refs,
            store,
            file,
            schema_path,
            shape,
        }
    }
    impl Dirs {
        fn command(&self, scenario: &str) -> Res<Vec<String>> {
            fake(&[
                format!("--fake-log={}", self.log.display()),
                format!("--fake-scenario={scenario}"),
            ])
        }
        fn ask<'a>(&'a self, readable: &'a [PathBuf], stop: &'a AtomicBool) -> Ask<'a> {
            Ask {
                prompt: format!(
                    "Confirm P1 from the brief.\nREAD-EVIDENCE {}\n",
                    self.file.display()
                ),
                cwd: &self.cwd,
                readable,
                schema: &self.shape,
                timeout: Duration::from_secs(30),
                stop,
                raw_path: None,
            }
        }
        fn argv(&self) -> Vec<String> {
            let text = std::fs::read_to_string(&self.log).unwrap();
            let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
            serde_json::from_value(last["argv"].clone()).unwrap()
        }
    }
    fn added(argv: &[String]) -> Vec<PathBuf> {
        argv.windows(2)
            .filter(|w| w[0] == "--add-dir")
            .map(|w| PathBuf::from(&w[1]))
            .collect()
    }
    fn value_of<'a>(argv: &'a [String], flag: &str) -> &'a str {
        let at = argv
            .iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("{flag} in {argv:?}"));
        &argv[at + 1]
    }

    #[test]
    fn agy_adds_each_readable_dir_stays_in_plan_mode_and_reads_outside_cwd() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::agy_adds_each_readable_dir_stays_in_plan_mode_and_reads_outside_cwd")) { return; }
        let d = dirs();
        let stop = AtomicBool::new(false);
        let readable = vec![d.cwd.clone(), d.refs.clone(), d.store.clone()];
        let answer = ask_agy(
            &d.command(""),
            d.ask(&readable, &stop),
            &d.schema_path,
            ARGON_MODEL,
        );
        assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
        assert_eq!(answer.output, Some(json!({"answer": EVIDENCE})));
        assert_eq!(answer.detail, None);
        let argv = d.argv();
        assert_eq!(added(&argv), readable);
        assert!(argv.iter().any(|a| a == "--sandbox"));
        assert_eq!(value_of(&argv, "--mode"), "plan");
        assert_eq!(argv[argv.len() - 2], "--print");
        assert!(argv[argv.len() - 1].contains("READ-EVIDENCE"));
    }

    #[test]
    fn a_prompt_too_long_for_a_command_line_goes_to_agy_on_stdin() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::a_prompt_too_long_for_a_command_line_goes_to_agy_on_stdin")) { return; }
        // The official 3.0.0 wish blocked at its council round with "prompt is too long for a
        // command line": Argon's prompt (with the dossier) exceeded ARGV_LIMIT_UTF16.
        let d = dirs();
        let stop = AtomicBool::new(false);
        let readable = vec![d.cwd.clone(), d.refs.clone(), d.store.clone()];
        let mut ask = d.ask(&readable, &stop);
        ask.prompt = format!(
            "{}\n{}",
            ask.prompt,
            "dossier 漢 ".repeat(ARGV_LIMIT_UTF16 / 5)
        );
        assert!(ask.prompt.encode_utf16().count() > ARGV_LIMIT_UTF16);
        let long = ask.prompt.clone();
        let answer = ask_agy(&d.command(""), ask, &d.schema_path, ARGON_MODEL);
        assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
        assert_eq!(answer.output, Some(json!({"answer": EVIDENCE})));
        let argv = d.argv();
        assert_eq!(value_of(&argv, "--input-format"), "stream-json");
        assert_eq!(value_of(&argv, "--output-format"), "stream-json");
        assert!(!argv.iter().any(|a| a == "--print"));
        assert_eq!(added(&argv), readable);
        assert_eq!(value_of(&argv, "--mode"), "plan");
        let text = std::fs::read_to_string(&d.log).unwrap();
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(last["prompt"].as_str(), Some(long.as_str()));
    }

    #[test]
    fn stream_result_reads_the_real_agy_stream() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::stream_result_reads_the_real_agy_stream")) { return; }
        // Lines the real agy printed on 2026-11-15 for a stream-json turn, trimmed.
        let stdout = concat!(
            "{\"event\":\"init\",\"conversation_id\":\"73fe\",\"init\":{\"model\":\"gemini-4-argon-high\"}}\n",
            "{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"state\":\"DONE\",\"text_delta\":\"\"}}\n",
            "{\"event\":\"result\",\"result\":{\"conversation_id\":\"73fe\",\"status\":\"SUCCESS\",\"response\":\"{\\\"ok\\\":true}\",\"num_turns\":1,",
            "\"usage\":{\"input_tokens\":15181,\"output_tokens\":1485,\"total_tokens\":16666}}}\n",
        );
        let envelope = stream_result(stdout).unwrap();
        assert_eq!(envelope["status"], "SUCCESS");
        let shape =
            json!({"type":"object","required":["ok"],"properties":{"ok":{"type":"boolean"}}});
        let answer = agy_answer(&envelope, &shape);
        assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
        assert_eq!(answer.output, Some(json!({"ok": true})));
        assert_eq!(answer.tokens, 16666);
        let rejected = "{\"event\":\"result\",\"result\":{\"status\":\"ERROR\",\"response\":\"\",\"error\":\"stream input message is missing the \\\"event\\\" field\"}}\n";
        assert_eq!(stream_result(rejected).unwrap()["status"], "ERROR");
        assert!(stream_result("not json\n").is_none());
    }

    #[test]
    fn agy_empty_response_reports_why() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::agy_empty_response_reports_why")) { return; }
        let d = dirs();
        let stop = AtomicBool::new(false);
        let cwd_only = vec![d.cwd.clone()];
        let refused = ask_agy(
            &d.command(""),
            d.ask(&cwd_only, &stop),
            &d.schema_path,
            ARGON_MODEL,
        );
        assert_eq!(refused.status, Status::Malformed);
        assert_eq!(
            refused.detail.as_deref(),
            Some("argon: empty response; agy refused read_file (ReadFile)")
        );
        assert_eq!(refused.tokens, 17360);
        assert!(refused.raw.unwrap().contains("denied_actions"));
        let mut ask = d.ask(&cwd_only, &stop);
        ask.prompt = "Say something.".into();
        let empty = ask_agy(
            &d.command("empty-response"),
            ask,
            &d.schema_path,
            ARGON_MODEL,
        );
        assert_eq!(empty.status, Status::Malformed);
        assert_eq!(empty.detail.as_deref(), Some("argon: empty response"));
    }

    #[test]
    fn the_observed_argon_envelope_is_an_empty_response_not_a_schema_error() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::the_observed_argon_envelope_is_an_empty_response_not_a_schema_error")) { return; }
        // The 3.0.0 wish's 01-investigation/argon/raw.txt, trimmed to the fields that matter.
        let envelope = json!({"conversation_id":"cc32a6cd","status":"SUCCESS","response":"","duration_seconds":18.97,"num_turns":1,
            "usage":{"input_tokens":16250,"output_tokens":1110,"thinking_tokens":1003,"cache_read_tokens":0,"total_tokens":17360},
            "denied_actions":[{"action":"read_file","display_name":"ReadFile"}]});
        let shape =
            json!({"type":"object","required":["items"],"properties":{"items":{"type":"array"}}});
        let answer = agy_answer(&envelope, &shape);
        assert_eq!(answer.status, Status::Malformed);
        assert_eq!(
            answer.detail.as_deref(),
            Some("argon: empty response; agy refused read_file (ReadFile)")
        );
        assert_eq!(answer.tokens, 17360);
        let mut usable = envelope.clone();
        usable["response"] = json!("{\"items\":[]}");
        let answer = agy_answer(&usable, &shape);
        assert_eq!(answer.status, Status::Failed);
        assert_eq!(
            answer.detail.as_deref(),
            Some("agy refused read_file (ReadFile)")
        );
        // An object without envelope fields is a (wrong) answer, not an empty one.
        let answer = agy_answer(&json!({"wrong": true}), &shape);
        assert_eq!(answer.status, Status::Malformed);
        assert_eq!(answer.detail.as_deref(), Some("argon: $.items: required"));
        // Prose instead of JSON is reported as what agy said.
        let mut prose = envelope.clone();
        prose["response"] = json!("I could not open the brief, so I have no findings.");
        let answer = agy_answer(&prose, &shape);
        assert_eq!(answer.status, Status::Malformed);
        assert_eq!(
            answer.detail.as_deref(),
            Some("argon: no JSON object; agy refused read_file (ReadFile); it replied: I could not open the brief, so I have no findings.")
        );
    }

    #[test]
    fn fable_reads_outside_cwd_with_read_only_tools_confined_to_the_readable_dirs() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::fable_reads_outside_cwd_with_read_only_tools_confined_to_the_readable_dirs")) { return; }
        let d = dirs();
        let stop = AtomicBool::new(false);
        let readable = vec![d.cwd.clone(), d.refs.clone(), d.store.clone()];
        let mut meter = Meter::single_call();
        let answer = ask_fable(
            &d.command(""),
            d.ask(&readable, &stop),
            Tools::ReadOnly,
            &mut meter,
        );
        assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
        assert_eq!(answer.output, Some(json!({"answer": EVIDENCE})));
        let argv = d.argv();
        assert_eq!(value_of(&argv, "--tools"), READ_ONLY_TOOLS);
        assert_eq!(value_of(&argv, "--allowedTools"), READ_ONLY_TOOLS);
        assert!(argv.iter().any(|a| a == "--restricted"));
        assert_eq!(added(&argv), readable);
        for tool in ["Write", "Edit", "Bash", "PowerShell", "WebFetch"] {
            assert!(!argv.iter().any(|a| a.contains(tool)), "{tool} in {argv:?}");
        }
        // Everything else in the invocation is unchanged.
        assert_eq!(value_of(&argv, "--model"), FABLE_MODEL);
        assert_eq!(value_of(&argv, "--setting-sources"), "local");
        assert!(argv.iter().any(|a| a == "--strict-mcp-config"));
    }

    #[test]
    fn fable_refused_read_and_tools_off_are_reported_with_the_reason() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::fable_refused_read_and_tools_off_are_reported_with_the_reason")) { return; }
        let d = dirs();
        let stop = AtomicBool::new(false);
        let cwd_only = vec![d.cwd.clone()];
        let mut meter = Meter::single_call();
        let refused = ask_fable(
            &d.command(""),
            d.ask(&cwd_only, &stop),
            Tools::ReadOnly,
            &mut meter,
        );
        assert_eq!(refused.status, Status::Malformed);
        let detail = refused.detail.unwrap();
        assert!(
            detail.starts_with("fable: no JSON object; refused: Read "),
            "{detail}"
        );
        assert!(detail.contains(&d.file.display().to_string()), "{detail}");
        assert!(detail.contains("it replied: I could not read"), "{detail}");
        let off = ask_fable(
            &d.command(""),
            d.ask(&cwd_only, &stop),
            Tools::None,
            &mut meter,
        );
        assert_eq!(off.status, Status::Malformed);
        let argv = d.argv();
        assert_eq!(value_of(&argv, "--tools"), "");
        assert!(added(&argv).is_empty() && !argv.iter().any(|a| a == "--restricted"));
        assert!(off.detail.unwrap().contains("it replied: I could not read"));
    }

    #[test]
    fn fable_that_cannot_comply_says_what_it_answered() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::fable_that_cannot_comply_says_what_it_answered")) { return; }
        let d = dirs();
        let stop = AtomicBool::new(false);
        let mut ask = d.ask(&[], &stop);
        ask.prompt = "Return the failures.".into();
        let answer = ask_fable(
            &d.command("prose"),
            ask,
            Tools::ReadOnly,
            &mut Meter::single_call(),
        );
        assert_eq!(answer.status, Status::Malformed);
        assert_eq!(
            answer.detail.as_deref(),
            Some("fable: no JSON object; it replied: I cannot produce that JSON: I have no findings to report.")
        );
    }
}

// agy stream-json transport: every agy call whose prompt does not fit on a command line.
#[allow(dead_code)]
pub(super) fn ask_argon_stdin(command: &Res<Vec<String>>, ask: Ask, schema_path: &Path) -> Answer {
    ask_agy_stdin(command, ask, schema_path, ARGON_MODEL)
}

/// The prompt goes on stdin as one stream-json message. agy's protocol (checked against the
/// real CLI on 2026-11-15): input `{"event":"user","message":{"role":"user","content":[...]}}`;
/// output NDJSON events ending in `{"event":"result","result":{status,response,usage,...}}`,
/// where `result` is the same envelope `--output-format json` prints. Same read-only sandbox
/// and readable directories as the command-line transport.
pub(super) fn ask_agy_stdin(
    command: &Res<Vec<String>>,
    ask: Ask,
    schema_path: &Path,
    model: &str,
) -> Answer {
    match agy_evidence(&ask, schema_path) {
        Err(e) => Answer::bad(Status::Failed, 0, format!("agy evidence isolation: {e}")),
        Ok(None) => ask_agy_stdin_direct(command, ask.cwd, ask, schema_path, model),
        Ok(Some(view)) => ask_agy_stdin_direct(
            command,
            ask.cwd,
            Ask {
                prompt: view.prompt.clone(),
                cwd: &view.cwd,
                readable: &view.readable,
                schema: ask.schema,
                timeout: ask.timeout,
                stop: ask.stop,
                raw_path: ask.raw_path,
            },
            schema_path,
            model,
        ),
    }
}
fn ask_agy_stdin_direct(
    command: &Res<Vec<String>>,
    project: &Path,
    ask: Ask,
    schema_path: &Path,
    model: &str,
) -> Answer {
    let mut argv = match command {
        Ok(argv) => argv.clone(),
        Err(e) => return Answer::bad(Status::Missing, 0, e.message.clone()),
    };
    argv.extend([
        "--model".to_owned(),
        model.to_owned(),
        "--input-format".to_owned(),
        "stream-json".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--json-schema".to_owned(),
        plain_path(schema_path).to_string_lossy().into_owned(),
        "--print-timeout".to_owned(),
        format!("{}s", ask.timeout.as_secs().max(1)),
        "--sandbox".to_owned(),
        "--mode".to_owned(),
        "plan".to_owned(),
    ]);
    add_dirs(&mut argv, ask.readable);
    let input = format!(
        "{}\n",
        json!({"event":"user","message":{"role":"user","content":[{"type":"text","text":ask.prompt}]}})
    );
    let mut child = proc::command(&argv);
    child.current_dir(plain_path(ask.cwd));
    child.env_remove(super::ENV);
    let _temp = match PlanTemp::open(&mut child, project, schema_path) {
        Ok(temp) => temp,
        Err(e) => return spawn_failure(e),
    };
    // A margin past --print-timeout, so agy can report its own timeout first.
    let limit = ask.timeout + Duration::from_secs(30);
    let finished = match run_process(
        child,
        Some(input),
        limit,
        ask.stop,
        "argon",
        ask.raw_path,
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
fn stream_result(stdout: &str) -> Option<Value> {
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
// END agy stream-json transport
