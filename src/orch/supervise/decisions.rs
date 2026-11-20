use super::{cycle, state};
use crate::{
    base::{self, Failure, Res},
    codex::slots,
    engine::policy,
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
}

#[derive(Default)]
pub(super) struct Queue {
    pending: BTreeMap<String, Ticket>,
    seen: BTreeSet<String>,
}

impl Queue {
    pub fn observe(&mut self, e: &Event) {
        let Some(id) = e.data["id"].as_str() else {
            return;
        };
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
        if !self.seen.contains(id) {
            self.pending.insert(
                id.into(),
                Ticket {
                    id: id.into(),
                    role: e.data["role"].as_str().unwrap_or(role).into(),
                    expected: role,
                    unit: e.unit.clone(),
                    detail: e.data.clone(),
                },
            );
        }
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
    let record = |status: &str, reason: &str, detail: Value| {
        events::append_event(
            store,
            "supervisor_decision",
            None,
            t.unit.as_deref(),
            json!({"id":t.id,"role":t.role,"status":status,"reason":reason,"detail":detail}),
        )
        .map(|_| ())
    };
    let blocked = |e: Failure| record("NOT_RUN", &e.kind, json!(e.message));
    if t.role != t.expected {
        return record("NOT_RUN", "unknown_role", json!(t.role));
    }
    if t.role == "reviewer" {
        let Some(unit) = t.unit.as_deref() else {
            return record("NOT_RUN", "missing_unit", Value::Null);
        };
        if let Err(e) = cycle::review_pack(store, unit, repo) {
            return blocked(e);
        }
        let attempt = orch::current_attempt(store, unit)?.unwrap_or_default();
        return blocked(cycle::protected_unavailable(
            store, unit, &attempt, "review",
        )?);
    }
    let packet = match orch::packet::packet(store) {
        Ok(p) if !p.trim().is_empty() => p,
        Ok(_) => return record("NOT_RUN", "empty_packet", Value::Null),
        Err(e) => return blocked(e),
    };
    let models = policy::effective_models(Some(home), store)?.models.core;
    let model = match t.role.as_str() {
        "architect" => models.planning,
        "adjudicator" => models.escalation,
        _ => models.build,
    };
    let request = seams::ClaudeRequest {
        command: match base::resolve_command("AXIOM_CLAUDE_CMD", "claude") {
            Ok(cmd) => cmd,
            Err(e) => return blocked(e),
        },
        model,
        cwd: repo.to_owned(),
        prompt: format!(
            "Role: {}\nDecision: {}\nRequest: {}\n\n{}",
            t.role, t.id, t.detail, packet
        ),
        schema: json!({"type":"object","properties":{"decision":{"type":"string"},"reason":{"type":"string"}},"required":["decision","reason"],"additionalProperties":false}),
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
    let claimed = events::append_if(
        store,
        "supervisor_decision",
        None,
        t.unit.as_deref(),
        json!({"id":t.id,"role":t.role,"status":"STARTED","model":request.model}),
        |rows| {
            if rows.iter().any(|e| {
                matches!(
                    e.kind.as_str(),
                    "supervisor_decision" | "decision_resolved" | "adjudication_resolved"
                ) && e.data["id"] == t.id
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
    let row = json!({"id":t.id,"role":t.role,"unit":t.unit,"answer":answer});
    record(
        "RESULT",
        "model_returned",
        json!({"row":row,"model":usage.model,"usd":usage.usd,"input_tokens":usage.input_tokens,"output_tokens":usage.output_tokens}),
    )?;
    match orch::decide::decide(store, &row) {
        Ok(()) => record("DONE", "applied", Value::Null),
        Err(e) => record("NOT_APPLIED", &e.kind, json!(e.message)),
    }
}
