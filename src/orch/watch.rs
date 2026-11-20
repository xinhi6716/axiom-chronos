use super::forensics::{append, ci_class, json_lines, record_ci};
use crate::base::{
    self,
    events::{self, Event, ProgressKind},
    Failure, Res,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
pub const FALLBACK_MS: u64 = 30 * SECOND;
const PATCH_STALL_MS: u64 = 30 * MINUTE;

#[derive(Clone, Copy)]
pub struct WaitSite {
    pub name: &'static str,
    pub deadline_ms: u64,
    pub stall_ms: u64,
    pub fallback_ms: u64,
    pub liveness: &'static str,
    pub progress: &'static str,
    pub basis: &'static str,
    recovery: &'static str,
}

const fn site(
    name: &'static str,
    deadline: u64,
    stall: u64,
    liveness: &'static str,
    progress: &'static str,
    recovery: &'static str,
) -> WaitSite {
    WaitSite {
        name,
        deadline_ms: deadline,
        stall_ms: stall,
        fallback_ms: FALLBACK_MS,
        liveness,
        progress,
        basis: "provisional; investigation P4 did not publish per-site p99",
        recovery,
    }
}

#[rustfmt::skip]
pub const WAIT_SITES: &[WaitSite] = &[
    site("supervisor", 120 * SECOND, 90 * SECOND, "owner pid or lease", "journal transition", "alert"),
    site("core", 120 * SECOND, 90 * SECOND, "session pid or lease", "decision receipt", "restart_fresh"),
    site("dispatcher", 120 * SECOND, 90 * SECOND, "child pid or lease", "dispatch receipt", "restart_fresh"),
    site("codex", 60 * MINUTE, 90 * SECOND, "child pid or claim lease", "attempt receipt, patch-id or typed progress", "reclaim"),
    site("build_test", 60 * MINUTE, PATCH_STALL_MS, "child pid or command lease", "check or matrix receipt", "mark_interrupted"),
    site("bridge", 90 * SECOND, 90 * SECOND, "host pid or request lease", "call result", "alert"),
    site("mcp", 90 * SECOND, 90 * SECOND, "transport heartbeat or request lease", "call result", "restart_fresh"),
    site("orch", 90 * SECOND, 90 * SECOND, "host pid or operation lease", "journal result", "mark_interrupted"),
    site("hook", 90 * SECOND, 90 * SECOND, "hook pid or invocation lease", "hook result", "alert"),
    site("council", 90 * SECOND, 90 * SECOND, "member pid or decision lease", "decision receipt", "alert"),
    site("background_agent", 120 * SECOND, 90 * SECOND, "child pid or agent lease", "worker result", "alert"),
    site("merge_queue", 90 * SECOND, 90 * SECOND, "queue lease or heartbeat", "candidate state event", "alert"),
    site("ci", 60 * MINUTE, 30 * MINUTE, "forge run state", "check transition or job log", "alert"),
];

fn site_for(name: &str) -> Option<&'static WaitSite> {
    WAIT_SITES.iter().find(|site| site.name == name)
}

fn stage_site(stage: &str) -> Option<&'static WaitSite> {
    site_for(match stage {
        "dispatch" => "dispatcher",
        "verify" | "accept" => "build_test",
        "decide" | "review" => "core",
        other => other,
    })
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn io_error(error: io::Error) -> Failure {
    Failure::new("io", error.to_string())
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v[key].as_str().filter(|v| !v.is_empty())
}

fn event_time(event: &Event) -> u64 {
    u64::try_from(event.ts_ms).unwrap_or_default()
}

#[derive(Clone)]
struct Wait {
    id: String,
    attempt: String,
    unit: Option<String>,
    module: Option<String>,
    site: &'static WaitSite,
    start: u64,
    pid: Option<u32>,
    pid_start: Option<u64>,
    lease: Option<u64>,
    notified: bool,
    exit: Option<u64>,
    forbidden: Option<u64>,
    limited: Option<(u64, u64)>,
    failure: Option<(u64, &'static str, &'static str)>,
    last_progress: u64,
    patches: BTreeSet<String>,
    patch_at: Option<u64>,
    slop: Option<(String, String, usize, u64)>,
    verify_ids: BTreeSet<String>,
    from_receipt: bool,
}

impl Wait {
    fn new(
        id: &str,
        attempt: &str,
        unit: Option<String>,
        module: Option<String>,
        site: &'static WaitSite,
        start: u64,
    ) -> Self {
        Self {
            id: id.into(),
            attempt: attempt.into(),
            unit,
            module,
            site,
            start,
            pid: None,
            pid_start: None,
            lease: None,
            notified: false,
            exit: None,
            forbidden: None,
            limited: None,
            failure: None,
            last_progress: start,
            patches: BTreeSet::new(),
            patch_at: None,
            slop: None,
            verify_ids: BTreeSet::new(),
            from_receipt: false,
        }
    }

