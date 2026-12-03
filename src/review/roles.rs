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
    usage::price,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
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
    let scope_home = match home {
        Some(home) => home,
        None => codex.slot_home()?,
    };
    let review = Review::prepare(scope_home, store, unit, repo, None)?;
    let judge = review.codex(codex);
    let value = review.run_astra(&judge, home)?;
    review.finish(&judge)?;
    Ok(value)
}

pub(crate) fn supervised_review(
    codex: &AppServer,
    home: &Path,
    store: &Path,
    unit: &str,
    repo: &Path,
    expected: (&str, &str),
) -> Res<Option<Value>> {
    let policy = policy::load(store)?;
    let review = Review::prepare(home, store, unit, repo, Some(expected))?;
    let judge = review.codex(codex);
    let required = [
        (matches!(policy.reviewer, ReviewerMode::AstraMax | ReviewerMode::Both), "engine-astra:"),
        (matches!(policy.reviewer, ReviewerMode::Claude | ReviewerMode::Both), "chronos:reviewer"),
        (policy.pm_qa, "chronos:pm-qa"),
    ];
    let mut verdicts = Vec::new();
    for (required, reviewer) in required {
        if !required || review.recorded(&review.current_rows()?, reviewer) {
            continue;
        }
        let verdict = if reviewer == "engine-astra:" {
            review.run_astra(&judge, Some(home))?
        } else {
            review.run_claude(reviewer)?
        };
        verdicts.extend(verdict);
    }
    review.finish(&judge)?;
    Ok(match verdicts.len() {
        0 | 1 => verdicts.pop(),
        _ => Some(json!(verdicts)),
    })
}

struct Review<'a> {
    store: &'a Path,
    unit: &'a str,
    repo: &'a Path,
    attempt: Option<String>,
    tree: String,
    pack: String,
    scope: base::proc::ReadScope,
    supervised: bool,
}

impl<'a> Review<'a> {
    fn prepare(
        home: &Path,
        store: &'a Path,
        unit: &'a str,
        repo: &'a Path,
        expected: Option<(&str, &str)>,
    ) -> Res<Self> {
        base::require_slug("unit", unit)?;
        let attempt = orch::current_attempt(store, unit)?;
        require_selfcheck(store, unit)?;
        let tree = orch::hooks::require_review_ready(store, unit, repo)?;
        if expected.is_some_and(|(a, t)| Some(a) != attempt.as_deref() || t != tree) {
            return Err(stale_review(unit));
        }
        let mut pack = orch::hooks::current_review_pack(store, unit, &tree)?;
        let manifest = orch::report::manifest_path(store, unit);
        if !manifest.try_exists().map_err(|err| Failure::new("no_review_pack", err.to_string()))? {
            orch::hooks::reviewer_start(store, &orch::hooks::UnitId::new(unit), repo)?;
            pack = orch::hooks::current_review_pack(store, unit, &tree)?;
        }
        let mut scope = base::proc::ReadScope::new(home, repo);
        scope.tree = orch::report::manifest_files(store, unit, repo, &tree, &pack)?;
        Ok(Self { store, unit, repo, attempt, tree, pack, scope, supervised: expected.is_some() })
    }

    fn current_rows(&self) -> Res<Vec<orch::Evidence>> {
        let rows = orch::evidence(self.store, self.unit)?;
        let verify = rows.iter().rfind(|r| matches!(r.kind.as_str(), "run" | "verify"));
        if orch::current_attempt(self.store, self.unit)? != self.attempt
            || !verify.is_some_and(|r| r.kind == "verify" && r.exit_code == 0 && r.commit == self.tree)
            || orch::snapshot(self.repo, &orch::unit_brief(self.store, self.unit)?.scope) != self.tree
        {
            return Err(stale_review(self.unit));
        }
        Ok(rows)
    }

    fn recorded(&self, rows: &[orch::Evidence], reviewer: &str) -> bool {
        rows.iter().rev().take_while(|row| row.kind != "run").any(|row| {
            let command = row.command.split_once(orch::CARRIED_MARK)
                .map_or(row.command.as_str(), |(name, _)| name);
            row.kind == "review" && row.commit == self.tree
                && (command == reviewer || reviewer == "engine-astra:" && command.starts_with(reviewer))
        })
    }

    fn codex(&self, codex: &AppServer) -> AppServer {
        let scope = self.scope.clone();
        codex.confined(Box::new(move |argv, args| {
            crate::council::sandbox_guard::launch_codex_required(argv, args, &scope)
        }))
    }

    fn run_astra(&self, judge: &AppServer, home: Option<&Path>) -> Res<Option<Value>> {
        let stage = policy::effective_models(home, self.store)?.models.reviewer;
        budgets::check(self.store, Role::Reviewer, "review")?;
        let model = judge.resolve_default_model(&stage.tier)?;
        let report = judge.run(&RunRequest {
            model: model.clone(),
            effort: Some(stage.effort),
            sandbox: "read-only".into(),
            developer_instructions: None,
            lean: true,
            web_search: false,
            output_schema: Some(review_schema()),
            brief: format!(
                "AXIOM-ENGINE reviewer review\n{}\n\n{}",
                engine::asset("roles/astra-reviewer.md").unwrap_or(""),
                self.pack,
            ),
            cwd: self.repo.to_string_lossy().into_owned(),
            timeout_s: 900,
            keep_plugins: vec![],
        })?;
        record_usage(self.store, &model, &report)?;
        if report["status"] != "completed" {
            return Err(Failure::new(
                report["error"]["kind"].as_str().unwrap_or("codex_call"),
                report["error"]["message"].as_str().unwrap_or("Codex call failed"),
            ));
        }
        self.publish(&format!("engine-astra:{model}"), &model,
            report["structured_output"].clone(), report["thread_id"].as_str())
    }

