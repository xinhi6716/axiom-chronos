use super::*;
use crate::orch::{evidence::snapshots::PublicationFence, lifecycle::Scan};

mod fix_rounds;
use fix_rounds::{rounds, MAX_FIX_ROUNDS};

pub(super) fn supersede<'a>(store: &'a Path, id: &str, by: &str) -> Res<(Unit, Scan<'a>)> {
    let scan = Scan::new(store)?;
    let mut rows = scan.units().to_vec();
    let (out, cross_track) = supersede_rows(store, &mut rows, id, by, &scan)?;
    save_units(store, &rows)?;
    if let Some((old_track, new_track, basis)) = cross_track {
        crate::orch::events::append_event(
            store,
            "unit_superseded_cross_track",
            None,
            None,
            serde_json::json!({"old": id, "new": by, "old_track": old_track, "new_track": new_track, "basis": basis}),
        )?;
    }
    Ok((out, scan.after_unit_change(rows)))
}
fn supersede_rows(
    store: &Path,
    rows: &mut [Unit],
    id: &str,
    by: &str,
    scan: &Scan<'_>,
) -> Res<(Unit, Option<(String, String, &'static str)>)> {
    let find = |name: &str| {
        rows.iter()
            .find(|u| u.id == name)
            .ok_or_else(|| Failure::new("not_found", format!("unit {name} not found")))
    };
    let (old, new) = (find(id)?, find(by)?);
    if id == by {
        return Err(fail(format!("unit {id} cannot supersede itself")));
    }
    if let Some(current) = old.superseded_by() {
        return Err(fail(format!(
            "unit {id} is already superseded by {current}"
        )));
    }
    if new.superseded_by().is_some() {
        return Err(fail(match standing_unit(rows, new) {
            Some(end) if end.id == id => format!("superseding {id} by {by} would form a cycle"),
            Some(end) => format!("unit {by} is already superseded; name {} instead", end.id),
            None => format!("unit {by} is already superseded and its replacement chain is broken"),
        }));
    }
    if read_claims(store)?.iter().any(|c| c.unit == id) {
        return Err(Failure::new(
            "busy",
            format!("unit {id} has a running claim; wait for its result or release it, then supersede it"),
        ));
    }
    let derived = scan.state(old)?;
    if old.state == "verified" || derived == "verified" {
        return Err(fail(format!(
            "unit {id} is verified and cannot be superseded; if its files changed, run orch accept <module> --repo <dir> first"
        )));
    }
    let cross_track = if old.track != new.track {
        let basis = if new.state == "verified" {
            Some("state")
        } else if scan.units().iter().any(|u| u.id == by) && scan.state(new)? == "verified"
        {
            Some("evidence")
        } else {
            None
        };
        let Some(basis) = basis else {
            return Err(fail(format!(
                "unit {by} belongs to {}, not {}; a replacement stays in its unit's track",
                new.track, old.track
            )));
        };
        Some((old.track.clone(), new.track.clone(), basis))
    } else {
        None
    };
    // The replacement inherits the completion of `id` and of every unit that already stands on it.
    let mut scope: Vec<String> = vec![];
    for u in rows
        .iter()
        .filter(|u| standing_unit(rows, u).is_some_and(|end| end.id == id))
    {
        match brief_for_row(u) {
            Ok(brief) => scope.extend(brief.scope),
            Err(e) if e.kind == "no_brief" => {}
            Err(e) => return Err(e),
        }
    }
    let replacement = brief_for_row(new)?.scope;
    let mut missing: Vec<&str> = scope
        .iter()
        .filter(|path| !crate::orch::covers(&replacement, path))
        .map(String::as_str)
        .collect();
    missing.sort_unstable();
    missing.dedup();
    if !missing.is_empty() {
        return Err(fail(format!(
            "unit {by} does not cover {} of the SCOPE it would take over from {id}; a replacement's SCOPE must cover every file of the units it replaces",
            missing.join(", ")
        )));
    }
    let row = rows.iter_mut().find(|u| u.id == id).unwrap();
    row.state = format!("{SUPERSEDED}:{by}");
    Ok((row.clone(), cross_track))
}
/// What `unit add --fixes` writes, decided from one reading of the units.
pub(super) enum FixPlan {
    /// The chain already has two fix units: record the adjudication, then refuse.
    Rounds(Failure),
    Write {
        rows: Vec<Unit>,
        record: crate::codex::routing::FixRecord,
        brief_text: String,
        updated: String,
    },
}

const PENDING_FIX: &str = ".fix-pending.json";

#[derive(Deserialize, Serialize)]
struct FixUndo {
    unit: String,
    brief: PathBuf,
    brief_before: String,
    brief_after: String,
    evidence_before: Option<Vec<u8>>,
    #[serde(default)]
    evidence_parent: Option<String>,
    routing_before: Option<Vec<u8>>,
}

fn fix_evidence_path(store: &Path, unit: &str) -> PathBuf {
    store.join("reports").join(format!("{unit}.evidence.tsv"))
}

fn read_optional(path: &Path) -> Res<Option<Vec<u8>>> {
    optional_bytes(std::fs::read(path))
}

fn optional_bytes(result: std::io::Result<Vec<u8>>) -> Res<Option<Vec<u8>>> {
    match result {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io(error)),
    }
}

