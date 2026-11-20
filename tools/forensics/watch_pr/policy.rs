use super::*;
use serde_json::json;

const AUTOMATION_TOKENS: &[&str] = &[
    "bugbot",
    "security review",
    "pr review automation",
    "review automation",
];

pub fn assess_github_merge(
    merge_state_status: &str,
    head_rollup_state: Option<&str>,
) -> GitHubMergeAssessment {
    if merge_state_status == "BLOCKED" {
        if matches!(head_rollup_state, Some("ERROR" | "FAILURE")) {
            return GitHubMergeAssessment {
                kind: "refused".into(),
                basis: None,
                merge_state_status: merge_state_status.into(),
                head_rollup_state: head_rollup_state.map(str::to_owned),
            };
        }
        return GitHubMergeAssessment {
            kind: "allowed".into(),
            basis: Some("rollup".into()),
            merge_state_status: merge_state_status.into(),
            head_rollup_state: head_rollup_state.map(str::to_owned),
        };
    }
    GitHubMergeAssessment {
        kind: "allowed".into(),
        basis: Some("merge-state".into()),
        merge_state_status: merge_state_status.into(),
        head_rollup_state: head_rollup_state.map(str::to_owned),
    }
}
pub fn read_snapshot(
    reader: &mut dyn GitHubReader,
    context: &PrContext,
    include_pending_history: bool,
    _allow_draft: bool,
) -> Result<Value, QueryFailure> {
    let facts = reader.pull_request(context)?;
    if facts.state == "MERGED" || facts.merged_at.is_some() {
        return Ok(json!({"kind":"merged","context":context,"facts":facts}));
    }
    if facts.state == "CLOSED" {
        return Ok(json!({"kind":"closed","context":context,"facts":facts}));
    }
    let threads = resolve_review_threads(reader, context)?;
    let checks = resolve_checks(reader, context)?;
    let failed: Vec<_> = checks
        .checks
        .iter()
        .filter(|c| c.kind == "failed")
        .cloned()
        .collect();
    let pending: Vec<_> = checks
        .checks
        .iter()
        .filter(|c| c.kind == "pending")
        .cloned()
        .collect();
    let ci = if failed.is_empty() && !pending.is_empty() && !include_pending_history {
        json!({"kind":"ci-pending","source":checks.source,"all":checks.checks,"failed":[],"pending":pending,"hadPreviousPassingCi":false})
    } else {
        let commits = reader.commit_rollups(context)?;
        let head_state = facts.head_ref_oid.as_deref().and_then(|oid| {
            commits
                .iter()
                .find(|c| c.oid == oid)
                .and_then(|c| c.state.as_deref())
        });
        let had_prev = commits.iter().any(|c| {
            facts.head_ref_oid.as_deref() != Some(c.oid.as_str())
                && c.state.as_deref() == Some("SUCCESS")
        });
        let gh = assess_github_merge(&facts.merge_state_status, head_state);
        if !failed.is_empty() {
            json!({"kind":"ci-failing","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":failed,"pending":pending,"github":gh})
        } else if gh.kind == "refused" {
            json!({"kind":"ci-github-rejected","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":[],"pending":pending,"github":gh})
        } else if !pending.is_empty() {
            json!({"kind":"ci-pending","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":[],"pending":pending})
        } else {
            json!({"kind":"ci-clean","source":checks.source,"all":checks.checks,"hadPreviousPassingCi":had_prev,"failed":[],"pending":[],"github":gh})
        }
    };
    let auto_running = checks.checks.iter().any(|c| {
        c.kind == "pending"
            && AUTOMATION_TOKENS
                .iter()
                .any(|t| c.name.to_ascii_lowercase().contains(t))
    });
    Ok(
        json!({"kind":"open","context":context,"facts":facts,"threads":threads,"ci":ci,"reviewAutomationRunning":auto_running}),
    )
}
fn conflict_blocker(row: &Value) -> Option<Value> {
    (row["kind"] == "open"
        && (row["facts"]["mergeable"] == "CONFLICTING"
            || matches!(
                row["facts"]["mergeStateStatus"].as_str(),
                Some("DIRTY" | "CONFLICTING")
            )))
    .then(|| json!({"kind":"merge-conflicts","pr":row["context"],"facts":row["facts"]}))
}
fn thread_blocker(row: &Value) -> Option<Value> {
    (row["kind"] == "open" && row["threads"].as_array().is_some_and(|a| !a.is_empty()))
        .then(|| json!({"kind":"review-threads","pr":row["context"],"threads":row["threads"]}))
}
fn ci_blocker(row: &Value) -> Option<Value> {
    (row["kind"] == "open"
        && matches!(
            row["ci"]["kind"].as_str(),
            Some("ci-failing" | "ci-github-rejected")
        ))
    .then(|| json!({"kind":"failing-checks","pr":row["context"],"ci":row["ci"]}))
}
fn gate_reason(row: &Value, allow_draft: bool) -> Option<&'static str> {
    if row["kind"] == "merged" {
        return None;
    }
    if row["kind"] == "closed" {
        return Some("closed-without-merge");
    }
    if row["facts"]["isDraft"] == true && !allow_draft {
        return Some("draft-pr");
    }
    (row["facts"]["reviewDecision"] == "CHANGES_REQUESTED").then_some("changes-requested")
}
fn gate_blocker(row: &Value, allow_draft: bool) -> Option<Value> {
    let reason = gate_reason(row, allow_draft)?;
    if reason == "draft-pr" && row["kind"] == "open" && row["ci"]["kind"] == "ci-pending" {
        return None;
    }
    Some(json!({"kind":"merge-gate","pr":row["context"],"reason":reason}))
}
fn ready_contrib(row: &Value, allow_draft: bool) -> Option<Value> {
    if row["kind"] == "merged" {
        return Some(
            json!({"kind":"merged-pr","context":row["context"],"mergedAt":row["facts"]["mergedAt"]}),
        );
    }
    if row["kind"] != "open"
        || row["ci"]["kind"] != "ci-clean"
        || row["threads"].as_array().is_none_or(|a| !a.is_empty())
        || conflict_blocker(row).is_some()
        || gate_reason(row, allow_draft).is_some()
    {
        return None;
    }
    let draft = if row["facts"]["isDraft"] == true {
        "draft-allowed"
    } else {
        "not-draft"
    };
    Some(
        json!({"kind":"ready-pr","context":row["context"],"proof":{"mergeability":"clear","threads":[],"ci":row["ci"],"gate":{"state":"OPEN","reviewDecision":row["facts"]["reviewDecision"],"draft":draft}}}),
    )
}
pub fn classify_pr(row: &Value, allow_draft: bool) -> Value {
    for b in [
        conflict_blocker(row),
        thread_blocker(row),
        ci_blocker(row),
        gate_blocker(row, allow_draft),
    ] {
        if let Some(blocker) = b {
            return json!({"kind":"blocker","blocker":blocker});
        }
    }
    if row["kind"] == "open" && row["ci"]["kind"] == "ci-pending" {
        return json!({"kind":"waiting","frontier":row["context"],"pending":row["ci"]["pending"]});
    }
    let pr = ready_contrib(row, allow_draft).unwrap_or_else(|| json!({"kind":"unknown"}));
    let kind = if pr["kind"] == "merged-pr" {
        "merged"
    } else {
        "ready"
    };
    json!({"kind":kind,"pr":pr})
}
pub fn select_tier_major_stack_decision(rows: &[Value], allow_draft: bool) -> Value {
    for tier in [conflict_blocker, thread_blocker, ci_blocker] {
        for r in rows {
            if let Some(b) = tier(r) {
                return json!({"kind":"blocker","blocker":b});
            }
        }
    }
    for r in rows {
        if let Some(b) = gate_blocker(r, allow_draft) {
            return json!({"kind":"blocker","blocker":b});
        }
    }
    for r in rows {
        if r["kind"] == "open" && r["ci"]["kind"] == "ci-pending" {
            return json!({"kind":"waiting","frontier":r["context"],"pending":r["ci"]["pending"]});
        }
    }
    let prs: Vec<_> = rows
        .iter()
        .filter_map(|r| ready_contrib(r, allow_draft))
        .collect();
    json!({"kind":"clear","prs":prs})
}
pub fn query_backoff_seconds(interval: f64, failures: usize) -> f64 {
    (interval.max(60.0) * 2.0_f64.powi(failures.saturating_sub(1) as i32)).min(300.0)
}
pub fn create_queue_state(queue: Vec<PrContext>, now: f64) -> QueueState {
    QueueState {
        work: Some(QueueWork::WholeStackSweep(queue.clone())),
        queue,
        snapshots: BTreeMap::new(),
        next_sweep_at: now,
        frontier: None,
        last_wait_key: None,
        started_at: now,
    }
}
fn ordered_rows(s: &QueueState) -> Vec<Value> {
    s.queue
        .iter()
        .filter_map(|c| s.snapshots.get(&c.number).cloned())
        .collect()
}
fn active_rows(s: &QueueState) -> Vec<Value> {
    ordered_rows(s)
        .into_iter()
        .filter(|r| r["kind"] != "merged")
        .collect()
}
pub fn plan_queue(mut state: QueueState, now: f64) -> QueueState {
    if state.work.is_some() {
        return state;
    }
    if state.snapshots.is_empty() || now >= state.next_sweep_at {
        let rem: Vec<_> = state
            .queue
            .iter()
            .filter(|c| {
                state
                    .snapshots
                    .get(&c.number)
                    .is_none_or(|r| r["kind"] != "merged")
            })
            .cloned()
            .collect();
        if !rem.is_empty() {
            state.work = Some(QueueWork::WholeStackSweep(rem));
            return state;
        }
    }
    if let Some(row) = active_rows(&state).first() {
        if let Ok(front) = serde_json::from_value::<PrContext>(row["context"].clone()) {
            state.work = Some(QueueWork::FrontierPoll(front));
        }
    }
    state
}
pub fn apply_queue_snapshot(
    mut state: QueueState,
    snapshot: Value,
    now: f64,
    opts: &PollingOptions,
) -> Result<(QueueState, Option<Vec<Value>>), String> {
    let work = state
        .work
        .take()
        .ok_or_else(|| "queue has no read in flight".to_owned())?;
    let num = snapshot["context"]["number"]
        .as_u64()
        .ok_or_else(|| "missing snapshot pr number".to_owned())?;
    state.snapshots.insert(num, snapshot);
    match work {
        QueueWork::FrontierPoll(_) => Ok((state, None)),
        QueueWork::WholeStackSweep(rem) => {
            if rem.first().map(|c| c.number) != Some(num) {
                return Err("snapshot does not match sweep head".into());
            }
            if rem.len() > 1 {
                state.work = Some(QueueWork::WholeStackSweep(rem[1..].to_vec()));
                return Ok((state, None));
            }
            let rows = ordered_rows(&state);
            if rows.len() != state.queue.len() {
                return Err("sweep completed without every snapshot".into());
            }
            state.next_sweep_at = now + opts.sweep_interval;
            Ok((state, Some(rows)))
        }
    }
}
fn deadline_passed(started: f64, opts: &PollingOptions, now: f64) -> bool {
    opts.timeout > 0.0 && now - started >= opts.timeout
}
pub fn evaluate_queue(state: &QueueState, now: f64, opts: &PollingOptions) -> Value {
    let active = active_rows(state);
    if active.is_empty() {
        let merged: Vec<_> = ordered_rows(state).into_iter().filter(|r| r["kind"] == "merged")
            .map(|r| json!({"kind":"merged-pr","context":r["context"],"mergedAt":r["facts"]["mergedAt"]})).collect();
        return json!({"kind":"complete","merged":merged});
    }
    let decision = select_tier_major_stack_decision(&active, opts.allow_draft);
    if decision["kind"] == "blocker" {
        return json!({"kind":"blocker","blocker":decision["blocker"]});
    }
    let frontier = &active[0]["context"];
    let fnum = frontier["number"].as_u64().unwrap_or(0);
    if let Some(prev) = &state.frontier {
        if prev.number != fnum {
            return json!({"kind":"advance","merged":prev,"frontier":frontier,"remaining":active.len()});
        }
    }
    if deadline_passed(state.started_at, opts, now) {
        return json!({"kind":"timeout","frontier":frontier,"unmergedCount":active.len()});
    }
    let pending = (active[0]["kind"] == "open" && active[0]["ci"]["kind"] == "ci-pending")
        .then(|| active[0]["ci"]["pending"].clone());
    let (reason, key) = match pending {
        Some(p) => {
            let len = p.as_array().map_or(0, Vec::len);
            (
                json!({"kind":"pending-checks","pending":p}),
                format!("pending:{fnum}:{len}"),
            )
        }
        None => (
            json!({"kind":"merge-queue","unmergedCount":active.len()}),
            format!("queue:{fnum}:{}", active.len()),
        ),
    };
    let emit = state.last_wait_key.as_deref() != Some(key.as_str());
    json!({"kind":"waiting","frontier":frontier,"reason":reason,"emit":emit,"lastWaitKey":key})
}
pub(crate) fn stamp(clock: &dyn WatchClock, seq: &mut u64, mode: &str, mut body: Value) -> Value {
    *seq += 1;
    if let Some(m) = body.as_object_mut() {
        m.insert("schemaVersion".into(), json!(1));
        m.insert("sequence".into(), json!(*seq));
        m.insert("observedAt".into(), json!(clock.observed_at()));
        m.insert("mode".into(), json!(mode));
    }
    body
}
pub(crate) fn status_query_verdict(
    clock: &dyn WatchClock,
    seq: &mut u64,
    mode: &str,
    failures: usize,
    failure: &QueryFailure,
) -> Value {
    stamp(
        clock,
        seq,
        mode,
        json!({"kind":"BLOCKER","terminal":true,"exitCode":7,"blocker":{"kind":"status-query","failures":failures,"failure":failure}}),
    )
}
fn blocker_verdict(clock: &dyn WatchClock, seq: &mut u64, mode: &str, blocker: Value) -> Value {
    let exit = match blocker["kind"].as_str() {
        Some("merge-conflicts") => 2,
        Some("review-threads") => 3,
        Some("failing-checks") => 4,
        _ => 6,
    };
    stamp(
        clock,
        seq,
        mode,
        json!({"kind":"BLOCKER","terminal":true,"exitCode":exit,"blocker":blocker}),
    )
}
fn capped_sleep(
    clock: &mut dyn WatchClock,
    started: f64,
    opts: &PollingOptions,
    secs: f64,
) -> Result<(), String> {
    let d = if opts.timeout > 0.0 {
        secs.min((opts.timeout - (clock.now() - started)).max(0.0))
    } else {
        secs
    };
    clock.sleep(d)
}