    fn run_claude(&self, reviewer: &str) -> Res<Option<Value>> {
        let agent = if reviewer == "chronos:pm-qa" { "agents/pm-qa.md" } else { "agents/reviewer.md" };
        let instruction = "Return the verdict as a JSON object with verdict and findings in your response. The host writes the verdict file.";
        let call = EngineCall {
            role: Role::Reviewer,
            case: "review",
            pack: format!("{}\n\n{instruction}\n\n{}", engine::asset(agent).unwrap_or(""), self.pack),
            cwd: self.repo,
            timeout_s: Duration::MAX.as_secs(),
            schema: review_schema(),
        };
        let model = "sonnet";
        let value = crate::council::sandbox_guard::with_required_claude_review(&self.scope, || {
            engine::calls::claude_quick(self.store, &call, model)
        })?;
        self.publish(reviewer, model, value, None)
    }

    fn publish(
        &self,
        reviewer: &str,
        model: &str,
        mut value: Value,
        thread: Option<&str>,
    ) -> Res<Option<Value>> {
        let object = value.as_object_mut()
            .ok_or_else(|| Failure::new("invalid_argument", "review verdict must be an object"))?;
        let bindings = [("tree", json!(self.tree)), ("attempt", json!(self.attempt))];
        for (field, expected) in bindings {
            if object.get(field).is_some_and(|binding| binding != &expected) {
                return Err(stale_review(self.unit));
            }
            object.insert(field.into(), expected);
        }
        object.insert("unit".into(), json!(self.unit));
        object.remove("thread_id");
        if let Some(thread) = thread {
            object.insert("thread_id".into(), json!(thread));
        }
        if reviewer.starts_with("engine-astra:") {
            if let Some(text) = object.get("verdict").and_then(Value::as_str) {
                let decision = text.split('.').next().unwrap_or_default().trim();
                if decision.eq_ignore_ascii_case("pass for the scoped review") {
                    object.insert("summary".into(), json!(text));
                    object.insert("verdict".into(), json!("pass"));
                }
            }
        }
        let recorded = self.record_review(reviewer, model, &value)?;
        Ok(recorded.then_some(value))
    }

    fn finish(&self, judge: &AppServer) -> Res<()> {
        crate::council::sandbox_guard::with_required_claude_review(&self.scope, || {
            finding_verification::verify_review(judge, self.store, self.unit, self.repo)
        })?;
        orch::evidence::update_unit_state(self.store, self.unit)?;
        Ok(())
    }

    fn record_review(&self, reviewer: &str, model: &str, value: &Value) -> Res<bool> {
        let Self { store, unit, repo, tree, .. } = self;
        let attempt = self.attempt.as_deref();
        let text = serde_json::to_string_pretty(value)
            .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
        let verdict = orch::parse_verdict(&text)?;
        orch::with_lock(store, false, || {
            let rows = self.current_rows()?;
            let key = if reviewer.starts_with("engine-astra:") { "engine-astra:" } else { reviewer };
            if self.supervised && self.recorded(&rows, key) {
                return Ok(false);
            }
            let brief = orch::unit_brief(store, unit)?;
            require_selfcheck(store, unit)?;
            orch::read_units(store)?.into_iter().find(|u| u.id == *unit)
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
                .find(|r| r.unit == *unit && attempt.is_none_or(|id| r.attempt == id));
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
            Ok(true)
        })
    }
}

fn require_selfcheck(store: &Path, unit: &str) -> Res<()> {
    match orch::selfcheck_state(store, unit)? {
        orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed => Ok(()),
        _ => Err(orch::selfcheck_required(unit)),
    }
}

fn stale_review(unit: &str) -> Failure {
    Failure::new("stale_review", format!("the reviewed attempt or tree changed for {unit}"))
}

pub(crate) fn review_schema() -> Value {
    json!({
        "type":"object",
        "required":["verdict","findings"],
        "properties":{
            "verdict":{"type":"string"},
            "findings":{"type":"array","items":{"type":"object","properties":{
                "severity":{"type":"string"},
                "location":{"type":"string"},
                "check":{"type":"string"},
                "evidence":{"type":"string"},
                "fix":{"type":"string"},
                "needs":{"type":["string","null"]},
                "command":{"type":["array","null"],"items":{"type":"string"},
                    "description":"Executable and arguments that reproduce a blocker or major finding on this tree."},
                "output":{"type":["string","null"],"description":"Observed failure from the reproducer."},
                "expected":{"type":["string","null"],"description":"Expected output when the finding is fixed."}
            }}}
        }
    })
}

fn record_usage(store: &Path, model: &str, report: &Value) -> Res<()> {
    let usage = &report["usage"];
    let input = usage["inputTokens"].as_u64();
    let cached = usage["cachedInputTokens"].as_u64();
    let output = usage["outputTokens"].as_u64();
    let uncached = input.zip(cached).and_then(|(input, cached)| input.checked_sub(cached));
    let usd = price::codex_report_usd(model, report);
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
        record_usage(store.path(), "unpriced", &json!({"usage":{"inputTokens":19}})).unwrap();
        let rows = base::events::read_events(store.path(), 0).unwrap();
        assert_eq!(rows.len(), 1);
        let data = &rows[0].data;
        assert_eq!(data["input_tokens"], 19);
        assert!(data["output_tokens"].is_null(), "missing output usage must remain unknown");
        assert!(data["usd"].is_null(), "incomplete usage cannot acquire a price");
        assert!(data["unpriced_tokens"].is_null(), "unpriced total needs both token counts");
    }
}