fn restore_file(path: &Path, before: Option<&[u8]>) -> Res<()> {
    if read_optional(path)?.as_deref() == before {
        return Ok(());
    }
    match before {
        Some(bytes) => base::atomic_write(path, bytes).map_err(io),
        None => std::fs::remove_file(path).map_err(io),
    }
}

fn retract_fix_evidence(store: &Path, undo: &FixUndo) -> Res<()> {
    let path = fix_evidence_path(store, &undo.unit);
    let Some(bytes) = optional_bytes(crate::storage::archive::read(&path))? else {
        return Ok(());
    };
    let decode_error = |error: std::str::Utf8Error| fail(error.to_string());
    let before = std::str::from_utf8(undo.evidence_before.as_deref().unwrap_or_default()).map_err(decode_error)?;
    let mut rows: Vec<_> = std::str::from_utf8(&bytes).map_err(decode_error)?.lines()
        .filter(|line| !line.is_empty()).collect();
    let original: Vec<_> = before.lines().filter(|line| !line.is_empty()).collect();
    if !rows.starts_with(&original) {
        return Err(Failure::new("invalid_fix_transaction", "evidence before the fix no longer matches"));
    }
    let original_len = original.len().max(1);
    let Some(candidate) = rows.get(original_len) else { return Ok(()) };
    let mut fields = candidate.split('\t');
    let is_fix = fields.next() == Some(crate::orch::FIXES_KIND)
        && fields.next().is_some_and(|parent| undo.evidence_parent.as_deref().is_none_or(|id| id == parent))
        && fields.next() == Some("0") && fields.next() == Some("") && fields.next().is_some();
    if !is_fix {
        return Ok(());
    }
    rows.remove(original_len);
    crate::storage::archive::restore(&path).map_err(io)?;
    if rows.len() == original_len {
        return restore_file(&path, undo.evidence_before.as_deref());
    }
    let mut text = rows.join("\n");
    text.push('\n');
    restore_file(&path, Some(text.as_bytes()))
}

impl Unit {
    pub(crate) fn recover_pending_fix(store: &Path) -> Res<()> {
        with_lock(store, false, || recover_pending_fix(store))
    }
}

pub(super) fn recover_pending_fix(store: &Path) -> Res<()> {
    let path = store.join(PENDING_FIX);
    let Some(bytes) = read_optional(&path)? else {
        return Ok(());
    };
    let undo: FixUndo = serde_json::from_slice(&bytes)
        .map_err(|error| Failure::new("invalid_fix_transaction", error.to_string()))?;
    base::require_slug("unit id", &undo.unit)?;
    if !read_units(store)?.iter().any(|unit| unit.id == undo.unit) {
        if undo.brief_after != undo.brief_before
            && read_optional(&undo.brief)?.as_deref() == Some(undo.brief_after.as_bytes())
        {
            base::atomic_write(&undo.brief, undo.brief_before.as_bytes()).map_err(io)?;
        }
        restore_file(
            &crate::codex::routing::fix_record_path(store, &undo.unit),
            undo.routing_before.as_deref(),
        )?;
        retract_fix_evidence(store, &undo)?;
    }
    std::fs::remove_file(path).map_err(io)
}

