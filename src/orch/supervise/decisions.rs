use super::{cycle, state};
use crate::{
    base::{self, Failure, Res},
    codex::{slots, AppServer},
    orch::{
        self,
        events::{self, Event},
    },
    seams,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    time::Duration,
};

pub(super) struct Ticket {
    id: String,
    role: String,
    expected: &'static str,
    unit: Option<String>,
    detail: Value,
    result: Option<Value>,
}

impl Ticket {
    fn record(&self, store: &Path, status: &str, reason: &str, detail: Value) -> Res<()> {
        events::append_event(
            store,
            "supervisor_decision",
            None,
            self.unit.as_deref(),
            json!({"id":self.id,"role":self.role,"status":status,"reason":reason,"detail":detail}),
        )
        .map(|_| ())
    }

    pub fn blocked(&self, store: &Path, error: &Failure) -> Res<()> {
        self.record(store, "NOT_RUN", &error.kind, json!(error.message))
    }

    fn replays(&self) -> bool {
        matches!(self.expected, "core" | "architect")
    }

    fn context(&self, store: &Path) -> Res<String> {
        if self.role == "architect" {
            let module = self.detail["module"].as_str().unwrap_or_default();
            let entry = super::planning::module_entry(store, module)?;
            return Ok(format!("MODULE ENTRY BEGIN\n{entry}\nMODULE ENTRY END\n"));
        }
        if self.role == "core" && self.detail["phase"] == "map" {
            return Ok(format!("{}\nMAP ARENA: {}\n", orch::map_template(), (cycle::services()?.run_map_arena)(store)?));
        }
        Ok(String::new())
    }

    fn matches_resolution(&self, event: &Event) -> bool {
        self.unit == event.unit
            && self.detail["attempt"] == event.data["attempt"]
            && self.detail["fence"] == event.data["fence"]
    }
}

#[derive(Default)]
pub(super) struct Queue {
    pending: BTreeMap<String, Ticket>,
    seen: BTreeSet<String>,
    resolved_cuts: BTreeSet<(String, String, u64)>,
}

impl Queue {
    pub fn observe(&mut self, e: &Event) {
        let Some(id) = e.data["id"].as_str() else {
            return;
        };
        if e.kind == "adjudication_resolved" && id.starts_with("interrupted/") {
            if let Some(cut) = cut(e) {
                self.resolved_cuts.insert(cut);
                if self
                    .pending
                    .get(id)
                    .is_some_and(|t| t.matches_resolution(e))
                {
                    self.seen.insert(id.into());
                    self.pending.remove(id);
                }
            }
            return;
        }
        if let Some(ticket) = self.pending.get_mut(id).filter(|ticket| ticket.replays()) {
            match (e.kind.as_str(), e.data["status"].as_str()) {
                ("supervisor_decision", Some("STARTED")) => return,
                ("supervisor_decision", Some("RESULT")) => {
                    ticket.result = Some(e.data["detail"]["row"].clone());
                    return;
                }
                ("decision_resolved", _) if ticket.result.is_some() => return,
                _ => (),
            }
        }
        let role = match e.kind.as_str() {
            "adjudication_pending" => "adjudicator",
            "module_brief_pending" => "architect",
            "review_pending" => "reviewer",
            "core_decision_pending" => "core",
            "supervisor_decision" | "adjudication_resolved" | "decision_resolved" => {
                self.seen.insert(id.into());
                self.pending.remove(id);
                return;
            }
            _ => return,
        };
        if !self.seen.contains(id)
            && !(e.kind == "adjudication_pending"
                && cut(e).is_some_and(|key| self.resolved_cuts.contains(&key)))
        {
            self.pending.insert(
                id.into(),
                Ticket {
                    id: id.into(),
                    role: e.data["role"].as_str().unwrap_or(role).into(),
                    expected: role,
                    unit: e.unit.clone(),
                    detail: e.data.clone(),
                    result: None,
                },
            );
        }
    }

    pub fn resolved_cut(&self, unit: &str, lease: &state::Lease) -> bool {
        self.resolved_cuts
            .contains(&(unit.into(), lease.attempt_id.clone(), lease.fence))
    }

