use super::*;
use crate::{
    base::events,
    orch::{forensics, parse_map, read_units, validation, Map},
};
use std::{
    collections::HashMap,
    io::Read,
    sync::atomic::{AtomicU64, Ordering},
};

const CONFLICT_HOLD: &str = "merge_conflict_hold";
const CONFLICT_LIMIT: usize = 3;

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
    land_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wait_id: Option<String>,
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

fn record_after(store: &Path, history: &[Row], row: &Row) -> Res<Value> {
    let result = record(store, row)?;
    sync_conflict_notice(store, history, row)?;
    Ok(result)
}

fn wait_event(store: &Path, row: &Row, id: &str, kind: &str) -> Res<()> {
    let pid = std::process::id();
    events::append_event(
        store,
        kind,
        Some(&row.module),
        None,
        json!({
            "site": "merge_queue", "id": id, "attempt": id, "branch": row.branch,
            "tip": row.tip, "pid": pid, "pid_start": forensics::process_start_token(pid),
        }),
    )?;
    Ok(())
}

fn recover_wait(store: &Path, history: &[Row]) -> Res<()> {
    let Some(row) = history.last() else {
        return Ok(());
    };
    let Some(id) = row.wait_id.as_deref() else {
        return Ok(());
    };
    let latest = events::read_events(store, 0)?
        .into_iter()
        .rev()
        .find(|event| {
            matches!(event.kind.as_str(), "wait_started" | "wait_finished")
                && event.data["id"] == id
                && event.data["attempt"] == id
        });
    if latest.is_some_and(|event| event.kind == "wait_started") {
        wait_event(store, row, id, "wait_finished")?;
    }
    Ok(())
}

fn held_conflict(row: &Row) -> bool {
    row.state == State::Conflict
        && row
            .reason
            .as_deref()
            .is_some_and(|r| r.starts_with(CONFLICT_HOLD))
}

fn sync_conflict_notice(store: &Path, history: &[Row], row: &Row) -> Res<()> {
    let previous = history
        .iter()
        .rev()
        .find(|r| r.module == row.module && r.branch == row.branch);
    let (held, kind) = if held_conflict(row) {
        (row, "person_request")
    } else if let Some(previous) = previous.filter(|r| held_conflict(r)) {
        (previous, "person_request_resolved")
    } else {
        return Ok(());
    };
    let id = format!(
        "merge-conflict/{}/{}/{}",
        held.module, held.branch, held.tip
    );
    let last = events::read_events(store, 0)?
        .into_iter()
        .rev()
        .find(|event| {
            matches!(
                event.kind.as_str(),
                "person_request" | "person_request_resolved"
            ) && event.data["id"] == id
        });
    if last.as_ref().map(|e| e.kind.as_str()) != Some(kind)
        && (kind == "person_request" || last.is_some())
    {
        events::append_event(
            store,
            kind,
            Some(&held.module),
            None,
            json!({
                "id": id, "tip": held.tip, "branch": held.branch,
                "what_changes": "Candidate held after three merge conflicts. Resolve locally and re-verify.",
                "evidence": "merge-queue.jsonl",
            }),
        )?;
    }
    Ok(())
}

fn reconcile(
    store: &Path,
    repo: &Path,
    ctx: &Context,
    history: &mut Vec<Row>,
) -> Res<Option<Value>> {
    recover_wait(store, history)?;
    let Some((last, previous)) = history.split_last() else {
        return Ok(None);
    };
    sync_conflict_notice(store, previous, last)?;
    if let (State::Gated, Some(landed)) = (last.state, last.land_commit.as_deref()) {
        require_direct_ref(repo, &ctx.integration, "integration_ref")?;
        let head = commit(repo, &ctx.integration)?;
        if landed != last.pre_ref && ancestor(repo, landed, &head)? {
            let mut merged = last.clone();
            merged.state = State::Merged;
            merged.wait_id = None;
            let outcome = record(store, &merged)?;
            history.push(merged);
            return Ok(Some(outcome));
        }
    }
    Ok(None)
}

fn modules(store: &Path) -> Res<Map> {
    match fs::read_to_string(store.join("modules.md")) {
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
    matches!(
        red_kind(row),
        Some("build_red" | "gate_red" | CANDIDATE_MOVED)
    )
}

pub fn enqueue(
    store: &Path,
    repo: &Path,
    module: &str,
    branch: &str,
    provenance: &[String],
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
    if !units
        .iter()
        .any(|u| u.track == module && u.state == "verified" && u.branch == branch && u.sha == tip)
    {
        return Err(Failure::new(
            "candidate_unverified",
            "verified unit must name the exact branch tip",
        ));
    }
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
    if let Some(existing) = history
        .iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch)
        .filter(|r| {
            r.tip == tip && r.state != State::Withdrawn && red_kind(r) != Some(CANDIDATE_MOVED)
        })
    {
        return serde_json::to_value(existing).map_err(io);
    }
    let row = Row {
        v: 1,
        module: module.into(),
        branch: branch.into(),
        candidate_tree: git(repo, &["rev-parse", &format!("{tip}^{{tree}}")])?,
        tip,
        state: State::Queued,
        provenance: provenance.to_vec(),
        pre_ref: ctx.head(repo)?,
        land_commit: None,
        reason: None,
        wait_id: None,
    };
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
    row.wait_id = None;
    record_after(store, &history, &row)
}