pub(super) fn completed_fix(
    store: &Path,
    rows: &[Unit],
    row: &Unit,
    old: &str,
    explicit: Option<(crate::codex::routing::Tier, crate::codex::routing::Effort)>,
    reason: Option<&str>,
) -> Res<Option<crate::codex::routing::FixRecord>> {
    use crate::codex::routing::{self, Rule};
    if !rows.iter().any(|u| u.id == row.id && u.track == row.track && u.brief == row.brief)
        || !rows.iter().any(|u| u.id == old && u.superseded_by() == Some(row.id.as_str()))
    {
        return Ok(None);
    }
    let Some(record) = routing::read_fix(store, &row.id)? else {
        return Ok(None);
    };
    let matches_route = match explicit {
        Some((tier, effort)) => record.rule == Rule::PlanException
            && (record.tier, record.effort) == (tier, effort)
            && reason.is_some_and(|reason| reason.trim() == record.reason),
        None => record.rule == Rule::FixEscalation,
    };
    Ok((matches_route && record.unit == row.id && record.parent == old
        && fixed_unit(store, &row.id)?.as_deref() == Some(old))
        .then_some(record))
}

fn fix_crash_point(step: &str) {
    if cfg!(debug_assertions) && std::env::var("AXIOM_TEST_CRASH_AT").as_deref() == Ok(step) {
        std::process::exit(86);
    }
}

pub(super) fn commit_fix(
    store: &Path,
    row: &Unit,
    rows: &[Unit],
    record: &crate::codex::routing::FixRecord,
    brief_before: String,
    brief_after: String,
) -> Res<()> {
    use crate::codex::routing;
    crate::orch::evidence(store, &row.id)?;
    let pending = store.join(PENDING_FIX);
    let undo = FixUndo {
        unit: row.id.clone(),
        brief: std::path::absolute(&row.brief).map_err(io)?,
        brief_before,
        brief_after,
        evidence_before: optional_bytes(crate::storage::archive::read(&fix_evidence_path(store, &row.id)))?,
        evidence_parent: Some(record.parent.clone()),
        routing_before: read_optional(&routing::fix_record_path(store, &row.id))?,
    };
    let bytes = serde_json::to_vec(&undo)
        .map_err(|error| Failure::new("invalid_fix_transaction", error.to_string()))?;
    base::atomic_write(&pending, &bytes).map_err(io)?;
    fix_crash_point("fix_prepared");
    let result = (|| {
        crate::orch::append_evidence_locked(store, &row.id, &crate::orch::Evidence {
            kind: crate::orch::FIXES_KIND.into(),
            command: record.parent.clone(),
            exit_code: 0,
            commit: String::new(),
            ts: base::now_iso(),
        })?;
        fix_crash_point("fix_evidence");
        routing::write_fix(store, record)?;
        fix_crash_point("fix_routing");
        if undo.brief_after != undo.brief_before {
            if cfg!(debug_assertions) && std::env::var("AXIOM_TEST_FAIL_FIX_BRIEF_WRITE").as_deref() == Ok("1") {
                return Err(io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "injected fix brief write failure",
                )));
            }
            base::atomic_write(&undo.brief, undo.brief_after.as_bytes()).map_err(io)?;
        }
        fix_crash_point("fix_brief");
        save_units(store, rows)
    })();
    if let Err(error) = result {
        recover_pending_fix(store)?;
        return Err(error);
    }
    fix_crash_point("fix_units");
    std::fs::remove_file(pending).map_err(io)
}