    pub fn adjudications(&mut self, store: &Path) -> Res<()> {
        let rows = match fs::read_to_string(store.join("adjudication.pending")) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(super::io(e)),
        };
        let mut live = BTreeSet::new();
        for line in rows.lines().filter(|s| !s.trim().is_empty()) {
            let (kind, target) = line.split_once(' ').ok_or_else(|| {
                Failure::new("invalid_decision", "invalid adjudication.pending entry")
            })?;
            if !matches!(kind, "fix_rounds" | "stuck") {
                continue;
            }
            base::require_slug("adjudication target", target)?;
            let id = format!("adjudication/{kind}/{target}");
            live.insert(id.clone());
            if !self.seen.contains(&id) {
                self.pending.entry(id.clone()).or_insert_with(|| Ticket {
                    id,
                    role: "adjudicator".into(),
                    expected: "adjudicator",
                    unit: (kind == "fix_rounds").then(|| target.into()),
                    detail: json!({"kind":kind,"target":target}),
                    result: None,
                });
            }
        }
        self.pending
            .retain(|id, _| !id.starts_with("adjudication/") || live.contains(id));
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
    pub fn pop(&mut self) -> Option<Ticket> {
        let (id, ticket) = self.pending.pop_first()?;
        self.seen.insert(id);
        Some(ticket)
    }
}

fn cut(event: &Event) -> Option<(String, String, u64)> {
    let unit = event.unit.clone()?;
    let attempt = event.data["attempt"].as_str()?;
    let fence = event.data["fence"].as_u64()?;
    (event.data["id"] == format!("interrupted/{attempt}")).then(|| (unit, attempt.into(), fence))
}

