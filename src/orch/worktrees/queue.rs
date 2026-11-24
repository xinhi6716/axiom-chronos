use super::*;
mod supervise;
pub(in crate::orch) use supervise::supervise_land;
use crate::orch::{parse_map, read_units, validation, Map};
use std::{
    collections::HashMap,
    io::Read,
    sync::atomic::{AtomicU64, Ordering},
};

const CONFLICT_HOLD: &str = "merge_conflict_hold";
const CONFLICT_LIMIT: usize = 3;
const CANDIDATE_REVIEW_FAILED: &str = "candidate_review_failed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Queued,
    Building,
    Gated,
    Merged,
    Conflict,
    Red,
    Withdrawn,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Row {
    v: u32,
    module: String,
    branch: String,
    tip: String,
    candidate_tree: String,
    state: State,
    provenance: Vec<String>,
    pre_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempt_base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    land_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wait_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry: Option<Retry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    candidate_verdict: Option<Value>,
}

fn rows(store: &Path) -> Res<Vec<Row>> {
    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .open(store.join("merge-queue.jsonl"))
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(io(e)),
    };
    let mut data = Vec::new();
    file.read_to_end(&mut data).map_err(io)?;
    let complete = data
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |end| end + 1);
    let history = data[..complete]
        .split_inclusive(|&byte| byte == b'\n')
        .enumerate()
        .map(|(i, line)| {
            let row: Row = serde_json::from_slice(line)
                .map_err(|e| Failure::new("queue_invalid", format!("line {}: {e}", i + 1)))?;
            if row.v != 1
                || !oid(&row.tip)
                || !oid(&row.candidate_tree)
                || !oid(&row.pre_ref)
                || row.attempt_base.as_deref().is_some_and(|base| !oid(base))
                || row.land_commit.as_deref().is_some_and(|c| !oid(c))
                || row.provenance.iter().any(|c| !oid(c))
            {
                return Err(Failure::new(
                    "queue_invalid",
                    format!("invalid v1 row on line {}", i + 1),
                ));
            }
            Ok(row)
        })
        .collect::<Res<Vec<_>>>()?;
    if complete < data.len() {
        file.set_len(u64::try_from(complete).map_err(io)?)
            .map_err(io)?;
        file.sync_data().map_err(io)?;
    }
    Ok(history)
}

fn record(store: &Path, row: &Row) -> Res<Value> {
    let value = serde_json::to_value(row).map_err(io)?;
    append(&store.join("merge-queue.jsonl"), &value)?;
    Ok(value)
}

mod recovery;
mod retry;
mod review;
use recovery::{landing_ref, reconcile, record_after, wait_event};
use retry::{close_deferred, Retry};