/// Every check of `unit add <row> --fixes <old>` on `rows` except the readiness scan, in the
/// order the command makes them. It writes nothing.
#[derive(PartialEq)]
pub(super) struct RouteInputs {
    rounds: Vec<String>,
    grant: Option<String>,
    findings: Vec<serde_json::Value>,
    failed_parent: bool,
}
impl RouteInputs {
    pub(super) fn read(store: &Path, old: &str, rows: &[Unit]) -> Res<Self> {
        let (rounds, grant) = rounds(store, old, rows)?;
        let findings = match std::fs::read(crate::orch::verdict_path(store,old)) {
            Ok(bytes) => {
                let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| Failure::new("invalid_findings",format!("cannot read parent findings: {e}")))?;
                v["findings"].as_array().cloned().ok_or_else(|| Failure::new("invalid_findings","expected parent findings array"))?
            }
            Err(e) if e.kind()==std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(io(e)),
        };
        let evidence = crate::orch::evidence(store, old)?;
        let active = evidence.iter().rposition(|row| row.kind == "run")
            .map_or(evidence.as_slice(), |start| &evidence[start..]);
        let failed_parent = ["run", "verify", "accept", "scope", "review"].into_iter().any(|kind| {
            active.iter().rfind(|row| row.kind == kind).is_some_and(|row| row.exit_code != 0)
        });
        Ok(Self { rounds, grant, findings, failed_parent })
    }
    pub(super) fn check_route(&self, store: &Path, old: &str, force: bool) -> Res<Option<PublicationFence>> {
        use crate::orch::hooks::{self,FixRoute,UnitId};
        let grant_fence = || {
            self.grant.as_ref().map(|_| {
                crate::orch::premise::standing_fence(store, old).map(|(_, fence)| fence)
            }).transpose()
        };
        if self.findings.is_empty() && !self.failed_parent {
            return grant_fence();
        }
        let round = u32::try_from(self.rounds.len()).map_err(|_| fail("fix round count overflow"))?;
        let (state, message) = match hooks::before_fix_route(store, &UnitId::new(old), round, &self.findings)? {
            FixRoute::Fix => return grant_fence(),
            FixRoute::Rebrief { .. } if self.grant.is_some() => return grant_fence(),
            FixRoute::Rebrief { reason } => ("rebrief", reason),
            FixRoute::PremiseCheck { tree } => ("premise_check", format!("check the premise for {old} at {tree}")),
        };
        with_lock(store, force, || {
            if Self::read(store, old, &read_units(store)?)? != *self {
                return Err(Failure::new("conflict", "parent findings or fix round changed during routing"));
            }
            save_unit_state(store, old, state)
        })?;
        Err(Failure::new(state, format!("{state}: {message}")))
    }
}

pub(crate) fn fix_rounds_exhausted(store: &Path, unit: &str) -> Res<bool> {
    let (rounds, grant) = rounds(store, unit, &read_units(store)?)?;
    Ok(rounds.len() >= MAX_FIX_ROUNDS && grant.is_none())
}

