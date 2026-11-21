//! One member's process: spawn it, meter it, and turn what it prints into an `Answer`.
mod agy;
mod claude;
#[cfg(test)]
mod claude_call_tests;
/// Members read evidence outside their cwd only through the CLIs' own confinement, and a
/// member that could not read says so instead of answering with nothing.
#[cfg(test)]
mod reading_tests;

pub(crate) use agy::{ask_agy, ask_agy_stdin};
pub(super) use agy::ask_argon;
pub(crate) mod gemini;
pub(super) use claude::ask_fable;
pub(crate) use claude::ask_fable_model;
pub use claude::{claude_call, MemberUsage};
pub(crate) use claude::claude_call_scoped;

use super::Status;
use crate::{
    base::{schema, Failure, Res},
    usage::price,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const STDERR_KEEP: usize = 64 * 1024;
pub(super) const ARGV_LIMIT_UTF16: usize = 30_000;

pub(crate) struct Answer {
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
pub(crate) struct Meter {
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
    closing_fields: claude::ReportedTokens,
}
#[derive(Default, Clone, Copy)]
struct Call {
    usage: price::CallUsage,
    reported: claude::ReportedTokens,
    usd: f64,
    unpriced: u64,
    tokens: u64,
    priced: bool,
    observed: bool,
    usage_unknown: bool,
}

fn revised_count(total: u64, before: u64, after: u64) -> Option<u64> {
    total.checked_sub(before)?.checked_add(after)
}

fn revise_field(row: &mut Value, field: &str, before: u64, after: u64) -> bool {
    let total = row.get(field).map_or(Some(0), Value::as_u64);
    let result = total.and_then(|v| revised_count(v, before, after));
    row[field] = json!(result);
    result.is_some()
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
            closing_fields: Default::default(),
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
            closing_fields: Default::default(),
        }
    }
    fn call_id(&mut self, id: Option<&str>) -> String {
        id.map(str::to_owned).unwrap_or_else(|| {
            self.anonymous += 1;
            format!("{}:anonymous-{}", self.runs, self.anonymous)
        })
    }
    fn observe(&mut self, id: Option<&str>, model: &str, usage: price::CallUsage) -> &mut Call {
        self.observe_usage(id, model, Some(usage))
    }
    fn observe_usage(
        &mut self,
        id: Option<&str>,
        model: &str,
        usage: Option<price::CallUsage>,
    ) -> &mut Call {
        self.observed = true;
        self.model = model.to_owned();
        let id = self.call_id(id);
        let call = self.calls.entry(id.clone()).or_default();
        let old = *call;
        call.usage_unknown = usage.is_none();
        call.usage.merge(&usage.unwrap_or_default());
        call.usage.cache_write_1h = call.usage.cache_write_1h.min(call.usage.cache_write);
        let fields = [call.usage.input, call.usage.cache_read, call.usage.cache_write, call.usage.output];
        let tokens = fields.into_iter().try_fold(0u64, u64::checked_add);
        match tokens.and_then(|n| revised_count(self.tokens, old.tokens, n).map(|sum| (n, sum))) {
            Some((n, sum)) => { call.tokens = n; self.tokens = sum; }
            None => {
                call.usage_unknown = true;
                call.usage = Default::default();
                call.tokens = 0;
                self.tokens -= old.tokens;
            }
        }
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
        if let Some(count) = revised_count(self.unpriced_calls, old_unknown, new_unknown) {
            self.unpriced_calls = count;
        } else {
            call.usage_unknown = true;
        }
        self.spent_usd += new.usd - old.usd;
        if let Some(n) = revised_count(self.unpriced_tokens, old.unpriced, new.unpriced) {
            self.unpriced_tokens = n;
        } else {
            call.usage_unknown = true;
        }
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
                if record.get("unpriced_calls").is_none() {
                    record["unpriced_calls"] = json!(u64::from(record["unpriced_tokens"].as_u64().unwrap_or(0) > 0));
                }
                let mut totals_known = revise_field(&mut record, "unpriced_calls", old_unknown, new_unknown);
                totals_known &= revise_field(&mut record, "unpriced_tokens", old.unpriced, new.unpriced);
                if new.usage_unknown {
                    record["unpriced_tokens"] = Value::Null;
                    totals_known = false;
                }
                record["priced_usd"] = json!(usd);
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
                    totals_known &= revise_field(&mut record, field, before, after);
                }
                let priced = totals_known && record["unpriced_calls"] == 0;
                record["usd"] = json!(priced.then_some(usd));
                record["price"] = json!(if priced { "known" } else { "unknown" });
                if !record["receipts"].is_object() {
                    record["receipts"] = json!({});
                }
                record["receipts"][format!("{}:{id}", self.instance)] = json!({
                    "model":model, "input_tokens":new.usage.context(),
                    "cached_input_tokens":new.usage.cache_read,
                    "uncached_input_tokens":new.usage.input + new.usage.cache_write,
                    "output_tokens":new.usage.output, "usd":new.priced.then_some(new.usd),
                    "unpriced_tokens":(!new.usage_unknown).then_some(new.unpriced),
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
        call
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
    pub(crate) fn charge_answer(&mut self, answer: &mut Answer, model: &str) {
        self.model = model.to_owned();
        let r = answer_receipt(answer, model);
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
    pub(crate) fn run_receipt(&self) -> std::collections::BTreeMap<String, Value> {
        self.receipt_since(self.runs)
    }
    pub(super) fn next_run(&self) -> u64 {
        self.runs + 1
    }
    pub(super) fn receipt_since(&self, run: u64) -> std::collections::BTreeMap<String, Value> {
        let mut totals = Some((0_u64, 0_u64, 0_u64, 0_u64));
        let mut cost = 0.0;
        let mut observed = false;
        let mut priced = true;
        let mut usage_unknown = false;
        for (id, c) in &self.calls {
            let run_id = id.split_once(':').and_then(|(n, _)| n.parse::<u64>().ok());
            if !c.observed || !run_id.is_some_and(|n| n >= run) {
                continue;
            }
            observed = true;
            priced &= c.priced;
            usage_unknown |= c.usage_unknown;
            totals = totals.and_then(|(input, cached, output, unpriced)| Some((
                input.checked_add(c.usage.checked_context()?)?,
                cached.checked_add(c.usage.cache_read)?,
                output.checked_add(c.usage.output)?,
                unpriced.checked_add(c.unpriced)?,
            )));
            cost += c.usd;
        }
        usage_unknown |= totals.is_none() || !observed;
        let (input, cached, output, unpriced) = totals.unwrap_or_default();
        let mut r = receipt(&self.model, input, cached, output,
            (!usage_unknown && priced && cost.is_finite()).then_some(cost),
            unpriced);
        if usage_unknown {
            r.insert("usage_unknown".into(), json!(true));
            for key in ["input_tokens", "cached_input_tokens", "uncached_input_tokens", "output_tokens", "usd", "unpriced_tokens"] {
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
    let mut r = receipt_value(turn_usage(answer, model));
    r.as_object_mut().unwrap().remove("detail");
    serde_json::from_value(r).unwrap()
}

pub(super) fn receipt_value(usage: crate::usage::receipt::UsageReceipt) -> Value {
    let unknown = usage.usage_unknown;
    let mut value: Value = usage.into();
    if unknown {
        value["unpriced_tokens"] = Value::Null;
    }
    value
}

pub(super) fn turn_usage(answer: &Answer, model: &str) -> crate::usage::receipt::UsageReceipt {
    if model.starts_with("gemini-") {
        return gemini::turn_usage(answer.raw.as_deref(), model);
    }
    let mut receipt = crate::usage::receipt::UsageReceipt::from_raw(answer.raw.as_deref(), model, answer.tokens);
    if receipt.input_tokens.checked_add(receipt.output_tokens).is_none() {
        receipt.usage_unknown = true;
        receipt.usd = None;
    }
    receipt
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
    mut launch: crate::sandbox::provider::Child,
    stdin: Option<String>,
    timeout: Duration,
    member: &str,
    ask: &Ask<'_>,
    on_line: &mut dyn FnMut(&[u8]) -> bool,
) -> std::io::Result<Finished> {
    let child = &mut launch.process;
    // Reporting failure must not abort a paid call or invent an occupancy.
    let _running = super::running::Member::start(ask.data_home, member).ok();
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let stdout = child.stdout.take().unwrap();
    let stderr_pipe = child.stderr.take().unwrap();
    let fixture_log = launch.fixture_log.take();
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
        let mut stderr_pipe = BufReader::new(stderr_pipe);
        let mut line = Vec::new();
        while let Ok(n) = stderr_pipe.read_until(b'\n', &mut line) {
            if n == 0 {
                break;
            }
            if fixture_log.as_ref().is_some_and(|log| log.record(String::from_utf8_lossy(&line).trim_end())) {
                line.clear();
                continue;
            }
            let mut kept = sink.lock().unwrap_or_else(|e| e.into_inner());
            kept.extend_from_slice(&line);
            let excess = kept.len().saturating_sub(STDERR_KEEP);
            kept.drain(..excess);
            line.clear();
        }
    });
    let start = Instant::now();
    let mut stdout = Vec::new();
    let mut raw_file: Option<std::fs::File> = None;
    let mut exited_at = None;
    let end = loop {
        if ask.stop.load(Ordering::SeqCst) {
            let _ = child.kill();
            break End::Stopped;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            break End::Timeout;
        }
        match lines.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                if let Some(path) = ask.raw_path {
                    let write = (|| -> std::io::Result<()> {
                        if raw_file.is_none() {
                            raw_file = Some(std::fs::File::create(path)?);
                        }
                        raw_file.as_mut().unwrap().write_all(&line)
                    })();
                    if let Err(e) = write {
                        let _ = child.kill();
                        return Err(e);
                    }
                }
                stdout.extend_from_slice(&line);
                if !on_line(&line) {
                    let _ = child.kill();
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
    let _ = child.wait();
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

fn launch_member(
    provider: crate::sandbox::provider::Provider,
    argv: &[String],
    configured: usize,
    ask: &Ask<'_>,
    config: Option<&Path>,
) -> Res<crate::sandbox::provider::Child> {
    let mut scope = ask.scope.clone();
    scope.files.extend(ask.readable.iter().filter(|p| p.is_file()).cloned());
    scope.files.extend(config.map(Path::to_path_buf));
    crate::council::sandbox_guard::launch(provider, &argv[..configured], &argv[configured..], &scope)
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

pub(crate) struct Ask<'a> {
    pub prompt: String,
    pub cwd: &'a Path,
    /// Individual packet inputs declared by the caller.
    pub readable: &'a [PathBuf],
    pub schema: &'a Value,
    pub timeout: Duration,
    pub stop: &'a AtomicBool,
    pub raw_path: Option<&'a Path>,
    pub scope: &'a crate::base::proc::ReadScope,
    pub data_home: &'a Path,
}

/// What a Claude member may use. There is no variant that writes or runs commands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tools {
    None,
    /// Read, Glob and Grep within the confined packet workspace.
    ReadOnly,
}
pub(super) const READ_ONLY_TOOLS: &str = "Read,Glob,Grep";

/// The start of a reply, on one line, so a failure says what the member answered instead.
fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = flat.chars().take(240).collect();
    if cut.len() < flat.len() {
        cut.push('…');
    }
    cut
}

#[allow(dead_code)]
pub(super) fn ask_argon_stdin(command: &Res<Vec<String>>, ask: Ask, schema_path: &Path) -> Answer {
    ask_agy_stdin(command, ask, schema_path, super::ARGON_MODEL)
}