fn modules(store: &Path) -> Res<Map> {
    match crate::base::read_view::read_to_string(store.join("modules.md")) {
        Ok(text) => parse_map(&text).map_err(|e| Failure::new("invalid_map", e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Failure::new(
            "map_missing",
            "modules.md is required to gate dependants",
        )),
        Err(e) => Err(io(e)),
    }
}

fn red_kind(row: &Row) -> Option<&str> {
    if row.state != State::Red {
        return None;
    }
    row.reason
        .as_deref()
        .and_then(|reason| reason.split_once(": "))
        .map(|(kind, _)| kind)
}

fn rejected(row: &Row) -> bool {
    red_kind(row).is_some_and(|kind| {
        matches!(kind, "build_red" | "gate_red" | CANDIDATE_MOVED | CANDIDATE_REVIEW_FAILED)
            || registry_rejected(kind)
    })
}

fn registry_rejected(kind: &str) -> bool {
    matches!(kind, "registry_conflict" | "registry_invalid")
}

pub fn enqueue(
    store: &Path,
    repo: &Path,
    module: &str,
    branch: &str,
    provenance: &[String],
) -> Res<Value> {
    enqueue_candidate(store, repo, module, branch, provenance, false)
}

fn enqueue_candidate(
    store: &Path,
    repo: &Path,
    module: &str,
    branch: &str,
    provenance: &[String],
    automatic: bool,
) -> Res<Value> {
    base::require_slug("module", module)?;
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    let mut history = rows(store)?;
    reconcile(store, repo, &ctx, &mut history)?;
    let reference = candidate_ref(repo, branch)?;
    require_direct_ref(repo, &reference, "integration_ref")?;
    require_direct_ref(repo, &ctx.integration, "integration_ref")?;
    let tip = commit(repo, &reference)?;
    let units = read_units(store)?;
    for unit in units.iter().filter(|unit| unit.track == module && unit.superseded_by().is_none() && !unit.brief.is_empty()) {
        if crate::orch::unit_kind(&crate::orch::unit_brief(store, &unit.id)?) == Some("prototype") {
            return Err(Failure::new("prototype_not_mergeable", format!("prototype {0} is confined to scratch", unit.id)));
        }
    }
    let unit = units
        .iter()
        .find(|u| u.track == module && u.state == "verified" && u.branch == branch && u.sha == tip
            && u.superseded_by().is_none())
        .ok_or_else(|| Failure::new(
            "candidate_unverified",
            "verified unit must name the exact branch tip",
        ))?;
    if provenance.last() != Some(&tip) || provenance.iter().any(|c| !oid(c)) {
        return Err(Failure::new(
            "candidate_provenance",
            "provenance must end with the verified commit",
        ));
    }
    for pair in provenance.windows(2) {
        if pair[0] == pair[1] || !ancestor(repo, &pair[0], &pair[1])? {
            return Err(Failure::new(
                "candidate_provenance",
                "unit commits are not ordered",
            ));
        }
    }
    if !modules(store)?.modules.iter().any(|m| m.id == module) {
        return Err(Failure::new(
            "not_found",
            format!("module {module} is not in the map"),
        ));
    }
    let previous = history
        .iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch);
    if let Some(existing) = previous.filter(|r| {
            r.tip == tip && (automatic || r.state != State::Withdrawn)
                && red_kind(r) != Some(CANDIDATE_MOVED)
        })
    {
        return serde_json::to_value(existing).map_err(io);
    }
    let pre_ref = ctx.head(repo)?;
    let writer = Ledger::open(&ctx.home)?.get(&writer_path(store, &unit.id))?;
    let attempt_base = match writer.as_ref().filter(|entry| entry.meta["engine_created"] == true) {
        Some(entry) => entry.meta["writer_base"].as_str().filter(|base| oid(base))
            .ok_or_else(|| Failure::new("registry_base", "the writer has no valid original attempt base"))?,
        None => &pre_ref,
    };
    let row = Row {
        v: 1,
        module: module.into(),
        branch: branch.into(),
        candidate_tree: git(repo, &["rev-parse", &format!("{tip}^{{tree}}")])?,
        tip,
        state: State::Queued,
        provenance: provenance.to_vec(),
        attempt_base: Some(attempt_base.to_owned()),
        pre_ref,
        land_commit: None,
        reason: None,
        wait_id: None,
        retry: None,
        candidate_verdict: None,
    };
    if let Some(previous) = previous {
        close_deferred(store, previous)?;
    }
    record_after(store, &history, &row)
}

pub fn withdraw(store: &Path, repo: &Path, module: &str, branch: &str) -> Res<Value> {
    base::require_slug("module", module)?;
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    let mut history = rows(store)?;
    reconcile(store, repo, &ctx, &mut history)?;
    let mut row = history
        .iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch)
        .cloned()
        .ok_or_else(|| Failure::new("not_found", format!("no queued row for {module} {branch}")))?;
    match row.state {
        State::Merged => {
            return Err(Failure::new(
                "withdraw_merged",
                "a merged branch cannot be withdrawn",
            ))
        }
        State::Withdrawn => return serde_json::to_value(row).map_err(io),
        _ => {}
    }
    row.state = State::Withdrawn;
    row.reason = Some("withdrawn".into());
    close_deferred(store, &row)?;
    row.wait_id = None;
    row.retry = None;
    record_after(store, &history, &row)
}

