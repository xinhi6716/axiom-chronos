use crate::base::{self, Failure, Res};
use crate::base::price;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File, OpenOptions, TryLockError},
    io::{ErrorKind, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptOpen {
    pub unit: Option<String>,
    pub attempt_id: String,
    pub stage: String,
    pub role: String,
    pub model: String,
    pub effort: String,
    pub reason: String,
    pub claimed_ms: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptEnd {
    Completed,
    Failed,
    Timeout,
    Interrupted,
    Crashed,
}
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_cached: Option<u64>,
    pub input_uncached: Option<u64>,
    pub output: Option<u64>,
    pub usd: Option<f64>,
    pub price_version: Option<String>,
}

#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct ReceiptUsage {
    #[serde(flatten)]
    pub(crate) common: Usage,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write_1h: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Open,
    Settle,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Receipt {
    v: u8,
    kind: Kind,
    #[serde(flatten)]
    pub(crate) claim: AttemptOpen,
    pub(crate) module: Option<String>,
    pid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    process_start: Option<String>,
    ended_ms: Option<u64>,
    end: Option<AttemptEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit_attempt_id: Option<String>,
    pub(crate) usage: Option<ReceiptUsage>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    evidence_errors: BTreeMap<String, String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    experiment: Option<Experiment>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Experiment {
    #[serde(skip_serializing_if = "Option::is_none")]
    hypothesis: Option<Hypothesis>,
    metric: String,
    before: f64,
    after: f64,
    #[serde(default)]
    delta: f64,
    verdict: String,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Hypothesis {
    text: String,
    mechanism: String,
}

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_attempt_receipt", message)
}

fn read_optional(path: &Path) -> Res<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}

fn read_evidence<T: serde::de::DeserializeOwned>(
    path: &Path,
    source: &str,
    errors: &mut BTreeMap<String, String>,
) -> Option<T> {
    let message = match read_optional(path) {
        Ok(Some(bytes)) => match serde_json::from_slice(&bytes) {
            Ok(evidence) => return Some(evidence),
            Err(error) => error.to_string(),
        },
        Ok(None) => return None,
        Err(error) => error.message,
    };
    errors.insert(source.to_owned(), message);
    None
}

struct AttemptLock {
    holder: PathBuf,
    _file: File,
}

impl Drop for AttemptLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.holder);
    }
}

fn lock(dir: &Path, operation: &str) -> Res<AttemptLock> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(5);
    fs::create_dir_all(dir).map_err(io)?;
    let path = dir.join("attempts.lock");
    let holder = dir.join("attempts.holder");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(io)?;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::Error(error)) => return Err(io(error)),
            Err(TryLockError::WouldBlock) => {}
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let record = fs::read_to_string(&holder).unwrap_or_default();
            let pid = record.lines().find_map(|line| {
                line.strip_prefix("pid=").and_then(|pid| pid.parse().ok())
            });
            let known = pid.is_some_and(base::proc::pid_alive)
                && record.lines().any(|line| line.starts_with("process_start="));
            let label = if known { "holder" } else { "holder unknown" };
            return Err(Failure::new(
                "lock_timeout",
                format!(
                    "lock={} operation={operation} waited_ms={} {label}: {}",
                    path.display(),
                    started.elapsed().as_millis(),
                    record.trim()
                ),
            ));
        }
        std::thread::sleep(left.min(Duration::from_millis(5)));
    }
    let pid = std::process::id();
    let record = format!(
        "pid={pid}\nprocess_start={}\ncall={:?}\noperation={operation}\nstarted={}\n",
        process_start(pid).unwrap_or_else(|| "unknown".into()),
        std::thread::current().id(),
        base::now_iso()
    );
    base::atomic_write(&holder, record.as_bytes()).map_err(io)?;
    Ok(AttemptLock { holder, _file: file })
}

