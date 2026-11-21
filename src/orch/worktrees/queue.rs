use super::*;
use crate::{
    base::events,
    orch::{forensics, parse_map, read_units, validation, Map},
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

const CANDIDATE_MOVED: &str = "candidate_moved";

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
    let data = match fs::read_to_string(store.join("merge-queue.jsonl")) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(io(e)),
    };
    data.lines()
        .enumerate()
        .map(|(i, line)| {
            let row: Row = serde_json::from_str(line)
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
        .collect()
}

fn record(store: &Path, row: &Row) -> Res<Value> {
    let value = serde_json::to_value(row).map_err(io)?;
    append(&store.join("merge-queue.jsonl"), &value)?;
    Ok(value)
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

fn require_direct_ref(repo: &Path, reference: &str, symbolic_kind: &str) -> Res<()> {
    let query = ["symbolic-ref", "--quiet", reference].map(OsStr::new);
    let out = run(repo, &query)?;
    match out.status.code() {
        Some(1) => Ok(()),
        Some(0) => Err(Failure::new(
            symbolic_kind,
            format!("symbolic branch {reference} is not eligible"),
        )),
        _ => checked(out).map(|_| ()),
    }
}

fn candidate_ref(repo: &Path, branch: &str) -> Res<String> {
    let reference = format!("refs/heads/{branch}");
    git(repo, &["check-ref-format", &reference])?;
    let namespace = if cfg!(windows) {
        branch.to_ascii_lowercase()
    } else {
        branch.to_owned()
    };
    if namespace == "integration" || namespace.starts_with("integration/") {
        return Err(Failure::new(
            "integration_ref",
            "integration cannot be queued as a writer branch",
        ));
    }
    Ok(reference)
}

fn require_candidate_tip(repo: &Path, reference: &str, tip: &str) -> Res<()> {
    require_direct_ref(repo, reference, CANDIDATE_MOVED)?;
    match git(repo, &["show-ref", "--verify", "--hash", "--", reference]) {
        Ok(actual) if actual == tip => Ok(()),
        Ok(_) => Err(Failure::new(
            CANDIDATE_MOVED,
            format!("{reference} changed after queueing; verify its current tip"),
        )),
        Err(error) if error.kind == "git" => {
            let out = run(repo, &["show-ref", "--exists", reference].map(OsStr::new))?;
            match out.status.code() {
                Some(0) => Err(error),
                Some(2) => Err(Failure::new(
                    CANDIDATE_MOVED,
                    format!("{reference} was deleted after queueing"),
                )),
                _ => checked(out).map(|_| ()),
            }
        }
        Err(error) => Err(error),
    }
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
    let history = rows(store)?;
    recover_wait(store, &history)?;
    if let Some(existing) = history
        .into_iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch)
        .filter(|r| {
            r.tip == tip && r.state != State::Withdrawn && red_kind(r) != Some(CANDIDATE_MOVED)
        })
    {
        return serde_json::to_value(existing).map_err(io);
    }
    record(
        store,
        &Row {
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
        },
    )
}

pub fn withdraw(store: &Path, repo: &Path, module: &str, branch: &str) -> Res<Value> {
    base::require_slug("module", module)?;
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    let history = rows(store)?;
    recover_wait(store, &history)?;
    let mut row = history
        .into_iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch)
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
    record(store, &row)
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
            State::Gated => land || row.land_commit.as_deref() == Some(current),
            State::Conflict => {
                history
                    .iter()
                    .filter(|r| {
                        r.module == row.module
                            && r.branch == row.branch
                            && r.tip == row.tip
                            && r.state == State::Conflict
                    })
                    .count()
                    < 3
                    && row.pre_ref != current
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
            &validation::integration_gate,
            space,
        )
    })
}

struct Checkout<'a> {
    ctx: &'a Context,
    repo: &'a Path,
    path: PathBuf,
}

