use super::server::Bridge;
use crate::orch::summary;
use crate::orch::supervise::cycle as unit_cycle;
use crate::{
    base::{self, Failure, Res},
    codex::{self, RunRequest},
    engine::{budgets, policy},
    goal, graph, orch,
    usage::price,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

mod claim;
mod paths;
mod reply;
mod services;
pub(super) use paths::destination;
use paths::{brief_has_luna_tier, register};
use reply::{resumed_review_pack, unit_reply};
pub(crate) use services::install_unit_services;
use claim::UnitGuard;

fn invalid(message: &str) -> Failure {
    Failure::new("invalid_argument", message)
}
fn string<'a>(a: &'a Value, key: &str) -> Option<&'a str> {
    a.get(key).and_then(Value::as_str)
}
pub fn codex_run(b: &Bridge, a: &Value) -> Value {
    let cycle = a.get("cycle") == Some(&Value::Bool(true)) && string(a, "unit").is_some();
    let root = if string(a, "unit").is_some() {
        string(a, "project").and_then(|p| b.home().ok().and_then(|h| orch::store_for(h, p).ok()))
    } else {
        None
    };
    let before = root
        .as_ref()
        .filter(|_| cycle)
        .and_then(|r| summary::cycle_ready(r).ok())
        .unwrap_or_default();
    let mut metering = Value::Null;
    let outcome = match (&root, string(a, "unit")) {
        (Some(root), Some(unit)) => unit_cycle::observed(root, unit, None, || run(b, a, &mut metering)),
        _ => run(b, a, &mut metering),
    };
    let mut result = match outcome {
        Ok(v) => v,
        Err(e) => {
            let mut failure = json!({"status":"bridge_error","error":e.to_json()});
            if let (Some(fields), Some(result)) = (metering.as_object(), failure.as_object_mut()) {
                result.extend(fields.clone());
            }
            failure
        }

    };
    if cycle {
        let ready = root
            .as_ref()
            .and_then(|r| summary::cycle_ready(r).ok())
            .unwrap_or_default();
        result["ready"] = json!(ready
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect::<Vec<_>>());
        result["core"] = summary::cycle_core(&result);
        result["handoff"] = json!(summary::cycle_handoff(&result));
    }
    result
}

fn resumable_cut(kind: &str) -> bool {
    matches!(
        kind,
        "interrupted"
            | "timeout"
            | "token_cap"
            | "usage_limit"
            | "usageLimitExceeded"
            | "disk_space"
    )
}
pub(crate) fn crash_point(name: &str) {
    if cfg!(debug_assertions) && std::env::var("AXIOM_TEST_CRASH_AT").ok().as_deref() == Some(name)
    {
        std::process::abort();
    }
}