fn process_start(pid: u32) -> Option<String> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, FILETIME},
            System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [start, exit, kernel, user] = &mut times;
        let ok = GetProcessTimes(handle, start, exit, kernel, user);
        CloseHandle(handle);
        let creation = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
        (ok != 0).then(|| creation.to_string())
    }
    #[cfg(target_os = "linux")]
    {
        let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
        let name_end = stat.iter().rposition(|&byte| byte == b')')?;
        let fields = std::str::from_utf8(&stat[name_end + 1..]).ok()?;
        let start = fields.split_ascii_whitespace().nth(19)?.parse::<u64>().ok()?;
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(format!("{}:{start}", boot.trim()))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

fn owner_alive(row: &Receipt, pid: u32) -> bool {
    if !base::proc::pid_alive(pid) {
        return false;
    }
    match row.process_start.as_deref() {
        Some(start) if pid == row.pid => process_start(pid).is_none_or(|current| current == start),
        _ => true,
    }
}

struct Journal {
    path: PathBuf,
    committed: usize,
    newline: bool,
    rows: Vec<Receipt>,
    index: HashMap<String, usize>,
}

impl Journal {
    fn read(dir: &Path) -> Res<Self> {
        let path = dir.join("attempts.jsonl");
        let bytes = read_optional(&path)?.unwrap_or_default();
        let mut journal = Self {
            path,
            committed: 0,
            newline: true,
            rows: Vec::new(),
            index: HashMap::new(),
        };
        for (i, line) in bytes.split_inclusive(|&b| b == b'\n').enumerate() {
            let newline = line.ends_with(b"\n");
            let row: Receipt = match serde_json::from_slice(line) {
                Ok(row) => row,
                Err(_) if !newline => break,
                Err(e) => return Err(invalid(format!("attempts.jsonl:{}: {e}", i + 1))),
            };
            if row.v != 1 {
                return Err(invalid(format!("unsupported receipt version {}", row.v)));
            }
            let id = &row.claim.attempt_id;
            match (row.kind, journal.index.get(id).copied()) {
                (Kind::Open, None) if row.end.is_none() && row.ended_ms.is_none() => {
                    journal.index.insert(id.clone(), journal.rows.len());
                    journal.rows.push(row);
                }
                (Kind::Settle, Some(at))
                    if journal.rows[at].kind == Kind::Open
                        && row.end.is_some()
                        && row.ended_ms.is_some() =>
                {
                    journal.rows[at] = row
                }
                _ => return Err(invalid(format!("invalid event sequence for {id}"))),
            }
            journal.committed += line.len();
            journal.newline = newline;
        }
        Ok(journal)
    }

    fn get(&self, id: &str) -> Option<&Receipt> {
        self.index.get(id).map(|&at| &self.rows[at])
    }

    fn append(&self, rows: &[Receipt]) -> Res<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut bytes = Vec::new();
        if !self.newline {
            bytes.push(b'\n');
        }
        for row in rows {
            serde_json::to_writer(&mut bytes, row).map_err(|e| invalid(e.to_string()))?;
            bytes.push(b'\n');
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.path)
            .map_err(io)?;
        if file.metadata().map_err(io)?.len() != self.committed as u64 {
            file.set_len(self.committed as u64).map_err(io)?;
        }
        file.seek(SeekFrom::End(0)).map_err(io)?;
        file.write_all(&bytes).map_err(io)?;
        file.sync_data().map_err(io)
    }
}

pub(crate) fn read_latest(store: &Path) -> Res<Vec<Receipt>> {
    let dir = store.join("receipts");
    match fs::metadata(&dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(e)),
        Ok(_) => (),
    }
    let _lock = lock(&dir, "read_latest")?;
    Ok(Journal::read(&dir)?.rows)
}

pub(crate) fn round_failed(rows: &[Receipt], unit: &str, attempt: &str) -> bool {
    rows.iter()
        .rev()
        .find(|row| {
            row.claim.unit.as_deref() == Some(unit)
                && matches!(row.claim.stage.as_str(), "codex" | "verify")
                && row.unit_attempt_id.as_deref().unwrap_or(&row.claim.attempt_id) == attempt
        })
        .is_some_and(|row| row.end == Some(AttemptEnd::Failed))
}

