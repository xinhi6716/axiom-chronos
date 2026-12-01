use super::{io, Brief, Failure, Path, Res, Unit, Value};
use crate::base::{self, Family};
use serde::Deserialize;
use std::{collections::BTreeSet, fs, sync::OnceLock};

fn invalid(s: impl ToString) -> Failure {
    Failure::new("invalid_report_record", s.to_string())
}
fn read(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}
fn json(path: &Path) -> Res<Option<Value>> {
    read(path)?
        .map(|s| serde_json::from_str(&s).map_err(|e| invalid(format!("{}: {e}", path.display()))))
        .transpose()
}
fn rows(path: &Path) -> Res<Vec<Value>> {
    read(path)?
        .unwrap_or_default()
        .lines()
        .enumerate()
        .map(|(i, s)| {
            serde_json::from_str(s)
                .map_err(|e| invalid(format!("{}:{}: {e}", path.display(), i + 1)))
        })
        .collect()
}
fn field<'a>(v: &'a Value, k: &str) -> Res<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("missing {k}")))
}

pub(super) fn stage_note(store: &Path) -> Res<Option<String>> {
    #[derive(Deserialize)]
    struct Position {
        member: String,
    }
    #[derive(Deserialize)]
    struct Round {
        positions: Vec<Position>,
    }
    #[derive(Deserialize)]
    struct Claim {
        status: String,
    }
    #[derive(Deserialize)]
    struct Council {
        rounds: Vec<Round>,
        claims: Vec<Claim>,
        degraded: bool,
    }
    let Some(s) = read(&store.join("astra/council.json"))? else {
        return Ok(None);
    };
    let c: Council = serde_json::from_str(&s).map_err(invalid)?;
    let sitting = c
        .rounds
        .iter()
        .flat_map(|r| &r.positions)
        .map(|p| p.member.as_str())
        .filter(|p| matches!(*p, "astra" | "fable" | "argon"))
        .collect::<BTreeSet<_>>()
        .len();
    if sitting < 2 {
        return Ok(Some("ordinary wish: no council".into()));
    }
    let agree = c.claims.iter().filter(|c| c.status == "consensus").count();
    let mut s = format!(
        "{agree} of {} claims agreed, {} disputed",
        c.claims.len(),
        c.claims.len() - agree
    );
    if c.degraded {
        s.push_str(&format!("; {sitting} of 3 members"));
    }
    Ok(Some(s))
}

pub(super) fn attention(store: &Path) -> Res<String> {
    let mut s = String::from("## Attention\n");
    let Some(a) = json(&store.join("attention.json"))? else {
        s.push_str("inconclusive: no trail audit recorded\n");
        return Ok(s);
    };
    let model = field(&a, "reviewed_by")?;
    let reviewer = base::family_of(model);
    let core = a["core_model"]
        .as_str()
        .map(base::family_of)
        .unwrap_or(Family::Unknown);
    if reviewer != Family::Unknown && core == reviewer {
        return Err(Failure::new(
            "invalid_close_audit",
            "An independent close audit must be reviewed by a different model family",
        ));
    }
    if reviewer == Family::Unknown || core == Family::Unknown {
        s.push_str("inconclusive: cross-family review not established\n");
    } else {
        s.push_str(&format!("reviewed by {model}\n"));
    }
    for f in a["flags"]
        .as_array()
        .ok_or_else(|| invalid("audit flags"))?
    {
        let pointer = f
            .get("row")
            .or_else(|| f.get("event"))
            .filter(|v| v.is_number() || v.as_str().is_some_and(|s| !s.is_empty()))
            .ok_or_else(|| invalid("audit flag has no row or event"))?;
        s.push_str(&format!("- {pointer}: {}\n", field(f, "why")?));
    }
    Ok(s)
}

