use super::forensics::{append, json_lines, record_ci};
use crate::base::{
    self,
    events::{self, Event, ProgressKind},
    Failure, Res,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "../../tools/forensics/ci.rs"]
mod ci;
#[path = "../../tools/forensics/eta.rs"]
mod eta;
#[path = "../../tools/forensics/watch_events.rs"]
mod watch_events;
use watch_events::try_lock;
use ci::{armed_ci, github};
pub use ci::poll_ci_with;
pub use super::forensics::watch_pr as pr;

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
    site("build_test", 60 * MINUTE, 30 * MINUTE, "child pid or command lease", "check or matrix receipt", "mark_interrupted"),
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
    last_progress: Option<u64>,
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
            last_progress: None,
            patches: BTreeSet::new(),
            patch_at: None,
            slop: None,
            verify_ids: BTreeSet::new(),
            from_receipt: false,
        }
    }

    fn note_progress(&mut self, at: u64) {
        self.last_progress = Some(self.last_progress.map_or(at, |previous| previous.max(at)));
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
                "wait_progress" => self.note_progress(at),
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
                self.note_progress(at);
            }
        }
        if let Some(kind) = ProgressKind::parse(&event.kind) {
            self.note_progress(at);
            let detail = &data["detail"];
            if kind == ProgressKind::WorkerStarted && self.site.name == "codex" && self.pid.is_none() {
                self.pid = detail["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
                self.pid_start = detail["pid_start"].as_u64();
            }
        }
        if event.kind == ProgressKind::VerifyEnd.as_str() || event.kind == "candidate_slop" {
            let detail = &data["detail"];
            let check_id = &detail["check_id"];
            if check_id.is_null() || self.verify_ids.insert(check_id.to_string()) {
                let slop = &detail["slop"];
                self.slop = text(slop, "rule_id").zip(text(slop, "location")).map(|(rule, loc)| {
                    let (count, since) = self
                        .slop
                        .as_ref()
                        .filter(|(r, l, _, _)| r == rule && l == loc)
                        .map_or((1, at), |(_, _, count, since)| (count.saturating_add(1), *since));
                    (rule.into(), loc.into(), count, since)
                });
            }
        }
    }

    fn decision(&self, now: u64, settled: Option<&Value>, alive: Option<bool>, failed_fixes: usize) -> Option<Value> {
        let progress = self.last_progress.or_else(|| (!self.from_receipt).then_some(self.start));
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
        } else if let Some(at) = self.patch_at.filter(|at| {
            self.site.name == "codex" && self.unit.is_some() && now.saturating_sub(*at) >= PATCH_STALL_MS
        }) {
            ("no_new_patch", "pause", at + PATCH_STALL_MS)
        } else if self.lease.is_some_and(|until| until <= now) {
            ("lease_expired", self.site.recovery, self.lease?)
        } else if now.saturating_sub(self.start) >= self.site.deadline_ms {
            ("deadline_elapsed", self.site.recovery, self.start + self.site.deadline_ms)
        } else if let Some(at) = progress.filter(|at| now.saturating_sub(*at) >= self.site.stall_ms) {
            ("no_progress", self.site.recovery, at + self.site.stall_ms)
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
    units: Vec<super::store::Unit>,
    events: Vec<Event>,
    receipts: Vec<Value>,
    waits: Vec<Wait>,
    settled: BTreeMap<String, Value>,
    remaining_units: usize,
    remaining_modules: usize,
    done_gate: Value,
}

struct Incident {
    row: Value,
    capture_target: Option<(u32, u64)>,
}

