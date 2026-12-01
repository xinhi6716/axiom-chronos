use super::*;

/// Project-relative paths of a worker report's `file_changes`.
pub(crate) fn report_paths(report: &Value, repo: &Path) -> Vec<String> {
    report
        .get("file_changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("path").and_then(Value::as_str))
        .map(|p| {
            let p = Path::new(p);
            let p = if p.is_absolute() {
                p.strip_prefix(repo).unwrap_or(p)
            } else {
                p
            };
            p.to_string_lossy().replace('\\', "/")
        })
        .collect()
}

fn ignored_reason(repo: &Path, path: &str) -> Option<&'static str> {
    let mut parts = path.split('/');
    let first = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    let scratch = path.starts_with(TEMP_DIR)
        || (first
            .strip_prefix("pytest-of-")
            .is_some_and(|name| !name.is_empty())
            && second.strip_prefix("pytest-").is_some_and(|n| {
                n == "current" || (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            && parts.next().is_some());
    if scratch {
        return Some("test-scratch");
    }
    base::proc::checked_cmd("git")
        .ok()?
        .current_dir(repo)
        .args(["check-ignore", "-q", "--", path])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|_| "git-ignored")
}

pub fn finish_unit(
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
    role: &str,
    model: &str,
    report: &Value,
) -> Res<Finished> {
    finish_inner(store, unit, attempt_id, repo, role, model, report, false)
}

pub(crate) fn finish_checkpointed(
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
    role: &str,
    model: &str,
    report: &Value,
) -> Res<Finished> {
    finish_inner(store, unit, attempt_id, repo, role, model, report, true)
}

fn finish_inner(
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
    role: &str,
    model: &str,
    report: &Value,
    keep_claim: bool,
) -> Res<Finished> {
    struct Release<'a> {
        store: &'a Path,
        unit: &'a str,
        attempt_id: &'a str,
        armed: bool,
    }
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            if self.armed {
                abort_unit(self.store, self.unit, self.attempt_id);
            }
        }
    }

    let brief = unit_brief(store, unit)?;
    let (before, had_peers, base_tree) = with_lock(store, false, || {
        let disk = check_owner(store, unit, attempt_id)?;
        let c = leaf_for(store).lock("finish_read_baseline")?
            .get(unit)
            .filter(|c| c.attempt_id == attempt_id)
            .cloned()
            .ok_or_else(|| Failure::new("conflict", "attempt has no local baseline"))?;
        let peers = disk.len() > 1 || disk.iter().any(|d| !d.peers.is_empty() && d.unit == unit);
        Ok((c.dirty, peers, c.base))
    })?;
    let tree = dirty(repo)?.difference(&before).cloned().collect();
    let mut release = (!keep_claim).then(|| Release {
        store,
        unit,
        attempt_id,
        armed: true,
    });
    let mut committing = false;
    let result = finish_body(
        store,
        unit,
        attempt_id,
        repo,
        role,
        model,
        report,
        &brief,
        tree,
        had_peers,
        base_tree,
        &mut committing,
    );
    match result {
        Ok(finished) => {
            if let Some(rel) = release.as_mut() {
                rel.armed = false;
                claims_impl::release_after_finish(store, unit, attempt_id)?;
            }
            Ok(finished)
        }
        Err(e) => {
            if let Some(rel) = release.as_mut() {
                rel.armed = false;
                if !committing && !matches!(e.kind.as_str(), "conflict" | "lock_timeout") {
                    claims_impl::release_after_finish(store, unit, attempt_id)?;
                }
            }
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_body(
    store: &Path,
    unit: &str,
    attempt_id: &str,
    repo: &Path,
    role: &str,
    model: &str,
    report: &Value,
    brief: &Brief,
    tree: BTreeSet<String>,
    had_peers: bool,
    base_tree: String,
    committing: &mut bool,
) -> Res<Finished> {
    let mut cp: Checkpoint = with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        serde_json::from_slice(
            &std::fs::read(checkpoint_path(store, unit))
                .map_err(|e| Failure::new("io", e.to_string()))?,
        )
        .map_err(|e| Failure::new("io", e.to_string()))
    })?;
    if let Some(finished) = &cp.finished {
        if cp.finished_tree == snapshot(repo, &brief.scope) {
            let mut finished = finished.clone();
            if matches!(finished.pack_error, Some(ReviewPackError::Legacy(_))) {
                match hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo) {
                    Ok(info) => {
                        finished.pack = Some(info.path);
                        finished.pack_error = None;
                    }
                    Err(e) => finished.pack_error = Some(e.into()),
                }
            }
            return Ok(finished);
        }
    }
    let append_once = |row: Evidence| -> Res<()> {
        with_lock(store, false, || {
            check_owner(store, unit, attempt_id)?;
            if evidence(store, unit)?
                .iter()
                .skip(cp.evidence_start)
                .any(|r| r.kind == row.kind)
            {
                return Ok(());
            }
            super::evidence::append_evidence_locked(store, unit, &row)
        })
    };
    struct ScratchCleanup(PathBuf, PathBuf, crate::storage::Owner);
    impl Drop for ScratchCleanup {
        fn drop(&mut self) {
            let result = crate::storage::retention::remove_scratch(
                &self.1,
                &self.0,
                &self.2,
                "unit_ended",
                false,
            );
            if result.outcome != "done" {
                eprintln!("scratch cleanup: {}", result.outcome);
            }
        }
    }
    let (home, owner) = super::store::storage_context(store)?;
    let status = report
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("failed");
    let attempt_scratch = scratch_dir(store, &[unit, attempt_id]);
    let _scratch = if status == "completed" || attempt_scratch.try_exists()
        .map_err(|e| Failure::new("io", e.to_string()))?
    {
        crate::storage::ensure_dir(
            &home,
            &attempt_scratch,
            crate::storage::Class::Scratch,
            &owner,
        )?;
        Some(ScratchCleanup(attempt_scratch, home.clone(), owner.clone()))
    } else {
        None
    };
    let mk = |kind: &str, command: &str, code: i32, commit: String| Evidence {
        kind: kind.into(),
        command: command.into(),
        exit_code: code,
        commit,
        ts: base::now_iso(),
    };
    append_once(mk(
        "run",
        model,
        if status == "completed" { 0 } else { 1 },
        base_tree,
    ))?;
    let dir = store.join("reports");
    crate::storage::ensure_dir(&home, &dir, crate::storage::Class::Evidence, &owner)?;
    let md = dir.join(format!("{unit}.md"));
    let mut saved_report = report.clone();
    if let Some(object) = saved_report.as_object_mut() {
        object.remove("engine_verify");
    }
    saved_report["brief_sha256"] = serde_json::json!(cp.brief_sha256);
    let json = serde_json::to_vec_pretty(&saved_report)
        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
    with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        base::atomic_write(
            &md,
            report
                .get("final_message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .as_bytes(),
        )
        .map_err(|e| Failure::new("io", e.to_string()))?;
        base::atomic_write(&dir.join(format!("{unit}.json")), &json)
            .map_err(|e| Failure::new("io", e.to_string()))?;
        super::store::push_inbox_locked(store, role, unit, status, Some(&md.to_string_lossy()))?;
        Ok(())
    })?;
    let mut paths: BTreeSet<String> = report_paths(report, repo).into_iter().collect();
    if !had_peers {
        paths.extend(tree.iter().cloned());
    }
    let changed: Vec<_> = paths.into_iter().collect();
    let ignored: Vec<_> = changed
        .iter()
        .filter_map(|p| ignored_reason(repo, p).map(|reason| (p.clone(), reason.to_owned())))
        .collect();
    let outside_scope: Vec<_> = changed
        .iter()
        .filter(|p| !ignored.iter().any(|(path, _)| path == *p) && !covers(&brief.scope, p))
        .cloned()
        .collect();
    let unattributed: Vec<_> = if had_peers {
        tree.into_iter()
            .filter(|p| {
                !changed.contains(p)
                    && !covers(&brief.scope, p)
                    && ignored_reason(repo, p).is_none()
            })
            .collect()
    } else {
        vec![]
    };
    let scope_json = serde_json::json!({
        "outside": outside_scope,
        "ignored": ignored.iter().map(|(path, reason)| serde_json::json!({"path": path, "reason": reason})).collect::<Vec<_>>(),
        "unattributed": unattributed
    });
    let scope_bytes = serde_json::to_vec_pretty(&scope_json)
        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
    let changed_bytes = serde_json::to_vec(&changed).ok();
    with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        if let Some(bytes) = &changed_bytes {
            let _ = base::atomic_write(&dir.join(format!("{unit}.changed.json")), bytes);
        }
        let append_row = |row: Evidence| -> Res<()> {
            if evidence(store, unit)?
                .iter()
                .skip(cp.evidence_start)
                .any(|r| r.kind == row.kind)
            {
                return Ok(());
            }
            super::evidence::append_evidence_locked(store, unit, &row)
        };
        append_row(mk(
            "scope",
            &outside_scope.join(" "),
            if outside_scope.is_empty() { 0 } else { 1 },
            String::new(),
        ))?;
        if !ignored.is_empty() {
            let command = ignored
                .iter()
                .map(|(path, reason)| format!("{path} ({reason})"))
                .collect::<Vec<_>>()
                .join("; ");
            append_row(mk("scope-ignored", &command, 0, String::new()))?;
        }
        if !unattributed.is_empty() {
            append_row(mk("scope-unattributed", &unattributed.join(" "), 0, String::new()))?;
        }
        base::atomic_write(&dir.join(format!("{unit}.scope.json")), &scope_bytes)
            .map_err(|e| Failure::new("io", e.to_string()))
    })?;
    let mut verify_output = None;
    let mut verify_exit = None;
    let mut verify_tree = None;
    let mut verify_tail = String::new();
    let mut verify_error = None;
    let mut pack = None;
    let mut pack_error = None;
    if status == "completed" && outside_scope.is_empty() {
        let verified_tree = snapshot(repo, &brief.scope);
        let existing = evidence(store, unit)?
            .into_iter()
            .skip(cp.evidence_start)
            .rev()
            .find(|r| r.kind == "verify" && r.command == brief.verify && r.commit == verified_tree);
        let output_path = dir.join(format!("{unit}.verify.txt"));
        if let Some(check) = existing.filter(|_| output_path.is_file()) {
            if let Some(writer) = super::worktrees::verified_writer(store, repo, unit, &check)? {
                with_lock(store, false, || {
                    check_owner(store, unit, attempt_id)?;
                    if evidence(store, unit)?.iter().rfind(|row| row.kind == "verify") != Some(&check) {
                        return Err(Failure::new("conflict", "VERIFY changed before recovering the writer"));
                    }
                    super::evidence::update_unit_state_with_writer_locked(store, unit, Some(writer))
                })?;
            }
            if check.exit_code == 0 {
                // A finish cut after its VERIFY row ran only part of that VERIFY's quality runs.
                super::evidence::record_quality(store, unit, repo, &check.commit, &|rows| with_lock(store, false, || {
                    check_owner(store, unit, attempt_id)?;
                    rows.iter().try_for_each(|row| super::evidence::append_evidence_locked(store, unit, row))
                }))?;
            }
            verify_exit = Some(check.exit_code);
            verify_tail = std::fs::read_to_string(&output_path).unwrap_or_default();
            verify_output = Some(output_path);
            verify_tree = Some(check.commit);
        } else {
            super::evidence::guard_verify(store, unit, repo)?;
            let verify_scratch = scratch_dir(store, &[unit, attempt_id, "verify"]);
            crate::storage::ensure_dir(
                &home,
                &verify_scratch,
                crate::storage::Class::Scratch,
                &owner,
            )?;
            let verify_cleanup =
                ScratchCleanup(verify_scratch.clone(), home.clone(), owner.clone());
            let lease = crate::storage::Ledger::open(&home)?.lease(&verify_scratch)?;
            let mut verify_env = base::proc::scratch_env(&verify_scratch)
                .map_err(|e| Failure::new("io", e.to_string()))?;
            let lane = super::evidence::unit_lane(store, unit, repo)?;
            // The hold keeps other evidence runs out of the lane from its clean through the
            // type check, which builds where VERIFY built.
            let verified: Res<(base::proc::ShellRun, String, Res<Vec<_>>)> = (|| {
                let _hold = lane
                    .as_ref()
                    .map(|lane| lane.hold(repo, crate::storage::lane::Clean::Always))
                    .transpose()?;
                verify_env.extend(lane.iter().flat_map(|l| l.env()));
                let result = if proof_inputs::surface_required(&brief) {
                    proof_inputs::run_journey(store, unit, repo, &brief)?
                } else {
                    base::proc::run_shell_env(&brief.verify, repo, Duration::from_secs(1800), &verify_env)?
                };
                let tree = snapshot(repo, &brief.scope);
                let produced = if result.exit_code == 0 && !result.timed_out {
                    let (name, sub) = super::evidence::CACHE_ENV;
                    let mut env = verify_env.clone();
                    env.push((name.to_owned(), verify_scratch.join(sub).to_string_lossy().into_owned()));
                    let run = |command: &str| base::proc::run_shell_env(command, repo, Duration::from_secs(1800), &env);
                    super::evidence::quality_rows(store, unit, repo, &tree, &run)
                } else {
                    Ok(Vec::new())
                };
                Ok((result, tree, produced))
            })();
            drop(lane);
            drop(lease);
            drop(verify_cleanup);
            match verified {
                Ok((result, post_verify_tree, produced)) => {
                    verify_exit = Some(result.exit_code);
                    let path = dir.join(format!("{unit}.verify.txt"));
                    with_lock(store, false, || {
                        check_owner(store, unit, attempt_id)?;
                        base::atomic_write(&path, result.output.as_bytes())
                            .map_err(|e| Failure::new("io", e.to_string()))
                    })?;
                    verify_output = Some(path);
                    verify_tail = result
                        .output
                        .chars()
                        .rev()
                        .take(2000)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    let produced = produced?;
                    super::evidence::append_check_with(
                        store,
                        unit,
                        repo,
                        &mk("verify", &brief.verify, result.exit_code, post_verify_tree.clone()),
                        &produced,
                    )?;
                    verify_tree = Some(post_verify_tree);
                }
                Err(e) => verify_error = Some(e.message),
            }
        }
    }
    if let (Some(code), Some(tree), Some(output)) = (verify_exit, verify_tree, verify_output.as_deref()) {
        proof_inputs::observe(store, &cp, repo, &brief.verify, code, tree, output)?;
        if code == 0 { matrix::pins_after_verify(store, unit, repo, Some(attempt_id))?; }
        proof_inputs::record(store, unit)?;
        if code == 0 {
            match hooks::reviewer_start(store, &hooks::UnitId::new(unit), repo) {
                Ok(info) => pack = Some(info.path),
                Err(e) => pack_error = Some(e.into()),
            }
        }
    }
    let temp = repo.join(TEMP_DIR);
    let _ = std::fs::remove_dir_all(temp.join(unit));
    let _ = std::fs::remove_dir(&temp);
    let line = match (&verify_output, verify_exit) {
        (Some(path), Some(code)) => format!("BRIDGE VERIFY exit={code} output={}", path.display()),
        _ if verify_error.is_some() => format!("BRIDGE VERIFY not run: {}", verify_error.unwrap()),
        _ if status != "completed" => "BRIDGE VERIFY not run: worker did not complete".to_string(),
        _ => "BRIDGE VERIFY not run: changes outside scope".to_string(),
    };
    let message = report
        .get("final_message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .replace("\r\n", "\n");
    let final_md = format!(
        "{}{}{}\n",
        message,
        if message.is_empty() || message.ends_with('\n') {
            ""
        } else {
            "\n"
        },
        line
    );
    with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        base::atomic_write(&md, final_md.as_bytes())
            .map_err(|e| Failure::new("io", e.to_string()))
    })?;
    let mut state = update_unit_state(store, unit)?;
    if verify_exit == Some(125) && proof_inputs::surface_required(&brief) {
        if let Err(error) = crate::orch::proof::block_missing_journey(store, unit, attempt_id) {
            if error.kind != "blocked_missing_check" {
                return Err(error);
            }
            state = error.kind;
        }
    }
    let finished = Finished {
        state,
        verify_exit,
        verify_tail,
        verify_output,
        outside_scope,
        ignored,
        unattributed,
        changed,
        pack,
        pack_error,
    };
    cp.finished = Some(finished.clone());
    cp.finished_tree = snapshot(repo, &brief.scope);
    cp.stage = if finished.verify_exit.is_some() {
        "verified"
    } else {
        "worker_done"
    }
    .into();
    cp.updated = base::now_iso();
    *committing = true;
    with_lock(store, false, || {
        check_owner(store, unit, attempt_id)?;
        hooks::on_settle(store, cp.accounting_id(), hooks::finish_end(&finished), &attempts::Usage::default())?;
        #[cfg(test)]
        hooks::recovery_tests::crash_at_receipt(store, "finish_settled");
        write_checkpoint(store, &cp)
    })?;
    Ok(finished)
}