    fn observe(&mut self, event: &Event) {
        let at = event_time(event);
        let data = &event.data;
        if text(data, "attempt") != Some(self.attempt.as_str()) || at < self.start {
            return;
        }
        if text(data, "id") == Some(self.id.as_str()) && self.unit == event.unit {
            match event.kind.as_str() {
                "wait_finished" => self.notified = true,
                "wait_exit" => self.exit = Some(at),
                "wait_lease" => {
                    if let Some(until) = data["lease_until_ms"].as_u64() {
                        self.lease = Some(until);
                    }
                }
                "http_response" => match data["status"].as_u64() {
                    Some(403) => {
                        self.forbidden.get_or_insert(at);
                    }
                    Some(429) => {
                        self.limited = Some((
                            at,
                            at.saturating_add(data["retry_after_ms"].as_u64().unwrap_or(FALLBACK_MS).max(SECOND)),
                        ))
                    }
                    _ => self.limited = None,
                },
                "wait_progress" => self.last_progress = self.last_progress.max(at),
                "worker_failure" if self.site.name == "codex" => {
                    self.failure = match text(data, "cause") {
                        Some("context_limit") => Some((at, "context_limit", "smaller_scope")),
                        Some("transport") => Some((at, "transport", "same_brief")),
                        Some("tool_error") => Some((at, "tool_error", "change_route")),
                        _ => self.failure,
                    };
                }
                _ => {}
            }
        }
        if self.unit != event.unit {
            return;
        }
        if event.kind == "worker_patch" {
            if text(data, "patch_id").is_some_and(|patch| self.patches.insert(patch.into())) {
                self.patch_at = Some(at);
                self.last_progress = self.last_progress.max(at);
            }
        }
        if let Some(kind) = ProgressKind::parse(&event.kind) {
            self.last_progress = self.last_progress.max(at);
            let detail = &data["detail"];
            if kind == ProgressKind::WorkerStarted && self.site.name == "codex" && self.pid.is_none() {
                self.pid = detail["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
                self.pid_start = detail["pid_start"].as_u64();
            }
            if kind == ProgressKind::VerifyEnd {
                let check_id = &detail["check_id"];
                if check_id.is_null() || self.verify_ids.insert(check_id.to_string()) {
                    let slop = &detail["slop"];
                    self.slop = text(slop, "rule_id").zip(text(slop, "location")).map(|(rule, loc)| {
                        let (count, since) = self
                            .slop
                            .as_ref()
                            .filter(|(r, l, _, _)| r == rule && l == loc)
                            .map_or((1, at), |(_, _, count, since)| (count + 1, *since));
                        (rule.into(), loc.into(), count, since)
                    });
                }
            }
        }
    }

    fn decision(&self, now: u64, settled: Option<&Value>, alive: Option<bool>, failed_fixes: usize) -> Option<Value> {
        let (why, action, since) = if let Some(at) = self.forbidden {
            ("security_403", "alert", at)
        } else if let Some((at, _)) = self.limited.filter(|(_, retry)| *retry > now) {
            ("rate_limited_429", "back_off", at)
        } else if let Some((at, cause, _)) = self.failure.filter(|_| settled.is_none_or(|r| r["end"] != "completed"))
        {
            (cause, if failed_fixes >= 2 { "alert" } else { "restart_fresh" }, at)
        } else if self.notified {
            return None;
        } else if let Some(row) = settled {
            if self.from_receipt {
                return None;
            }
            let at = row["ended_ms"].as_u64()?;
            if at > now {
                return None;
            }
            if row["end"] == "completed" {
                ("completion_recovered", "alert", at)
            } else {
                ("attempt_settled_without_notification", "alert", at)
            }
        } else if let Some((at, _)) = self.limited {
            ("rate_limited_429", "back_off", at)
        } else if let Some(at) = self.exit {
            ("missing_result", "mark_interrupted", at)
        } else if alive == Some(false) {
            ("process_gone", self.site.recovery, now)
        } else if let Some((_, _, _, since)) = self.slop.as_ref().filter(|(_, _, count, _)| *count >= 3) {
            ("repeated_slop", "pause", *since)
        } else if self.site.name == "codex"
            && self.unit.is_some()
            && now.saturating_sub(self.patch_at.unwrap_or(self.start)) >= PATCH_STALL_MS
        {
            ("no_new_patch", "pause", self.patch_at.unwrap_or(self.start) + PATCH_STALL_MS)
        } else if self.lease.is_some_and(|until| until <= now) {
            ("lease_expired", self.site.recovery, self.lease?)
        } else if now.saturating_sub(self.start) >= self.site.deadline_ms {
            ("deadline_elapsed", self.site.recovery, self.start + self.site.deadline_ms)
        } else if self.site.name == "codex" && now.saturating_sub(self.last_progress) >= self.site.stall_ms {
            ("no_progress", self.site.recovery, self.last_progress + self.site.stall_ms)
        } else {
            return None;
        };
        let key = json!([self.id, self.attempt, why, if why == "rate_limited_429" { since } else { self.start }]);
        let mut row = json!({"key":key,"id":self.id,"attempt":self.attempt,"unit":self.unit,"module":self.module,"what":self.site.name,"why":why,"since_ms":since,"action":action});
        if why == "rate_limited_429" {
            row["retry_at_ms"] = json!(self.limited?.1);
        }
        if let Some((_, _, pick)) = self.failure.filter(|(_, cause, _)| *cause == why) {
            row["redispatch"] = json!(if failed_fixes >= 2 { "rebrief" } else { pick });
            row["failed_fixes"] = json!(failed_fixes);
        }
        Some(row)
    }
}

struct Snapshot {
    events: Vec<Event>,
    receipts: Vec<Value>,
    waits: Vec<Wait>,
    settled: BTreeMap<String, Value>,
    remaining_units: usize,
    remaining_modules: usize,
    done_gate: Value,
}

impl Snapshot {
    fn load(store: &Path, now: u64) -> Res<Self> {
        let events: Vec<_> = events::read_events(store, 0)?.into_iter().filter(|e| event_time(e) <= now).collect();
        let receipts = json_lines(&store.join("receipts/attempts.jsonl"))?;
        let units = if store.join("units.tsv").exists() { super::store::read_units(store)? } else { vec![] };
        let claims = super::store::read_claims(store)?;
        let mut current = BTreeMap::<String, (u64, String)>::new();
        let mut settled = BTreeMap::new();
        let mut waits = BTreeMap::new();
        for row in &receipts {
            if row["v"] != 1 {
                continue;
            }
            let Some(id) = text(row, "attempt_id") else {
                continue;
            };
            match text(row, "kind") {
                Some("settle") if row["ended_ms"].as_u64().is_some_and(|at| at <= now) => {
                    settled.insert(id.to_owned(), row.clone());
                }
                Some("open") => {
                    let (Some(at), Some(site)) =
                        (row["claimed_ms"].as_u64(), text(row, "stage").and_then(stage_site))
                    else {
                        continue;
                    };
                    if at > now {
                        continue;
                    }
                    let mut wait = Wait::new(
                        id,
                        id,
                        text(row, "unit").map(str::to_owned),
                        text(row, "module").map(str::to_owned),
                        site,
                        at,
                    );
                    wait.from_receipt = true;
                    note_current(&mut current, &wait);
                    waits.insert((id.to_owned(), id.to_owned()), wait);
                }
                _ => {}
            }
        }
        let mut explicit = BTreeSet::new();
        for e in &events {
            if e.kind != "wait_started" {
                continue;
            }
            let (Some(id), Some(attempt), Some(site)) =
                (text(&e.data, "id"), text(&e.data, "attempt"), text(&e.data, "site").and_then(site_for))
            else {
                continue;
            };
            let mut wait = Wait::new(id, attempt, e.unit.clone(), e.module.clone(), site, event_time(e));
            wait.pid = e.data["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()).filter(|pid| *pid != 0);
            wait.pid_start = e.data["pid_start"].as_u64();
            wait.lease = e.data["lease_until_ms"].as_u64();
            note_current(&mut current, &wait);
            explicit.insert(attempt.to_owned());
            waits
                .entry((id.to_owned(), attempt.to_owned()))
                .and_modify(|old| {
                    if old.from_receipt {
                        *old = wait.clone();
                    }
                })
                .or_insert(wait);
        }
        for claim in claims {
            current.insert(claim.unit.clone(), (u64::MAX, claim.attempt.clone()));
            if let Some(wait) = waits.get_mut(&(claim.attempt.clone(), claim.attempt)) {
                if wait.from_receipt {
                    wait.pid = claim.pid.parse().ok().filter(|pid| *pid != 0);
                }
            }
        }
        let waits = waits
            .into_values()
            .filter(|w| {
                !(w.from_receipt && explicit.contains(&w.attempt))
                    && w.unit.as_ref().and_then(|u| current.get(u)).is_none_or(|(_, id)| id == &w.attempt)
            })
            .map(|mut wait| {
                for e in &events {
                    wait.observe(e);
                }
                wait
            })
            .collect();
        let remaining: Vec<_> =
            units.iter().filter(|u| u.superseded_by().is_none() && u.state != "verified").collect();
        let remaining_modules = remaining.iter().map(|u| &u.track).collect::<BTreeSet<_>>().len();
        let done_gate = match super::evidence::done_gate(store, true) {
            Ok(()) => json!({"passed":true}),
            Err(err) => json!({"passed":false,"kind":err.kind,"reason":err.message}),
        };
        Ok(Self { events, receipts, waits, settled, remaining_units: remaining.len(), remaining_modules, done_gate })
    }
}

fn note_current(current: &mut BTreeMap<String, (u64, String)>, wait: &Wait) {
    if let Some(unit) = &wait.unit {
        let old = current.entry(unit.clone()).or_insert_with(|| (wait.start, wait.attempt.clone()));
        if old.0 <= wait.start {
            *old = (wait.start, wait.attempt.clone());
        }
    }
}

fn latest_progress(snapshot: &Snapshot) -> Option<String> {
    let event = snapshot.events.iter().rev().find(|e| {
        ProgressKind::parse(&e.kind).is_some()
            || matches!(
                e.kind.as_str(),
                "unit_state"
                    | "module_verified"
                    | "module_claimed"
                    | "module_released"
                    | "activity_start"
                    | "activity_finish"
                    | "check"
                    | "ci_result"
                    | "wait_progress"
                    | "wait_finished"
            )
    });
    event.map(|e| e.ts.clone())
}

fn pending_and_checks(snapshot: &Snapshot) -> (Vec<Value>, Vec<Value>) {
    let mut pending = BTreeMap::new();
    let mut checks = BTreeMap::new();
    for e in &snapshot.events {
        let data = &e.data;
        let id = text(data, "id").map(str::to_owned).unwrap_or_else(|| e.seq.to_string());
        let kind = match e.kind.as_str() {
            "approval_requested" => "approval",
            "person_request" => "person_request",
            "adjudication_pending" => "adjudication",
            "goal_blocked" => "blocked_goal",
            "approval_approved" | "approval_denied" | "approval_executed" => {
                pending.remove(&("approval", id));
                continue;
            }
            "person_request_resolved" => {
                pending.remove(&("person_request", id));
                continue;
            }
            "adjudication_resolved" => {
                pending.remove(&("adjudication", id));
                continue;
            }
            "goal_resumed" => {
                pending.remove(&("blocked_goal", id));
                continue;
            }
            "check" => {
                checks.insert(id, data.clone());
                continue;
            }
            _ => continue,
        };
        pending.insert((kind, id.clone()), json!({"kind":kind,"id":id,"what_changes":data.get("what_changes").or_else(|| data.get("reason")),"evidence":data.get("evidence"),"risk":data.get("risk"),"pick":data.get("pick")}));
    }
    (pending.into_values().collect(), checks.into_values().filter(|c| c["status"] == "inconclusive").collect())
}

fn status(store: &Path, now: u64, snapshot: &Snapshot, stuck: &[Value], history: &[Value]) -> Res<PathBuf> {
    let running: Vec<Value> = snapshot
        .waits
        .iter()
        .filter(|w| !w.notified && !snapshot.settled.contains_key(&w.attempt))
        .map(|w| json!({"unit":w.unit,"module":w.module,"stage":w.site.name,"since_ms":w.start}))
        .collect();
    let alerts: Vec<Value> = history.iter().map(|r| json!({"kind":r["why"],"at_ms":r["at_ms"],"text":format!("{}: {} ({})", r["what"].as_str().unwrap_or("wait"), r["why"].as_str().unwrap_or("unknown").replace('_', " "), r["action"].as_str().unwrap_or("alert").replace('_', " "))})).collect();
    let (pending, checks) = pending_and_checks(snapshot);
    let owner = if pending.is_empty() {
        "Nothing is waiting on your decision.".into()
    } else {
        format!("You have {} pending decision(s).", pending.len())
    };
    let mut summary = format!("{owner} {} active wait(s), {} requiring attention. {} unit(s) remain across {} module(s). {} check(s) are inconclusive.", running.len(), stuck.len(), snapshot.remaining_units, snapshot.remaining_modules, checks.len());
    let ci = if let Some(seq) = armed_ci(&snapshot.events, now).map(|e| e.seq) {
        let latest = json_lines(&store.join("ci-watch.jsonl"))?.into_iter().rev().find(|r| r["source_seq"] == seq);
        if let Some(row) = latest {
            if let Some(label) = text(&row, "status") {
                summary.push_str(&format!(" GitHub PR watch: {}.", label.replace('_', " ")));
            }
            json!({"target":row["key"],"status":row["status"]})
        } else {
            json!({"status":"awaiting_observation"})
        }
    } else {
        Value::Null
    };
    let latest_receipt = snapshot
        .receipts
        .iter()
        .filter(|row| row["v"] == 1)
        .filter_map(|row| match text(row, "kind") {
            Some("open") => row["claimed_ms"].as_u64(),
            Some("settle") => row["ended_ms"].as_u64(),
            _ => None,
        })
        .filter(|at| *at <= now)
        .max();
    let value = json!({"version":1,"wish":base::wish_of_store(store),"generated_ms":now,"seq":snapshot.events.last().map_or(0, |e| e.seq),"running":running,"stuck":stuck,"remaining":{"units":snapshot.remaining_units,"modules":snapshot.remaining_modules},"eta":null,"alerts":alerts,"summary":summary,"latest_activity_at":latest_progress(snapshot),"latest_receipt_ms":latest_receipt,"waiting_on_owner":pending,"inconclusive_checks":checks,"done_gate":snapshot.done_gate,"ci_watch":ci});
    let path = store.join("status.json");
    let bytes = serde_json::to_vec(&value).map_err(|err| Failure::new("invalid_data", err.to_string()))?;
    base::atomic_write(&path, &bytes).map_err(io_error)?;
    Ok(path)
}

pub fn tick(store: &Path) -> Res<Vec<Value>> {
    let now = now_ms();
    let actions = run_tick(
        store,
        now,
        |pid, start| {
            if !base::proc::pid_alive(pid) {
                return Some(false);
            }
            start.zip(super::forensics::process_start(pid)).map(|(expected, actual)| expected == actual)
        },
        true,
    )?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    match poll_ci_with(store, now, |argv| github(argv, deadline)) {
        Err(e) if e.kind == "ci_busy" => (),
        other => other?,
    }
    Ok(actions)
}

#[doc(hidden)]
pub fn tick_at(store: &Path, now_ms: u64, alive: impl Fn(u32) -> Option<bool>) -> Res<Vec<Value>> {
    run_tick(store, now_ms, |pid, _| alive(pid), false)
}

#[doc(hidden)]
pub fn poll_ci_with(store: &Path, now: u64, mut gh: impl FnMut(&[&str]) -> Res<String>) -> Res<()> {
    let events = events::read_events(store, 0)?;
    let Some(armed) = armed_ci(&events, now) else {
        return Ok(());
    };
    let (Some(repo), Some(pr), Some(tree)) =
        (text(&armed.data, "repo"), armed.data["pr"].as_u64(), text(&armed.data, "tree"))
    else {
        return Err(ci_error("watch requires repo, PR and head SHA"));
    };
    let (owner, project) = repo.split_once('/').ok_or_else(|| ci_error("expected owner/repository"))?;
    if [owner, project].iter().any(|part| {
        part.is_empty()
            || part.starts_with(['.', '-'])
            || !part.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    }) || pr == 0
        || pr > i32::MAX as u64
        || tree.len() != 40
        || !tree.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(ci_error("invalid CI watch coordinates"));
    }
    let _lock = try_lock(store, "ci-watch.lock", "ci_busy")?;
    let journal = store.join("ci-watch.jsonl");
    let history = json_lines(&journal)?;
    let key = json!([repo.to_ascii_lowercase(), pr, tree.to_ascii_lowercase()]);
    if let Some(denied) = history.iter().rev().find(|r| r["key"][0] == key[0] && r["status"] == "security_403") {
        if denied["source_seq"] != armed.seq {
            append(
                &journal,
                &json!({"key":key,"source_seq":armed.seq,"at_ms":now,"status":"security_403","terminal":true}),
            )?;
        }
        return Ok(());
    }
    if let Some(last) = history.iter().rev().find(|r| r["key"] == key && r["source_seq"] == armed.seq) {
        if last["terminal"] == true || last["next_ms"].as_u64().is_some_and(|at| at > now) {
            return Ok(());
        }
    }
    let (status, terminal, delay) = if now.saturating_sub(event_time(armed)) >= 60 * MINUTE {
        ("deadline_elapsed".to_owned(), true, 0)
    } else {
        match query_pr(&mut gh, owner, project, pr, tree).and_then(|status| {
            if !matches!(status, "merged" | "closed" | "head_changed") {
                observe_runs(store, &mut gh, repo, tree, armed.data["allow_retrigger"] == true)?;
            }
            Ok(status)
        }) {
            Ok(status) => {
                (status.to_owned(), matches!(status, "ready" | "merged" | "closed" | "head_changed"), FALLBACK_MS)
            }
            Err(e) if e.kind == "security_403" => (e.kind, true, 0),
            Err(e) if e.kind == "rate_limited_429" => {
                (e.kind, false, e.message.parse().unwrap_or(MINUTE).max(SECOND))
            }
            Err(_) => ("status_unavailable".into(), false, MINUTE),
        }
    };
    append(
        &journal,
        &json!({"key":key,"source_seq":armed.seq,"at_ms":now,"next_ms":now.saturating_add(delay),"status":status,"terminal":terminal}),
    )
}

fn armed_ci(events: &[Event], now: u64) -> Option<&Event> {
    events
        .iter()
        .rev()
        .find(|e| matches!(e.kind.as_str(), "ci_watch_started" | "ci_watch_stopped") && event_time(e) <= now)
        .filter(|e| e.kind == "ci_watch_started")
}

fn ci_error(message: impl Into<String>) -> Failure {
    Failure::new("ci_watch", message)
}

fn github(argv: &[&str], deadline: std::time::Instant) -> Res<String> {
    use std::process::Stdio;
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return Err(ci_error("GitHub query deadline elapsed"));
    }
    let mut cmd = base::proc::cmd("gh");
    cmd.args(argv)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_HOST", "github.com")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let result = base::proc::capture(base::proc::spawn_group(&mut cmd).map_err(io_error)?, remaining)?;
    if result.exit_code == 0 && !result.holders_ended {
        return String::from_utf8(result.stdout).map_err(|e| ci_error(e.to_string()));
    }
    let stderr = String::from_utf8_lossy(&result.stderr);
    if stderr.contains("HTTP 403") {
        return Err(Failure::new("security_403", "GitHub refused access"));
    }
    if stderr.contains("HTTP 429") {
        let ms = stderr
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
            .unwrap_or(60)
            .saturating_mul(SECOND);
        return Err(Failure::new("rate_limited_429", ms.to_string()));
    }
    Err(ci_error("gh command failed or exceeded deadline"))
}