pub(crate) fn land_policy(store: &Path) -> Res<Option<bool>> {
    match fs::read(store.join("merge-policy.json")) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(io)?["land"]
            .as_bool()
            .map(Some)
            .ok_or_else(|| {
                Failure::new(
                    "queue_invalid",
                    "merge-policy.json must have a boolean land field",
                )
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}

fn conflict_count(history: &[Row], row: &Row) -> usize {
    history
        .iter()
        .filter(|r| {
            r.module == row.module
                && r.branch == row.branch
                && r.tip == row.tip
                && r.state == State::Conflict
        })
        .count()
}

fn retire_held(store: &Path, repo: &Path, history: &mut Vec<Row>, land: bool) -> Res<()> {
    let latest: HashMap<_, _> = history
        .iter()
        .enumerate()
        .map(|(index, row)| ((&row.module, &row.branch), index))
        .collect();
    let mut retired = Vec::new();
    for (index, row) in history.iter().enumerate() {
        if latest[&(&row.module, &row.branch)] != index
            || !(row.state == State::Conflict || (!land && row.state == State::Gated))
        {
            continue;
        }
        let reference = candidate_ref(repo, &row.branch)?;
        match require_candidate_tip(repo, &reference, &row.tip) {
            Ok(()) => {}
            Err(error) if error.kind == CANDIDATE_MOVED => {
                close_deferred(store, row)?;
                let retired_row = moved(row.clone(), &error);
                record_after(store, history, &retired_row)?;
                retired.push(retired_row);
            }
            Err(error) => return Err(error),
        }
    }
    history.extend(retired);
    Ok(())
}

fn next_row(
    store: &Path,
    repo: &Path,
    current: &str,
    history: &[Row],
    land: bool,
    automatic: bool,
    now_ms: i64,
) -> Res<Option<Row>> {
    let map = modules(store)?;
    for (index, row) in history.iter().enumerate() {
        if history[index + 1..]
            .iter()
            .any(|r| r.module == row.module && r.branch == row.branch)
        {
            continue;
        }
        let runnable = match row.state {
            State::Queued | State::Building => true,
            State::Red => !rejected(row) || (row.pre_ref != current && red_kind(row)
                .is_some_and(|kind| kind == CANDIDATE_REVIEW_FAILED || registry_rejected(kind))),
            State::Gated => land,
            State::Conflict => {
                conflict_count(history, row) < CONFLICT_LIMIT && row.pre_ref != current
            }
            State::Merged | State::Withdrawn => false,
        };
        if !runnable {
            continue;
        }
        if let Some(retry) = row.retry.as_ref().filter(|_| automatic) {
            if !retry.ready(store, current, row, now_ms)? {
                continue;
            }
        }
        let deps = map
            .modules
            .iter()
            .find(|m| m.id == row.module)
            .ok_or_else(|| {
                Failure::new(
                    "not_found",
                    format!("module {} is not in the map", row.module),
                )
            })?
            .depends
            .as_slice();
        let mut ready = true;
        for dep in deps {
            let latest: HashMap<_, _> = history
                .iter()
                .filter(|r| r.module == *dep)
                .map(|r| (&r.branch, r))
                .collect();
            let mut landed = false;
            for previous in latest.into_values() {
                match (previous.state, &previous.land_commit) {
                    (State::Merged, Some(sha)) if ancestor(repo, sha, current)? => landed = true,
                    (State::Withdrawn, _) => {}
                    _ if rejected(previous) => {}
                    _ => ready = false,
                }
            }
            ready &= landed;
        }
        if ready {
            return Ok(Some(row.clone()));
        }
    }
    Ok(None)
}

pub fn merge_next(store: &Path, repo: &Path) -> Res<Option<Value>> {
    merge_next_observed(store, repo, false)
}

fn merge_next_observed(store: &Path, repo: &Path, automatic: bool) -> Res<Option<Value>> {
    with_os_space(|space| {
        merge_in_space(
            store,
            repo,
            &|path, _| {
                let target = validation::lane_target(0)?;
                fs::create_dir_all(&target).map_err(io)?;
                let _lock = lock(&target.join("axiom-merge.lock"), "lane_busy")?;
                cargo_check(path, &target, space)
            },
            None,
            space,
            automatic,
            base::clock::wall_ms,
        )
    })
}

struct Checkout<'a> {
    ctx: &'a Context,
    repo: &'a Path,
    path: PathBuf,
    identity: String,
    storage: Ledger,
    lease: Option<Lease>,
}

impl<'a> Checkout<'a> {
    fn new(ctx: &'a Context, store: &Path, repo: &'a Path, current: &str) -> Res<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let store = ledger::normalize(store);
        let (parent, identity) = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("merge-{}-{n}", std::process::id());
            let path = store.join(&name);
            match fs::create_dir(&path) {
                Ok(()) => {
                    break (
                        path,
                        format!("axiom-{name}-{}", base::locks::process_start_id()),
                    )
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(e)),
            }
        };
        let path = parent.join("checkout");
        let storage = Ledger::open(&ctx.home)?;
        let lease = storage.lease(&path)?;
        storage.register(
            &path,
            crate::storage::Class::Worktree,
            &ctx.owner,
            json!({"validation_checkout_id": identity, "engine_created": false}),
        )?;
        let checkout = Self {
            ctx,
            repo,
            path,
            identity,
            storage,
            lease: Some(lease),
        };
        worktree_cmd(
            repo,
            &[
                "worktree",
                "add",
                "--detach",
                "--lock",
                "--reason",
                &checkout.identity,
                "--",
            ],
            &checkout.path,
            &[current],
        )?;
        worktree::register_engine(&ctx.home, &checkout.path, &ctx.owner)?
            .ok_or_else(|| Failure::new("git", "validation checkout is not a linked worktree"))?;
        Ok(checkout)
    }
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        if let Some(store) = self.path.parent().and_then(Path::parent) {
            let witness = store.join("candidate-fail-before-checkout-drop");
            if witness.is_file() {
                let journal = fs::read(store.join("merge-queue.jsonl")).unwrap();
                fs::write(witness, journal).unwrap();
            }
        }
        drop(self.lease.take());
        if let Err(e) = worktree::remove_validation_checkout(
            &self.ctx.common,
            &self.storage,
            self.repo,
            &self.path,
            Some(&self.identity),
        ) {
            eprintln!("merge checkout {}: {e}", self.path.display());
        }
    }
}

