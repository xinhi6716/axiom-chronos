use super::{
    adjudicator::{self, Case, Outcome},
    budgets::{self, Role},
    calls::{self, EngineCall},
    kinds, lanes, policy,
};
use crate::{
    base::{self, proc::{self, ReadScope}, Failure, Family, Res},
    codex::AppServer,
    orch::{self, events, Evidence, Finding, Severity},
    sandbox,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    io::{Read, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Confirmed,
    Rejected,
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub review_id: String,
    pub unit: String,
    pub tree: String,
    pub finding: usize,
    pub location: String,
    pub severity: String,
    pub status: Status,
    pub reason: String,
    pub failed: bool,
    pub reviewer: String,
    pub verifier_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<lanes::Confidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_evidence: Option<Value>,
    #[serde(default)]
    proof_checked: bool,
}

type Key = (String, String, usize);
fn key(c: &Check) -> Key {
    (c.review_id.clone(), c.tree.clone(), c.finding)
}
fn review_family(reviewer: &str) -> Family {
    if reviewer.starts_with("engine-astra:") { Family::OpenAi } else { base::family_of(reviewer) }
}

pub(crate) fn independent(reviewer: &str, verifier: &str) -> bool {
    let reviewer = review_family(reviewer);
    let verifier = base::family_of(verifier);
    reviewer != Family::Unknown && verifier != Family::Unknown && reviewer != verifier
}

fn reusable(check: &Check) -> bool {
    !check.failed && check.proof_checked && (check.reason != "deprecated_target" || check.severity == "minor")
}

fn all_checks(store: &Path) -> Res<BTreeMap<Key, Check>> {
    let mut latest = BTreeMap::new();
    for event in events::read_events(store, 0)? {
        if event.kind == kinds::FINDING_VERIFIED {
            let mut check = serde_json::from_value::<Check>(event.data)
                .map_err(|err| Failure::new("invalid_finding_record", err.to_string()))?;
            if !check.failed && !independent(&check.reviewer, &check.verifier_model) {
                check.status = Status::Inconclusive;
                check.reason = "verifier family is not independent".into();
                check.failed = true;
            }
            latest.insert(key(&check), check);
        }
    }
    Ok(latest)
}
pub fn checks(store: &Path, unit: &str) -> Res<Vec<Check>> {
    Ok(all_checks(store)?
        .into_values()
        .filter(|c| c.unit == unit)
        .collect())
}
pub fn rejection_rate(store: &Path) -> Res<(u64, u64)> {
    let checks = all_checks(store)?;
    let valid = || checks.values().filter(|c| !c.failed && c.reason != "deprecated_target");
    let count = |n| u64::try_from(n).map_err(|_| Failure::new("invalid_finding_record", "finding count overflow"));
    let verified = count(valid().count())?;
    let rejected = count(valid().filter(|c| c.status == Status::Rejected).count())?;
    Ok((rejected, verified))
}

struct Review {
    id: String,
    row: Evidence,
    findings: Vec<Finding>,
    waived: BTreeSet<usize>,
    has_verdict: bool,
    metadata: Vec<Value>,
}
fn current_reviews(store: &Path, unit: &str, rows: &[Evidence]) -> Res<Vec<Review>> {
    let Some(last) = rows.iter().rev().find(|r| r.kind == "review") else {
        return Ok(vec![]);
    };
    let mut reviews = Vec::new();
    let mut number = 0;
    for (i, row) in rows.iter().enumerate() {
        if row.kind != "review" {
            continue;
        }
        number += 1;
        if row.commit != last.commit {
            continue;
        }
        let reviewer = row
            .command
            .split_once(orch::CARRIED_MARK)
            .map_or(row.command.as_str(), |(s, _)| s);
        let path = orch::review_verdict_path(store, unit, reviewer);
        let verdict = match std::fs::read_to_string(path) {
            Ok(text) => Some((orch::parse_verdict(&text)?, serde_json::from_str::<Value>(&text)
                .map_err(|e| Failure::new("invalid_argument", e.to_string()))?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(Failure::new("io", e.to_string())),
        }
        .filter(|(v, _)| v.tree == row.commit);
        let end = rows[i + 1..]
            .iter()
            .position(|r| r.kind == "review")
            .map_or(rows.len(), |n| i + 1 + n);
        let waived = orch::waivers(&rows[i..end])
            .into_iter()
            .map(|w| w.number)
            .collect();
        reviews.push(Review {
            id: orch::review_id(unit, number),
            row: row.clone(),
            findings: verdict
                .as_ref()
                .map(|(v, _)| v.findings.iter().filter(|f| f.fails()).cloned().collect())
                .unwrap_or_default(),
            waived,
            has_verdict: verdict.is_some(),
            metadata: verdict.and_then(|(_, metadata)| metadata["findings"].as_array().cloned()).unwrap_or_default(),
        });
    }
    Ok(reviews)
}
fn severity(f: &Finding) -> &'static str {
    match f.severity {
        Severity::Blocker => "blocker",
        Severity::Major => "major",
        Severity::Minor => "minor",
    }
}
fn answer_for(value: &Value, number: usize) -> Option<(Status, String, &Value)> {
    let number = u64::try_from(number).ok()?;
    let items = value.get("findings")?.as_array()?;
    let mut matched = items
        .iter()
        .filter(|v| v.get("finding").and_then(Value::as_u64) == Some(number));
    let item = matched.next()?;
    if matched.next().is_some() {
        return None;
    }
    let status = match item.get("status")?.as_str()? {
        "confirmed" => Status::Confirmed,
        "rejected" => Status::Rejected,
        "inconclusive" => Status::Inconclusive,
        _ => return None,
    };
    let reason = item.get("reason")?.as_str()?.trim();
    if reason.is_empty() {
        return None;
    }
    Some((status, reason.to_owned(), item))
}

fn protected(value: Option<&str>) -> bool {
    matches!(value, Some("security" | "privacy" | "migration" | "data_loss" | "data-loss"))
}

fn unit_risk(store: &Path, unit: &str) -> Res<Option<String>> {
    match orch::unit_brief(store, unit) {
        Ok(brief) => Ok(brief.risk),
        Err(err) if matches!(err.kind.as_str(), "not_found" | "no_brief") => Ok(None),
        Err(err) => Err(err),
    }
}

fn planned_deletions(store: &Path) -> Res<BTreeSet<String>> {
    let plan = optional_text(&store.join("astra/plan.json"))?;
    if plan.is_empty() {
        return Ok(BTreeSet::new());
    }
    let plan: Value = serde_json::from_str(&plan).map_err(|err| Failure::new("invalid_plan", err.to_string()))?;
    let Some(paths) = plan.get("planned_deletions") else { return Ok(BTreeSet::new()); };
    serde_json::from_value(paths.clone()).map_err(|err| Failure::new("invalid_plan", err.to_string()))
}

fn reproduce(store: &Path, repo: &Path, unit: &str, tree: &str, f: &Finding, data: &Value) -> Res<Option<&'static str>> {
    let field = |name| data.get(name).and_then(Value::as_str).filter(|text| !text.trim().is_empty()).map(str::to_owned);
    let command = data.get("command").and_then(|value| {
        if value.is_array() { Some(value.to_string()) } else { value.as_str().map(str::to_owned) }
    }).filter(|value| !value.trim().is_empty());
    let Some(command) = command else { return Ok(Some("no_command")); };
    let (Some(output), Some(expected)) = (field("output"), field("expected")) else {
        return Ok(Some("missing_proof_evidence"));
    };
    let verified = orch::evidence(store, unit)?.into_iter().rev().find(|row| row.kind == "verify");
    let brief = orch::unit_brief(store, unit)?;
    if !verified.is_some_and(|row| row.exit_code == 0 && row.commit == tree)
        || !tree.starts_with("tree:")
        || orch::snapshot(repo, &brief.scope) != tree
    {
        return Err(Failure::new("no_review_tree", "reproducer requires the verified review tree"));
    }
    lanes::rerun_proof(store, repo, &lanes::LaneFinding {
        lane: lanes::Lane::Adversary,
        severity: severity(f).into(),
        location: Some(f.location.clone()),
        command: Some(command),
        output: Some(output),
        expected: Some(expected),
        confidence: lanes::Confidence::Inferred,
        text: f.evidence.clone(),
    }).map(|reproduced| (!reproduced).then_some("not_reproduced"))
}

pub fn verify_review(codex: &AppServer, store: &Path, unit: &str, repo: &Path) -> Res<Vec<Check>> {
    base::require_slug("unit", unit)?;
    let rows = orch::evidence(store, unit)?;
    let reviews = current_reviews(store, unit, &rows)?;
    let deletions = planned_deletions(store)?;
    let mut latest = all_checks(store)?;
    let mut result = Vec::new();
    for review in &reviews {
        let missing: Vec<_> = review
            .findings
            .iter()
            .filter(|f| f.is_serious())
            .filter(|f| {
                !latest
                    .get(&(review.id.clone(), review.row.commit.clone(), f.number))
                    .is_some_and(reusable)
            })
            .collect();
        if !missing.is_empty() {
            let reviewer = review
                .row
                .command
                .split_once(orch::CARRIED_MARK)
                .map_or(review.row.command.as_str(), |(s, _)| s);
            let family = review_family(reviewer);
            let mut pack = format!(
                "{}\nTree: {}\n",
                include_str!("../../engine/roles/verifier.md"),
                review.row.commit
            );
            for f in &missing {
                pack.push_str(&format!(
                    "\nFinding {}\nLocation: {}\nCheck: {}\nEvidence: {}\nFix: {}\n",
                    f.number, f.location, f.check, f.evidence, f.fix
                ));
            }
            let call = EngineCall {
                role: Role::Verifier,
                case: "finding",
                pack,
                cwd: repo,
                timeout_s: 120,
                schema: finding_schema(),
            };
            let (reply, model) = match family {
                Family::Anthropic => {
                    let before = events::read_events(store, 0)?.last().map_or(0, |e| e.seq);
                    let answer = calls::codex_low(codex, store, &call);
                    let model = events::read_events(store, before)?
                        .into_iter()
                        .rev()
                        .find(|e| {
                            e.kind == kinds::ROLE_SPEND
                                && e.data["role"] == "verifier"
                                && e.data["call"] == "finding"
                        })
                        .and_then(|e| e.data["model"].as_str().map(str::to_owned))
                        .unwrap_or_default();
                    (answer, model)
                }
                Family::OpenAi => (calls::claude_quick(store, &call, "sonnet"), "sonnet".into()),
                _ => (
                    Err(Failure::new("unknown_family", "unknown reviewer family")),
                    String::new(),
                ),
            };
            let reply = reply.and_then(|answer| {
                if independent(reviewer, &model) {
                    Ok(answer)
                } else {
                    Err(Failure::new("same_family_verifier", "verification requires a known independent model"))
                }
            });
            let risk = unit_risk(store, unit)?;
            for f in missing {
                let judgment = reply.as_ref().map_err(Clone::clone).and_then(|value| {
                    let (status, reason, item) = answer_for(value, f.number)
                        .ok_or_else(|| Failure::new("invalid_response", "missing or invalid verifier result"))?;
                    let confidence = adjudicator::response_confidence(item, repo, store)?;
                    let evidence = (confidence != lanes::Confidence::Inferred)
                        .then(|| json!({"quote":item["quote"],"searched":item["searched"]}));
                    let status = if confidence == lanes::Confidence::Unknown { Status::Inconclusive } else { status };
                    Ok((status, reason, confidence, evidence))
                });
                let (mut status, mut reason, mut failed, confidence, claim_evidence) = match judgment {
                    Ok((status, reason, confidence, evidence)) => (status, reason, false, Some(confidence), evidence),
                    Err(error) => (Status::Inconclusive, format!("{}: {}", error.kind, error.message), true, None, None),
                };
                let metadata = f.number.checked_sub(1).and_then(|index| review.metadata.get(index)).unwrap_or(&Value::Null);
                let requires_adjudication = protected(risk.as_deref())
                    || protected(metadata["risk_class"].as_str())
                    || protected(metadata["check_class"].as_str());
                if !failed && (status == Status::Confirmed
                    || matches!(f.severity, Severity::Blocker) && status == Status::Inconclusive && !requires_adjudication)
                {
                    match reproduce(store, repo, unit, &review.row.commit, f, metadata) {
                        Ok(Some(drop_reason)) => {
                            status = Status::Rejected;
                            reason = drop_reason.into();
                        }
                        Ok(None) => (),
                        Err(err) => {
                            status = Status::Inconclusive;
                            reason = format!("{}: {}", err.kind, err.message);
                            failed = true;
                        }
                    }
                }
                let mut finding_severity = severity(f);
                if requires_adjudication {
                    let case = Case::NeedsCheck {
                        unit: unit.into(),
                        finding: f.number,
                        needs: format!("protected review finding: {}", f.check),
                    };
                    let mut evidence = adjudicator::evidence_for(store, repo, &case)?;
                    evidence.push(adjudicator::Evidence {
                        id: "review-finding".into(), path: None, text: f.evidence.clone(),
                    });
                    let outcome = adjudicator::adjudicate_from(codex, store, repo, &case, evidence, false, family)?;
                    if status == Status::Rejected {
                        status = Status::Inconclusive;
                    }
                    let ruling = match outcome {
                        Outcome::Ruled(ruling) => ruling.id,
                        Outcome::Person { reason } => reason,
                    };
                    reason = format!("protected finding sent to adjudication ({ruling}): {reason}");
                } else if f.location.rsplit_once(':').is_some_and(|(path, line)| {
                    deletions.contains(path) && line.parse::<usize>().is_ok_and(|line| line > 0)
                }) {
                    finding_severity = "minor";
                    reason = "deprecated_target".into();
                }
                let check = Check {
                    review_id: review.id.clone(),
                    unit: unit.into(),
                    tree: review.row.commit.clone(),
                    finding: f.number,
                    location: f.location.clone(),
                    severity: finding_severity.into(),
                    status,
                    reason,
                    failed,
                    reviewer: reviewer.into(),
                    verifier_model: model.clone(),
                    confidence,
                    claim_evidence,
                    proof_checked: true,
                };
                let check = orch::with_lock(store, false, || {
                    if let Some(previous) = all_checks(store)?.remove(&key(&check)).filter(reusable) {
                        return Ok(previous);
                    }
                    events::append_event(store, kinds::FINDING_VERIFIED, None, Some(unit),
                        serde_json::to_value(&check).map_err(|e| Failure::new("invalid_argument", e.to_string()))?)?;
                    Ok(check)
                })?;
                latest.insert(key(&check), check);
            }
        }
        for f in &review.findings {
            if let Some(check) =
                latest.get(&(review.id.clone(), review.row.commit.clone(), f.number))
            {
                result.push(check.clone());
            }
        }
    }
    // Checked evidence has no review identifier. A successful row must therefore be safe
    // for every current review that derive_state could close with that row.
    let closed = reviews.iter().all(|r| {
        (r.row.exit_code == 0 || (r.has_verdict && !r.findings.is_empty()))
            && r.findings.iter().all(|f| {
                r.waived.contains(&f.number)
                    || latest
                        .get(&(r.id.clone(), r.row.commit.clone(), f.number))
                        .is_some_and(|c| !c.failed && c.reason != "deprecated_target" && c.status == Status::Rejected)
            })
    });
    let rejected: Vec<_> = result.iter()
        .filter(|c| !c.failed && c.reason != "deprecated_target" && c.status == Status::Rejected).collect();
    if !rejected.is_empty() {
        write_checked_rows(store, unit, &rows, rejected, closed)?;
    }
    Ok(result)
}

fn decision_rows(rows: &[Evidence]) -> impl Iterator<Item = (&str, &str, &str, i32, &str)> {
    rows.iter().filter(|row| matches!(row.kind.as_str(), "verify" | "review" | "waive"))
        .map(|row| (row.kind.as_str(), row.command.as_str(), row.commit.as_str(), row.exit_code, row.ts.as_str()))
}

fn write_checked_rows(store: &Path, unit: &str, initial: &[Evidence], checks: Vec<&Check>, closed: bool) -> Res<()> {
    orch::with_lock(store, false, || {
        let rows = orch::evidence(store, unit)?;
        if !decision_rows(&rows).eq(decision_rows(initial)) {
            return Err(Failure::new("review_changed", "review evidence changed during verification"));
        }
        let Some(index) = rows.iter().rposition(|row| row.kind == "review") else {
            return Err(Failure::new("review_changed", "review evidence is missing"));
        };
        let code = if closed { 0 } else { 1 };
        for check in checks {
            let command = format!("{} rejected {}", check.finding, check.reason);
            if !rows[index + 1..].iter().any(|row| row.kind == orch::CHECKED_KIND
                && row.command == command && row.commit == check.tree && row.exit_code == code)
            {
                orch::append_evidence_locked(store, unit, &Evidence {
                    kind: orch::CHECKED_KIND.into(), command, exit_code: code, commit: check.tree.clone(),
                    ts: base::iso_ms(base::clock::now_ms(Some(store))?),
                })?;
            }
        }
        Ok(())
    })
}

pub fn fix_gate(codex: &AppServer, store: &Path, old_unit: &str, repo: &Path) -> Res<()> {
    let checks = verify_review(codex, store, old_unit, repo)?;
    let rows = orch::evidence(store, old_unit)?;
    let reviews = current_reviews(store, old_unit, &rows)?;
    let mut remaining = Vec::new();
    for r in reviews {
        for f in r.findings.iter().filter(|f| !r.waived.contains(&f.number)) {
            remaining.push(
                checks.iter().find(|c| {
                    c.review_id == r.id && c.tree == r.row.commit && c.finding == f.number
                }),
            );
        }
    }
    if !remaining.is_empty()
        && remaining
            .iter()
            .all(|c| c.is_some_and(|c| !c.failed && c.status == Status::Rejected))
    {
        let reasons = remaining
            .into_iter()
            .flatten()
            .map(|c| format!("{} #{}: {}", c.review_id, c.finding, c.reason.clone()))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(Failure::new("findings_rejected", reasons));
    }
    Ok(())
}

const AUDIT_COMPLETED: &str = "close_audit_completed";

fn audit_trail(store: &Path, decisions: &str, history: &[events::Event]) -> Res<Value> {
    let audited: Vec<_> = history.iter().filter(|event| {
        event.kind != AUDIT_COMPLETED
            && !(event.kind == kinds::ROLE_SPEND && event.data["call"] == "close_audit")
    }).collect();
    Ok(json!({
        "decisions_tsv": decisions,
        "event_high_water": audited.last().map(|event| event.seq),
        "events": audited,
        "proof_receipts": optional_text(&store.join("evidence/proof.jsonl"))?,
        "run_receipts": optional_text(&store.join("receipts/runs.jsonl"))?,
    }))
}

fn trail_digest(trail: &Value) -> String {
    format!("{:x}", Sha256::digest(trail.to_string().as_bytes()))
}

pub(crate) fn close_audit(home: &Path, store: &Path) -> Res<Value> {
    match close_audit_with_command(home, store, None, None)? {
        CloseAudit::Completed(record) => Ok(record),
        CloseAudit::Unavailable { error, .. } => Err(error),
    }
}

pub(crate) enum CloseAudit {
    Completed(Value),
    Unavailable { seq: u64, error: Failure },
}

pub(crate) fn close_audit_with_command(
    home: &Path, store: &Path, codex: Option<&Res<Vec<String>>>, request: Option<u64>,
) -> Res<CloseAudit> {
    let path = store.join("attention.json");
    let history = events::read_events(store, 0)?;
    let cached = match fs::read_to_string(&path) {
        Ok(text) => Some(serde_json::from_str::<Value>(&text)
            .map_err(|err| Failure::new("invalid_audit_record", err.to_string()))?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(audit_io(err)),
    };
    if cached.as_ref().is_some_and(|record| !history.iter().any(|event| {
        event.kind == AUDIT_COMPLETED && event.data == *record
    })) {
        return Err(Failure::new("invalid_audit_record", "attention record lacks a matching audit event"));
    }
    let decisions = recover_decision_rows(store, &history)?;
    let trail = audit_trail(store, &decisions, &history)?;
    let digest = trail_digest(&trail);
    let models = policy::effective_models(Some(home), store)?.models;
    let core = &models.core.planning;
    let matches_audit = |event: &&events::Event| {
        event.kind == AUDIT_COMPLETED && event.data["trail_digest"] == digest
            && event.data["core_model"] == core.as_str()
            && event.data["reviewed_by"].as_str().is_some_and(|model| {
                models.cross_judge_pool.iter().any(|seat| seat == model)
            })
    };
    let record = if let Some(event) = history.iter().rev().find(matches_audit) {
        event.data.clone()
    } else {
        let mut record = match run_close_audit(store, home, &models, &trail, codex, request)? {
            CloseAudit::Completed(record) => record,
            unavailable => return Ok(unavailable),
        };
        record["trail_digest"] = json!(digest);
        record
    };
    let confirm = |current: &[events::Event]| {
        let decisions = optional_text(&store.join("decisions.tsv"))?;
        if trail_digest(&audit_trail(store, &decisions, current)?) != digest {
            return Err(Failure::new("audit_inconclusive", "decision trail changed during close audit"));
        }
        Ok(())
    };
    let published = orch::with_lock(store, false, || {
        let current = events::read_events(store, 0)?;
        confirm(&current)?;
        let matching = current.iter().rev().find(matches_audit);
        let record = matching.map_or(record, |event| event.data.clone());
        lanes::validate_audit(&record, &decisions, &current)?;
        if matching.is_none() {
            events::append_if(store, AUDIT_COMPLETED, None, None, record.clone(), confirm)?;
        }
        if cached.as_ref() != Some(&record) {
            let text = serde_json::to_vec_pretty(&record).map_err(|err| Failure::new("invalid_response", err.to_string()))?;
            base::atomic_write(&path, &text).map_err(audit_io)?;
        }
        Ok(record)
    });
    match published {
        Ok(record) => Ok(CloseAudit::Completed(record)),
        Err(error) if error.kind == "audit_inconclusive" => audit_failure(store, request, None, error),
        Err(error) => Err(error),
    }
}

fn audit_failure(
    store: &Path, request: Option<u64>, model: Option<&str>, error: Failure,
) -> Res<CloseAudit> {
    let status = if error.kind == "audit_inconclusive" {
        "not_run"
    } else {
        lanes::seat_error_status(&error)
    };
    let event = events::append_event(store, "review_lane", None, None, json!({
        "lane":"trail_audit", "status":status, "reason":error.message,
        "error_kind":error.kind, "model":model, "person_request_seq":request,
    }))?;
    Ok(CloseAudit::Unavailable { seq: event.seq, error })
}

fn run_close_audit(
    store: &Path, home: &Path, models: &policy::Models, pack: &Value,
    codex: Option<&Res<Vec<String>>>, request: Option<u64>,
) -> Res<CloseAudit> {
    let unavailable = |error| audit_failure(store, request, None, error);
    if let Err(reason) = sandbox::available() {
        return unavailable(Failure::new("sandbox_unavailable", reason));
    }
    let core = &models.core.planning;
    let core_family = base::family_of(core);
    if core_family == Family::Unknown {
        return unavailable(Failure::new("audit_inconclusive", "close audit requires a resolved core family"));
    }
    let Some(model) = models.cross_judge_pool.iter()
        .filter_map(|model| policy::model_switch(model))
        .find(|model| {
            let family = base::family_of(model);
            family != core_family && matches!(family, Family::Anthropic | Family::OpenAi)
        }) else {
        return unavailable(Failure::new("audit_inconclusive", "no independent reviewer configured"));
    };
    let instructions = super::pstack::skill("show-me-your-work")?;
    let call = EngineCall {
        role: Role::Reviewer,
        case: "close_audit",
        pack: format!("{instructions}\nReview this decision trail. Every attention item must cite its TSV line number or event sequence.\n{pack}"),
        cwd: store,
        timeout_s: 900,
        schema: trail_audit_schema(),
    };
    let answer = match lanes::confined_seat_with_command(
        store, &ReadScope::new(home, store), model, &models.reviewer.effort, &call, codex,
    ) {
        Ok((answer, _)) => answer,
        Err(error) => return audit_failure(store, request, Some(model), error),
    };
    Ok(CloseAudit::Completed(json!({"reviewed_by":model,"core_model":core,"flags":answer["flags"]})))
}

pub(super) fn claude_seat(store: &Path, scope: &ReadScope, model: &str, effort: &str, call: &EngineCall<'_>) -> Res<(Value, base::events::Event)> {
    let argv = base::resolve_command("AXIOM_CLAUDE_CMD", "claude")?;
    let args = [
        "-p", "--model", model, "--effort", effort, "--output-format", "json",
        "--json-schema", &call.schema.to_string(), "--setting-sources", "",
        "--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#,
        "--tools", "Read,Glob,Grep", "--allowedTools", "Read,Glob,Grep",
        "--disallowedTools", "mcp__*", "--no-session-persistence",
    ].map(str::to_owned);
    let launch = sandbox::provider::launch(
        sandbox::provider::Provider::Claude, &argv, &args, scope,
        sandbox::Confinement::Required, None,
    )
        .map_err(|error| {
            if error.kind == "provider_command" { Failure::new("no_confined_launcher", error.message) } else { error }
        })?;
    let output = collect_claude(launch.app(), &call.pack, Duration::from_secs(call.timeout_s));
    let report = output.as_ref().ok().and_then(|(_, stdout, _)| serde_json::from_slice::<Value>(stdout).ok());
    let report = report.as_ref().unwrap_or(&Value::Null);
    let usage = &report["usage"];
    let uncached = usage["input_tokens"].as_u64();
    let read = usage["cache_read_input_tokens"].as_u64();
    let write = usage["cache_creation_input_tokens"].as_u64();
    let output_tokens = usage["output_tokens"].as_u64();
    let input = uncached.zip(read).zip(write)
        .and_then(|((uncached, read), write)| uncached.checked_add(read)?.checked_add(write));
    let usd = report["total_cost_usd"].as_f64().filter(|usd| usd.is_finite() && *usd >= 0.0);
    let receipt = budgets::record_receipt(store, call.role, &json!({
        "model":model, "usd":usd, "input_tokens":input, "uncached_input_tokens":uncached,
        "cached_input_tokens":read, "cache_write_tokens":write, "output_tokens":output_tokens,
        "usage_unknown":input.is_none() || output_tokens.is_none(),
        "unpriced_tokens":if usd.is_none() { input.zip(output_tokens).and_then(|(i,o)| i.checked_add(o)) } else { Some(0) },
    }), call.case)?;
    let (success, _, stderr) = output?;
    if report["subtype"] == "error_max_structured_output_retries" {
        return Err(Failure::new("invalid_response", "Claude could not produce the requested structured response"));
    }
    if !success {
        return Err(Failure::new("lane_call_failed", format!("Claude exited unsuccessfully: {}", String::from_utf8_lossy(&stderr).trim())));
    }
    if report["type"] != "result" || report["subtype"] != "success" || report["is_error"] != false {
        return Err(Failure::new("invalid_response", "Claude did not return a successful result"));
    }
    let answer = &report["structured_output"];
    base::schema::validate(&call.schema, answer).map_err(|error| Failure::new("invalid_response", error))?;
    Ok((answer.clone(), receipt))
}

fn collect_claude(launch: proc::ManagedLaunch, prompt: &str, timeout: Duration) -> Res<(bool, Vec<u8>, Vec<u8>)> {
    let proc::ManagedLaunch { mut child, mut stdin, stdout, stderr, .. } = launch;
    let drain = |mut pipe: Box<dyn Read + Send>| {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).map(|_| bytes)
    };
    let start = Instant::now();
    thread::scope(|threads| {
        let input = threads.spawn(move || stdin.write_all(prompt.as_bytes()));
        let out = threads.spawn(move || drain(stdout));
        let err = threads.spawn(move || drain(stderr));
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
                Ok(None) => {
                    child.stop();
                    return Err(Failure::new("lane_timeout", "confined Claude reviewer exceeded its deadline"));
                }
                Err(error) => {
                    child.stop();
                    return Err(audit_io(error));
                }
            }
        };
        let input = input.join().map_err(|_| Failure::new("process", "Claude prompt writer failed"))?;
        if status.success() {
            input.map_err(audit_io)?;
        }
        let out = out.join().map_err(|_| Failure::new("process", "Claude stdout reader failed"))?.map_err(audit_io)?;
        let err = err.join().map_err(|_| Failure::new("process", "Claude stderr reader failed"))?.map_err(audit_io)?;
        Ok((status.success(), out, err))
    })
}