fn query_pr(
    gh: &mut impl FnMut(&[&str]) -> Res<String>,
    owner: &str,
    project: &str,
    pr: u64,
    tree: &str,
) -> Res<&'static str> {
    const QUERY: &str = "query($owner:String!,$repo:String!,$pr:Int!,$cursor:String){repository(owner:$owner,name:$repo){pullRequest(number:$pr){headRefOid state isDraft mergeable mergeStateStatus reviewDecision commits(last:1){nodes{commit{oid statusCheckRollup{state}}}} reviewThreads(first:100,after:$cursor){nodes{isResolved} pageInfo{hasNextPage endCursor}}}}}";
    let (owner, repo, pr) = (format!("owner={owner}"), format!("repo={project}"), format!("pr={pr}"));
    let query = format!("query={QUERY}");
    let mut cursor = None::<String>;
    let mut cursors = BTreeSet::new();
    loop {
        let mut args = vec!["api", "graphql", "-f", &query, "-F", &owner, "-F", &repo, "-F", &pr];
        let extra = cursor.as_ref().map(|s| format!("cursor={s}"));
        if let Some(extra) = &extra {
            args.extend(["-f", extra]);
        }
        let page: Value = serde_json::from_str(&gh(&args)?).map_err(|e| ci_error(e.to_string()))?;
        let p = &page["data"]["repository"]["pullRequest"];
        if page.get("errors").is_some() || p["headRefOid"].as_str().is_none() {
            return Err(ci_error("missing PR facts"));
        }
        if !text(p, "headRefOid").is_some_and(|head| head.eq_ignore_ascii_case(tree)) {
            return Ok("head_changed");
        }
        match p["state"].as_str() {
            Some("MERGED") => return Ok("merged"),
            Some("CLOSED") => return Ok("closed"),
            Some("OPEN") => (),
            _ => return Err(ci_error("unknown PR state")),
        }
        if p["mergeable"] == "CONFLICTING" || matches!(p["mergeStateStatus"].as_str(), Some("DIRTY" | "CONFLICTING"))
        {
            return Ok("merge_conflicts");
        }
        let threads = &p["reviewThreads"];
        let nodes = threads["nodes"].as_array().ok_or_else(|| ci_error("missing review threads"))?;
        if nodes.iter().any(|n| n["isResolved"] == false) {
            return Ok("review_threads");
        }
        if nodes.iter().any(|n| !n["isResolved"].is_boolean()) {
            return Err(ci_error("invalid review thread"));
        }
        if threads["pageInfo"]["hasNextPage"] == false {
            let commit = &p["commits"]["nodes"][0]["commit"];
            if !text(commit, "oid").is_some_and(|oid| oid.eq_ignore_ascii_case(tree)) {
                return Ok("checks_unavailable");
            }
            return Ok(match commit["statusCheckRollup"]["state"].as_str() {
                Some("FAILURE" | "ERROR") => "failing_checks",
                Some("PENDING" | "EXPECTED") => "pending_checks",
                Some("SUCCESS") if p["isDraft"] == true || p["reviewDecision"] == "CHANGES_REQUESTED" => "merge_gate",
                Some("SUCCESS")
                    if p["mergeStateStatus"] == "CLEAN"
                        && p["isDraft"] == false
                        && p["mergeable"] == "MERGEABLE"
                        && (p["reviewDecision"].is_null() || p["reviewDecision"] == "APPROVED") =>
                {
                    "ready"
                }
                Some("SUCCESS") => "merge_gate",
                _ => "checks_unavailable",
            });
        }
        cursor = text(&threads["pageInfo"], "endCursor")
            .filter(|c| threads["pageInfo"]["hasNextPage"] == true && cursors.insert(c.to_string()))
            .map(str::to_owned);
        if cursor.is_none() {
            return Err(ci_error("invalid review-thread pagination"));
        }
    }
}