fn retry_query(
    f: &QueryFailure,
    failures: usize,
    opts: &PollingOptions,
    started: f64,
    clock: &mut dyn WatchClock,
    emit: &mut dyn FnMut(Value),
    seq: &mut u64,
    mode: &str,
) -> Result<Option<Value>, String> {
    if !f.retryable || failures >= opts.max_query_errors {
        return Ok(Some(status_query_verdict(clock, seq, mode, failures, f)));
    }
    let mut retry = query_backoff_seconds(opts.interval, failures);
    if f.code == Some(429) {
        if let Some(header) = &f.raw_value {
            let Ok(seconds) = header.parse::<u64>() else {
                return Ok(Some(status_query_verdict(clock, seq, mode, failures, f)));
            };
            retry = retry.max(seconds as f64);
        }
    }
    emit(stamp(
        clock,
        seq,
        mode,
        json!({"kind":"RETRY","terminal":false,"failure":f,"consecutiveFailures":failures,"retryInSeconds":retry}),
    ));
    if !deadline_passed(started, opts, clock.now()) {
        capped_sleep(clock, started, opts, retry)?;
    }
    Ok(deadline_passed(started,opts,clock.now()).then(|| stamp(clock,seq,mode,json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"status-unavailable","failure":f}}))))
}
pub fn run_simple(
    reader: &mut dyn GitHubReader,
    clock: &mut dyn WatchClock,
    emit: &mut dyn FnMut(Value),
    contexts: &[PrContext],
    mode: &str,
    status_only: bool,
    opts: &PollingOptions,
) -> Result<Value, String> {
    let (started, mut seq, mut failures) = (clock.now(), 0_u64, 0_usize);
    loop {
        let step = (|| -> Result<Vec<Value>, QueryFailure> {
            contexts
                .iter()
                .map(|c| read_snapshot(reader, c, true, opts.allow_draft))
                .collect()
        })();
        let rows = match step {
            Ok(r) => {
                failures = 0;
                r
            }
            Err(f) => {
                failures += 1;
                if let Some(verdict) =
                    retry_query(&f, failures, opts, started, clock, emit, &mut seq, mode)?
                {
                    return Ok(verdict);
                }
                continue;
            }
        };
        if status_only {
            return Ok(stamp(
                clock,
                &mut seq,
                mode,
                json!({"kind":"STATUS","terminal":true,"exitCode":0,"reason":"status-only","rows":rows}),
            ));
        }
        if mode == "stack" {
            emit(stamp(
                clock,
                &mut seq,
                mode,
                json!({"kind":"STATUS","terminal":false,"reason":"poll","rows":rows}),
            ));
        }
        let dec = if mode == "single" {
            classify_pr(&rows[0], opts.allow_draft)
        } else {
            select_tier_major_stack_decision(&rows, opts.allow_draft)
        };
        match dec["kind"].as_str() {
            Some("blocker") => {
                return Ok(blocker_verdict(
                    clock,
                    &mut seq,
                    mode,
                    dec["blocker"].clone(),
                ))
            }
            Some("ready" | "merged") => {
                return Ok(stamp(
                    clock,
                    &mut seq,
                    mode,
                    json!({"kind":"READY","terminal":true,"exitCode":0,"scope":{"kind":"single","pr":dec["pr"]}}),
                ))
            }
            Some("clear") => {
                return Ok(stamp(
                    clock,
                    &mut seq,
                    mode,
                    json!({"kind":"READY","terminal":true,"exitCode":0,"scope":{"kind":"stack","prs":dec["prs"]}}),
                ))
            }
            _ => {
                emit(stamp(
                    clock,
                    &mut seq,
                    mode,
                    json!({"kind":"WAITING","terminal":false,"frontier":dec["frontier"],"reason":{"kind":"pending-checks","pending":dec["pending"]}}),
                ));
                if deadline_passed(started, opts, clock.now()) {
                    return Ok(stamp(
                        clock,
                        &mut seq,
                        mode,
                        json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"pending-checks","pending":dec["pending"]}}),
                    ));
                }
                capped_sleep(clock, started, opts, opts.interval)?;
            }
        }
    }
}
pub fn run_queued(
    reader: &mut dyn GitHubReader,
    clock: &mut dyn WatchClock,
    emit: &mut dyn FnMut(Value),
    contexts: &[PrContext],
    opts: &PollingOptions,
) -> Result<Value, String> {
    let (started, mut seq, mut failures) = (clock.now(), 0_u64, 0_usize);
    let mut state = create_queue_state(contexts.to_vec(), started);
    emit(stamp(
        clock,
        &mut seq,
        "queued-stack",
        json!({"kind":"QUEUE","terminal":false,"queue":contexts}),
    ));
    loop {
        state = plan_queue(state, clock.now());
        let Some(work) = state.work.clone() else {
            let ev = evaluate_queue(&state, clock.now(), opts);
            return Ok(stamp(
                clock,
                &mut seq,
                "queued-stack",
                json!({"kind":"COMPLETE","terminal":true,"exitCode":0,"queue":state.queue,"merged":ev["merged"]}),
            ));
        };
        let target = match &work {
            QueueWork::WholeStackSweep(r) => &r[0],
            QueueWork::FrontierPoll(f) => f,
        };
        let snap = match read_snapshot(reader, target, false, opts.allow_draft) {
            Ok(s) => {
                failures = 0;
                s
            }
            Err(f) => {
                failures += 1;
                if let Some(verdict) = retry_query(
                    &f,
                    failures,
                    opts,
                    started,
                    clock,
                    emit,
                    &mut seq,
                    "queued-stack",
                )? {
                    return Ok(verdict);
                }
                continue;
            }
        };
        let (next, completed) = apply_queue_snapshot(state, snap, clock.now(), opts)?;
        state = next;
        if let Some(rows) = completed {
            emit(stamp(
                clock,
                &mut seq,
                "queued-stack",
                json!({"kind":"STATUS","terminal":false,"reason":"whole-stack-sweep","rows":rows}),
            ));
        }
        if state.work.is_some() {
            continue;
        }
        let ev = evaluate_queue(&state, clock.now(), opts);
        match ev["kind"].as_str() {
            Some("complete") => {
                return Ok(stamp(
                    clock,
                    &mut seq,
                    "queued-stack",
                    json!({"kind":"COMPLETE","terminal":true,"exitCode":0,"queue":state.queue,"merged":ev["merged"]}),
                ))
            }
            Some("blocker") => {
                return Ok(blocker_verdict(
                    clock,
                    &mut seq,
                    "queued-stack",
                    ev["blocker"].clone(),
                ))
            }
            Some("advance") => {
                state.frontier = serde_json::from_value(ev["frontier"].clone()).ok();
                state.last_wait_key = None;
                emit(stamp(
                    clock,
                    &mut seq,
                    "queued-stack",
                    json!({"kind":"ADVANCE","terminal":false,"merged":ev["merged"],"frontier":ev["frontier"],"remaining":ev["remaining"]}),
                ));
            }
            Some("timeout") => {
                return Ok(stamp(
                    clock,
                    &mut seq,
                    "queued-stack",
                    json!({"kind":"TIMEOUT","terminal":true,"exitCode":5,"reason":{"kind":"queued-stack","frontier":ev["frontier"],"unmergedCount":ev["unmergedCount"]}}),
                ))
            }
            _ => {
                state.frontier = serde_json::from_value(ev["frontier"].clone()).ok();
                state.last_wait_key = ev["lastWaitKey"].as_str().map(str::to_owned);
                if ev["emit"] == true {
                    emit(stamp(
                        clock,
                        &mut seq,
                        "queued-stack",
                        json!({"kind":"WAITING","terminal":false,"frontier":ev["frontier"],"reason":ev["reason"]}),
                    ));
                }
                capped_sleep(clock, started, opts, opts.interval)?;
            }
        }
    }
}