pub(super) fn plan_fix(
    store: &Path,
    mut rows: Vec<Unit>,
    row: &Unit,
    old: &str,
    explicit: Option<(crate::codex::routing::Tier, crate::codex::routing::Effort)>,
    reason: Option<&str>,
    inputs: &RouteInputs,
) -> Res<FixPlan> {
    use crate::codex::routing::{
        self, Effort, Escalation, FixRecord, Risk, Routing, Rule, Tier,
    };
    if !rows.iter().any(|u| u.id == old) {
        return Err(Failure::new("not_found", format!("unit {old} not found")));
    }
    if rows.iter().any(|u| u.id == row.id) {
        return Err(fail(format!("unit {} already exists", row.id)));
    }
    let chain = rows
        .iter()
        .filter(|u| standing_unit(&rows, u).is_some_and(|end| end.id == old))
        .map(|u| u.id.clone())
        .collect::<Vec<_>>();
    let scan = Scan::with_units(store, rows.clone());
    rows.push(row.clone());
    supersede_rows(store, &mut rows, old, &row.id, &scan)?;
    if inputs.rounds.len() >= MAX_FIX_ROUNDS && inputs.grant.is_none() {
        return Ok(FixPlan::Rounds(Failure::new("fix_rounds", format!(
            "fix_rounds: fix units {} already belong to this chain; report to the core for adjudication, waiver or blocked close",
            inputs.rounds.join(", ")
        ))));
    }
    let parent = rows.iter().find(|u| u.id == old).unwrap();
    let snapshot = routing::read_snapshot(store, old)?;
    let map_text = match crate::base::read_view::read_to_string(store.join("modules.md")) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(io(e)),
    };
    let line = crate::orch::parse::parse_map(&map_text)
        .ok()
        .and_then(|m| m.modules.into_iter().find(|m| m.id == parent.track))
        .and_then(|m| {
            m.routing
                .iter()
                .find(|r| r.key == old)
                .or_else(|| m.routing.iter().find(|r| r.key == "default"))
                .cloned()
        });
    let invalid = |e| Failure::new("invalid_argument", e);
    let missing = || Failure::new(
        "routing_missing",
        format!("routing_missing: parent unit {old} needs a routing decision and risk (ROUTING or RISK)"),
    );
    let (parent_tier, parent_effort) =
        if let Some(s) = snapshot.as_ref().filter(|s| s.tier.is_some()) {
            (s.tier, s.effort)
        } else if snapshot.as_ref().is_some_and(|s| {
            s.rule == Rule::ExplicitModel && s.tier.is_none()
        }) {
            if explicit.is_none() {
                return Err(Failure::new("routing_missing", format!("routing_missing: parent unit {old} has an explicit model without a tier; supply --routing <tier>/<effort> --reason")));
            }
            (None, snapshot.as_ref().unwrap().effort)
        } else if let Some(l) = &line {
            (
                Some(routing::parse_tier(&l.tier).map_err(invalid)?),
                Some(routing::parse_effort(&l.effort).map_err(invalid)?),
            )
        } else {
            return Err(missing());
        };
    let risk = if let Some(r) = snapshot.as_ref().and_then(|s| s.risk) {
        r
    } else if let Some(l) = &line {
        serde_json::from_value(serde_json::Value::String(l.risk.clone()))
            .map_err(|e| invalid(format!("{e}")))?
    } else {
        let text = std::fs::read_to_string(&parent.brief).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound || parent.brief.is_empty() {
                missing()
            } else {
                io(e)
            }
        })?;
        let parent_brief = parse_brief(&text).map_err(invalid)?;
        let value = parent_brief.risk.ok_or_else(missing)?;
        serde_json::from_value::<Risk>(serde_json::Value::String(value))
            .map_err(|e| invalid(format!("{e}")))?
    };
    let (route, rule) = if let Some((tier, effort)) = explicit {
        let r = Routing {
            tier,
            effort,
            risk: Some(risk),
            reason: reason.unwrap().trim().into(),
        };
        routing::check_rubric(&r).map_err(|e| {
            Failure::new("routing_rubric", format!("routing_rubric: {e}"))
        })?;
        (r, Rule::PlanException)
    } else {
        match routing::escalate(parent_tier.ok_or_else(missing)?, parent_effort) {
            Escalation::Next(r)
                if r.tier == Tier::Astra
                    && !two_failed_sol_rounds(store, &chain, old, snapshot.as_ref())? =>
            {
                let effort = match (parent_tier, parent_effort) {
                    (Some(Tier::Sol), Some(Effort::Max)) => Effort::Max,
                    _ => Effort::Xhigh,
                };
                (
                    Routing {
                        tier: Tier::Sol,
                        effort,
                        risk: None,
                        reason: "Astra requires two evidenced failed Sol rounds; continue on Sol"
                            .into(),
                    },
                    Rule::FixEscalation,
                )
            }
            Escalation::Next(r) => (r, Rule::FixEscalation),
            Escalation::Saturated => {
                return Err(Failure::new(
                    "escalation_saturated",
                    "escalation_saturated: parent routing is saturated",
                ))
            }
        }
    };
    let brief_text = std::fs::read_to_string(&row.brief).map_err(io)?;
    let parsed = parse_brief(&brief_text).map_err(invalid)?;
    if parsed
        .tier
        .as_deref()
        .is_some_and(|s| routing::parse_tier(s).ok() != Some(route.tier))
        || parsed.effort.as_deref().is_some_and(|s| {
            routing::parse_effort(s).ok() != Some(route.effort)
        })
    {
        return Err(Failure::new(
            "routing_mismatch",
            "routing_mismatch: brief conflicts with routing",
        ));
    }
    let tier = serde_json::to_value(route.tier)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    let effort = serde_json::to_value(route.effort)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    let mut additions = String::new();
    if parsed.tier.is_none() {
        additions.push_str(&format!("TIER {tier}\n"));
    }
    if parsed.effort.is_none() {
        additions.push_str(&format!("EFFORT {effort}\n"));
    }
    if parsed.risk.is_none() {
        let name = serde_json::to_value(risk).unwrap();
        additions.push_str(&format!("RISK {}\n", name.as_str().unwrap()));
    }
    let mut updated = String::new();
    for part in brief_text.split_inclusive('\n') {
        updated.push_str(part);
        if part
            .strip_prefix("GOAL")
            .is_some_and(|s| s.is_empty() || s.starts_with(char::is_whitespace))
            && !additions.is_empty()
        {
            if !part.ends_with('\n') {
                updated.push('\n');
            }
            updated.push_str(&additions);
            additions.clear();
        }
    }
    let record = FixRecord {
        unit: row.id.clone(),
        parent: old.to_string(),
        parent_tier,
        parent_effort,
        tier: route.tier,
        effort: route.effort,
        rule,
        reason: route.reason,
    };
    Ok(FixPlan::Write {
        rows,
        record,
        brief_text,
        updated,
    })
}

