use super::*;
use crate::orch::{parse_map, read_units, validation, Map};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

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
        .collect()
}

fn record(store: &Path, row: &Row) -> Res<Value> {
    let value = serde_json::to_value(row).map_err(io)?;
    append(&store.join("merge-queue.jsonl"), &value)?;
    Ok(value)
}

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

fn rejected(row: &Row) -> bool {
    row.state == State::Red
        && row
            .reason
            .as_deref()
            .and_then(|reason| reason.split_once(": "))
            .is_some_and(|(kind, _)| matches!(kind, "build_red" | "gate_red"))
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
    let reference = format!("refs/heads/{branch}");
    git(repo, &["check-ref-format", &reference])?;
    if reference == ctx.integration {
        return Err(Failure::new(
            "integration_ref",
            "integration cannot be queued as a writer branch",
        ));
    }
    let tip = commit(repo, &reference)?;
    let units = read_units(store)?;
    for unit in units.iter().filter(|unit| unit.track == module && unit.superseded_by().is_none() && !unit.brief.is_empty()) {
        if crate::orch::unit_kind(&crate::orch::unit_brief(store, &unit.id)?) == Some("prototype") {
            return Err(Failure::new("prototype_not_mergeable", format!("prototype {0} is confined to scratch", unit.id)));
        }
    }
    let unit = units
        .iter()
        .find(|u| u.track == module && u.state == "verified" && u.branch == branch && u.sha == tip)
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
    if let Some(existing) = rows(store)?
        .into_iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch && r.tip == tip)
        .filter(|r| r.state != State::Withdrawn)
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
            attempt_base: Some(attempt_base.to_owned()),
            pre_ref,
            land_commit: None,
            reason: None,
        },
    )
}

pub fn withdraw(store: &Path, repo: &Path, module: &str, branch: &str) -> Res<Value> {
    base::require_slug("module", module)?;
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    let mut row = rows(store)?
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
    record(store, &row)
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
        )
    })
}

struct Checkout<'a> {
    repo: &'a Path,
    home: PathBuf,
    path: PathBuf,
}

impl<'a> Checkout<'a> {
    fn new(ctx: &Context, store: &Path, repo: &'a Path, current: &str) -> Res<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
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
        let created = worktree_cmd(
            repo,
            &["worktree", "add", "--detach", "--"],
            &path,
            &[current],
        )
        .and_then(|_| {
            worktree::register_engine(&ctx.home, &path, &ctx.owner)?
                .ok_or_else(|| Failure::new("git", "validation checkout is not a linked worktree"))
        });
        let checkout = Self {
            repo,
            home: ctx.home.clone(),
            path,
        };
        match created {
            Ok(_) => Ok(checkout),
            Err(e) => {
                drop(checkout);
                let _ = fs::remove_dir(parent);
                Err(e)
            }
        }
    }
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        let removed = worktree_cmd(
            self.repo,
            &["worktree", "remove", "--force", "--"],
            &self.path,
            &[],
        );
        if let Err(e) = removed {
            eprintln!("merge checkout {}: {e}", self.path.display());
            return;
        }
        if let Some(parent) = self.path.parent() {
            let _ = fs::remove_dir(parent);
        }
        if let Err(e) =
            Ledger::open(&self.home).and_then(|l| l.mark_deleted(&self.path, ledger::now()))
        {
            eprintln!("merge checkout {}: {e}", self.path.display());
        }
    }
}