pub(super) fn receipts(
    store: &Path,
    units: &[&Unit],
    module: Option<&str>,
    s: &mut String,
) -> Res<()> {
    s.push_str("\n## Proof receipts\n");
    let mut seen = BTreeSet::new();
    for r in rows(&store.join("evidence/proof.jsonl"))? {
        let unit = field(&r, "unit")?;
        if module.is_some() && !units.iter().any(|u| u.id == unit) {
            continue;
        }
        seen.insert(unit.to_owned());
        s.push_str(&format!(
            "{unit} / {} / {}\n",
            field(&r, "attempt_id")?,
            field(&r, "tree")?
        ));
        for (key, label) in [
            ("e01_revision", "E01 REVISION"),
            ("e02_repro", "E02 REPRO"),
            ("e03_run", "E03 RUN"),
            ("e04_proof", "E04 PROOF"),
            ("e05_limits", "E05 LIMITS"),
        ] {
            match r.get(key) {
                Some(value) if !value.is_null() => s.push_str(&format!("  {label}: {value}\n")),
                _ => s.push_str(&format!("  {label}: inconclusive (missing)\n")),
            }
        }
        for n in r["e05_limits"]["not_run"].as_array().into_iter().flatten() {
            s.push_str(&format!(
                "  NOT_RUN {}: {} (missing: {})\n",
                field(n, "check")?,
                field(n, "reason")?,
                field(n, "missing_tool")?
            ));
        }
    }
    for u in units.iter().filter(|u| !seen.contains(&u.id)) {
        s.push_str(&format!("{}: inconclusive (no proof receipt)\n", u.id));
    }
    for r in rows(&store.join("evidence/mutations.jsonl"))? {
        if units.iter().any(|u| r["unit"] == u.id) {
            let label = if r["status"] == "NOT_RUN" {
                "E05 LIMITS"
            } else {
                "mutation"
            };
            s.push_str(&format!("{label}: {r}\n"));
        }
    }
    if module.is_none() {
        for env in rows(&store.join("evidence/environment.jsonl"))? {
            if env["runtime"]["ort_runtime"] == "missing" {
                s.push_str(&format!(
                    "E05 LIMITS: {}: {}\n",
                    env["command"], env["runtime"]
                ));
            }
        }
        if let Some(status) = json(&store.join("status.json"))? {
            if !status["ci_watch"].is_null() {
                s.push_str(&format!("CI observation: {}\n", status["ci_watch"]));
            }
            for (key, label) in [
                ("waiting_on_owner", "waiting on owner"),
                ("inconclusive_checks", "inconclusive"),
            ] {
                for r in status[key].as_array().into_iter().flatten() {
                    s.push_str(&format!("{label}: {r}\n"));
                }
            }
        }
    }
    for u in units {
        let Some(verdict) = json(&store.join("reports").join(format!("{}.verdict.json", u.id)))?
        else {
            continue;
        };
        if let Some(sf) = verdict.get("safety_fact") {
            let level = sf["level"].as_u64().unwrap_or(0);
            let proof_cmd = sf["proof_command"].as_str().unwrap_or("").trim();
            let proven = level >= 4
                && !proof_cmd.is_empty()
                && sf["proof_passed"].as_bool() == Some(true);
            let claim = sf["claim"].as_str().unwrap_or("unspecified");
            if proven {
                s.push_str(&format!(
                    "{} safety_fact (level {level}): {claim}\n",
                    u.id
                ));
            } else {
                s.push_str(&format!(
                    "{} safety_fact: unproven (level {level}): {claim}\n",
                    u.id
                ));
            }
        }
        if let Some(br) = verdict.get("blast_radius") {
            if let Some(test) = br["catching_test"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                s.push_str(&format!(
                    "{} suggested regression catching_test: {test}\n",
                    u.id
                ));
            }
            for item in br["cleared"].as_array().into_iter().flatten() {
                if let (Some(what), Some(why)) = (item["what"].as_str(), item["why"].as_str()) {
                    s.push_str(&format!("{} cleared: {what} ({why})\n", u.id));
                }
            }
            for risk in br["risks"].as_array().into_iter().flatten() {
                if let (Some(fl), Some(how)) =
                    (risk["file_line"].as_str(), risk["breaks_how"].as_str())
                {
                    s.push_str(&format!("{} risk: {fl} ({how})\n", u.id));
                }
            }
        }
    }
    for r in rows(&store.join("merge-queue.jsonl"))? {
        if r["state"] == "merged" && module.is_none_or(|m| r["module"] == m) {
            s.push_str(&format!(
                "rollback point for {}: {}\n",
                field(&r, "module")?,
                field(&r, "pre_ref")?
            ));
        }
    }
    Ok(())
}

pub(super) fn restated_goal(store: &Path) -> Res<Option<String>> {
    if let Some(plan) = json(&store.join("astra/plan.json"))? {
        if let Some(goal) = plan["restated_goal"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(goal.to_owned()));
        }
    }
    let (home, _) = crate::orch::store::storage_context(store)?;
    let dir = home.join("goals");
    if dir.try_exists().map_err(io)? {
        for entry in fs::read_dir(dir).map_err(io)? {
            let path = entry.map_err(io)?.path();
            if !path.extension().is_some_and(|e| e == "json") {
                continue;
            }
            let Some(goal) = json(&path)? else { continue };
            let Ok(g) = serde_json::from_value::<base::goal::Goal>(goal) else {
                continue;
            };
            if crate::orch::store_for_goal(&home, &g).is_ok_and(|p| p == store)
                && !g.wish.trim().is_empty()
            {
                return Ok(Some(g.wish.trim().to_owned()));
            }
        }
    }
    Ok(None)
}

