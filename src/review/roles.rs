use crate::{
    base::{self, Failure, Res},
    codex::{AppServer, RunRequest},
    engine::{
        self,
        budgets::{self, Role},
        calls::EngineCall,
        finding_verification,
        policy::{self, ReviewerMode},
    },
    orch,
    usage::price::{self, CodexUsage},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub struct ReviewItem {
    pub unit: String,
    pub reviewer: String,
    pub pack: PathBuf,
    pub verdict_file: PathBuf,
}

pub fn review_items(store: &Path, unit: &str) -> Res<Vec<ReviewItem>> {
    base::require_slug("unit", unit)?;
    let policy = policy::load(store)?;
    let rows = orch::evidence(store, unit)?;
    let rows = rows
        .iter()
        .rposition(|r| r.kind == "run")
        .map_or(&[][..], |i| &rows[i..]);
    let tree = rows
        .iter()
        .rev()
        .find(|r| r.kind == "verify")
        .map(|r| r.commit.as_str())
        .unwrap_or("");
    let mut names = Vec::new();
    if matches!(policy.reviewer, ReviewerMode::Claude | ReviewerMode::Both) {
        names.push("chronos:reviewer");
    }
    if policy.pm_qa {
        names.push("chronos:pm-qa");
    }
    Ok(names
        .into_iter()
        .filter(|name| {
            let matching: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.kind == "review"
                        && r.command
                            .split_once(orch::CARRIED_MARK)
                            .map_or(r.command.as_str(), |(s, _)| s)
                            == *name
                        && r.commit == tree
                })
                .collect();
            matching.is_empty()
                || matching
                    .iter()
                    .any(|(i, _)| !orch::evidence::review_passes(rows, *i))
        })
        .map(|name| ReviewItem {
            unit: unit.into(),
            reviewer: name.into(),
            pack: orch::pack_path(store, unit),
            verdict_file: orch::review_verdict_path(store, unit, name),
        })
        .collect())
}

pub fn engine_review(
    codex: &AppServer,
    store: &Path,
    unit: &str,
    repo: &Path,
) -> Res<Option<Value>> {
    engine_review_with_home(codex, None, store, unit, repo)
}

