//! Per-run Claude and Codex usage, measured from the records a run leaves behind.
//!
//! A run is one Claude session. Its transcript and subagent transcripts are preferred over the
//! headless stream-json log: the log holds every assistant event at stream start, so its
//! `output_tokens` are far below what was billed.

pub mod gemini;
pub mod laya;
pub use crate::base::price;
// r9-p5b begin
pub mod extensions;
// r9-p5b end
pub mod quota;
pub mod pools;
pub mod receipt;
pub mod review_stats;
mod report;
mod scan;
mod tally;
#[cfg(test)]
mod locate_tests;

pub use tally::{
    AgentRow, CodexRow, CodexTokens, Instance, Ledger, Period, PeriodRun, Prices, RunCost, Tally,
    Thresholds, Warning,
};

pub(crate) use scan::call_usage;

use crate::base::{self, Failure, Res};
use scan::{Call, FileScan};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const CONTEXT_WARN: u64 = 500_000;
pub const LARGE_CACHE_WRITE: u64 = 50_000;
pub const CACHE_GAP_MS: i64 = 5 * 60 * 1000;
pub const LARGE_READ_BYTES: u64 = 50_000;
pub const DAY_MS: i64 = 86_400_000;

const MAIN: &str = "main";
const UNKNOWN_AGENT: &str = "unknown";

pub struct Locations {
    pub home: PathBuf,
    pub projects: PathBuf,
}
impl Locations {
    #[track_caller]
    pub fn from_env() -> Res<Self> {
        Ok(Self {
            home: base::axiom_home()?,
            projects: Self::projects_from_env(),
        })
    }

    pub(crate) fn projects_from_env() -> PathBuf {
        let config = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(
                    std::env::var_os("USERPROFILE")
                        .or_else(|| std::env::var_os("HOME"))
                        .unwrap_or_default(),
                )
                .join(".claude")
            });
        config.join("projects")
    }
}

/// Claude Code's project directory name: every character outside `[A-Za-z0-9]` becomes `-`.
pub fn transcript_dir_name(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

#[derive(Default)]
struct Run {
    cwd: Option<String>,
    transcript: Option<PathBuf>,
    logs: Vec<PathBuf>,
    gemini_logs: Vec<PathBuf>,
    activity: Option<SystemTime>,
}
impl Run {
    fn touch(&mut self, path: &Path) {
        let modified = std::fs::metadata(path)
            .or_else(|_| std::fs::metadata(crate::storage::archive::archived_path(path)))
            .and_then(|m| m.modified())
            .ok();
        self.activity = self.activity.max(modified);
    }
    fn has_records(&self) -> bool {
        self.transcript.is_some() || !self.logs.is_empty()
    }
}

fn io_failure(path: &Path, e: std::io::Error) -> Failure {
    Failure::new("io", format!("{}: {e}", path.display()))
}

fn entries_with_suffix(dir: &Path, suffix: &str) -> Res<Vec<PathBuf>> {
    match crate::storage::archive::list(dir, suffix) {
        Ok(paths) => Ok(paths),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io_failure(dir, e)),
    }
}

#[cfg(test)]
thread_local! {
    static IDENTITY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TRANSCRIPT_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Counts reading a log to learn its session, and looking for a session's transcript.
fn note_identity_read() {
    #[cfg(test)]
    IDENTITY_READS.set(IDENTITY_READS.get() + 1);
}
#[cfg(test)]
fn take_test_reads() -> (usize, usize) {
    (IDENTITY_READS.replace(0), TRANSCRIPT_LOOKUPS.replace(0))
}

fn find_transcript(projects: &Path, session: &str, cwd: Option<&str>) -> Res<Option<PathBuf>> {
    #[cfg(test)]
    TRANSCRIPT_LOOKUPS.set(TRANSCRIPT_LOOKUPS.get() + 1);
    let name = format!("{session}.jsonl");
    if let Some(cwd) = cwd {
        let path = projects.join(transcript_dir_name(cwd)).join(&name);
        if crate::storage::archive::exists(&path) {
            return Ok(Some(path));
        }
    }
    let reader = match std::fs::read_dir(projects) {
        Ok(reader) => reader,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_failure(projects, e)),
    };
    let mut dirs = Vec::new();
    for entry in reader {
        dirs.push(entry.map_err(|e| io_failure(projects, e))?.path());
    }
    dirs.sort();
    Ok(dirs
        .into_iter()
        .map(|d| d.join(&name))
        .find(|p| crate::storage::archive::exists(p)))
}