fn two_failed_sol_rounds(
    store: &Path,
    chain: &[String],
    old: &str,
    current: Option<&crate::codex::routing::RoutingSnapshot>,
) -> Res<bool> {
    use crate::codex::{routing, rpc::role_matches};
    use crate::orch::{attempts, receipts};

    let Some(previous_unit) = fixed_unit(store, old)? else {
        return Ok(false);
    };
    if previous_unit == old || !chain.contains(&previous_unit) {
        return Ok(false);
    }
    let (Some(current), Some(previous)) = (current, routing::read_snapshot(store, &previous_unit)?)
    else {
        return Ok(false);
    };
    let sol = |unit: &str, snapshot: &routing::RoutingSnapshot| {
        snapshot.unit == unit
            && !snapshot.attempt_id.is_empty()
            && snapshot.tier == Some(routing::Tier::Sol)
            && role_matches("sol", &snapshot.model)
    };
    if !sol(old, current) || !sol(&previous_unit, &previous) {
        return Ok(false);
    }
    let attempts = attempts::read_latest(store)?;
    let routes = receipts::read_routing(store)?;
    Ok([current, &previous].iter().all(|snapshot| {
        let mut matched = routes
            .iter()
            .filter(|row| row.unit == snapshot.unit && row.attempt == snapshot.attempt_id);
        matched.next().is_some_and(|row| {
            row.tier.as_deref() == Some("sol")
                && row.model_assigned == snapshot.model
                && row.model_used.as_deref().is_some_and(|model| role_matches("sol", model))
        }) && matched.next().is_none()
            && attempts::round_failed(&attempts, &snapshot.unit, &snapshot.attempt_id)
    }))
}

/// The add response computes readiness: reject existing invalid data before changing either
/// the units or evidence files. It reads the evidence of every unit, so it runs without the lock.
pub(super) fn fix_readiness_scan(store: &Path, unit: &str) -> Res<()> {
    crate::orch::evidence(store, unit)?;
    crate::orch::ready_units(store)?;
    crate::orch::waiting_units(store)?;
    Ok(())
}
pub(crate) fn push(
    store: &Path,
    agent: &str,
    unit: &str,
    status: &str,
    report: Option<&str>,
) -> Res<(serde_json::Value, String)> {
    let ts = base::now_iso();
    let a = required(agent, "agent")?;
    let u = required(unit, "unit")?;
    let s = required(status, "status")?;
    let r = report
        .map(|x| required(x, "report"))
        .transpose()?
        .unwrap_or_default();
    let filename = format!(
        "{}-{}-{}.tsv",
        ts.replace([':', '.'], "-"),
        std::process::id(),
        base::unique()
    );
    write(
        store,
        &format!("inbox/{filename}"),
        &format!(
            "{}\t{}\t{}\t{}\t{}\n",
            clean(&ts),
            clean(&a),
            clean(&u),
            clean(&s),
            clean(&r)
        ),
    )?;
    Ok((
        serde_json::json!({"ts":ts,"agent":a,"unit":u,"status":s,"report":r}),
        filename,
    ))
}
pub fn append_inbox(
    store: &Path,
    agent: &str,
    unit: &str,
    status: &str,
    report: Option<&str>,
) -> Res<()> {
    with_lock(store, false, || {
        push(store, agent, unit, status, report)?;
        Ok(())
    })
}