fn run(b: &Bridge, a: &Value, metering: &mut Value) -> Res<Value> {
    install_unit_services();
    orch::supervise::preflight(&[
        ("brief", string(a, "brief").unwrap_or_default()),
        (
            "developer_instructions",
            string(a, "developer_instructions").unwrap_or_default(),
        ),
    ])?;
    let role = string(a, "role");
    let cycle = a.get("cycle") == Some(&Value::Bool(true));
    if cycle && string(a, "unit").is_none() {
        return Err(invalid("cycle needs unit mode"));
    }
    if string(a, "unit").is_some()
        && (!matches!(role, Some("terra" | "sol"))
            || a.get("brief").is_some()
            || a.get("save_to").is_some()
            || string(a, "sandbox").is_some_and(|s| s != "workspace-write"))
    {
        return Err(invalid(
            "unit mode takes exactly project, unit, role (terra or sol) and cwd; brief and save_to belong to astra brief mode",
        ));
    }
    if string(a, "unit").is_some() && a.get("effort").is_some() {
        return Err(invalid(
            "a registered unit takes its effort from EFFORT in its brief, not from an effort argument",
        ));
    }
    if a.get("role").is_some() && !matches!(role, Some("terra" | "sol" | "astra")) {
        return Err(invalid("invalid role"));
    }
    let explicit = string(a, "model").filter(|s| !s.is_empty());
    if let Some(m) = explicit {
        codex::routing::check_floor(None, m)?;
    }
    if let (None, Some(r), Some(m)) = (string(a, "unit"), role, explicit) {
        if !codex::role_matches(r, m) {
            return Err(invalid("model does not match role"));
        }
    }
    if role.is_none() && explicit.is_none() {
        return Err(invalid("model or role is required"));
    }
    if let Some(r) = role {
        crate::laya::router::observe_routing(
            b.config.data_home.as_deref(),
            None,
            string(a, "unit"),
            r,
            string(a, "brief").unwrap_or(""),
        );
    } // laya-shadow
    let project = string(a, "project");
    let unit = string(a, "unit");
    let save = string(a, "save_to");
    let track = string(a, "track");
    let brief_file = string(a, "brief_file");
    if (track.is_some() || brief_file.is_some()) && unit.is_none() {
        return Err(invalid(
            "track and brief_file register a unit; they need unit mode",
        ));
    }
    if track.is_some() != brief_file.is_some() {
        return Err(invalid("track and brief_file go together"));
    }
    if unit.is_none() && string(a, "brief").is_none() {
        return Err(invalid("brief is required outside unit mode"));
    }
    if a.get("unit").is_some() && (project.is_none() || unit.is_none()) {
        return Err(invalid("unit requires project"));
    }
    if save.is_some() && (project.is_none() || role != Some("astra") || unit.is_some()) {
        return Err(invalid("save_to requires project and astra role"));
    }
    if unit.is_none() && string(a, "sandbox").unwrap_or("workspace-write") != "read-only" {
        return Err(Failure::new("unbound_write", "a writing codex_run needs project and unit; register the unit with orch and dispatch it by id"));
    }
    let store = project.map(|p| orch::store_for(b.home()?, p)).transpose()?;
    let budget_role = budgets::role_for_codex(role.unwrap_or(""));
    if let Some(root) = &store {
        if let Err(e) = budgets::check(root, budget_role, "codex_run") {
            if e.kind == "budget_exceeded" {
                return Ok(json!({"status":"refused","error":e.to_json()}));
            }
            return Err(e);
        }
    }
    let dest = match (save, &store) {
        (Some(s), Some(root)) => Some(destination(root, s)?),
        _ => None,
    };
    let cwd = string(a, "cwd").unwrap_or("");
    base::require_directory(cwd)?;
    let plugins = match a.get("keep_plugins") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(v)) => v
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("keep_plugins must contain strings"))
            })
            .collect::<Res<Vec<_>>>()?,
        _ => return Err(invalid("keep_plugins must be an array")),
    };
    let mut brief = string(a, "brief").unwrap_or("").to_owned();
    let mut effort = string(a, "effort").map(str::to_owned);
    let mut tier = None;
    let mut routing_snapshot = None;
    let mut attempt = 0;
    let mut attempt_id = String::new();
    let mut guard = UnitGuard(None);
    let mut registered = false;
    if let (Some(u), Some(root), Some(r)) = (unit, &store, role) {
        UnitGuard::retry_handback(root, u)?;
        orch::Unit::recover_pending_fix(root)?;
        if let (Some(t), Some(file)) = (track, brief_file) {
            registered = register(root, u, t, file)?;
        }
        let active = goal::find_active(b.home()?, project.unwrap())?;
        if active
            .as_ref()
            .is_some_and(|(_, g)| goal::creative_requested(g))
            && !root.join("modules.md").exists()
        {
            return Err(Failure::new(
                "architect_required",
                "creative goal requires modules.md",
            ));
        }
        let required = active.is_some();
        let (begin_result, refused_owner) =
            orch::lifecycle::begin_dispatch(root, u, r, Path::new(cwd), required, cycle);
        let begin = match begin_result {
            Ok(begin) => begin,
            Err(e) if e.kind == "already_running" || e.kind == "already_verified" => {
                let rows = orch::evidence(root, u)?;
                let state = orch::derive_unit_state(root, u, &rows, orch::needs_accept(root, u)?);
                let owner = refused_owner.expect("refused begin records its owner under the lock");
                let mut result = json!({"status":"refused", "error":e.to_json(), "unit":u, "state":state, "owner":owner});
                if cycle {
                    result["next"] = json!(if e.kind == "already_running" {
                        "wait"
                    } else {
                        "done"
                    });
                }
                return Ok(result);
            }
            Err(e)
                if e.kind == "invalid_argument"
                    && orch::read_units(root)
                        .ok()
                        .and_then(|units| units.into_iter().find(|unit| unit.id == u))
                        .is_some_and(|unit| brief_has_luna_tier(Path::new(&unit.brief))) =>
            {
                codex::routing::check_floor(Some(codex::routing::Tier::Luna), "")?;
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        match begin {
            None => {
                let rows = orch::evidence(root, u)?;
                let verify = rows.iter().rev().find(|r| r.kind == "verify");
                let saved: Value = std::fs::read(root.join("reports").join(format!("{u}.json")))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_else(|| json!({}));
                let verify_path = root.join("reports").join(format!("{u}.verify.txt"));
                let (pack, pack_failure) =
                    match resumed_review_pack(root, u, Path::new(cwd), verify, &verify_path) {
                        Ok(pack) => (pack, None),
                        Err(error) => (None, Some(error)),
                    };
                let scope: Value =
                    std::fs::read(root.join("reports").join(format!("{u}.scope.json")))
                        .ok()
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or_else(|| json!({}));
                let finished = orch::Finished {
                    state: "built".into(),
                    verify_exit: verify.map(|v| v.exit_code),
                    verify_tail: String::new(),
                    verify_output: verify_path.is_file().then_some(verify_path),
                    outside_scope: vec![],
                    ignored: scope["ignored"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|item| {
                            Some((
                                item["path"].as_str()?.to_owned(),
                                item["reason"].as_str()?.to_owned(),
                            ))
                        })
                        .collect(),
                    unattributed: scope["unattributed"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect(),
                    changed: std::fs::read(root.join("reports").join(format!("{u}.changed.json")))
                        .ok()
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or_else(|| {
                            let mut paths = orch::lifecycle::report_paths(&saved, Path::new(cwd));
                            paths.sort();
                            paths.dedup();
                            paths
                        }),
                    pack,
                    pack_error: pack_failure.map(Into::into),
                };
                let model = rows
                    .iter()
                    .rev()
                    .find(|r| r.kind == "run")
                    .map(|r| r.command.as_str())
                    .unwrap_or("");
                return unit_reply(
                    b,
                    project.unwrap(),
                    root,
                    u,
                    Path::new(cwd),
                    registered,
                    model,
                    rows.iter().filter(|r| r.kind == "run").count() as u32,
                    Value::Null,
                    &saved,
                    finished,
                    cycle,
                    false,
                );
            }
            Some(orch::Begin::Run {
                brief: value,
                attempt: n,
                attempt_id: id,
            }) => {
                attempt = n;
                attempt_id = id;
                guard.0 = Some((root.to_path_buf(), u.to_owned(), attempt_id.clone()));
                orch::Unit::recover_pending_fix(root)?;
                if orch::unit_brief(root, u)?.text != value.text {
                    return Err(Failure::new("brief_changed", "brief changed while claiming the unit"));
                }
                let server = b.codex()?;
                let snapshot = orch::brief_gate::for_attempt(
                    &server, root, u, &attempt_id, r, &value, explicit,
                    || policy::effective_models(b.home().ok(), root).map(|settings| settings.version),
                )?;
                orch::lifecycle::checkpoint_routing(root, u, &snapshot)?;
                effort = snapshot.effort.map(|e| format!("{e:?}").to_lowercase());
                tier = value.tier;
                brief = value.text;
                if let Some(packet) = crate::engine::arena::active(root, u)?.and_then(|arena| arena.packet()) {
                    brief = format!("{packet}\n{brief}");
                }
                routing_snapshot = Some(snapshot);
                brief = graph::constraints::prepend(
                    &brief,
                    &graph::constraints::load(
                        Path::new(cwd),
                        Some(root),
                        graph::constraints::DEFAULT_BUDGET,
                    )?,
                );
            }
            Some(_) => unreachable!("begin never reuses a verified unit"),
        }
    }
    if let Ok(home) = b.home() {
        if let Ok(graph_store) = graph::GraphStore::open(home) {
            let options = graph::code::SyncOptions {
                deadline: Some(std::time::Instant::now() + std::time::Duration::from_secs(5)),
                ..Default::default()
            };
            let _ = graph::code::sync(&graph_store, Path::new(cwd), None, &options);
            if let Some(root) = &store {
                let _ = graph::ingest::sync_orch(&graph_store, root, Path::new(cwd));
            }
        }
    }
    let mut resolved = explicit.unwrap_or("").to_owned();
    let mut implementation_seen = false;
    let meter = |model: &str, usage: &Value| json!({"unit":unit,"attempt":attempt,"attempt_id":attempt_id,"model":model,"usage":usage});
    let result = (|| -> Res<(String, Value)> {
        let server = b.codex()?;
        let model = if let Some(snapshot) = &routing_snapshot {
            snapshot.model.clone()
        } else {
            match explicit {
                Some(m) => m.to_owned(),
                None => server.resolve_default_model(tier.as_deref().or(role).unwrap())?,
            }
        };
        codex::routing::check_floor(None, &model)?;
        resolved = model.clone();
        let mut req = RunRequest {
            brief,
            cwd: cwd.into(),
            model: model.clone(),
            sandbox: string(a, "sandbox").unwrap_or("workspace-write").into(),
            effort,
            output_schema: a.get("output_schema").filter(|v| !v.is_null()).cloned(),
            developer_instructions: string(a, "developer_instructions").map(str::to_owned),
            timeout_s: a
                .get("timeout_s")
                .and_then(Value::as_u64)
                .filter(|x| *x > 0)
                .unwrap_or(1800),
            lean: a.get("lean") != Some(&Value::Bool(false)),
            keep_plugins: plugins,
            web_search: a.get("web_search") == Some(&Value::Bool(true)),
        };
        let saved_worker = match (&store, unit) {
            (Some(root), Some(u)) => {
                orch::lifecycle::checkpoint_worker(root, u, &attempt_id, None)?
            }
            _ => None,
        };
        let lane = match (&store, unit) {
            (Some(root), Some(u)) => orch::unit_lane(root, u, Path::new(cwd))?,
            _ => None,
        };
        let lane_env: Vec<(String, String)> = lane.iter().flat_map(|l| l.env()).collect();
        let lane_roots: Vec<PathBuf> = lane.iter().map(|l| l.dir.clone()).collect();
        if let (Some(root), Some(u)) = (&store, unit) {
            let matrix = orch::unit_brief(root, u)?;
            unit_cycle::add_skills(&mut req, &matrix, role.unwrap_or_default(), false)?;
            unit_cycle::request_preflight(&req)?;
            unit_cycle::tests_first(root, u, &attempt_id, Path::new(cwd), &mut req, |req| {
                let report = if lane.is_some() {
                    unit_cycle::run_worker_turns(&server, req, root, None, &lane_env, &lane_roots,
                        lane.as_ref(), &mut |_| Ok(None))
                } else {
                    server.run(req)
                }?;
                *metering = meter(&model, &report["usage"]);
                Ok(report)
            })?;
        } else {
            unit_cycle::request_preflight(&req)?;
        }
        let from_checkpoint = saved_worker.is_some();
        let mut report = if let Some(report) = saved_worker {
            report
        } else if let Some(root) = &store {
            let path = if let Some(u) = unit {
                orch::scratch_dir(root, &[u, &attempt_id])
            } else {
                orch::scratch_dir(root, &["astra", &base::unique()])
            };
            let (home, owner) = orch::store::storage_context(root)?;
            crate::storage::ensure_dir(&home, &path, crate::storage::Class::Scratch, &owner)?;
            let _ = crate::storage::ensure_dir(
                &home,
                &root.join("receipts"),
                crate::storage::Class::Evidence,
                &owner,
            );
            let lease = crate::storage::Ledger::open(&home)?.lease(&path)?;
            let result = (|| {
                let mut env = base::proc::scratch_env(&path)
                    .map_err(|e| Failure::new("io", e.to_string()))?;
                let mut roots = if unit.is_some() {
                    vec![path.clone()]
                } else {
                    vec![]
                };
                if unit.is_some() {
                    crate::storage::worktree::register(&home, Path::new(cwd), &owner)?;
                    roots.extend(lane_roots.iter().cloned());
                    env.extend(lane_env.iter().cloned());
                }
                match unit {
                    Some(u) => {
                        unit_cycle::implement(&server, &req, root, u, Path::new(cwd), None, &env, &roots, lane.as_ref(),
                            &mut |report| {
                                implementation_seen = true;
                                *metering = meter(&model, &report["usage"]);
                            })
                    }
                    None => server.run_with_store(&req, Some(root), Some(&env), &roots),
                }
            })();
            drop(lease);
            if unit.is_none() || result.is_err() {
                let cleanup = crate::storage::retention::remove_scratch(
                    &home,
                    &path,
                    &owner,
                    "unit_ended",
                    false,
                );
                if cleanup.outcome != "done" {
                    eprintln!("scratch cleanup: {}", cleanup.outcome);
                }
            }
            result?
        } else {
            server.run(&req)?
        };
        if !from_checkpoint {
            if let (Some(root), Some(unit)) = (&store, unit) {
                *metering = meter(&model, &report["usage"]);
                report["usage"] = unit_cycle::worker_usage(root, unit, &attempt_id, &report)?;
                *metering = meter(&model, &report["usage"]);
            }
        }
        Ok((model, report))
    })();
    let (model, mut report) = match result {
        Ok(r) => r,
        Err(e) => {
            let resumable = resumable_cut(&e.kind);
            if resumable { guard.suspend()?; }
            if dest.is_some() {
                let _ = orch::record_stage(store.as_ref().unwrap(), "astra", &resolved, false);
            }
            // A resumed attempt rolls tests-first receipts into its eventual reply.
            if resumable {
                *metering = Value::Null;
            } else if let (Some(root), Some(u)) = (&store, unit) {
                if implementation_seen {
                    let partial = json!({"usage":metering["usage"]});
                    if let Ok(usage) = unit_cycle::worker_usage(root, u, &attempt_id, &partial) {
                        *metering = meter(&resolved, &usage);
                    }
                }
            }
            return Err(e);
        }
    };
    if unit.is_some()
        && (resumable_cut(report["status"].as_str().unwrap_or(""))
            || resumable_cut(report["error"]["kind"].as_str().unwrap_or("")))
    {
        // Keep the existing interruption timing receipt for diagnostics. This is
        // not counting run evidence and never drives fix limits or unit state.
        if report["status"] == "interrupted" {
            if let (Some(root), Some(u), Some(started_ms), Some(ended_ms)) = (
                &store,
                unit,
                report["run_started_ms"].as_i64(),
                report["run_ended_ms"].as_i64(),
            ) {
                if orch::receipts::read_runs(root)
                    .is_ok_and(|rows| !rows.iter().any(|r| r.unit == u && r.attempt == attempt_id))
                {
                    let _ = orch::receipts::record_run(
                        root,
                        &orch::receipts::RunRecord {
                            unit: u.into(),
                            attempt: attempt_id.clone(),
                            started_ms,
                            ended_ms,
                            status: "interrupted".into(),
                        },
                    );
                }
            }
        }
        guard.suspend()?;
        return Ok(json!({"status":"interrupted","error":report["error"],"unit":unit,
            "attempt":attempt,"attempt_id":attempt_id,"model":model,"next":"wait",
            "usage":report["usage"]}),
        );
    }
    if let (Some(root), Some(u)) = (&store, unit) {
        if !orch::lifecycle::validate_red(root, u, &attempt_id, Path::new(cwd))? {
            return Err(Failure::new("red_invalid", "matrix row has no engine RED"));
        }
        orch::lifecycle::checkpoint_worker(root, u, &attempt_id, Some(&report))?;
        crash_point("after_worker");
    }
    if let (Some(root), Some(snapshot)) = (&store, &routing_snapshot) {
        let name = |v: serde_json::Value| v.as_str().map(str::to_owned);
        let record = orch::receipts::RoutingReceipt {
            unit: snapshot.unit.clone(),
            attempt: snapshot.attempt_id.clone(),
            tier: name(json!(snapshot.tier)),
            effort: name(json!(snapshot.effort)),
            risk: name(json!(snapshot.risk)),
            model_assigned: snapshot.model.clone(),
            model_used: Some(report["model"].as_str().unwrap_or(&snapshot.model).to_owned()),
            rule: name(json!(snapshot.rule)).unwrap_or_default(),
            reason: snapshot.reason.clone(),
            settings_version: snapshot.settings_version.clone(),
        };
        let persisted = orch::store::with_lock(root, false, || {
            let rows = orch::receipts::read_routing(root)?;
            let mut matching = rows.iter().filter(|r| r.unit == record.unit && r.attempt == record.attempt);
            match matching.next() {
                None => orch::receipts::record_routing(root, &record),
                Some(previous) if previous == &record && matching.next().is_none() => Ok(()),
                Some(_) => Err(Failure::new("routing_mismatch", "routing receipts disagree with the checkpoint")),
            }
        });
        if let Err(error) = persisted {
            guard.hand_back_checkpoint()?;
            return Err(error);
        }
    }
    if let Some(root) = &store {
        let usage = &report["usage"];
        let input = usage["inputTokens"].as_u64();
        let cached = usage["cachedInputTokens"].as_u64();
        let output = usage["outputTokens"].as_u64();
        let uncached = input.zip(cached).and_then(|(input, cached)| input.checked_sub(cached));
        let usd = price::codex_report_usd(&model, &report);
        orch::store::with_lock(root, false, || {
            let recorded = unit.is_some()
                && orch::events::read_events(root, 0)?.iter().any(|e| {
                    e.kind == crate::engine::kinds::ROLE_SPEND
                        && e.unit.as_deref() == unit
                        && e.data["attempt_id"] == attempt_id
                        && e.data["call"] == "codex_run"
                });
            if !recorded {
                orch::events::append_event(
                    root,
                    crate::engine::kinds::ROLE_SPEND,
                    None,
                    unit,
                    json!({"role":budget_role.name(),"model":model,"usd":usd,"input_tokens":input,
                        "cached_input_tokens":cached,"uncached_input_tokens":uncached,
                        "output_tokens":output,"call":"codex_run","attempt_id":attempt_id}),
                )?;
            }
            Ok(())
        })?;
    }
    if let (Some(u), Some(root), Some(r)) = (unit, &store, role) {
        if let (Some(started_ms), Some(ended_ms), Some(status)) = (
            report["run_started_ms"].as_i64(),
            report["run_ended_ms"].as_i64(),
            report["status"].as_str(),
        ) {
            if orch::receipts::read_runs(root).is_ok_and(|rows| {
                !rows
                    .iter()
                    .any(|row| row.unit == u && row.attempt == attempt_id)
            }) {
                let _ = orch::receipts::record_run(
                    root,
                    &orch::receipts::RunRecord {
                        unit: u.to_owned(),
                        attempt: attempt_id.clone(),
                        started_ms,
                        ended_ms,
                        status: status.to_owned(),
                    },
                );
            }
        }
        let finished =
            match unit_cycle::finish(root, u, &attempt_id, Path::new(cwd), r, &model, &report) {
                Ok(finished) => finished,
                Err(e) if resumable_cut(&e.kind) => {
                    guard.suspend()?;
                    return Ok(
                        json!({"status":"interrupted", "error":e.to_json(), "unit":u,
                    "attempt":attempt, "attempt_id":attempt_id, "model":model, "next":"wait",
                    "usage":report["usage"]}),
                    );
                }
                Err(e) => return Err(e),
            };
        if finished.verify_exit.is_some() {
            crash_point("after_verify");
        }
        let graph_sync = match graph::GraphStore::open(b.home()?) {
            Ok(store) => {
                let options = graph::code::SyncOptions {
                    deadline: Some(std::time::Instant::now() + std::time::Duration::from_secs(5)),
                    ..Default::default()
                };
                let code = graph::code::sync(&store, Path::new(cwd), None, &options);
                let orch = graph::ingest::sync_orch(&store, root, Path::new(cwd));
                json!({"code":match code { Ok(report) => json!({"partial":report.partial,"partial_reason":report.partial_reason,"parse_failures":report.parse_failures}), Err(e) => json!({"error":e.to_json()}) }, "orch":match orch { Ok(report) => json!({"nodes_written":report.nodes_written,"edges_written":report.edges_written,"skipped":report.skipped}), Err(e) => json!({"error":e.to_json()}) }})
            }
            Err(e) => json!({"error":e.to_json()}),
        };
        let reply = unit_reply(
            b,
            project.unwrap(),
            root,
            u,
            Path::new(cwd),
            registered,
            &model,
            attempt,
            json!(attempt_id),
            &report,
            finished,
            cycle,
            false,
        );
        if reply.as_ref().is_err_and(|e| resumable_cut(&e.kind)) {
            guard.suspend()?;
        }
        let mut reply = reply?;
        reply["graph_sync"] = graph_sync;
        return Ok(reply);
    }
    if let Some(dest) = dest {
        let valid = report["status"] == "completed" && !report["structured_output"].is_null();
        if valid {
            let bytes = serde_json::to_vec_pretty(&report["structured_output"])
                .map_err(|e| Failure::new("io", e.to_string()))?;
            base::atomic_write(&dest, &bytes).map_err(|e| Failure::new("io", e.to_string()))?;
        } else if report["status"] == "completed" {
            report["status"] = json!("failed");
            report["error"] = json!({"kind":"invalid_structured_output","message":"structured output is required"});
        }
        orch::record_stage(store.as_ref().unwrap(), "astra", &model, valid)?;
        let coverage = report["structured_output"].get("coverage").cloned();
        let obj = report.as_object_mut().unwrap();
        obj.remove("structured_output");
        obj.remove("final_message");
        if valid {
            obj.insert("saved_to".into(), json!(dest));
        }
        if let Some(v) = coverage {
            obj.insert("coverage".into(), v);
        }
    }
    Ok(report)
}