/// Session identities recorded by Chronos goals and wish logs, regardless of age.
pub fn chronos_sessions(home: &Path) -> Res<BTreeSet<String>> {
    let mut sessions = BTreeSet::new();
    for goal in entries_with_suffix(&home.join("goals"), ".json")? {
        if let Some(session) = goal.file_stem().and_then(|s| s.to_str()) {
            sessions.insert(session.to_owned());
        }
    }
    for log in entries_with_suffix(&home.join("logs"), ".jsonl")? {
        if let Some((session, _)) = scan::log_identity(&log).or_else(|| gemini::identity(&log)) {
            sessions.insert(session);
        }
    }
    Ok(sessions)
}

fn discover(locations: &Locations) -> Res<BTreeMap<String, Run>> {
    let mut runs = BTreeMap::<String, Run>::new();
    for log in entries_with_suffix(&locations.home.join("logs"), ".jsonl")? {
        note_identity_read();
        let gemini = gemini::identity(&log);
        let is_gemini = gemini.is_some();
        let Some((session, cwd)) = scan::log_identity(&log).or(gemini) else {
            continue;
        };
        let run = runs.entry(session).or_default();
        run.cwd = run.cwd.take().or(cwd);
        run.touch(&log);
        if is_gemini {
            run.gemini_logs.push(log.clone());
        }
        run.logs.push(log);
    }
    for goal in entries_with_suffix(&locations.home.join("goals"), ".json")? {
        let Some(session) = goal.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let cwd = crate::storage::archive::read(&goal)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| v["cwd"].as_str().map(str::to_owned));
        let run = runs.entry(session.to_owned()).or_default();
        run.cwd = run.cwd.take().or(cwd);
        run.touch(&goal);
    }
    for (session, run) in &mut runs {
        run.transcript = find_transcript(&locations.projects, session, run.cwd.as_deref())?;
        if let Some(transcript) = run.transcript.clone() {
            run.touch(&transcript);
        }
    }
    Ok(runs)
}

fn locate(locations: &Locations, session: Option<&str>) -> Res<(String, Run)> {
    if let Some(session) = session {
        base::require_slug("session", session)?;
    }
    let mut runs = discover(locations)?;
    let Some(session) = session else {
        return runs
            .into_iter()
            .filter(|(_, run)| run.has_records())
            .max_by_key(|(_, run)| run.activity)
            .ok_or_else(|| {
                Failure::new("not_found", "no runs found; name one with --session <id>")
            });
    };
    if let Some(run) = runs.remove(session).filter(Run::has_records) {
        return Ok((session.to_owned(), run));
    }
    let transcript = find_transcript(&locations.projects, session, None)?
        .ok_or_else(|| Failure::new("not_found", format!("no records for session {session}")))?;
    Ok((
        session.to_owned(),
        Run {
            transcript: Some(transcript),
            ..Run::default()
        },
    ))
}

struct Agent {
    id: String,
    agent_type: String,
    description: Option<String>,
    calls: Vec<Call>,
    compactions: u64,
}

#[derive(Default)]
struct Agents {
    agents: Vec<Agent>,
    index: HashMap<String, usize>,
}
impl Agents {
    fn slot(&mut self, id: &str, agent_type: &str, description: Option<&str>) -> usize {
        if let Some(&at) = self.index.get(id) {
            return at;
        }
        self.agents.push(Agent {
            id: id.to_owned(),
            agent_type: agent_type.to_owned(),
            description: description.map(str::to_owned),
            calls: Vec::new(),
            compactions: 0,
        });
        self.index.insert(id.to_owned(), self.agents.len() - 1);
        self.agents.len() - 1
    }
}

