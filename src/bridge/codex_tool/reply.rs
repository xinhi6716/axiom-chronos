use super::{crash_point, unit_cycle, Bridge};
use crate::{
    base::{self, Failure, Res},
    engine::policy::{self, ReviewerMode},
    goal, orch,
    orch::ReviewPackError,
    orch::summary::{self, Next, Outcome, ReviewItem},
    review::roles as review_roles,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub(super) fn resumed_review_pack(
    store: &Path,
    unit: &str,
    repo: &Path,
    verify: Option<&orch::Evidence>,
    verify_output: &Path,
) -> Res<Option<PathBuf>> {
    let Some(verify) = verify.filter(|row| row.exit_code == 0) else { return Ok(None) };
    let path = orch::pack_path(store, unit);
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if modified(&path) >= modified(verify_output)
        && orch::hooks::current_review_pack(store, unit, &verify.commit).is_ok()
    {
        let tree = orch::hooks::require_review_ready(store, unit, repo)?;
        orch::hooks::current_review_pack(store, unit, &tree)?;
        return Ok(Some(path));
    }
    orch::hooks::reviewer_start(store, &orch::hooks::UnitId::new(unit), repo).map(|pack| Some(pack.path))
}

fn ensure_review_requirements(root: &Path, unit: &str) -> Res<()> {
    let policy = policy::load(root)?;
    if policy.reviewer == ReviewerMode::Claude && !policy.pm_qa {
        return Ok(());
    }
    let rows = orch::evidence(root, unit)?;
    let Some(verify) = rows
        .iter()
        .rposition(|r| r.kind == "verify" && r.exit_code == 0)
    else {
        return Ok(());
    };
    let tree = &rows[verify].commit;
    let mut required = Vec::new();
    if matches!(policy.reviewer, ReviewerMode::Claude | ReviewerMode::Both) {
        required.push("chronos:reviewer");
    }
    if matches!(policy.reviewer, ReviewerMode::AstraMax | ReviewerMode::Both) {
        required.push("engine-astra:");
    }
    if policy.pm_qa {
        required.push("chronos:pm-qa");
    }
    for reviewer in required {
        if !rows[verify + 1..]
            .iter()
            .any(|r| r.kind == "require" && r.command == reviewer && r.commit == *tree)
        {
            orch::append_evidence(
                root,
                unit,
                &orch::Evidence {
                    kind: "require".into(),
                    command: reviewer.into(),
                    exit_code: 0,
                    commit: tree.clone(),
                    ts: base::now_iso(),
                },
            )?;
        }
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
pub(super) fn unit_reply(
    b: &Bridge,
    project: &str,
    root: &Path,
    unit: &str,
    repo: &Path,
    registered: bool,
    model: &str,
    attempt: u32,
    attempt_id: Value,
    report: &Value,
    mut finished: orch::Finished,
    cycle: bool,
    reused: bool,
) -> Res<Value> {
    let mut review_block = match &finished.pack_error {
        Some(ReviewPackError::Failure { kind, message }) if kind == "pre_review_lint" => {
            Some(Failure::new("pre_review_lint", message.clone()))
        }
        _ => None,
    };
    let built = finished.state == "built" || reused;
    if !reused && built && finished.verify_exit == Some(0) && review_block.is_none() {
        if !orch::unit_brief(root, unit)?.test_matrix.is_empty() {
            let id = attempt_id
                .as_str()
                .map(str::to_owned)
                .or(orch::current_attempt(root, unit)?)
                .ok_or_else(|| Failure::new("red_invalid", "matrix row has no attempt"))?;
            match unit_cycle::final_matrix(root, unit, repo, &id) {
                Ok(()) => {
                    let pack = orch::pack_path(root, unit);
                    if pack.is_file() {
                        finished.pack = Some(pack);
                        finished.pack_error = None;
                    }
                }
                Err(e) if e.kind == "pre_review_lint" => review_block = Some(e),
                Err(e) => return Err(e),
            }
        }
    }
    if built
        && finished.verify_exit == Some(0)
        && review_block.is_none()
        && !matches!(
            orch::selfcheck_state(root, unit)?,
            orch::SelfCheckState::NotRequired | orch::SelfCheckState::Passed
        )
    {
        let id = match attempt_id.as_str() {
            Some(id) => id.to_owned(),
            None => orch::current_attempt(root, unit)?.unwrap_or_default(),
        };
        if reused {
            unit_cycle::require_selfcheck(root, unit, &id)?;
        } else {
            let check = crate::engine::self_check::run_settled(
                b.codex()?.as_ref(),
                b.home().ok(),
                root,
                unit,
                &id,
                repo,
            )
            .map_err(|e| {
                if e.kind != "sandbox_unavailable" {
                    return e;
                }
                unit_cycle::protected_unavailable(root, unit, &id, "selfcheck", &e.message)
                    .unwrap_or_else(|e| e)
            })?;
            if check.status != "pass" {
                return Err(crate::engine::self_check::block(root, unit, &id, &check.tree)?);
            }
        }
    }
    if built && finished.verify_exit.is_some() && review_block.is_none() {
        if let Some(id) = attempt_id.as_str() { orch::lifecycle::checkpoint_stage(root, unit, id, "selfchecked", repo)?; }
        crash_point("after_selfcheck");
    }
    let mut accept = json!({"ran":false,"reason":if reused {"reused"} else {"not_built"},"detail":"","tests":null,"failing":[],"output_file":null});
    if !reused && built && finished.verify_exit == Some(0) && review_block.is_none() {
        let result = goal::accept_hold(b.home()?, project).and_then(|hold| match hold {
            Some(reason) => Ok(orch::AutoAccept::Skipped {
                reason,
                detail: String::new(),
            }),
            None => orch::accept_if_ready(root, unit, repo),
        });
        match result {
            Ok(orch::AutoAccept::Ran {
                module,
                exit_code,
                output_file,
                states,
                ..
            }) => {
                let output = std::fs::read_to_string(&output_file).unwrap_or_default();
                let sum = summary::summary(Some(exit_code), &output, Some(&output_file), None);
                let states: serde_json::Map<String, Value> =
                    states.into_iter().map(|(u, s)| (u, json!(s))).collect();
                accept = json!({"ran":true,"module":module,"exit_code":exit_code,"states":states,"tests":sum["tests"],"failing":sum["failing"],"output_file":sum["output_file"]});
            }
            Ok(orch::AutoAccept::Skipped { reason, detail }) => {
                accept["reason"] = json!(reason);
                accept["detail"] = json!(summary::one_line(&detail));
            }
            Err(e) => {
                accept["reason"] = json!("error");
                accept["detail"] = json!(summary::one_line(&e.message));
                if e.kind == "pre_review_lint" {
                    review_block = Some(e);
                }
            }
        }
    }
    let mut state = if reused {
        "verified".to_string()
    } else {
        orch::derive_unit_state(root, unit,
            &orch::evidence(root, unit)?,
            orch::needs_accept(root, unit)?,
        )
    };
    let mut error = if built {
        Value::Null
    } else if report["status"] != "completed" {
        report["error"].clone()
    } else if !finished.outside_scope.is_empty() {
        json!({"kind":"outside_scope","message":"changes outside unit scope"})
    } else if finished.verify_exit.is_some_and(|code| code != 0) {
        json!({"kind":"verify_failed","message":"unit verification failed"})
    } else {
        json!({"kind":"unit_not_built","message":"unit was not built"})
    };
    if let Some(message) = error.get("message").and_then(Value::as_str) {
        error["message"] = json!(summary::one_line(message));
    }
    let output = finished
        .verify_output
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let sum = summary::summary(
        finished.verify_exit,
        &output,
        finished.verify_output.as_deref(),
        Some(&finished.changed),
    );
    let mut result = json!({"status":if built {"completed"} else {"failed"},"error":error,"unit":unit,"state":state,"registered":registered,"model":model,"attempt":attempt,"attempt_id":attempt_id,"verify_exit":finished.verify_exit,"verify_output":sum["output_file"],"tests":sum["tests"],"failing":sum["failing"],"changed":sum["changed"],"outside_scope":finished.outside_scope.iter().take(summary::MAX_PATH_SAMPLE).collect::<Vec<_>>(),"outside_scope_count":finished.outside_scope.len(),"accept":accept,"report":root.join("reports").join(format!("{unit}.md")),"report_json":root.join("reports").join(format!("{unit}.json")),"pack":finished.pack,"usage":report["usage"],"slot_wait_ms":report["slot_wait_ms"],"slot_wait":report["slot_wait"]});
    result["scope_ignored"] = json!(finished
        .ignored
        .iter()
        .take(summary::MAX_PATH_SAMPLE)
        .map(|(path, reason)| json!({"path":path,"reason":reason}))
        .collect::<Vec<_>>());
    result["scope_ignored_count"] = json!(finished.ignored.len());
    result["unattributed"] = json!(finished
        .unattributed
        .iter()
        .take(summary::MAX_PATH_SAMPLE)
        .collect::<Vec<_>>());
    result["unattributed_count"] = json!(finished.unattributed.len());
    if reused {
        result["reused"] = json!(true);
    }
    if let Some(ReviewPackError::Failure { message, .. } | ReviewPackError::Legacy(message)) =
        &finished.pack_error
    {
        result["pack_error"] = json!(summary::one_line(message));
    }
    if cycle {
        let mut next = if review_block.is_some() {
            Next::Fix
        } else if reused {
            Next::Done
        } else {
            summary::next_for(root, unit)?
        };
        let accept_reason = accept["reason"].as_str().unwrap_or("");
        let reason = if accept["ran"] == false
            && !matches!(
                accept_reason,
                "not_built" | "not_module" | "already_accepted" | "reused"
            ) {
            if matches!(
                accept_reason,
                "units_pending" | "claimed" | "amend_pending" | "stopped"
            ) || accept_reason.starts_with("goal_")
            {
                next = Next::Wait;
            }
            format!(
                "{}: {}",
                accept_reason,
                accept["detail"].as_str().unwrap_or("")
            )
        } else if !error.is_null() {
            error["message"].as_str().unwrap_or("").to_owned()
        } else if accept["exit_code"].as_i64().is_some_and(|v| v != 0) {
            "accept failed".into()
        } else {
            String::new()
        };
        let mut review = Vec::new();
        let mut review_reply = Vec::new();
        let mut reviewed_primary = false;
        if review_block.is_none() && (next == Next::Review || (accept["ran"] == true && accept["exit_code"] == 0)) {
            let units = orch::read_units(root)?;
            let track = units
                .iter()
                .find(|u| u.id == unit)
                .map(|u| u.track.as_str())
                .unwrap_or("");
            for u in units.iter().filter(|u| {
                u.superseded_by().is_none()
                    && (u.id == unit
                        || (accept["ran"] == true && accept["exit_code"] == 0 && u.track == track))
            }) {
                if summary::next_for(root, &u.id)? == Next::Review {
                    ensure_review_requirements(root, &u.id)?;
                    let policy = policy::load(root)?;
                    let dispatch: Res<(bool, bool)> = (|| {
                        let mut external_ready = false;
                        if matches!(policy.reviewer, ReviewerMode::Claude | ReviewerMode::Both) || policy.pm_qa {
                            let tree = orch::hooks::require_review_ready(root, &u.id, repo)?;
                            let pack = orch::hooks::current_review_pack(root, &u.id, &tree).map(|_| ())
                                .or_else(|_| orch::hooks::reviewer_start(root, &orch::hooks::UnitId::new(&u.id), repo).map(|_| ()));
                            match pack {
                                Ok(()) => external_ready = true,
                                Err(e) if e.kind == "pre_review_lint" => return Err(e),
                                Err(e) if u.id == unit => result["pack_error"] = json!(summary::one_line(&e.message)),
                                Err(_) => {}
                            }
                        }
                        let review_in_engine = matches!(policy.reviewer, ReviewerMode::AstraMax | ReviewerMode::Both);
                        if review_in_engine {
                            review_roles::engine_review_with_home(b.codex()?.as_ref(), b.home().ok(), root, &u.id, repo)?;
                        }
                        Ok((external_ready, review_in_engine))
                    })();
                    let (external_ready, reviewed) = match dispatch {
                        Ok(ready) => ready,
                        Err(e) if e.kind == "pre_review_lint" => {
                            review_block = Some(e);
                            break;
                        }
                        Err(e) => return Err(e),
                    };
                    if reviewed {
                        if u.id == unit {
                            if let Some(id) = attempt_id.as_str() { orch::lifecycle::checkpoint_stage(root, unit, id, "reviewed", repo)?; }
                        }
                        crash_point("after_review");
                        reviewed_primary |= u.id == unit;
                    }
                    if external_ready {
                        for item in review_roles::review_items(root, &u.id)? {
                            review_reply.push(json!({"unit":item.unit,"reviewer":item.reviewer,"pack":item.pack}));
                        }
                    }
                    let path = orch::pack_path(root, &u.id);
                    review.push(ReviewItem {
                        unit: u.id.clone(),
                        pack: path.is_file().then_some(path),
                    });
                }
            }
        }
        if reviewed_primary {
            state = orch::derive_unit_state(root, unit,
                &orch::evidence(root, unit)?,
                orch::needs_accept(root, unit)?,
            );
            let pending_primary = review_reply.iter().any(|item| item["unit"] == unit);
            if next == Next::Review {
                next = if pending_primary && (state == "built" || state == "verified") {
                    Next::Review
                } else if state == "verified" && !pending_primary {
                    Next::Done
                } else {
                    summary::next_for(root, unit)?
                };
            }
        }
        if review_block.is_some() {
            next = Next::Fix;
            finished.pack = None;
        }
        let mut paths = std::collections::BTreeMap::new();
        paths.insert(
            "report".into(),
            root.join("reports").join(format!("{unit}.md")),
        );
        paths.insert(
            "report_json".into(),
            root.join("reports").join(format!("{unit}.json")),
        );
        if let Some(path) = &finished.verify_output {
            paths.insert("verify_output".into(), path.clone());
        }
        if let Some(path) = &finished.pack {
            paths.insert("pack".into(), path.clone());
        }
        if let Some(path) = accept["output_file"].as_str() {
            paths.insert("accept_output".into(), path.into());
        }
        let outcome = Outcome {
            unit: unit.into(),
            state,
            next,
            reason: summary::one_line(review_block.as_ref().map_or(&reason, |e| &e.message)),
            verdict: None,
            review,
            paths,
            module_done: None,
        };
        for (key, value) in serde_json::to_value(outcome).unwrap().as_object().unwrap() {
            result[key] = value.clone();
        }
        result["review"] = json!(review_reply);
    }
    if let Some(error) = review_block {
        result["error"] = error.to_json();
        result["pack"] = Value::Null;
    }
    // Preserve the ignored-scope sample when a cycle reply's additional paths would
    // otherwise force the shared reply limiter to trim both samples equally.
    let ignored_len = result["scope_ignored"].as_array().map_or(0, Vec::len);
    while ignored_len > 0
        && crate::bridge::tools::bound_reply(result.clone())["scope_ignored"]
            .as_array()
            .map_or(0, Vec::len)
            < ignored_len
    {
        let Some(sample) = result["changed"]["sample"].as_array_mut() else {
            break;
        };
        if sample.pop().is_none() {
            break;
        }
        result["truncated"] = json!(true);
    }
    Ok(result)
}