pub fn open(store: &Path, a: &AttemptOpen) -> Res<()> {
    let mut claim = a.clone();
    if claim.stage == "claimed" {
        claim.stage = "codex".into();
    }
    if claim.attempt_id.trim().is_empty()
        || !matches!(
            claim.stage.as_str(),
            "dispatch" | "codex" | "verify" | "accept" | "review" | "decide" | "council" | "core"
        )
    {
        return Err(invalid(
            "attempt requires a nonempty id and a recognized stage",
        ));
    }
    if matches!(claim.stage.as_str(), "core" | "council" | "decide") {
        claim.unit = None;
    }
    let dir = store.join("receipts");
    let _lock = lock(&dir, "open")?;
    let journal = Journal::read(&dir)?;
    if let Some(existing) = journal.get(&claim.attempt_id) {
        if existing.kind == Kind::Settle {
            return Err(Failure::new(
                "attempt_already_settled",
                format!("attempt {} is already settled; open a new attempt ID", claim.attempt_id),
            ));
        }
        if existing.claim.unit != claim.unit || existing.claim.stage != claim.stage {
            return Err(invalid(
                "attempt id already belongs to a different unit or stage",
            ));
        }
        return Ok(());
    }
    let mut module = None;
    if let Some(unit) = &claim.unit {
        module = super::store::read_claims(store)?
            .into_iter()
            .find(|c| c.unit == *unit && c.attempt == claim.attempt_id && !c.module.is_empty())
            .map(|c| c.module);
        if module.is_none() && store.join("units.tsv").try_exists().map_err(io)? {
            module = super::read_units(store)?
                .into_iter()
                .find(|u| u.id == *unit)
                .map(|u| u.track)
                .filter(|m| !m.is_empty());
        }
    }
    let pid = std::process::id();
    journal.append(&[Receipt {
        v: 1,
        kind: Kind::Open,
        claim,
        module,
        pid,
        process_start: process_start(pid),
        ended_ms: None,
        end: None,
        unit_attempt_id: None,
        usage: None,
        evidence_errors: BTreeMap::new(),
        experiment: None,
    }])
}

fn checkpoint(store: &Path, row: &mut Receipt) -> Value {
    let Some(unit) = &row.claim.unit else {
        return Value::Null;
    };
    let mut parts = Path::new(unit).components();
    if !matches!(parts.next(), Some(Component::Normal(part)) if part == unit.as_str())
        || parts.next().is_some()
        || unit.contains(['/', '\\', ':'])
    {
        return Value::Null;
    }
    let path = store.join("checkpoints").join(format!("{unit}.json"));
    read_evidence::<Value>(&path, "checkpoint", &mut row.evidence_errors)
        .filter(|cp| cp["unit"] == *unit)
        .unwrap_or_default()
}

fn accounting_id(cp: &Value) -> Option<&str> {
    cp["receipt_id"].as_str().or_else(|| cp["attempt_id"].as_str())
}

fn for_period<'a>(cp: &'a Value, attempt: &str) -> &'a Value {
    if accounting_id(cp) == Some(attempt) { cp } else { &Value::Null }
}

fn worker_report<'a>(row: &Receipt, cp: &'a Value) -> &'a Value {
    if cp["receipt_id"].is_string() && matches!(row.claim.stage.as_str(), "verify" | "review") {
        &Value::Null
    } else {
        &cp["worker_result"]
    }
}

fn price_usage(model: &str, usage: &mut ReceiptUsage) {
    let u = &mut usage.common;
    let priced = (|| {
        let (cached, uncached, output) = (u.input_cached?, u.input_uncached?, u.output?);
        let total = cached.checked_add(uncached)?;
        let (usd, version) = if model.starts_with("claude-") {
            let cache_write = usage.cache_write?;
            let cache_write_1h = usage.cache_write_1h.unwrap_or_default();
            if cache_write_1h > cache_write {
                return None;
            }
            total.checked_add(cache_write)?;
            (
                price::usd(
                    model,
                    &price::CallUsage {
                        input: uncached,
                        cache_read: cached,
                        cache_write,
                        cache_write_1h,
                        output,
                        ..Default::default()
                    },
                ),
                price::PRICES_AS_OF,
            )
        } else {
            (
                price::codex_usd(
                    model,
                    &price::CodexUsage {
                        input: total,
                        cached_input: cached,
                        output,
                    },
                ),
                price::CODEX_PRICES_AS_OF,
            )
        };
        Some((usd?, version))
    })();
    if let Some((usd, version)) = priced {
        u.usd = Some(usd);
        u.price_version = Some(version.to_owned());
    } else if !u
        .usd
        .zip(u.price_version.as_deref())
        .is_some_and(|(cost, version)| cost.is_finite() && cost >= 0.0 && !version.trim().is_empty())
    {
        u.usd = None;
        u.price_version = None;
    }
}