fn audit_io(error: io::Error) -> Failure {
    Failure::new("io", error.to_string())
}

fn optional_text(path: &Path) -> Res<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(audit_io(err)),
    }
}

fn recover_decision_rows(store: &Path, history: &[events::Event]) -> Res<String> {
    const HEADER: &str = "ts\tphase\tdecision\twhy\tevidence\tresult\n";
    let path = store.join("decisions.tsv");
    orch::with_lock(store, false, || {
        let current = optional_text(&path)?;
        let mut decisions = if current.is_empty() { HEADER.to_owned() } else { current.clone() };
        if !decisions.starts_with(HEADER) || !decisions.ends_with('\n')
            || decisions.lines().any(|line| line.split('\t').count() != 6)
        {
            return Err(Failure::new("invalid_decision_trail", "decisions.tsv has an invalid row"));
        }
        let mut references: BTreeSet<_> = decisions.lines()
            .filter_map(|line| line.split('\t').nth(4))
            .map(str::to_owned)
            .collect();
        for event in history.iter().filter(|event| {
            matches!(event.kind.as_str(), kinds::ADJUDICATION | kinds::ADJUDICATION_OVERTURNED | "rearchitect" | "waive")
                || (event.kind == kinds::DUAL_CORE && event.data["step"] == "arbiter" && event.data["agree"] == false)
        }) {
            let reference = format!("event:{}", event.seq);
            if references.insert(reference.clone()) {
                let kind = event.kind.replace(['\n', '\r', '\t'], " ");
                let at = event.ts.replace(['\n', '\r', '\t'], " ");
                decisions.push_str(&format!("{at}\tclose_audit\t{kind}\trecovered from the event trail\t{reference}\trecorded\n"));
            }
        }
        if decisions != current {
            base::atomic_write(&path, decisions.as_bytes()).map_err(audit_io)?;
        }
        Ok(decisions)
    })
}

pub(crate) fn finding_schema() -> Value {
    let mut schema = json!({"type":"object","required":["findings"],"properties":{"findings":{"type":"array","items":{"type":"object","required":["finding","status","reason"],"properties":{"finding":{"type":"integer"},"status":{"type":"string","enum":["confirmed","rejected","inconclusive"]},"reason":{"type":"string"}}}}}});
    adjudicator::confidence_fields(&mut schema["properties"]["findings"]["items"]["properties"]);
    schema
}

pub(crate) fn trail_audit_schema() -> Value {
    json!({"type":"object","required":["flags"],"properties":{"flags":{"type":"array","items":{
            "type":"object","required":["why","row","event"],"properties":{
                "why":{"type":"string"},"row":{"type":["integer","null"]},"event":{"type":["integer","null"]}
            },"additionalProperties":false
        }}},"additionalProperties":false})
}