impl<'a> Checkout<'a> {
    fn new(ctx: &'a Context, store: &Path, repo: &'a Path, current: &str) -> Res<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let store = ledger::normalize(store);
        let parent = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = store.join(format!("merge-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(e)),
            }
        };
        let path = parent.join("checkout");
        Ledger::open(&ctx.home)?.register(
            &path,
            crate::storage::Class::Worktree,
            &ctx.owner,
            json!({"engine_created": true}),
        )?;
        worktree_cmd(
            repo,
            &["worktree", "add", "--detach", "--"],
            &path,
            &[current],
        )?;
        let checkout = Self { ctx, repo, path };
        worktree::register_engine(&ctx.home, &checkout.path, &ctx.owner)?
            .ok_or_else(|| Failure::new("git", "validation checkout is not a linked worktree"))?;
        Ok(checkout)
    }
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        if let Err(e) = Ledger::open(&self.ctx.home)
            .and_then(|storage| remove_checkout(self.ctx, &storage, self.repo, &self.path))
        {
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

fn remove_checkout(ctx: &Context, storage: &Ledger, repo: &Path, path: &Path) -> Res<()> {
    if storage.kept(path)? || storage.in_use(path)? {
        return Err(Failure::new(
            "worktree_busy",
            format!("{} is kept or in use", path.display()),
        ));
    }
    if ledger::normalize(path) != path {
        return Err(Failure::new(
            "ownership_conflict",
            format!("{} aliases another checkout", path.display()),
        ));
    }
    let exists = path.try_exists().map_err(io)?;
    let listed = git(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let registered = listed
        .split('\0')
        .filter_map(|field| field.strip_prefix("worktree "))
        .any(|entry| ledger::normalize(Path::new(entry)) == path);
    if exists && (!registered || worktree::common_dir(path)?.as_ref() != Some(&ctx.common)) {
        return Err(Failure::new(
            "ownership_conflict",
            format!("{} is no longer a validation checkout", path.display()),
        ));
    }
    if registered {
        worktree_cmd(repo, &["worktree", "remove", "--force", "--"], path, &[])?;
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
        if ledger::normalize(&path) == path
            && storage.get(&path)?.is_some_and(|row| {
                row.owner == ctx.owner
                    && row.class == crate::storage::Class::Worktree
                    && row.state == EntryState::Present
                    && row.meta["engine_created"] == true
            })
        {
            remove_checkout(ctx, &storage, repo, &path)?;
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
    sweep_checkouts(&ctx, store, repo)?;
    let history = rows(store)?;
    if history.is_empty() {
        return Ok(None);
    }
    recover_wait(store, &history)?;
    require_direct_ref(repo, &ctx.integration, "integration_ref")?;
    let current = ctx.head(repo)?;
    let land = land_enabled(store)?;
    let Some(mut row) = next_row(store, repo, &current, &history, land)? else {
        return Ok(None);
    };
    if row.state == State::Gated
        && row.land_commit.as_deref() == Some(&current)
        && row.pre_ref != current
    {
        row.state = State::Merged;
        row.wait_id = None;
        return record(store, &row).map(Some);
    }
    let reference = candidate_ref(repo, &row.branch)?;
    if let Err(error) = require_candidate_tip(repo, &reference, &row.tip) {
        return finish_merge(store, row, Err(error));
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
                row.reason = Some(format!("{}: {}", e.kind, e.message));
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
        advance(repo, &ctx.integration, &reference, &row, &head)?;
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
    finish_merge(store, row, result)
}

fn finish_merge(store: &Path, mut row: Row, result: Res<()>) -> Res<Option<Value>> {
    row.wait_id = None;
    match result {
        Ok(()) => record(store, &row).map(Some),
        Err(error) if error.kind == CANDIDATE_MOVED => {
            row.state = State::Red;
            row.land_commit = None;
            row.reason = Some(format!("{}: {}", error.kind, error.message));
            record(store, &row)?;
            Err(error)
        }
        Err(error) => Err(error),
    }
}

fn advance(repo: &Path, integration: &str, reference: &str, row: &Row, head: &str) -> Res<()> {
    require_direct_ref(repo, integration, "integration_ref")?;
    require_direct_ref(repo, reference, CANDIDATE_MOVED)?;
    let mut git = base::proc::cmd("git")
        .args(["update-ref", "--stdin"])
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    let commands = format!(
        "option no-deref\nverify {reference} {}\noption no-deref\nupdate {integration} {head} {}\n",
        row.tip, row.pre_ref
    );
    let sent = git
        .stdin
        .take()
        .ok_or_else(|| io("git update-ref stdin is unavailable"))
        .and_then(|mut pipe| pipe.write_all(commands.as_bytes()).map_err(io));
    if let Err(error) = checked(git.wait_with_output().map_err(io)?) {
        require_candidate_tip(repo, reference, &row.tip)?;
        return Err(error);
    }
    sent
}
