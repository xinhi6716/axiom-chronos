use super::*;

pub(super) fn apply_batch(
    state: &mut AppState,
    updates: Vec<Update>,
    cx: &mut App,
) -> Vec<crate::board::TokenUse> {
    let mut pools = None;
    let updates = updates
        .into_iter()
        .filter_map(|update| match update {
            Update::Pools(snapshot) => {
                pools = Some(snapshot);
                None
            }
            other => Some(other),
        })
        .collect();
    let spent = apply(state, updates);
    if let Some(snapshot) = pools {
        quota::publish_pools(snapshot, cx);
    }
    spent
}

pub(super) fn apply(state: &mut AppState, updates: Vec<Update>) -> Vec<crate::board::TokenUse> {
    let mut spent = Vec::new();
    for update in updates {
        match update {
            Update::Pools(_) => {}
            Update::Board { session, entry } => {
                state.board.insert(session.into(), entry);
            }
            Update::BoardSpent(tokens) => spent.push(tokens),
            Update::EvolveChecked(result) => {
                state.evolve.checking = false;
                match result {
                    Ok((preview, runs)) => {
                        state.evolve.preview = Some(preview);
                        state.evolve.runs = runs;
                    }
                    Err(failure) => state.evolve.error = Some(failure.into()),
                }
            }
            Update::EvolveStarted { result, runs } => {
                state.evolve.starting = false;
                match result {
                    Ok(outcome) => {
                        state.evolve.error = None;
                        state.evolve.outcome = Some(outcome);
                    }
                    Err(failure) => {
                        state.evolve.outcome = None;
                        state.evolve.error = Some(failure.into());
                    }
                }
                match runs {
                    Ok(runs) => state.evolve.runs = runs,
                    Err(failure) if state.evolve.error.is_none() => {
                        state.evolve.error = Some(failure.into())
                    }
                    Err(_) => {}
                }
            }
            Update::EvolveBusy => {
                state.evolve.error =
                    Some(Failure::new("busy", "an evolve run is already in progress").into())
            }
            // ux: begin feed apply
            Update::Ux(rows) => feed::apply(&mut state.ux, rows),
            Update::UxChanged(rows, gone) => feed::apply_changed(&mut state.ux, rows, &gone),
            Update::Runs {
                runs,
                order,
                renamed,
                open,
            } => {
                feed::rename(&mut state.ux, &renamed);
                state.merge_runs(runs, order.as_deref(), &renamed, open.as_deref());
            }
            // ux: end
            Update::Memory(memory) => state.memory = memory,
            Update::MeshGraph(map) => state.mesh_graph = map,
            Update::Quota(quotas) => {
                state.quota = quotas;
                state.feeds.quota.loaded = true;
            }
            Update::CodexSlots(used) => state.codex_slots = used,
            Update::CodexModels(models) => state.codex_models = models,
            Update::LiveModels(models) => state.live_models = models,
            Update::Corrected { id, prior } => state.record_undo(Undoable::Memory { id, prior }),
            Update::QuitRequested => state.feeds.quit_requested = true,
            Update::LoginStart(on) => state.feeds.login_start = on,
            Update::Feed { kind, error } => {
                let feed = state.feeds.get_mut(kind);
                match error {
                    None => {
                        feed.loaded = true;
                        feed.error = None;
                    }
                    Some(message) => feed.error = Some((message.into(), SystemTime::now())),
                }
            }
            Update::Checks(checks) => state.checks = checks,
            Update::Disk(space) => state.ux.disk = space,
            Update::Failed {
                action,
                session,
                message,
            } => state.report(action, session.map(Into::into), message),
        }
    }
    spent
}

pub(super) fn evolve_preview(digest: &Digest, repo: Option<PathBuf>) -> EvolvePreview {
    EvolvePreview {
        issues: digest
            .problems
            .iter()
            .take(digest::MAX_PROBLEMS)
            .map(|p| EvolveIssue {
                id: p.id.clone().into(),
                title: p.title.clone().into(),
                count: p.count,
                cost_usd: p.cost_usd,
            })
            .collect(),
        more_issues: digest.problems.len().saturating_sub(digest::MAX_PROBLEMS),
        estimate_usd: digest.estimate.median_usd,
        estimate_samples: digest.estimate.samples,
        gaps: digest
            .gaps
            .iter()
            .map(|g| EvolveGap {
                family: g.family.clone().into(),
                location: g.location.clone().into(),
                reason: g.reason.clone().into(),
            })
            .collect(),
        repo,
        text: digest::render(digest).into(),
    }
}

pub(super) fn evolve_runs(home: &Path, digest: &Digest) -> Res<Vec<PastEvolve>> {
    let runs = evolve::list_runs(home)?;
    Ok(digest::verdicts(&runs, digest)
        .into_iter()
        .map(|v| PastEvolve {
            id: v.run.id.into(),
            started_ms: v.run.started_ms,
            repo: v.run.repo.into(),
            branch: v.run.branch.into(),
            state: v.run.state.into(),
            verdict: v.verdict,
        })
        .collect())
}