fn experiment_path(dir: &Path, id: &str) -> PathBuf {
    dir.join("experiments")
        .join(format!("{}.json", crate::seams::sha256_hex(id.as_bytes())))
}

fn token_field(tokens: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|key| tokens[*key].as_u64())
}

fn recover_usage(model: &str, base: &Usage, tokens: &Value) -> ReceiptUsage {
    let mut usage = ReceiptUsage {
        common: base.clone(),
        ..Default::default()
    };
    let u = &mut usage.common;
    let input = token_field(tokens, &["inputTokens", "input_tokens"]);
    let output = token_field(tokens, &["outputTokens", "output_tokens"]);
    if model.starts_with("claude-") {
        let cached = token_field(
            tokens,
            &[
                "cacheReadInputTokens",
                "cache_read_input_tokens",
                "cachedInputTokens",
            ],
        );
        u.input_cached = u.input_cached.or(cached);
        u.input_uncached = u.input_uncached.or(input);
        usage.cache_write = token_field(
            tokens,
            &["cacheCreationInputTokens", "cache_creation_input_tokens"],
        );
        usage.cache_write_1h = ["cacheCreation", "cache_creation"]
            .iter()
            .find_map(|key| {
                token_field(
                    &tokens[*key],
                    &["ephemeral1hInputTokens", "ephemeral_1h_input_tokens"],
                )
            });
    } else {
        let cached = token_field(tokens, &["cachedInputTokens"]);
        u.input_cached = u.input_cached.or(cached);
        u.input_uncached = u
            .input_uncached
            .or_else(|| input?.checked_sub(cached?));
    }
    u.output = u.output.or(output);
    usage
}

fn terminal(dir: &Path, mut row: Receipt, end: AttemptEnd, u: &Usage, cp: &Value) -> Receipt {
    let report = worker_report(&row, cp);
    let routing = &cp["routing"];
    for (dest, sources) in [
        (&mut row.claim.model, [&report["resolved_model"], &routing["model"]]),
        (&mut row.claim.effort, [&report["resolved_effort"], &routing["effort"]]),
        (&mut row.claim.reason, [&routing["reason"], &Value::Null]),
    ] {
        if let Some(text) = sources.into_iter().filter_map(Value::as_str).find(|s| !s.is_empty()) {
            *dest = text.to_string();
        }
    }
    let mut usage = recover_usage(&row.claim.model, u, &report["usage"]);
    price_usage(&row.claim.model, &mut usage);
    row.usage = (usage != ReceiptUsage::default()).then_some(usage);
    row.kind = Kind::Settle;
    row.end = Some(end);
    row.unit_attempt_id = cp["attempt_id"]
        .as_str()
        .filter(|id| !id.is_empty() && *id != row.claim.attempt_id)
        .map(str::to_owned);
    row.ended_ms = Some(
        (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64)
            .max(row.claim.claimed_ms),
    );
    row.experiment = read_evidence(
        &experiment_path(dir, &row.claim.attempt_id),
        "experiment",
        &mut row.evidence_errors,
    );
    row
}

pub fn settle(store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
    let dir = store.join("receipts");
    let _lock = lock(&dir, "settle")?;
    let journal = Journal::read(&dir)?;
    let row = journal.get(attempt).ok_or_else(|| {
        Failure::new("attempt_not_open", format!("attempt {attempt} has no open receipt"))
    })?;
    if row.kind == Kind::Settle {
        return Ok(());
    }
    let mut row = row.clone();
    let cp = checkpoint(store, &mut row);
    let cp = for_period(&cp, attempt);
    let end = match worker_report(&row, cp)["status"].as_str() {
        Some("timeout") if end == AttemptEnd::Failed => AttemptEnd::Timeout,
        Some("interrupted") if end == AttemptEnd::Failed => AttemptEnd::Interrupted,
        _ => end,
    };
    journal.append(&[terminal(&dir, row, end, u, cp)])
}