fn sweep_checkouts(ctx: &Context, store: &Path, repo: &Path) -> Res<()> {
    let storage = Ledger::open(&ctx.home)?;
    for entry in fs::read_dir(ledger::normalize(store)).map_err(io)? {
        let entry = entry.map_err(io)?;
        if !entry.file_type().map_err(io)?.is_dir()
            || !worktree::validation_checkout_parent(&entry.file_name())
        {
            continue;
        }
        let path = entry.path().join("checkout");
        if ledger::normalize(&path) != path {
            continue;
        }
        if let Some(row) = storage.get(&path)?.filter(|row| {
            row.owner == ctx.owner
                && row.class == crate::storage::Class::Worktree
                && row.state == EntryState::Present
                && (row.meta["engine_created"] == true
                    || row.meta["validation_checkout_id"].is_string())
        }) {
            worktree::remove_validation_checkout(
                &ctx.common,
                &storage,
                repo,
                &path,
                row.meta["validation_checkout_id"].as_str(),
            )?;
        }
    }
    Ok(())
}

pub fn merge_next_with(
    store: &Path,
    repo: &Path,
    build: &dyn Fn(&Path, &str) -> Res<()>,
    gate: &dyn Fn(&Path, &Path, &str) -> Res<()>,
) -> Res<Option<Value>> {
    with_os_space(|space| merge_next_space(store, repo, build, gate, space))
}

pub fn merge_next_space(
    store: &Path,
    repo: &Path,
    build: &dyn Fn(&Path, &str) -> Res<()>,
    gate: &dyn Fn(&Path, &Path, &str) -> Res<()>,
    space: &Space,
) -> Res<Option<Value>> {
    merge_in_space(store, repo, build, Some(gate), space, false, base::clock::wall_ms)
}