impl Incident {
    fn last_action<'a>(&self, history: &'a [Value]) -> Option<&'a Value> {
        history.iter().rfind(|old| old["key"] == self.row["key"])
    }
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
        let remaining_units = remaining.len();
        Ok(Self { units, events, receipts, waits, settled, remaining_units, remaining_modules, done_gate })
    }

    fn incidents(&self, now: u64, alive: impl Fn(u32, Option<u64>) -> Option<bool>) -> Vec<Incident> {
        let mut fixes = BTreeMap::<_, BTreeSet<_>>::new();
        for e in self.events.iter().filter(|e| e.kind == "worker_fix_result") {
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
        self.waits.iter().filter_map(|wait| {
            let live = wait.pid.and_then(|pid| alive(pid, wait.pid_start));
            let count = wait.unit.as_deref().and_then(|unit| fixes.get(unit)).map_or(0, BTreeSet::len);
            let row = wait.decision(now, self.settled.get(&wait.attempt), live, count)?;
            let capture_target = wait.pid.zip(wait.pid_start).filter(|_| live == Some(true));
            Some(Incident { row, capture_target })
        }).collect()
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
        let id = text(data, "id")
            .map(str::to_owned)
            .unwrap_or_else(|| e.seq.to_string());
        let kind = match e.kind.as_str() {
            "approval_requested" => "approval",
            super::events::PERSON_REQUEST => "person_request",
            "adjudication_pending" => "adjudication",
            "goal_blocked" => "blocked_goal",
            "approval_approved" | "approval_denied" | "approval_executed" => {
                pending.remove(&("approval", id));
                continue;
            }
            super::events::PERSON_REQUEST_RESOLVED => {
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
        let evidence = data
            .get("evidence")
            .or_else(|| data.get("digest"))
            .cloned()
            .unwrap_or_else(|| json!(format!("events.jsonl#{}", e.seq)));
        let mut item = json!({"kind":kind,"id":id,"what_changes":data.get("what_changes").or_else(|| data.get("reason")),"evidence":evidence,"risk":data.get("risk"),"pick":data.get("pick")});
        if kind == "person_request" && data.get("decisions").is_some() {
            item["case"] = data["case"].clone();
            item["unit"] = json!(e.unit);
            item["decisions"] = data["decisions"].clone();
        }
        pending.insert((kind, id), item);
    }
    (
        pending.into_values().collect(),
        checks
            .into_values()
            .filter(|c| c["status"] == "inconclusive")
            .collect(),
    )
}

fn unit_surfaces(store: &Path, snapshot: &Snapshot) -> Vec<Value> {
    let mut captures = BTreeMap::<&str, BTreeSet<&str>>::new();
    let root = store.canonicalize().ok();
    for e in snapshot.events.iter().filter(|e| e.kind == "capture_recorded") {
        let (Some(unit), Some(path)) = (e.unit.as_deref(), text(&e.data, "path")) else {
            continue;
        };
        let artifact = store.join(path);
        if !Path::new(path).is_absolute()
            && root.as_ref().is_some_and(|root| {
                artifact
                    .canonicalize()
                    .is_ok_and(|p| p.starts_with(root) && p.is_file())
            })
        {
            captures.entry(unit).or_default().insert(path);
        }
    }
    snapshot.units.iter().filter(|u| u.superseded_by().is_none()).map(|u| {
        let brief = fs::read_to_string(&u.brief).ok().and_then(|b| super::parse::parse_brief(&b).ok());
        let visible = brief.map(|b| b.scope.iter().any(|p| {
            let path = Path::new(p);
            path.starts_with("src/desktop") || path.starts_with("src/cli") || path == Path::new("src/main.rs")
        }));
        json!({"unit":u.id,"visible_surface":visible,"captures":captures.remove(u.id.as_str()).unwrap_or_default()})
    }).collect()
}

fn status(store: &Path, now: u64, snapshot: &Snapshot, incidents: &[Incident], history: &[Value]) -> Res<PathBuf> {
    let stuck: Vec<_> = incidents.iter()
        .filter(|incident| incident.row["why"] != "completion_recovered")
        .map(|incident| incident.last_action(history).unwrap_or(&incident.row))
        .collect();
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
    for row in &stuck {
        if let Some(err) = text(row, "pause_error") {
            let subject = text(row, "unit").unwrap_or("the wish");
            summary.push_str(&format!(" Pause unconfirmed for {subject} ({}).", err.replace('_', " ")));
        }
    }
    for decision in &pending {
        summary.push_str(&format!(
            " {}: {}.",
            decision["id"].as_str().unwrap_or("Decision"),
            decision["what_changes"].as_str().unwrap_or("Decision requested")
        ));
        for (key, label) in [
            ("pick", "Suggested choice"),
            ("evidence", "Evidence"),
            ("risk", "Risk"),
        ] {
            if let Some(detail) = text(decision, key) {
                summary.push_str(&format!(" {label}: {detail}."));
            }
        }
    }
    let (eta, basis) = eta::estimate(snapshot, now);
    let revision = eta::record(store, now, &eta, &basis)?;
    summary.push_str(&eta::summary(&eta, &basis, &revision));
    let ci = if let Some(seq) = armed_ci(&snapshot.events, now).map(|e| e.seq) {
        let latest = json_lines(&store.join("ci-watch.jsonl"))?
            .into_iter()
            .rev()
            .find(|r| r["source_seq"] == seq);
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
    let value = json!({
        "version": 1,
        "wish": base::wish_of_store(store),
        "generated_ms": now,
        "seq": snapshot.events.last().map_or(0, |e| e.seq),
        "running": running,
        "stuck": stuck,
        "remaining": {"units":snapshot.remaining_units, "modules":snapshot.remaining_modules},
        "eta": eta,
        "eta_basis": basis,
        "units": unit_surfaces(store, snapshot),
        "alerts": alerts,
        "summary": summary,
        "latest_activity_at": latest_progress(snapshot),
        "latest_receipt_ms": latest_receipt,
        "waiting_on_owner": pending,
        "inconclusive_checks": checks,
        "done_gate": snapshot.done_gate,
        "ci_watch": ci,
    });
    let path = store.join("status.json");
    let bytes = serde_json::to_vec(&value).map_err(|err| Failure::new("invalid_data", err.to_string()))?;
    base::atomic_write(&path, &bytes).map_err(io_error)?;
    Ok(path)
}

pub fn tick(store: &Path) -> Res<Vec<Value>> {
    tick_with(store, super::pause::pause, super::forensics::capture_wait, github)
}

fn pid_liveness(pid: u32, start: Option<u64>) -> Option<bool> {
    if !base::proc::pid_alive(pid) {
        return Some(false);
    }
    Some(start? == super::forensics::process_start(pid)?)
}

#[doc(hidden)]
pub fn tick_with(
    store: &Path,
    mut pause: impl FnMut(&Path) -> Res<Value>,
    capture: impl FnMut(&Path, &Value, Option<(u32, u64)>) -> Res<PathBuf>,
    mut github: impl FnMut(&[&str], std::time::Instant) -> Res<String>,
) -> Res<Vec<Value>> {
    let now = now_ms();
    let actions = run_tick(store, now, pid_liveness, Some(&mut pause), capture)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    match poll_ci_with(store, now, |argv| github(argv, deadline)) {
        Err(e) if e.kind == "ci_busy" => (),
        other => other?,
    }
    Ok(actions)
}

#[doc(hidden)]
pub fn tick_at(store: &Path, now_ms: u64, alive: impl Fn(u32) -> Option<bool>) -> Res<Vec<Value>> {
    run_tick(store, now_ms, |pid, _| alive(pid), None, |store, row, _| {
        super::forensics::capture_wait(store, row, None)
    })
}

fn watch_lock(store: &Path) -> Res<watch_events::FileLock> {
    if !store.is_dir() {
        return Err(Failure::new("not_found", format!("store not found: {}", store.display())));
    }
    try_lock(store, "watch.lock", "watch_busy")
}

fn run_tick(
    store: &Path,
    now: u64,
    alive: impl Fn(u32, Option<u64>) -> Option<bool>,
    mut pause: Option<&mut dyn FnMut(&Path) -> Res<Value>>,
    mut capture: impl FnMut(&Path, &Value, Option<(u32, u64)>) -> Res<PathBuf>,
) -> Res<Vec<Value>> {
    let _lock = watch_lock(store)?;
    let snapshot = Snapshot::load(store, now)?;
    let history_path = store.join("watch-events.jsonl");
    let mut history = json_lines(&history_path)?;
    let mut actions = Vec::new();
    let incidents = snapshot.incidents(now, alive);
    for incident in &incidents {
        let previous = incident.last_action(&history);
        let pause_action = pause.as_mut().filter(|_| incident.row["action"] == "pause");
        if previous.is_some_and(|old| pause_action.is_none() || old["pause_confirmed"] == true) {
            continue;
        }
        let mut row = incident.row.clone();
        row["kind"] = json!(if row["action"] == "alert" || row["action"] == "back_off" { "alert" } else { "stall" });
        row["at_ms"] = json!(now);
        if let Some(old) = previous {
            for key in ["forensics", "forensics_error"] {
                if let Some(value) = old.get(key) {
                    row[key] = value.clone();
                }
            }
        } else if !matches!(row["why"].as_str(), Some("completion_recovered" | "security_403" | "rate_limited_429")) {
            match capture(store, &row, incident.capture_target) {
                Ok(path) => row["forensics"] = json!(path),
                Err(err) => row["forensics_error"] = json!(err.message),
            }
        }
        if let Some(action) = pause_action {
            match action(store) {
                Ok(_) => row["pause_confirmed"] = json!(true),
                Err(err) => {
                    if previous.is_some_and(|old| {
                        old["kind"] == "alert" && old["pause_error"] == err.kind
                    }) {
                        continue;
                    }
                    row["kind"] = json!("alert");
                    row["pause_error"] = json!(err.kind);
                }
            }
        }
        append(&history_path, &row)?;
        history.push(row.clone());
        actions.push(row);
    }
    watch_events::publish(store, &history, &snapshot.events)?;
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
    status(store, now, &snapshot, &incidents, &history)?;
    Ok(actions)
}

pub fn write_status(store: &Path) -> Res<PathBuf> {
    let _lock = watch_lock(store)?;
    let now = now_ms();
    let snapshot = Snapshot::load(store, now)?;
    let history = json_lines(&store.join("watch-events.jsonl"))?;
    let incidents = snapshot.incidents(now, pid_liveness);
    status(store, now, &snapshot, &incidents, &history)
}