pub fn reconcile(store: &Path) -> Res<Vec<String>> {
    let dir = store.join("receipts");
    if !dir.join("attempts.jsonl").try_exists().map_err(io)? {
        return Ok(Vec::new());
    }
    super::with_lock(store, false, || {
        let _lock = lock(&dir, "reconcile")?;
        let journal = Journal::read(&dir)?;
        let claims = super::store::read_claims(store)?;
        let owners: HashMap<_, _> = claims.iter().map(|c| (c.unit.as_str(), c)).collect();
        let mut settled = Vec::new();
        for row in journal.rows.iter().filter(|row| row.kind == Kind::Open) {
            let mut row = row.clone();
            let cp = checkpoint(store, &mut row);
            let claim_pid = row
                .claim
                .unit
                .as_deref()
                .and_then(|unit| owners.get(unit))
                .filter(|c| {
                    let period = if cp["attempt_id"] == c.attempt {
                        accounting_id(&cp)
                    } else {
                        Some(c.attempt.as_str())
                    };
                    period == Some(row.claim.attempt_id.as_str())
                })
                .map(|c| c.pid.as_str());
            if claim_pid == Some("") {
                continue;
            }
            let pid = claim_pid
                .and_then(|pid| pid.parse::<u32>().ok().filter(|&pid| pid > 0))
                .unwrap_or(row.pid);
            if owner_alive(&row, pid) {
                continue;
            }
            let cp = for_period(&cp, &row.claim.attempt_id);
            let end = if cp["side_effect_in_flight"] == true
                || worker_report(&row, cp)["status"] == "interrupted"
            {
                AttemptEnd::Interrupted
            } else {
                AttemptEnd::Crashed
            };
            settled.push(terminal(&dir, row, end, &Usage::default(), cp));
        }
        journal.append(&settled)?;
        Ok(settled
            .into_iter()
            .map(|row| row.claim.attempt_id)
            .collect())
    })
}

fn grounded(repo: &Path, hypothesis: &Hypothesis) -> bool {
    if hypothesis.text.trim().is_empty() {
        return false;
    }
    let Some((path, line)) = hypothesis.mechanism.rsplit_once(':') else {
        return false;
    };
    let Ok(line @ 1..) = line.parse::<usize>() else {
        return false;
    };
    let path = Path::new(path);
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return false;
    }
    let Ok(repo) = repo.canonicalize() else {
        return false;
    };
    let Ok(path) = repo.join(path).canonicalize() else {
        return false;
    };
    path.starts_with(repo)
        && path.is_file()
        && fs::read_to_string(path).is_ok_and(|text| text.lines().nth(line - 1).is_some())
}

pub fn record_experiment(store: &Path, attempt: &str, repo: &Path, evidence: &Value) -> Res<()> {
    let mut experiment: Experiment =
        serde_json::from_value(evidence.clone()).map_err(|e| invalid(e.to_string()))?;
    if experiment
        .hypothesis
        .as_ref()
        .is_some_and(|h| !grounded(repo, h))
    {
        return Err(Failure::new(
            "ungrounded_mechanism",
            "hypothesis must cite an existing repository file and line",
        ));
    }
    experiment.delta = experiment.after - experiment.before;
    if experiment.metric.trim().is_empty()
        || experiment.verdict.trim().is_empty()
        || !experiment.delta.is_finite()
    {
        return Err(invalid(
            "experiment requires a named metric, finite before/after delta, and verdict",
        ));
    }
    let dir = store.join("receipts");
    let _lock = lock(&dir, "record_experiment")?;
    let journal = Journal::read(&dir)?;
    let row = journal
        .get(attempt)
        .ok_or_else(|| invalid("experiment requires an open attempt"))?;
    if row.kind == Kind::Settle {
        return if row.experiment.as_ref() == Some(&experiment) {
            Ok(())
        } else {
            Err(invalid("attempt is already settled"))
        };
    }
    let path = experiment_path(&dir, attempt);
    let bytes = serde_json::to_vec(&experiment).map_err(|e| invalid(e.to_string()))?;
    if let Some(saved) = read_optional(&path)? {
        return if saved == bytes {
            Ok(())
        } else {
            Err(invalid("attempt already has different experiment evidence"))
        };
    }
    fs::create_dir_all(dir.join("experiments")).map_err(io)?;
    base::atomic_write(&path, &bytes).map_err(io)
}