fn observe_runs(
    store: &Path,
    gh: &mut impl FnMut(&[&str]) -> Res<String>,
    repo: &str,
    tree: &str,
    allow: bool,
) -> Res<()> {
    let path = store.join("ci-evidence.jsonl");
    let mut records = json_lines(&path)?;
    let endpoint = format!("repos/{repo}/actions/runs?head_sha={tree}&per_page=100");
    let data: Value = serde_json::from_str(&gh(&["api", &endpoint])?).map_err(|e| ci_error(e.to_string()))?;
    let runs = data["workflow_runs"].as_array().ok_or_else(|| ci_error("missing workflow runs"))?;
    if data["total_count"].as_u64().is_some_and(|n| n > runs.len() as u64) {
        return Err(ci_error("workflow run listing incomplete"));
    }
    for run in runs.iter().filter(|r| r["head_sha"] == tree && r["status"] == "completed") {
        let (Some(id), Some(attempt), Some(conclusion)) =
            (run["id"].as_u64(), run["run_attempt"].as_u64(), text(run, "conclusion"))
        else {
            continue;
        };
        if id == 0
            || attempt == 0
            || records.iter().any(|r| same_repo(r, repo) && r["run_id"] == id && r["run_attempt"] == attempt)
        {
            continue;
        }
        let class = ci_class(conclusion);
        let retry = allow
            && class == "infrastructure"
            && attempt == 1
            && !records.iter().any(|r| same_repo(r, repo) && r["tree"] == tree && r["retrigger"] == true);
        let run_id = id.to_string();
        let log = if class == "passed" {
            None
        } else {
            Some(gh(&["run", "view", &run_id, "--repo", repo, "--attempt", &attempt.to_string(), "--log-failed"])?)
        };
        let row = json!({"repo":repo,"run_id":id,"tree":tree,"run_attempt":attempt,"conclusion":conclusion,"job_log":log,"command":"fulltest --external","provenance":"ci","class":class,"retrigger":retry});
        append(&path, &row)?;
        records.push(row);
        if retry {
            gh(&["run", "rerun", &run_id, "--repo", repo])?;
        }
    }
    Ok(())
}