pub type PlaybookReplyFields = fn(&str) -> Option<(String, Vec<&'static str>)>;
pub static PLAYBOOK_REPLY_FIELDS: OnceLock<PlaybookReplyFields> = OnceLock::new();

pub type ProseCheck = fn(&str, &str) -> Vec<String>;
pub static PROSE_CHECK: OnceLock<ProseCheck> = OnceLock::new();

pub(super) fn reply(store: &Path, s: &mut String) -> Res<()> {
    s.push_str("\n## Reply\n");
    let (home, _) = crate::orch::store::storage_context(store)?;
    let dir = home.join("goals");
    if dir.try_exists().map_err(io)? {
        for entry in fs::read_dir(dir).map_err(io)? {
            let path = entry.map_err(io)?.path();
            if !path.extension().is_some_and(|e| e == "json") {
                continue;
            }
            let Some(goal) = json(&path)? else { continue };
            let Ok(g) = serde_json::from_value::<base::goal::Goal>(goal.clone()) else {
                continue;
            };
            if !crate::orch::store_for_goal(&home, &g).is_ok_and(|p| p == store) {
                continue;
            }
            s.push_str(&format!("Goal: {}\n", g.wish));
            if let Some(raw_pb) = goal["playbook"].as_str().filter(|p| !p.trim().is_empty()) {
                let Some(provider) = PLAYBOOK_REPLY_FIELDS.get() else {
                    s.push_str(&format!("Playbook: {raw_pb}\n"));
                    s.push_str("inconclusive: no playbook reply provider installed\n");
                    return Ok(());
                };
                if let Some((pb_id, fields)) = provider(raw_pb) {
                    s.push_str(&format!("Playbook: {pb_id}\n"));
                    if fields.is_empty() {
                        s.push_str("inconclusive: no reply contract published\n");
                    }
                    let digest = s.clone();
                    for k in fields {
                        let value = goal["reply"][k].as_str().filter(|text| {
                            !text.trim().is_empty()
                                && PROSE_CHECK
                                    .get()
                                    .is_some_and(|check| check(text, &digest).is_empty())
                        });
                        s.push_str(&format!(
                            "- {k}: {}\n",
                            value.unwrap_or("inconclusive: no grounded reply record")
                        ));
                    }
                } else {
                    s.push_str("inconclusive: unknown playbook recorded\n");
                }
            } else {
                s.push_str("inconclusive: playbook not recorded\n");
            }
            return Ok(());
        }
    }
    s.push_str("inconclusive: no goal record\n");
    Ok(())
}

/// The step journal the goal tool writes as each playbook step lands (AM-2026-12-01-250), in
/// catalog order: done with the coordinator's self-reported pointer, or skipped with its reason.
pub(super) fn playbook_steps(store: &Path, s: &mut String) -> Res<()> {
    s.push_str("\n## Playbook steps\n");
    let path = store.join("step-journal.json");
    let rows = match read(&path)?.map(|text| serde_json::from_str::<Vec<Value>>(&text)) {
        None => vec![],
        Some(Ok(rows)) => rows,
        Some(Err(e)) => {
            s.push_str(&format!("unreadable: {} ({e})\n", path.display()));
            return Ok(());
        }
    };
    if rows.is_empty() {
        s.push_str("none recorded\n");
    }
    let text = |row: &Value, key: &str| {
        row[key].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
    };
    for (i, row) in rows.iter().enumerate() {
        if i == 0 || text(row, "playbook") != text(&rows[i - 1], "playbook") {
            s.push_str(&format!("Playbook: {}\n", text(row, "playbook")));
        }
        let state = text(row, "state");
        let outcome = if state == "done" { format!("done: {}", text(row, "evidence")) } else { state };
        s.push_str(&format!("- {}: {outcome} ({})\n", text(row, "step"), text(row, "ts")));
    }
    Ok(())
}

pub type ReviewMaterial = fn(&Path, &str, &Brief) -> Res<String>;
pub static REVIEW_MATERIAL: OnceLock<ReviewMaterial> = OnceLock::new();

pub(super) fn review_material(
    store: &Path,
    repo: &Path,
    unit: &Unit,
    brief: &Brief,
    base: Option<&str>,
    tree: &str,
    s: &mut String,
) -> Res<()> {
    if let Some(material) = REVIEW_MATERIAL.get() {
        s.push_str(&material(store, &unit.id, brief)?);
    } else {
        s.push_str("\nReview skills: NOT_RUN (no review material provider)\n");
    }
    s.push_str("\n## Blast radius\n");
    let mut listed = false;
    if let Some(before) = base {
        let deps = crate::orch::validation::blast::out_of_scope_dependents(
            repo,
            before,
            tree,
            &brief.scope,
        )?;
        for (path, syms) in deps {
            s.push_str(&format!("- {path}: references {}\n", syms.join(", ")));
            listed = true;
        }
    }
    if let Some(oracle) = crate::seams::conflict_oracle() {
        for other in crate::orch::read_units(store)?
            .iter()
            .filter(|o| o.id != unit.id && o.superseded_by().is_none())
        {
            let scope = crate::orch::unit_brief(store, &other.id)?.scope;
            match oracle.check(repo, &brief.scope, &scope) {
                crate::seams::ConflictVerdict::Overlap { paths } => {
                    s.push_str(&format!("{}: {}\n", other.id, paths.join(", ")));
                }
                crate::seams::ConflictVerdict::Unknown { reason } => {
                    s.push_str(&format!("{}: inconclusive ({reason})\n", other.id));
                }
                crate::seams::ConflictVerdict::Disjoint => {}
            }
        }
    } else if !listed {
        s.push_str("NOT_RUN: no graph conflict oracle installed\n");
    }
    Ok(())
}

pub(crate) fn arenas(store: &Path, units: &[&Unit], module: Option<&str>, out: &mut String) -> Res<()> {
    use crate::base::arena::{ArmStatus, ArenaKind, JudgeOutcome, MAP_SUBJECT};
    use std::fmt::Write;

    let subjects = module.is_none().then_some((MAP_SUBJECT, None)).into_iter()
        .chain(units.iter().map(|&unit| (unit.id.as_str(), Some(unit))));
    for (subject, unit) in subjects {
        let arena = crate::seams::arena_record::active(store, subject)?;
        if arena.as_ref().is_none_or(|arena| arena.kind != ArenaKind::Prototype)
            && unit.and_then(|unit| crate::orch::store::brief_for_row(unit).ok())
                .is_some_and(|brief| crate::orch::unit_kind(&brief) == Some("prototype"))
        {
            let _ = writeln!(out, "- parked: prototype {subject} has no closed current decision");
        }
        let Some(arena) = arena else { continue };
        let lifecycle = if arena.closed { "closed" } else { "open" };
        let revision = match (arena.is_current(), &arena.current_revision, &arena.input_revision) {
            (true, _, _) => "current",
            (_, None, _) | (_, _, None) => "input unknown",
            _ => "stale",
        };
        let _ = writeln!(out, "\nArena {} ({}, subject {}): {lifecycle}, {revision}",
            arena.id, arena.kind.as_str(), arena.subject);
        let judge = match &arena.judge {
            JudgeOutcome::Completed { model, base, .. } => format!("completed by {model}, base {base}"),
            JudgeOutcome::Skipped { failures } if !failures.is_empty() => {
                let reasons = failures.iter().map(|failure| format!("{}: {}", failure.model, failure.reason))
                    .collect::<Vec<_>>().join("; ");
                format!("skipped after provider failures: {reasons}")
            }
            JudgeOutcome::Skipped { .. } if !arena.arms.iter().any(|arm| arm.status == ArmStatus::Submitted) => {
                "skipped: no submitted candidates".into()
            }
            JudgeOutcome::Skipped { .. } => "skipped: no eligible cross-vendor judge".into(),
        };
        let _ = writeln!(out, "- Judge: {judge}");
        if let Some(base) = &arena.base {
            let _ = writeln!(out, "- Base: {base}");
        }
        for graft in &arena.grafts {
            let _ = writeln!(out, "- Graft from {}: {}", graft.source, graft.change);
        }
        for arm in &arena.arms {
            let verify = arm.verify.as_ref().map_or_else(|| "unknown".into(), |verify| {
                format!("{}: {}", if verify.passed { "PASS" } else { "FAIL" }, verify.result)
            });
            let _ = writeln!(out, "- Arm {} VERIFY: {verify}", arm.label);
        }
        if arena.kind == ArenaKind::Prototype {
            if let Some(decision) = arena.prototype.as_ref().filter(|_| arena.closed && arena.is_current()) {
                let digest = decision.artifact_hashes.get(&decision.artifact).ok_or_else(|| {
                    Failure::new("arena_inconsistent", "prototype decision does not have an artifact digest")
                })?;
                let _ = writeln!(out, "- Prototype decision: {} ({} sha256 {digest})",
                    decision.text, decision.artifact);
            } else {
                let _ = writeln!(out, "- parked: prototype {subject} has no closed current decision");
            }
        }
    }
    Ok(())
}