fn land_enabled(store: &Path) -> Res<bool> {
    match fs::read(store.join("merge-policy.json")) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(io)?["land"]
            .as_bool()
            .ok_or_else(|| {
                Failure::new(
                    "queue_invalid",
                    "merge-policy.json must have a boolean land field",
                )
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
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
            State::Red => !rejected(row),
            State::Gated => land,
            State::Conflict => {
                conflict_count(history, row) < CONFLICT_LIMIT && row.pre_ref != current
            }
            State::Merged | State::Withdrawn => false,
        };
        if !runnable {
            continue;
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
    with_os_space(|space| {
        merge_next_space(
            store,
            repo,
            &|path, _| {
                let target = validation::lane_target(0)?;
                fs::create_dir_all(&target).map_err(io)?;
                let _lock = lock(&target.join("axiom-merge.lock"), "lane_busy")?;
                cargo_check(path, &target, space)
            },
            &real_gate,
            space,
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
        drop(self.lease.take());
        if let Err(e) = remove_checkout(
            self.ctx,
            &self.storage,
            self.repo,
            &self.path,
            Some(&self.identity),
        ) {
            eprintln!("merge checkout {}: {e}", self.path.display());
        }
    }
}

fn stale_name(name: &str) -> bool {
    name.strip_prefix("merge-")
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(pid, n)| {
            [pid, n]
                .into_iter()
                .all(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn remove_checkout(
    ctx: &Context,
    storage: &Ledger,
    repo: &Path,
    path: &Path,
    identity: Option<&str>,
) -> Res<()> {
    if ledger::normalize(path) != path || storage.in_use(path)? {
        return Ok(());
    }
    let exists = path.try_exists().map_err(io)?;
    let (registered, mut owned) = worktree_lock(repo, path, identity)?;
    if exists && owned {
        owned = worktree::common_dir(path)?.as_ref() == Some(&ctx.common)
            && worktree::validation_identity(path)?.as_deref() == identity;
    }
    if !owned && (exists || registered) {
        storage.set_meta(
            path,
            json!({"engine_created": false, "validation_checkout_id": null}),
        )?;
        return Ok(());
    }
    if owned {
        worktree_cmd(
            repo,
            &["worktree", "remove", "--force", "--force", "--"],
            path,
            &[],
        )?;
    }
    storage.mark_deleted(path, ledger::now())?;
    let parent = path
        .parent()
        .ok_or_else(|| io("validation checkout has no parent"))?;
    match fs::remove_dir(parent) {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(io(err)),
    }
}

fn sweep_checkouts(ctx: &Context, store: &Path, repo: &Path) -> Res<()> {
    let storage = Ledger::open(&ctx.home)?;
    for entry in fs::read_dir(ledger::normalize(store)).map_err(io)? {
        let entry = entry.map_err(io)?;
        if !entry.file_type().map_err(io)?.is_dir()
            || !entry.file_name().to_str().is_some_and(stale_name)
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
            remove_checkout(
                ctx,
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
    let land = land_enabled(store)?;
    retire_held(store, repo, &mut history, land)?;
    let Some(mut row) = next_row(store, repo, &current, &history, land)? else {
        return Ok(None);
    };
    let reference = candidate_ref(repo, &row.branch)?;
    if let Err(error) = require_candidate_tip(repo, &reference, &row.tip) {
        return finish_merge(store, &history, row, Err(error));
    }
    disk(space, store)?;
    static NEXT_WAIT: AtomicU64 = AtomicU64::new(0);
    let id = format!(
        "merge-{}-{}-{}",
        std::process::id(),
        base::locks::process_start_id(),
        NEXT_WAIT.fetch_add(1, Ordering::Relaxed)
    );
    row.state = State::Building;
    row.pre_ref = current;
    row.reason = None;
    row.land_commit = None;
    row.wait_id = Some(id.clone());
    record(store, &row)?;
    wait_event(store, &row, &id, "wait_started")?;

    let result: Res<()> = (|| {
        let checkout = Checkout::new(&ctx, store, repo, &row.pre_ref)?;
        let result: Res<String> = (|| {
            merge(&checkout.path, &row.tip)?;
            let head = commit(&checkout.path, "HEAD")?;
            row.candidate_tree = git(&checkout.path, &["rev-parse", "HEAD^{tree}"])?;
            disk(space, &checkout.path)?;
            build(&checkout.path, &row.candidate_tree)?;
            clean_checkout(&checkout.path, &head)?;
            gate(store, &checkout.path, &row.candidate_tree)?;
            clean_checkout(&checkout.path, &head)?;
            Ok(head)
        })();
        let head = match result {
            Ok(head) => head,
            Err(e) => {
                row.state = match e.kind.as_str() {
                    "merge_conflict" => State::Conflict,
                    "build_red" | "gate_red" => State::Red,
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
    wait_event(store, &row, &id, "wait_finished")?;
    finish_merge(store, &history, row, result)
}

fn moved(mut row: Row, error: &Failure) -> Row {
    row.wait_id = None;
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
        Err(error) => Err(error),
    }
}