struct SourceFile {
    path: PathBuf,
    instance: String,
    agent_type: String,
    description: Option<String>,
}

fn subagent_sources(transcript: &Path) -> Res<Vec<SourceFile>> {
    let mut sources = Vec::new();
    for path in entries_with_suffix(&transcript.with_extension("").join("subagents"), ".jsonl")? {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(instance) = stem.strip_prefix("agent-") else {
            continue;
        };
        let meta = crate::storage::archive::read(&path.with_extension("meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null);
        sources.push(SourceFile {
            instance: instance.to_owned(),
            agent_type: meta["agentType"]
                .as_str()
                .unwrap_or(UNKNOWN_AGENT)
                .to_owned(),
            description: meta["description"].as_str().map(str::to_owned),
            path,
        });
    }
    Ok(sources)
}

fn mark_gap_rewrites(calls: &mut [Call]) {
    calls.sort_by_key(|call| call.first_ms.unwrap_or(i64::MAX));
    let mut previous_end: Option<i64> = None;
    for call in calls.iter_mut() {
        if let (Some(end), Some(start)) = (previous_end, call.first_ms) {
            call.gap_rewrite =
                start - end > CACHE_GAP_MS && call.usage.cache_write >= LARGE_CACHE_WRITE;
        }
        previous_end = previous_end.max(call.last_ms);
    }
}

struct Built {
    ledger: Ledger,
    history: Tally,
    history_last_ms: Option<i64>,
    first_ms: Option<i64>,
    last_ms: Option<i64>,
    undated_calls: u64,
}

fn in_window(ms: Option<i64>, window: Option<(i64, i64)>) -> bool {
    window.map_or(true, |(start, end)| {
        ms.is_some_and(|ms| (start..=end).contains(&ms))
    })
}

fn build(session: String, run: Run, window: Option<(i64, i64)>) -> Res<Built> {
    let transcript_source = run.transcript.is_some();
    let mut sources = Vec::new();
    if let Some(transcript) = &run.transcript {
        sources.push(SourceFile {
            path: transcript.clone(),
            instance: MAIN.to_owned(),
            agent_type: MAIN.to_owned(),
            description: None,
        });
        sources.extend(subagent_sources(transcript)?);
    } else {
        sources.extend(run.logs.iter().map(|path| SourceFile {
            path: path.clone(),
            instance: MAIN.to_owned(),
            agent_type: MAIN.to_owned(),
            description: None,
        }));
    }
    let subagent_files = if transcript_source {
        sources.len() as u64 - 1
    } else {
        0
    };

    let mut agents = Agents::default();
    let mut seen_calls = HashMap::<String, (usize, usize)>::new();
    let mut seen_tools = HashSet::<String>::new();
    let mut warnings = Vec::new();
    let mut reads = BTreeMap::<(String, String, String), (u64, u64)>::new();
    let mut codex = BTreeMap::<String, CodexRow>::new();
    let mut codex_runs_without_usage = 0;
    let mut codex_missing_models = Vec::new();
    let (mut copied_calls, mut compactions) = (0, 0);
    let mut claude_code_usd = None;
    let gemini_logs = gemini::read_all(&run.gemini_logs);
    let mut skipped_lines = if transcript_source {
        gemini_logs.skipped_lines
    } else {
        0
    };

    for source in &sources {
        let scanned = match scan::scan(&source.path) {
            Ok(scanned) => scanned,
            Err(_) => {
                skipped_lines += 1;
                continue;
            }
        };
        let FileScan {
            calls,
            large_reads,
            codex_runs,
            subagents,
            copied_calls: copied,
            inseparable_copies,
            skipped_lines: skipped,
            compactions: compacted,
            claude_code_usd: reported,
            ..
        } = scanned;
        copied_calls += copied;
        compactions += compacted;
        skipped_lines += skipped;
        if source.instance == MAIN {
            claude_code_usd = reported.or(claude_code_usd);
        }
        if inseparable_copies > 0 {
            warnings.push(Warning::CopiedHistoryNotSeparable {
                file: source.path.display().to_string(),
                zeroed_calls: inseparable_copies,
            });
        }
        let own = agents.slot(
            &source.instance,
            &source.agent_type,
            source.description.as_deref(),
        );
        agents.agents[own].compactions += compacted;
        let attribute = |agents: &mut Agents, parent: Option<&str>| match parent {
            Some(parent) => {
                let (kind, description) = subagents
                    .get(parent)
                    .map(|(k, d)| (k.as_str(), d.as_deref()))
                    .unwrap_or((UNKNOWN_AGENT, None));
                agents.slot(parent, kind, description)
            }
            None => own,
        };
        for call in calls {
            match seen_calls.get(&call.id) {
                Some(&(agent, at)) => agents.agents[agent].calls[at].merge(&call),
                None => {
                    let agent = attribute(&mut agents, call.parent.as_deref());
                    seen_calls.insert(call.id.clone(), (agent, agents.agents[agent].calls.len()));
                    agents.agents[agent].calls.push(call);
                }
            }
        }
        for read in large_reads {
            if !seen_tools.insert(read.tool_use_id.clone()) {
                continue;
            }
            if !in_window(read.ms, window) {
                continue;
            }
            let at = attribute(&mut agents, read.parent.as_deref());
            let key = (
                agents.agents[at].agent_type.clone(),
                agents.agents[at].id.clone(),
                read.path,
            );
            let (count, largest) = reads.entry(key).or_default();
            *count += 1;
            *largest = (*largest).max(read.bytes);
        }
        for run in codex_runs {
            if !seen_tools.insert(run.tool_use_id.clone()) {
                continue;
            }
            if !in_window(run.ms, window) {
                continue;
            }
            let Some(tokens) = run.tokens else {
                codex_runs_without_usage += 1;
                if let Some(model) = run.model {
                    codex_missing_models.push(model);
                }
                continue;
            };
            let model = run.model.unwrap_or_else(|| UNKNOWN_AGENT.to_owned());
            codex
                .entry(model.clone())
                .or_insert_with(|| CodexRow::new(model))
                .add(tokens);
        }
    }

    let mut totals = Tally {
        usd: Some(0.0),
        ..Tally::default()
    };
    let mut rows = BTreeMap::<(String, String), Tally>::new();
    let mut instances = Vec::new();
    let mut history = Tally {
        usd: Some(0.0),
        ..Tally::default()
    };
    let (mut history_last_ms, mut first_ms, mut last_ms) = (None::<i64>, None::<i64>, None::<i64>);
    let mut undated_calls = 0;
    for agent in &mut agents.agents {
        if agent.calls.is_empty() {
            continue;
        }
        mark_gap_rewrites(&mut agent.calls);
        for call in &agent.calls {
            history.add(call);
            history_last_ms = history_last_ms.max(call.last_ms);
            if call.first_ms.is_none() {
                undated_calls += 1;
            }
        }
        agent.calls.retain(|call| in_window(call.first_ms, window));
        if agent.calls.is_empty() {
            continue;
        }
        let mut instance = Tally::default();
        let mut peak_model = "";
        for call in &agent.calls {
            if let Some(ms) = call.first_ms {
                first_ms = Some(first_ms.map_or(ms, |first| first.min(ms)));
            }
            last_ms = last_ms.max(call.last_ms);
            if instance.add(call) {
                peak_model = &call.model;
            }
            totals.add(call);
            rows.entry((agent.agent_type.clone(), call.model.clone()))
                .or_default()
                .add(call);
        }
        if instance.peak_context > CONTEXT_WARN && !instance.overflowed.contains("peak_context") {
            warnings.push(Warning::ContextHigh {
                agent_type: agent.agent_type.clone(),
                instance: agent.id.clone(),
                model: peak_model.to_owned(),
                peak_context: instance.peak_context,
            });
        }
        if instance.gap_rewrites > 0
            && !instance.overflowed.contains("gap_rewrite_tokens")
            && !instance.overflowed.contains("gap_rewrite_usd")
        {
            warnings.push(Warning::CacheRewritesAfterGap {
                agent_type: agent.agent_type.clone(),
                instance: agent.id.clone(),
                count: instance.gap_rewrites,
                tokens: instance.gap_rewrite_tokens,
                usd: instance.gap_rewrite_usd,
            });
        }
        instances.push(Instance {
            id: agent.id.clone(),
            agent_type: agent.agent_type.clone(),
            description: agent.description.clone(),
            peak_model: peak_model.to_owned(),
            compactions: agent.compactions,
            tally: instance,
        });
    }
    gemini::join(&gemini_logs, window, &mut totals, &mut rows, &mut instances);
    instances.sort_by(|a, b| {
        b.tally
            .peak_context
            .cmp(&a.tally.peak_context)
            .then(a.id.cmp(&b.id))
    });
    let mut by_agent: Vec<AgentRow> = rows
        .into_iter()
        .map(|((agent_type, model), tally)| AgentRow {
            agent_type,
            model,
            tally,
        })
        .collect();
    by_agent.sort_by(|a, b| b.tally.priced_usd.total_cmp(&a.tally.priced_usd));
    warnings.extend(reads.into_iter().map(
        |((agent_type, instance, path), (reads, largest_bytes))| Warning::LargeFileRead {
            agent_type,
            instance,
            path,
            reads,
            largest_bytes,
        },
    ));
    warnings.sort_by_key(|w| std::cmp::Reverse(w.severity()));

    for sample in &gemini_logs.samples {
        history_last_ms = history_last_ms.max(sample.ms);
        if sample.ms.is_none() {
            undated_calls += 1;
        }
        if let Some(ms) = sample.ms.filter(|&ms| in_window(Some(ms), window)) {
            first_ms = Some(first_ms.map_or(ms, |first| first.min(ms)));
            last_ms = last_ms.max(Some(ms));
        }
    }
    if !gemini_logs.samples.is_empty() {
        history.calls += gemini_logs.samples.len() as u64;
        history.unpriced_calls += gemini_logs.samples.len() as u64;
        history.usd = None;
    }
    if !gemini_logs.unreadable.is_empty() {
        totals.usd = None;
        totals.missing[0] = true;
        totals.missing[1] = true;
        totals.missing[3] = true;
        history.usd = None;
    }
    Ok(Built {
        history,
        history_last_ms,
        first_ms,
        last_ms,
        undated_calls,
        ledger: Ledger {
            session,
            cwd: run.cwd,
            source: if transcript_source {
                "transcript"
            } else {
                "log"
            },
            subagent_files,
            output_tokens_partial: !transcript_source,
            totals,
            by_agent,
            instances,
            codex: codex.into_values().collect(),
            gemini: gemini::totals(&gemini_logs.samples, window),
            gemini_unreadable: gemini_logs.unreadable,
            codex_missing_models,
            codex_runs_without_usage,
            warnings,
            copied_calls,
            compactions,
            skipped_lines,
            claude_code_usd: if window.is_some() {
                None
            } else {
                claude_code_usd
            },
            prices: Prices {
                as_of: price::PRICES_AS_OF,
                source: price::PRICES_SOURCE,
            },
            thresholds: Thresholds {
                context_warn: CONTEXT_WARN,
                large_cache_write: LARGE_CACHE_WRITE,
                cache_gap_seconds: CACHE_GAP_MS / 1000,
                large_read_bytes: LARGE_READ_BYTES,
            },
        },
    })
}

pub fn ledger(locations: &Locations, session: Option<&str>) -> Res<Ledger> {
    let (session, mut run) = locate(locations, session)?;
    if run.cwd.is_none() {
        if let Some(transcript) = &run.transcript {
            run.cwd = scan::transcript_cwd(transcript);
        }
    }
    Ok(build(session, run, None)?.ledger)
}

pub fn render(ledger: &Ledger) -> String {
    use std::fmt::Write;
    let mut out = report::render(ledger);
    for path in &ledger.gemini_unreadable {
        let _ = writeln!(out, "\nGemini usage log unreadable, usage unknown: {path}");
    }
    if !ledger.gemini.is_empty() {
        let _ = writeln!(out, "\nGemini tokens by model:");
        let count = |n: Option<u64>| n.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
        for row in &ledger.gemini {
            let _ = writeln!(
                out,
                "  {}: input {}, cached {}, output {}, reasoning {}, USD unknown",
                row.model,
                count(row.input),
                count(row.cached_input),
                count(row.output),
                count(row.reasoning)
            );
        }
    }
    out
}

fn log_skill(run: &Run) -> Option<String> {
    run.logs.iter().find_map(|path| {
        let name = path.file_stem()?.to_str()?;
        let mut parts = name.split('-');
        parts.next()?;
        parts.next()?;
        match parts.next()? {
            skill @ ("wish" | "research") => Some(skill.to_owned()),
            _ => None,
        }
    })
}

pub fn period(locations: &Locations, now_ms: i64, since_days: u32) -> Res<Period> {
    period_impl(locations, now_ms, since_days, false)
}

/// Usage for sessions identified by Chronos goals and wish logs only.
pub fn chronos_period(locations: &Locations, now_ms: i64, since_days: u32) -> Res<Period> {
    period_impl(locations, now_ms, since_days, true)
}

fn period_impl(locations: &Locations, now_ms: i64, since_days: u32, scoped: bool) -> Res<Period> {
    if since_days == 0 {
        return Err(Failure::new(
            "invalid_argument",
            "since_days must be greater than zero",
        ));
    }
    let start_ms = now_ms
        .checked_sub(i64::from(since_days) * DAY_MS)
        .ok_or_else(|| Failure::new("invalid_argument", "period start is out of range"))?;
    let mut runs = discover(locations)?;
    if !scoped {
        let dirs = match std::fs::read_dir(&locations.projects) {
            Ok(dirs) => Some(dirs),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io_failure(&locations.projects, e)),
        };
        if let Some(dirs) = dirs {
            let mut dirs = dirs
                .map(|entry| {
                    entry
                        .map(|e| e.path())
                        .map_err(|e| io_failure(&locations.projects, e))
                })
                .collect::<Res<Vec<_>>>()?;
            dirs.sort();
            for dir in dirs.into_iter().filter(|path| path.is_dir()) {
                for path in entries_with_suffix(&dir, ".jsonl")? {
                    let Some(session) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let run = runs.entry(session.to_owned()).or_default();
                    if run.transcript.is_none() {
                        run.transcript = Some(path);
                    }
                }
            }
        }
    }
    let mut result = Period {
        start_ms,
        end_ms: now_ms,
        runs: Vec::new(),
        history: Vec::new(),
        undated_calls: 0,
        skipped_lines: 0,
    };
    for (session, mut run) in runs.into_iter().filter(|(_, run)| run.has_records()) {
        let skill = log_skill(&run);
        if run.cwd.is_none() {
            run.cwd = run.transcript.as_deref().and_then(scan::transcript_cwd);
        }
        let built = build(session.clone(), run, Some((start_ms, now_ms)))?;
        result.undated_calls += built.undated_calls;
        result.skipped_lines += built.ledger.skipped_lines;
        result.history.push(RunCost {
            session: session.clone(),
            skill: skill.clone(),
            last_ms: built.history_last_ms,
            calls: built.history.calls,
            usd: built.history.usd,
            priced_usd: built.history.priced_usd,
            unpriced_calls: built.history.unpriced_calls,
        });
        if built.ledger.totals.calls > 0
            || !built.ledger.gemini.is_empty()
            || !built.ledger.gemini_unreadable.is_empty()
        {
            result.runs.push(PeriodRun {
                session,
                cwd: built.ledger.cwd.clone(),
                skill,
                first_ms: built.first_ms,
                last_ms: built.last_ms,
                ledger: built.ledger,
            });
        }
    }
    Ok(result)
}