fn same_repo(row: &Value, repo: &str) -> bool {
    text(row, "repo").is_some_and(|old| old.eq_ignore_ascii_case(repo))
}

fn watch_lock(store: &Path) -> Res<fs::File> {
    if !store.is_dir() {
        return Err(Failure::new("not_found", format!("store not found: {}", store.display())));
    }
    try_lock(store, "watch.lock", "watch_busy")
}

fn try_lock(store: &Path, name: &str, busy: &str) -> Res<fs::File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join(name))
        .map_err(io_error)?;
    file.try_lock().map_err(|err| Failure::new(busy, err.to_string()))?;
    Ok(file)
}

fn run_tick(
    store: &Path,
    now: u64,
    alive: impl Fn(u32, Option<u64>) -> Option<bool>,
    capture_live: bool,
) -> Res<Vec<Value>> {
    let _lock = watch_lock(store)?;
    let snapshot = Snapshot::load(store, now)?;
    let history_path = store.join("watch-events.jsonl");
    let mut history = json_lines(&history_path)?;
    let mut actions = Vec::new();
    let mut stuck = Vec::new();
    let mut fixes = BTreeMap::<_, BTreeSet<_>>::new();
    for e in snapshot.events.iter().filter(|e| e.kind == "worker_fix_result") {
        if let (Some(unit), Some(id)) = (e.unit.as_deref(), text(&e.data, "fix_id")) {
            let failed = fixes.entry(unit).or_default();
            match text(&e.data, "outcome") {
                Some("failed") => {
                    failed.insert(id);
                }
                Some("passed" | "rebriefed") => failed.clear(),
                _ => {}
            }
        }
    }
    for wait in &snapshot.waits {
        let liveness = wait.pid.and_then(|pid| alive(pid, wait.pid_start));
        let count = wait.unit.as_deref().and_then(|unit| fixes.get(unit)).map_or(0, BTreeSet::len);
        let Some(mut row) = wait.decision(now, snapshot.settled.get(&wait.attempt), liveness, count) else {
            continue;
        };
        if let Some(old) = history.iter().find(|old| old["key"] == row["key"]) {
            if old["why"] != "completion_recovered" {
                stuck.push(old.clone());
            }
            continue;
        }
        row["kind"] = json!(if row["action"] == "alert" || row["action"] == "back_off" { "alert" } else { "stall" });
        row["at_ms"] = json!(now);
        if !matches!(row["why"].as_str(), Some("completion_recovered" | "security_403" | "rate_limited_429")) {
            let target = if capture_live && liveness == Some(true) { wait.pid.zip(wait.pid_start) } else { None };
            match super::forensics::capture_wait(store, &row, target) {
                Ok(path) => row["forensics"] = json!(path),
                Err(err) => row["forensics_error"] = json!(err.message),
            }
        }
        if row["action"] == "pause" && capture_live {
            if let Err(err) = super::pause::pause(store) {
                row["pause_error"] = json!(err.kind);
            }
        }
        append(&history_path, &row)?;
        history.push(row.clone());
        if row["why"] != "completion_recovered" {
            stuck.push(row.clone());
        }
        actions.push(row);
    }
    if snapshot.events.iter().any(|e| e.kind == "ci_result") {
        match try_lock(store, "ci-watch.lock", "ci_busy") {
            Ok(_lock) => record_ci(store, &snapshot.events)?,
            Err(e) if e.kind == "ci_busy" => (),
            Err(e) => return Err(e),
        }
    }
    let trail = store.join("trail.jsonl");
    let previous = json_lines(&trail)?.pop();
    let seq = snapshot.events.last().map_or(0, |e| e.seq);
    let activity = latest_progress(&snapshot);
    let mut changes = Vec::new();
    if previous.as_ref().and_then(|row| row["seq"].as_u64()) != Some(seq) {
        changes.push("events");
    }
    if previous.as_ref().and_then(|row| row["latest_activity_at"].as_str()) != activity.as_deref() {
        changes.push("activity");
    }
    if previous.as_ref().is_none_or(|row| row["done_gate"] != snapshot.done_gate) {
        changes.push("done_gate");
    }
    if !actions.is_empty() {
        changes.push("actions");
    }
    append(
        &trail,
        &json!({"tick":now,"seq":seq,"latest_activity_at":activity,"changes":changes,"done_gate":snapshot.done_gate,"actions":actions}),
    )?;
    status(store, now, &snapshot, &stuck, &history)?;
    Ok(actions)
}