pub(super) fn request_adjudication(
    store: &Path,
    unit: &str,
    lease: &state::Lease,
    message: Option<&str>,
) -> Res<()> {
    let id = format!("interrupted/{}", lease.attempt_id);
    let event = json!({"id":id,"role":"adjudicator","attempt":lease.attempt_id,"fence":lease.fence,"reason":message});
    match events::append_if(
        store,
        "adjudication_pending",
        None,
        Some(unit),
        event,
        |rows| {
            if rows.iter().any(|r| r.kind == "adjudication_pending" && r.data["id"] == id) {
                Err(Failure::new("already_pending", "adjudication was requested"))
            } else {
                Ok(())
            }
        },
    ) {
        Ok(_) => Ok(()),
        Err(e) if e.kind == "already_pending" => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn limit() -> Res<usize> {
    match std::env::var("AXIOM_CLAUDE_MAX_PARALLEL") {
        Err(std::env::VarError::NotPresent) => Ok(4),
        Ok(raw) => raw.parse::<usize>().ok().filter(|v| *v > 0).ok_or_else(|| {
            Failure::new(
                "invalid_argument",
                "AXIOM_CLAUDE_MAX_PARALLEL must be a positive integer",
            )
        }),
        Err(e) => Err(Failure::new("invalid_argument", e.to_string())),
    }
}

pub(super) fn dispatch(
    store: &Path,
    repo: &Path,
    home: &Path,
    limit: usize,
    t: &Ticket,
) -> Res<()> {
    let record = |status, reason, detail| t.record(store, status, reason, detail);
    let blocked = |e: Failure| t.blocked(store, &e);
    if t.role != t.expected {
        return record("NOT_RUN", "unknown_role", json!(t.role));
    }
    if t.role == "reviewer" {
        let Some(unit) = t.unit.as_deref() else {
            return record("NOT_RUN", "missing_unit", Value::Null);
        };
        let result = (|| {
            let attempt = orch::current_attempt(store, unit)?.ok_or_else(|| {
                Failure::new("missing_attempt", format!("no review attempt for {unit}"))
            })?;
            let expected = t.detail["review_attempt"].as_str()
                .or_else(|| t.detail["attempt"].as_str());
            if expected != Some(attempt.as_str()) {
                return Err(Failure::new("stale_review", format!("review ticket no longer matches attempt {attempt} for {unit}")));
            }
            let journal = state::load(store)?;
            let brief = orch::unit_brief(store, unit)?;
            let rows = orch::evidence(store, unit)?;
            let verify = rows.iter().rfind(|row| row.kind == "verify");
            let candidate = if verify.is_some_and(|row| row.commit == orch::snapshot(repo, &brief.scope)) {
                repo
            } else {
                journal.entries.get(unit).and_then(|entry| entry.writer.as_ref())
                    .map_or(repo, |writer| writer.path.as_path())
            };
            let pack = cycle::review_pack(store, unit, candidate)?;
            let server = AppServer::in_home(cycle::worker_command(home)?, home.to_owned());
            match (cycle::services()?.run_review)(&server, home, store, unit, candidate, (&attempt, &pack.tree)) {
                Ok(Some(verdict)) => record("DONE", "review_recorded", verdict),
                Ok(None) => record("DONE", "already_recorded", Value::Null),
                Err(error) if error.kind == "sandbox_unavailable" => {
                    Err(cycle::protected_unavailable(store, unit, &attempt, "review", &error.message)?)
                }
                Err(error) => Err(error),
            }
        })();
        return match result {
            Ok(()) => Ok(()),
            Err(error) if error.kind == "security_403" || (error.kind == "codex_rpc"
                && (error.message.split(": ").nth(1) == Some("403") || error.message.contains("403 Forbidden"))) => {
                let error = Failure::new("security_403", error.message);
                state::set_stopped(store, true)?;
                events::append_event(store, "supervisor_alert", None, Some(unit), error.to_json())?;
                t.record(store, "INTERRUPTED", &error.kind, json!(error.message))
            }
            Err(error) => blocked(error),
        };
    }
    if let Some(row) = &t.result {
        return apply_result(store, home, t, row);
    }
    let session = (t.role == "core").then(base::unique);
    let rendered = if let Some(session) = &session {
        orch::packet::core_packet(store, Some(repo), Some(session))
    } else {
        orch::packet::packet(store)
    };
    let packet = match rendered {
        Ok(p) if !p.trim().is_empty() => p,
        Ok(_) => return record("NOT_RUN", "empty_packet", Value::Null),
        Err(e) => return blocked(e),
    };
    let model = match cycle::services()
        .and_then(|services| (services.decision_model)(home, store, &t.role))
    {
        Ok(model) => model,
        Err(error) => return blocked(error),
    };
    let context = match t.context(store) {
        Ok(context) => context,
        Err(error) => return blocked(error),
    };
    let (actions, action_text, content_text) = if t.role == "architect" {
        (vec!["brief"], "Use brief for the module's unit brief", "Complete unit brief text for brief")
    } else {
        let mut actions = vec!["plan", "map"];
        if t.detail["interjection"].is_string() && t.detail["session"].is_string() {
            actions.push("new_task");
        }
        (actions,
            "Use plan for a ruled plan, map for a module map (SERVES uses saved plan item IDs), or new_task for an owner request that starts a separate wish",
            "Complete ruled plan Markdown for plan or modules.md Markdown for map")
    };
    let mut schema = json!({"type":"object","properties":{
        "decision":{"type":"string"}, "reason":{"type":"string"},
        "action":{"type":"string","enum":actions,"description":action_text},
        "content":{"type":"string","description":content_text}
    },"required":["decision","reason"],"additionalProperties":false});
    if t.role == "core" && t.detail["phase"] == "map" {
        schema["properties"]["synthesis"] = json!({"type":"object","description":
            "For a map with more than one module or file: the MAP ARENA synthesis with base (a submitted label), reason, convergence, rejections, scores (candidate, criterion, score, reason for every submitted arm and rubric criterion), grafts (source, change) and disagreement when the base differs from the judge"});
    }
    let request = seams::ClaudeRequest {
        command: match base::resolve_command("AXIOM_CLAUDE_CMD", "claude") {
            Ok(cmd) => cmd,
            Err(e) => return blocked(e),
        },
        model,
        cwd: repo.to_owned(),
        config_home: match base::axiom_home() {
            Ok(home) => home,
            Err(e) => return blocked(e),
        },
        data_home: home.to_owned(),
        prompt: format!(
            "Role: {}\nDecision: {}\nRequest: {}\n{}Respond with a JSON object matching: {}\n\n{}",
            t.role, t.id, t.detail, context, schema, packet
        ),
        schema,
        timeout: Duration::from_secs(1800),
    };
    let call = match seams::claude_call() {
        Ok(c) => c,
        Err(e) => return blocked(e),
    };
    let folder = home.join("claude-decisions");
    let _slot = match slots::acquire(&folder, limit as u64, &mut slots::Wait::default(), || {
        let journal = state::load(store)?;
        if journal.held || journal.stopped {
            Err(Failure::new("interrupted", "supervisor held or stopped"))
        } else {
            Ok(())
        }
    }) {
        Ok(s) => s,
        Err(e) => return blocked(e),
    };
    let mut claim = json!({"id":t.id,"role":t.role,"status":"STARTED","model":request.model});
    if let Some(session) = session {
        claim["session"] = json!(session);
    }
    let claimed = events::append_if(
        store,
        "supervisor_decision",
        None,
        t.unit.as_deref(),
        claim,
        |rows| {
            if rows.iter().any(|e| {
                e.data["id"] == t.id
                    && match e.kind.as_str() {
                        "supervisor_decision" => !(t.replays()
                            && e.data["role"] == t.expected && e.data["status"] == "STARTED"),
                        "decision_resolved" => true,
                        "adjudication_resolved" => {
                            !t.id.starts_with("interrupted/") || t.matches_resolution(e)
                        }
                        _ => false,
                    }
            }) {
                Err(Failure::new(
                    "already_decided",
                    "decision already claimed or resolved",
                ))
            } else {
                Ok(())
            }
        },
    );
    match claimed {
        Err(e) if e.kind == "already_decided" => return Ok(()),
        other => {
            other?;
        }
    }
    let (answer, usage) = match call.call(&request) {
        Ok(r) => r,
        Err(e) => return record("INTERRUPTED", &e.kind, json!(e.message)),
    };
    let mut row = json!({"id":t.id,"role":t.role,"unit":t.unit,"answer":answer});
    if row["answer"].get("action").is_some() {
        row["repo"] = json!(repo);
    }
    record(
        "RESULT",
        "model_returned",
        json!({"row":row,"model":usage.model,"usd":usage.usd,"input_tokens":usage.input_tokens,"output_tokens":usage.output_tokens}),
    )?;
    apply_result(store, home, t, &row)
}

fn apply_result(store: &Path, home: &Path, ticket: &Ticket, row: &Value) -> Res<()> {
    if ticket.role == "architect" {
        let module = ticket.detail["module"].as_str().unwrap_or_default();
        return match super::planning::apply_brief(store, module, &row["answer"]) {
            Ok(()) => ticket.record(store, "DONE", "applied", Value::Null),
            Err(e) => ticket.record(store, "NOT_APPLIED", &e.kind, json!(e.message)),
        };
    }
    if row["answer"]["action"] == "new_task" {
        let (session, interjection) = (ticket.detail["session"].as_str(), ticket.detail["interjection"].as_str());
        let answer = &row["answer"];
        if ticket.role != "core" || ticket.unit.is_some() || answer.get("content").is_some()
            || ["decision", "reason"].iter().any(|&field| answer[field].as_str().is_none_or(|text| text.trim().is_empty()))
        {
            return ticket.record(store, "NOT_APPLIED", "invalid_decision", json!("invalid new_task answer"));
        }
        let (Some(session), Some(interjection)) = (session, interjection) else {
            return ticket.record(store, "NOT_APPLIED", "invalid_decision", json!("new_task requires a hosted interjection"));
        };
        if let Err(error) = (cycle::services()?.classify_new_task)(home, store, session, interjection) {
            return match error.kind.as_str() {
                "stale_interjection" | "held" | "invalid_argument" => {
                    ticket.record(store, "NOT_APPLIED", &error.kind, json!(error.message))
                }
                _ => Err(error),
            };
        }
    }
    if let Some(synthesis) = row["answer"].get("synthesis").filter(|value| !value.is_null() && row["answer"]["action"] == "map") {
        let closed = match (row["repo"].as_str(), row["answer"]["content"].as_str()) {
            (Some(repo), Some(map)) => (cycle::services()?.close_map_arena)(store, Path::new(repo), map, synthesis),
            _ => Err(Failure::new("invalid_decision", "a map synthesis requires its map and supervised repo")),
        };
        if let Err(error) = closed {
            return ticket.record(store, "NOT_APPLIED", &error.kind, json!(error.message));
        }
    }
    match orch::decide::decide(store, row) {
        Ok(()) => ticket.record(store, "DONE", "applied", Value::Null),
        Err(e) => ticket.record(store, "NOT_APPLIED", &e.kind, json!(e.message)),
    }
}