pub fn engine_review_with_home(
    codex: &AppServer,
    home: Option<&Path>,
    store: &Path,
    unit: &str,
    repo: &Path,
) -> Res<Option<Value>> {
    if !matches!(
        policy::load(store)?.reviewer,
        ReviewerMode::AstraMax | ReviewerMode::Both
    ) {
        return Ok(None);
    }
    let attempt = orch::current_attempt(store, unit)?;
    if !matches!(
        orch::selfcheck_state(store, unit)?,
        orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed
    ) {
        return Err(orch::selfcheck_required(unit));
    }
    base::require_slug("unit", unit)?;
    let tree = orch::hooks::require_review_ready(store, unit, repo)?;
    let mut pack = orch::hooks::current_review_pack(store, unit, &tree)?;
    let manifest = orch::report::manifest_path(store, unit);
    if !manifest.try_exists().map_err(|err| Failure::new("no_review_pack", err.to_string()))? {
        orch::hooks::reviewer_start(store, &orch::hooks::UnitId::new(unit), repo)?;
        pack = orch::hooks::current_review_pack(store, unit, &tree)?;
    }
    let stage = policy::effective_models(home, store)?.models.reviewer;
    let call = EngineCall {
        role: Role::Reviewer,
        case: "review",
        cwd: repo,
        timeout_s: 900,
        pack: format!(
            "{}\n\n{}",
            engine::asset("roles/astra-reviewer.md").unwrap_or(""),
            pack
        ),
        schema: json!({"type":"object","properties":{"verdict":{"type":"string"},"findings":{"type":"array","items":{"type":"object","properties":{"severity":{"type":"string"},"location":{"type":"string"},"check":{"type":"string"},"evidence":{"type":"string"},"fix":{"type":"string"},"needs":{"type":["string","null"]}}}}},"required":["verdict","findings"]}),
    };
    budgets::check(store, call.role, call.case)?;
    let mut scope = base::proc::ReadScope::new(match home {
        Some(home) => home,
        None => codex.slot_home()?,
    }, repo);
    scope.tree = orch::report::manifest_files(store, unit, repo, &tree, &pack)?;
    let judge = codex.confined(Box::new(move |argv, args| {
        crate::council::sandbox_guard::launch_codex_required(argv, args, &scope)
    }));
    let model = judge.resolve_model(&stage.tier)?;
    let report = judge.run(&RunRequest {
        model: model.clone(),
        effort: Some(stage.effort),
        sandbox: "read-only".into(),
        developer_instructions: None,
        lean: true,
        web_search: false,
        output_schema: Some(call.schema.clone()),
        brief: format!("AXIOM-ENGINE reviewer review\n{}", call.pack),
        cwd: call.cwd.to_string_lossy().into_owned(),
        timeout_s: call.timeout_s,
        keep_plugins: vec![],
    })?;
    record_usage(store, &model, &report["usage"])?;
    if report["status"] != "completed" {
        return Err(Failure::new(
            report["error"]["kind"].as_str().unwrap_or("codex_call"),
            report["error"]["message"].as_str().unwrap_or("Codex call failed"),
        ));
    }
    let mut value = report["structured_output"].clone();
    let object = value
        .as_object_mut()
        .ok_or_else(|| Failure::new("invalid_argument", "review verdict must be an object"))?;
    object.insert("unit".into(), json!(unit));
    object.insert("tree".into(), json!(tree));
    // Preserve supplied thread evidence without inventing an id when it is absent.
    object.remove("thread_id");
    if let Some(thread) = report["thread_id"].as_str() {
        object.insert("thread_id".into(), json!(thread));
    }
    let reviewer = format!("engine-astra:{model}");
    record_review(store, unit, repo, attempt.as_deref(), &tree, &reviewer, &model, &mut value)?;
    finding_verification::verify_review(&judge, store, unit, repo)?;
    orch::evidence::update_unit_state(store, unit)?;
    Ok(Some(value))
}