pub fn write_status(store: &Path) -> Res<PathBuf> {
    let _lock = watch_lock(store)?;
    let now = now_ms();
    let snapshot = Snapshot::load(store, now)?;
    let history = json_lines(&store.join("watch-events.jsonl"))?;
    let path = store.join("status.json");
    let previous: Option<Value> = fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let stuck = previous.as_ref().and_then(|v| v["stuck"].as_array()).map(Vec::as_slice).unwrap_or_default();
    status(store, now, &snapshot, stuck, &history)
}

pub mod pr {
    pub use super::super::forensics::watch_pr::*;
    use serde_json::Value;
    use std::collections::BTreeSet;

    const HELP: &str = "Usage: watch-pr [options]\n\nWatch one pull request, a connected stack, or an immutable queued stack.\nJSON (NDJSON while polling) is the default; --pretty renders human text.\n";
    fn parse_pr_num(s: &str) -> Result<u64, ()> { s.trim().strip_prefix('#').unwrap_or(s.trim()).parse::<u64>().ok().filter(|n| *n > 0).ok_or(()) }
    fn parse_pos(s: &str) -> Result<f64, ()> { s.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).ok_or(()) }
    fn parse_non_neg(s: &str) -> Result<f64, ()> { s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).ok_or(()) }
    fn parse_pos_int(s: &str) -> Result<usize, ()> { s.parse::<usize>().ok().filter(|v| *v > 0).ok_or(()) }
    pub fn parse_args(argv: &[&str]) -> Result<CliOptions, (i32, String)> {
        if argv.iter().any(|a| *a == "--help" || *a == "-h") { return Err((0, HELP.into())); }
        let (mut owner, mut repo, mut pr, mut stack, mut queued) = (None, None, None, false, false);
        let (mut stack_prs, mut status_only, mut pretty) = (Vec::new(), false, false);
        let mut polling = PollingOptions { interval: 60.0, sweep_interval: 300.0, timeout: 0.0, max_query_errors: 5, allow_draft: false };
        let (mut i, mut has_stack_prs) = (0, false);
        let usage = |msg: String| (64, format!("error: {msg}\n"));
        while i < argv.len() {
            let next = |i: &mut usize, opt: &str| -> Result<&str, (i32, String)> {
                *i += 1;
                argv.get(*i).copied().ok_or_else(|| usage(format!("option '{opt}' argument missing")))
            };
            match argv[i] {
                "--owner" => owner = Some(next(&mut i, "--owner <owner>")?.into()),
                "--repo" => repo = Some(next(&mut i, "--repo <repo>")?.into()),
                "--pr" => { let v = next(&mut i, "--pr <number>")?; pr = Some(parse_pr_num(v).map_err(|_| usage(format!("option '--pr <number>' argument '{v}' is invalid")))?); }
                "--stack" => stack = true,
                "--queued-stack" => queued = true,
                "--stack-prs" => {
                    let v = next(&mut i, "--stack-prs <n,...>")?;
                    let mut seen = BTreeSet::new();
                    let mut nums = Vec::new();
                    for part in v.split(',') {
                        let n = parse_pr_num(part).map_err(|_| usage(format!("option '--stack-prs <n,...>' argument '{v}' is invalid")))?;
                        if !seen.insert(n) { return Err(usage(format!("option '--stack-prs <n,...>' argument '{v}' is invalid. contains a duplicate PR"))); }
                        nums.push(n);
                    }
                    if nums.is_empty() { return Err(usage("option '--stack-prs <n,...>' cannot be empty".into())); }
                    stack_prs = nums;
                    has_stack_prs = true;
                }
                "--interval" => { let v = next(&mut i, "--interval <seconds>")?; polling.interval = parse_pos(v).map_err(|_| usage(format!("option '--interval <seconds>' argument '{v}' is invalid")))?; }
                "--sweep-interval" => { let v = next(&mut i, "--sweep-interval <seconds>")?; polling.sweep_interval = parse_pos(v).map_err(|_| usage(format!("option '--sweep-interval <seconds>' argument '{v}' is invalid")))?; }
                "--timeout" => { let v = next(&mut i, "--timeout <seconds>")?; polling.timeout = parse_non_neg(v).map_err(|_| usage(format!("option '--timeout <seconds>' argument '{v}' is invalid")))?; }
                "--max-query-errors" => { let v = next(&mut i, "--max-query-errors <count>")?; polling.max_query_errors = parse_pos_int(v).map_err(|_| usage(format!("option '--max-query-errors <count>' argument '{v}' is invalid")))?; }
                "--status-only" => status_only = true,
                "--allow-draft" => polling.allow_draft = true,
                "--pretty" => pretty = true,
                other => return Err(usage(format!("unknown option '{other}'"))),
            }
            i += 1;
        }
        if stack && queued { return Err(usage("option '--stack' cannot be used with option '--queued-stack'".into())); }
        if has_stack_prs && !queued { return Err(usage("--stack-prs requires --queued-stack".into())); }
        let mode = if queued { "queued-stack" } else if stack { "stack" } else { "single" }.into();
        Ok(CliOptions { owner, repo, pr, mode, stack_prs, status_only, pretty, polling })
    }
    pub fn render_json(verdict: &Value) -> String { format!("{}\n", serde_json::to_string(verdict).unwrap_or_default()) }
    pub fn render_pretty(v: &Value) -> String {
        match v["kind"].as_str() {
            Some("STATUS") => {
                let mut lines = vec!["| PR | CI | Review | Merge |".into(), "| --- | --- | --- | --- |".into()];
                for row in v["rows"].as_array().into_iter().flatten() {
                    let (o, r, n) = (row["context"]["owner"].as_str().unwrap_or(""), row["context"]["repo"].as_str().unwrap_or(""), row["context"]["number"].as_u64().unwrap_or(0));
                    let (ci, rev, mrg): (String, String, String) = if row["kind"] == "merged" { ("\u{2014}".into(), "\u{2014}".into(), "\u{2705} merged".into()) }
                    else if row["kind"] == "closed" { ("\u{2014}".into(), "\u{2014}".into(), "\u{274c} closed".into()) }
                    else {
                        let was = if row["ci"]["hadPreviousPassingCi"] == true { ", was \u{2705}" } else { "" };
                        let ci = match row["ci"]["kind"].as_str() {
                            Some("ci-clean") => "\u{2705}".into(),
                            Some("ci-pending") => format!("\u{23f3} {} pending{was}", row["ci"]["pending"].as_array().map_or(0, Vec::len)),
                            Some("ci-failing") => format!("\u{274c} {} failed{was}", row["ci"]["failed"].as_array().map_or(0, Vec::len)),
                            _ => format!("\u{274c} GitHub reports failing checks{was}"),
                        };
                        let open = row["threads"].as_array().map_or(0, Vec::len);
                        let rev = if row["reviewAutomationRunning"] == true { if open > 0 { format!("\u{1f916} running, {open} open") } else { "\u{1f916} running".into() } }
                            else if open > 0 { format!("\u{1f4dd} {open} open") } else { "\u{2705}".into() };
                        let mrg = if row["facts"]["isDraft"] == true { "\u{23f8} draft" } else if row["facts"]["reviewDecision"] == "CHANGES_REQUESTED" { "\u{26a0}\u{fe0f} changes requested" }
                            else if row["facts"]["mergeable"] == "CONFLICTING" || matches!(row["facts"]["mergeStateStatus"].as_str(), Some("DIRTY" | "CONFLICTING")) { "\u{26a0}\u{fe0f} conflict" } else { "\u{2705}" };
                        (ci, rev, mrg.into())
                    };
                    lines.push(format!("| [#{n}](https://github.com/{o}/{r}/pull/{n}) | {ci} | {rev} | {mrg} |"));
                }
                format!("{}\n", lines.join("\n"))
            }
            Some("READY") => "READY: no merge conflicts, no unresolved review threads, no failing or pending checks\n".into(),
            Some("COMPLETE") => format!("COMPLETE: queued stack merged ({} PRs)\n", v["queue"].as_array().map_or(0, Vec::len)),
            Some("BLOCKER") => format!("BLOCKER: {}\n", v["blocker"]["kind"].as_str().unwrap_or("unknown")),
            Some("TIMEOUT") => "TIMEOUT\n".into(),
            _ => render_json(v),
        }
    }
    pub fn main_with(argv: &[&str], reader: &mut dyn GitHubReader, clock: &mut dyn WatchClock) -> (i32, Vec<String>, Vec<String>) {
        let opts = match parse_args(argv) {
            Ok(o) => o,
            Err((0, msg)) => return (0, vec![msg], vec![]),
            Err((code, msg)) => return (code, vec![], vec![msg]),
        };
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let render = |v: &Value| if opts.pretty { render_pretty(v) } else { render_json(v) };
        let seed = match resolve_context(reader, opts.owner.as_deref(), opts.repo.as_deref(), opts.pr.or_else(|| opts.stack_prs.first().copied())) {
            Ok(s) => s,
            Err(f) => {
                let mut seq = 0;
                let v = super::super::forensics::watch_pr::status_query_verdict(clock, &mut seq, &opts.mode, 1, &f);
                stdout.push(render(&v));
                return (v["exitCode"].as_i64().unwrap_or(7) as i32, stdout, stderr);
            }
        };
        let contexts = if !opts.stack_prs.is_empty() {
            opts.stack_prs.iter().map(|&n| PrContext { number: n, ..seed.clone() }).collect()
        } else if opts.mode == "single" {
            vec![seed]
        } else {
            match discover_stack(reader, &seed) {
                Ok(list) => list,
                Err(f) => {
                    let mut seq = 0;
                    let v = super::super::forensics::watch_pr::status_query_verdict(clock, &mut seq, &opts.mode, 1, &f);
                    stdout.push(render(&v));
                    return (v["exitCode"].as_i64().unwrap_or(7) as i32, stdout, stderr);
                }
            }
        };
        let mut emit = |v: Value| stdout.push(render(&v));
        let res = if opts.mode == "queued-stack" && !opts.status_only {
            run_queued(reader, clock, &mut emit, &contexts, &opts.polling)
        } else {
            run_simple(reader, clock, &mut emit, &contexts, &opts.mode, opts.status_only, &opts.polling)
        };
        match res {
            Ok(v) => { stdout.push(render(&v)); (v["exitCode"].as_i64().unwrap_or(1) as i32, stdout, stderr) }
            Err(e) => { stderr.push(format!("error: {e}\n")); (1, stdout, stderr) }
        }
    }
    pub fn main_to(argv: &[&str], reader: &mut dyn GitHubReader, clock: &mut dyn WatchClock,
        out: &mut dyn FnMut(&str), err: &mut dyn FnMut(&str)) -> i32 {
        let (code, stdout, stderr) = main_with(argv, reader, clock);
        for line in stdout { out(&line); }
        for line in stderr { err(&line); }
        code
    }
    struct RealClock(std::time::Instant);
    impl WatchClock for RealClock {
        fn now(&self) -> f64 { self.0.elapsed().as_secs_f64() }
        fn observed_at(&self) -> String { format!("{}", super::now_ms()) }
        fn sleep(&mut self, seconds: f64) -> Result<(), String> {
            std::thread::sleep(std::time::Duration::from_secs_f64(seconds.max(0.0)));
            Ok(())
        }
    }
    pub fn run_cli(args: &[String]) -> i32 {
        let refs: Vec<_> = args.iter().map(String::as_str).collect();
        let mut reader = GhGitHubReader::new("gh");
        let mut clock = RealClock(std::time::Instant::now());
        let (code, out, err) = main_with(&refs, &mut reader, &mut clock);
        for s in out { print!("{s}"); }
        for s in err { eprint!("{s}"); }
        code
    }
}