fn stale_name(name: &str) -> bool {
    name.strip_prefix("merge-").is_some_and(|rest| {
        rest.split('-')
            .all(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn sweep_checkouts(ctx: &Context, store: &Path, repo: &Path) -> Res<()> {
    let storage = Ledger::open(&ctx.home)?;
    for entry in fs::read_dir(store).map_err(io)? {
        let dir = entry.map_err(io)?.path();
        if !dir.is_dir()
            || !dir
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(stale_name)
        {
            continue;
        }
        let checkout = dir.join("checkout");
        let _ = worktree_cmd(
            repo,
            &["worktree", "remove", "--force", "--"],
            &checkout,
            &[],
        );
        fs::remove_dir_all(&dir).map_err(io)?;
        storage.mark_deleted(&checkout, ledger::now())?;
    }
    git(repo, &["worktree", "prune"])?;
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
    merge_in_space(store, repo, build, Some(gate), space)
}

fn merge_in_space(
    store: &Path,
    repo: &Path,
    build: &dyn Fn(&Path, &str) -> Res<()>,
    gate: Option<&dyn Fn(&Path, &Path, &str) -> Res<()>>,
    space: &Space,
) -> Res<Option<Value>> {
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    sweep_checkouts(&ctx, store, repo)?;
    let history = rows(store)?;
    if history.is_empty() {
        return Ok(None);
    }
    let current = ctx.head(repo)?;
    let land = land_policy(store)?.unwrap_or(true);
    let Some(mut row) = next_row(store, repo, &current, &history, land)? else {
        return Ok(None);
    };
    if row.state == State::Gated && row.land_commit.as_deref() == Some(&current) {
        row.state = State::Merged;
        return record(store, &row).map(Some);
    }
    disk(space, store)?;
    let checkout = Checkout::new(&ctx, store, repo, &current)?;
    let attempt_base = row.attempt_base.clone().or_else(|| history.iter().rev()
        .find(|queued| queued.state == State::Queued && queued.module == row.module
            && queued.branch == row.branch && queued.tip == row.tip)
        .map(|queued| queued.pre_ref.clone()))
        .ok_or_else(|| Failure::new("registry_base", "queue has no original candidate base"))?;
    row.state = State::Building;
    row.pre_ref = current;
    row.reason = None;
    row.land_commit = None;
    record(store, &row)?;

    let result: Res<String> = (|| {
        merge(&checkout.path, &row.tip)?;
        let head = commit(&checkout.path, "HEAD")?;
        row.candidate_tree = git(&checkout.path, &["rev-parse", "HEAD^{tree}"])?;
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
            review_candidate(&ctx, store, &checkout.path, &head, &row)?;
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
                "build_red" | "gate_red" => State::Red,
                _ => return Err(e),
            };
            row.reason = Some(format!("{}: {}", e.kind, e.message));
            return record(store, &row).map(Some);
        }
    };
    row.state = State::Gated;
    if !land {
        return record(store, &row).map(Some);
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
    git(
        repo,
        &[
            "update-ref",
            "--no-deref",
            &ctx.integration,
            &head,
            &row.pre_ref,
        ],
    )?;
    if commit(repo, &ctx.integration)? != head {
        return Err(Failure::new(
            "integration_moved",
            "integration changed after landing",
        ));
    }
    row.state = State::Merged;
    record(store, &row).map(Some)
}

fn writer_model(store: &Path, row: &Row) -> Res<String> {
    let invalid = || Failure::new("integration_gate", "candidate verdict requires a current writer receipt");
    let unit = read_units(store)?.into_iter().find(|unit| {
        unit.track == row.module && unit.branch == row.branch && unit.sha == row.tip
            && unit.state == "verified" && unit.superseded_by().is_none()
    }).ok_or_else(invalid)?;
    super::super::evidence(store, &unit.id)?.into_iter().rfind(|record| record.kind == "run")
        .filter(|record| record.exit_code == 0 && base::family_of(&record.command) != base::Family::Unknown)
        .map(|record| record.command)
        .ok_or_else(invalid)
}

fn review_candidate(ctx: &Context, store: &Path, checkout: &Path, head: &str, row: &Row) -> Res<()> {
    validation::require_integration_suite(store, checkout, &row.candidate_tree)?;
    let writer = writer_model(store, row)?;
    let verdict = super::super::ext::candidate_review(
        &ctx.home, store, checkout, &row.pre_ref, &row.candidate_tree, &writer,
    )?;
    clean_checkout(checkout, head)?;
    if writer_model(store, row)? != writer {
        return Err(Failure::new("integration_gate", "candidate writer changed during review"));
    }
    let bytes = serde_json::to_vec(&verdict).map_err(io)?;
    base::atomic_write(&store.join("evidence/candidate-verdict.json"), &bytes).map_err(io)
}