fn record_review(
    store: &Path,
    unit: &str,
    repo: &Path,
    attempt: Option<&str>,
    tree: &str,
    reviewer: &str,
    model: &str,
    value: &mut Value,
) -> Res<()> {
    value["attempt"] = json!(attempt);
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
    let verdict = orch::parse_verdict(&text)?;
    orch::with_lock(store, false, || {
        let brief = orch::unit_brief(store, unit)?;
        let rows = orch::evidence(store, unit)?;
        let verify = rows.iter().rfind(|r| matches!(r.kind.as_str(), "run" | "verify"));
        if orch::current_attempt(store, unit)?.as_deref() != attempt
            || !verify.is_some_and(|r| r.kind == "verify" && r.exit_code == 0 && r.commit == tree)
            || orch::snapshot(repo, &brief.scope) != tree
        {
            return Err(Failure::new("stale_review", format!("the reviewed attempt or tree changed for {unit}")));
        }
        if !matches!(
            orch::selfcheck_state(store, unit)?,
            orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed
        ) {
            return Err(orch::selfcheck_required(unit));
        }
        orch::read_units(store)?.into_iter().find(|u| u.id == unit)
            .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?
            .refuse_superseded()?;
        let is_astra = reviewer.starts_with("engine-astra:");
        if !is_astra && rows.iter().any(|r| {
            r.kind == "run" && base::family_of(&r.command) == base::family_of(reviewer)
        }) {
            return Err(Failure::new("same_family", format!("reviewer {reviewer} has the same family as worker for {unit}")));
        }
        let paths: Vec<_> = brief.scope.iter().filter_map(|s| {
            let path = Path::new(s);
            let relative = if path.is_absolute() { path.strip_prefix(repo).ok()? } else { path };
            if relative.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                return None;
            }
            Some(relative.to_string_lossy().replace('\\', "/"))
        }).collect();
        let routing = orch::receipts::read_routing(store)?.into_iter().rev()
            .find(|r| r.unit == unit && attempt.is_none_or(|id| r.attempt == id));
        let findings: Vec<_> = verdict.findings.iter().map(|f| json!({
            "number":f.number, "location":f.location, "severity": match f.severity {
                orch::Severity::Blocker => "blocker", orch::Severity::Major => "major",
                orch::Severity::Minor => "minor",
            }
        })).collect();
        let number = rows.iter().filter(|r| r.kind == "review").count().checked_add(1)
            .ok_or_else(|| Failure::new("overflow", "review count overflowed"))?;
        let pass = orch::passes(&verdict, &BTreeSet::new());
        let path = orch::review_verdict_path(store, unit, reviewer);
        base::atomic_write(&path, text.as_bytes()).map_err(|e| Failure::new("io", e.to_string()))?;
        orch::append_evidence_locked(store, unit, &orch::Evidence {
            kind: "review".into(), command: reviewer.into(), exit_code: i32::from(!pass),
            commit: tree.into(), ts: base::now_iso(),
        })?;
        let role = if is_astra { "astra-max" } else if reviewer == "chronos:pm-qa" { "pm-qa" } else { "reviewer" };
        orch::events::append_event(store, "review_recorded", None, Some(unit), json!({
            "review_id":orch::review_id(unit, number), "unit":unit, "role":role, "reviewer":reviewer,
            "model":model, "family":if is_astra { "openai" } else { "anthropic" },
            "tree":tree, "paths":paths, "findings":findings, "pass":pass,
            "worker_model":routing.as_ref().map(|r| r.model_used.as_ref().unwrap_or(&r.model_assigned)),
            "worker_tier":routing.as_ref().and_then(|r| r.tier.as_ref()),
            "worker_effort":routing.as_ref().and_then(|r| r.effort.as_ref()),
            "risk":routing.as_ref().and_then(|r| r.risk.as_ref()),
            "routing_rule":routing.as_ref().map(|r| &r.rule), "attempt":attempt,
        }))?;
        Ok(())
    })
}

fn record_usage(store: &Path, model: &str, usage: &Value) -> Res<()> {
    let input = usage["inputTokens"].as_u64();
    let cached = usage["cachedInputTokens"].as_u64();
    let output = usage["outputTokens"].as_u64();
    let uncached = input.zip(cached).and_then(|(input, cached)| input.checked_sub(cached));
    let usd = match (input, cached, output) {
        (Some(input), Some(cached_input), Some(output)) if uncached.is_some() => price::codex_usd(
            model, &CodexUsage { input, cached_input, output },
        ),
        _ => None,
    };
    let unpriced = if usd.is_some() {
        Some(0)
    } else {
        input.zip(output).and_then(|(input, output)| input.checked_add(output))
    };
    budgets::record_receipt(store, Role::Reviewer, &json!({
        "model": model,
        "input_tokens": input,
        "cached_input_tokens": cached,
        "uncached_input_tokens": uncached,
        "output_tokens": output,
        "usd": usd,
        "unpriced_tokens": unpriced,
    }), "review")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_reviewer_usage_stays_unknown() {
        let store = tempfile::tempdir().unwrap();
        record_usage(store.path(), "unpriced", &json!({"inputTokens":19})).unwrap();
        let rows = base::events::read_events(store.path(), 0).unwrap();
        assert_eq!(rows.len(), 1);
        let data = &rows[0].data;
        assert_eq!(data["input_tokens"], 19);
        assert!(data["output_tokens"].is_null(), "missing output usage must remain unknown");
        assert!(data["usd"].is_null(), "incomplete usage cannot acquire a price");
        assert!(data["unpriced_tokens"].is_null(), "unpriced total needs both token counts");
    }
}