fn merge_in_space(
    store: &Path,
    repo: &Path,
    build: &dyn Fn(&Path, &str) -> Res<()>,
    gate: Option<&dyn Fn(&Path, &Path, &str) -> Res<()>>,
    space: &Space,
    automatic: bool,
    now_ms: impl Fn() -> i64,
) -> Res<Option<Value>> {
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    let mut history = rows(store)?;
    let recovered = reconcile(store, repo, &ctx, &mut history)?;
    sweep_checkouts(&ctx, store, repo)?;
    if recovered.is_some() {
        return Ok(recovered);
    }
    if history.is_empty() {
        return Ok(None);
    }
    require_direct_ref(repo, &ctx.integration, "integration_ref")?;
    let current = ctx.head(repo)?;
    let land = land_policy(store)?.unwrap_or(true);
    retire_held(store, repo, &mut history, land)?;
    let Some(mut row) = next_row(store, repo, &current, &history, land, automatic, now_ms())? else {
        return Ok(None);
    };
    let reference = candidate_ref(repo, &row.branch)?;
    if let Err(error) = require_candidate_tip(repo, &reference, &row.tip) {
        close_deferred(store, &row)?;
        if automatic {
            supervise::record_blocked(store, &row.module, &row.branch, &row.tip, &error)?;
        }
        return finish_merge(store, &history, row, Err(error));
    }
    if let Err(error) = disk(space, store) {
        if automatic {
            supervise::record_blocked(store, &row.module, &row.branch, &row.tip, &error)?;
        }
        return Err(error);
    }
    let previous_retry = row.retry.take();
    let resuming = previous_retry.is_some();
    let previous_retry = previous_retry.filter(|_| row.pre_ref == current);
    let inputs = (automatic || resuming).then(|| Retry::inputs(store)).transpose()?;
    static NEXT_WAIT: AtomicU64 = AtomicU64::new(0);
    let existing = row.wait_id.take().filter(|_| resuming);
    let id = existing.clone().unwrap_or_else(|| format!(
        "merge-{}-{}-{}",
        std::process::id(),
        base::locks::process_start_id(),
        NEXT_WAIT.fetch_add(1, Ordering::Relaxed)
    ));
    let attempt_base = row.attempt_base.clone().or_else(|| history.iter().rev()
        .find(|queued| queued.state == State::Queued && queued.module == row.module
            && queued.branch == row.branch && queued.tip == row.tip)
        .map(|queued| queued.pre_ref.clone()))
        .ok_or_else(|| Failure::new("registry_base", "queue has no original candidate base"))?;
    row.state = State::Building;
    row.pre_ref = current;
    row.reason = None;
    row.land_commit = None;
    row.candidate_verdict = None;
    row.wait_id = Some(id.clone());
    record(store, &row)?;
    if existing.is_none() {
        wait_event(store, &row, &id, "wait_started")?;
    }

    let mut rejection = None;
    let result: Res<()> = (|| {
        let checkout = Checkout::new(&ctx, store, repo, &row.pre_ref)?;
        let result: Res<String> = (|| {
            merge(&checkout.path, &row.tip)?;
            let head = commit(&checkout.path, "HEAD")?;
            row.candidate_tree = git(&checkout.path, &["rev-parse", "HEAD^{tree}"])?;
            review::require_unrejected_tree(&history, &mut row)?;
            disk(space, &checkout.path)?;
            build(&checkout.path, &row.candidate_tree)?;
            clean_checkout(&checkout.path, &head)?;
            crate::orch::hooks::check_registry_candidate(&checkout.path, &attempt_base)?;
            if attempt_base != row.pre_ref {
                crate::orch::hooks::check_registry_candidate(&checkout.path, &row.pre_ref)?;
            }
            if let Some(gate) = gate {
                gate(store, &checkout.path, &row.candidate_tree)?;
            } else {
                review::check(&ctx, store, &checkout.path, &head, &mut row)?;
                validation::integration_gate(store, &checkout.path, &row.candidate_tree)?;
            }
            clean_checkout(&checkout.path, &head)?;
            Ok(head)
        })();
        let head = match result {
            Ok(head) => head,
            Err(e) => {
                row.state = match e.kind.as_str() {
                    "merge_conflict" => State::Conflict,
                    "build_red" | "gate_red" | CANDIDATE_REVIEW_FAILED => State::Red,
                    _ => return Err(e),
                };
                let kind = if row.state == State::Conflict
                    && conflict_count(&history, &row) >= CONFLICT_LIMIT - 1
                {
                    CONFLICT_HOLD
                } else {
                    &e.kind
                };
                row.reason = Some(format!("{kind}: {}", e.message));
                if e.kind == CANDIDATE_REVIEW_FAILED {
                    rejection = Some(record_after(store, &history, &row));
                }
                return Ok(());
            }
        };
        row.state = State::Gated;
        if !land {
            require_candidate_tip(repo, &reference, &row.tip)?;
            return Ok(());
        }
        let listed = git(repo, &["worktree", "list", "--porcelain"])?;
        if listed
            .lines()
            .any(|line| line.strip_prefix("branch ") == Some(&ctx.integration))
        {
            return Err(Failure::new(
                "integration_checked_out",
                "integration ref is checked out; refusing to move it",
            ));
        }
        row.land_commit = Some(head.clone());
        git(
            repo,
            &["update-ref", "--no-deref", &landing_ref(&ctx), &head],
        )?;
        record(store, &row)?;
        advance(
            repo,
            &ctx.integration,
            &reference,
            &row.tip,
            &row.pre_ref,
            &head,
        )?;
        if commit(repo, &ctx.integration)? != head {
            return Err(Failure::new(
                "integration_moved",
                "integration changed after landing",
            ));
        }
        row.state = State::Merged;
        Ok(())
    })();
    let rejection = rejection.transpose()?;
    if let (Some(inputs), Err(error)) = (inputs, result.as_ref()) {
        if error.kind != CANDIDATE_MOVED && !registry_rejected(&error.kind) {
            if row.land_commit.is_none() {
                row.state = State::Building;
            }
            row.retry = Some(Retry::after_failure(inputs, now_ms(), previous_retry.as_ref()));
            record(store, &row)?;
        }
    }
    if row.retry.is_none() {
        wait_event(store, &row, &id, "wait_finished")?;
    }
    if automatic {
        if let Some(error) = result.as_ref().err() {
            supervise::record_blocked(store, &row.module, &row.branch, &row.tip, error)?;
        } else if let Some((kind, message)) = row.reason.as_deref().and_then(|r| r.split_once(": ")) {
            supervise::record_blocked(store, &row.module, &row.branch, &row.tip, &Failure::new(kind, message))?;
        }
    }
    let outcome = match rejection {
        Some(recorded) => Some(recorded),
        None => finish_merge(store, &history, row, result)?,
    };
    git(
        repo,
        &["update-ref", "--no-deref", "-d", &landing_ref(&ctx)],
    )?;
    Ok(outcome)
}

fn moved(mut row: Row, error: &Failure) -> Row {
    row.wait_id = None;
    row.retry = None;
    row.state = State::Red;
    row.land_commit = None;
    row.reason = Some(format!("{}: {}", error.kind, error.message));
    row
}

fn finish_merge(
    store: &Path,
    history: &[Row],
    mut row: Row,
    result: Res<()>,
) -> Res<Option<Value>> {
    row.wait_id = None;
    match result {
        Ok(()) => record_after(store, history, &row).map(Some),
        Err(error) if error.kind == CANDIDATE_MOVED => {
            record(store, &moved(row, &error))?;
            Err(error)
        }
        Err(error) if registry_rejected(&error.kind) => {
            row.state = State::Red;
            row.reason = Some(error.to_string());
            record_after(store, history, &row)?;
            Err(error)
        }
        Err(error) => Err(error),
    }
}
