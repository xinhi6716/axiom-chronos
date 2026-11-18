use super::{dag, store, validation};
use crate::base::{self, Failure, Res};
use crate::storage::{ledger, preflight, worktree, EntryState, Lease, Ledger, Owner};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::{self, File, OpenOptions, TryLockError},
    io::Write,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, MutexGuard, OnceLock,
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Writer {
    pub unit: String,
    pub module: String,
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
}

fn io(err: impl std::fmt::Display) -> Failure {
    Failure::new("io", err.to_string())
}

fn run(repo: &Path, args: &[&OsStr]) -> Res<Output> {
    base::proc::cmd("git")
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(repo)
        .stdin(Stdio::null())
        .output()
        .map_err(io)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn checked(out: Output) -> Res<String> {
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        Err(Failure::new("git", text(&out.stderr)))
    }
}

fn git(repo: &Path, args: &[&str]) -> Res<String> {
    checked(run(repo, &args.iter().map(OsStr::new).collect::<Vec<_>>())?)
}

fn worktree_cmd(repo: &Path, before: &[&str], path: &Path, after: &[&str]) -> Res<String> {
    let mut args: Vec<_> = before.iter().map(OsStr::new).collect();
    args.push(path.as_os_str());
    args.extend(after.iter().map(OsStr::new));
    checked(run(repo, &args)?)
}

fn commit(repo: &Path, reference: &str) -> Res<String> {
    git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{reference}^{{commit}}"),
        ],
    )
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ancestor(repo: &Path, a: &str, b: &str) -> Res<bool> {
    let out = run(repo, &["merge-base", "--is-ancestor", a, b].map(OsStr::new))?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => checked(out).map(|_| false),
    }
}

fn disk(path: &Path) -> Res<()> {
    #[cfg(windows)]
    {
        let e = Path::new("E:/");
        let volume = if e.is_dir() { e } else { path };
        let free = preflight::os_probe().free_bytes(volume)?;
        if free < 100_000_000_000 {
            return Err(Failure::new(
                "disk_space",
                format!("{} has {free} bytes free; need 100 GB", volume.display()),
            ));
        }
    }
    #[cfg(not(windows))]
    {
        preflight::os_probe().free_bytes(path)?;
    }
    Ok(())
}

fn lock(path: &Path, busy: &str) -> Res<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            Err(Failure::new(busy, format!("{} is held", path.display())))
        }
        Err(TryLockError::Error(e)) => Err(io(e)),
    }
}

struct Context {
    home: PathBuf,
    owner: Owner,
    wish: String,
    common: PathBuf,
    integration: String,
}

impl Context {
    fn new(store_path: &Path, repo: &Path) -> Res<Self> {
        let (home, mut owner) = store::storage_context(store_path);
        base::require_slug("project", &owner.project)?;
        let wish = owner.wish.clone().unwrap_or_else(|| owner.project.clone());
        let common =
            worktree::common_dir(repo)?.ok_or_else(|| Failure::new("git", "not a worktree"))?;
        let home = if store_path
            .parent()
            .and_then(Path::parent)
            .is_some_and(|dir| dir.ends_with("orchestrate"))
            || store_path
                .parent()
                .is_some_and(|dir| dir.ends_with("orchestrate"))
        {
            home
        } else {
            let data = base::data_home()?;
            owner.project = base::slug_for_dir(repo);
            data
        };
        Ok(Self {
            home,
            owner,
            integration: format!("refs/heads/integration/{wish}"),
            wish,
            common,
        })
    }

    fn lock_dir(&self) -> Res<PathBuf> {
        let dir = self.common.join("axiom-worktrees").join(&self.wish);
        fs::create_dir_all(&dir).map_err(io)?;
        Ok(dir)
    }

    fn head(&self, repo: &Path) -> Res<String> {
        if let Ok(head) = commit(repo, &self.integration) {
            return Ok(head);
        }
        let initial = commit(repo, "HEAD")?;
        let _ = git(
            repo,
            &[
                "update-ref",
                "--no-deref",
                &self.integration,
                &initial,
                &"0".repeat(initial.len()),
            ],
        );
        commit(repo, &self.integration)
    }

    fn path(&self, store: &Path, unit: &str) -> PathBuf {
        ledger::normalize(&store.join("writer-worktrees").join(unit))
    }

    fn branch(&self, unit: &str) -> String {
        format!("w/{}/{unit}", self.wish)
    }
}

struct HeldWriter {
    attempt: Option<String>,
    _file: File,
    _storage: Lease,
    _target: Option<Lease>,
}

fn held() -> Res<MutexGuard<'static, HashMap<PathBuf, HeldWriter>>> {
    static HELD: OnceLock<Mutex<HashMap<PathBuf, HeldWriter>>> = OnceLock::new();
    HELD.get_or_init(Mutex::default).lock().map_err(io)
}

fn cargo_check(repo: &Path, target: &Path) -> Res<()> {
    disk(target)?;
    let output = base::proc::cmd("cargo")
        .args(["check", "--locked", "--offline"])
        .current_dir(repo)
        .env("CARGO_TARGET_DIR", target)
        .stdin(Stdio::null())
        .output()
        .map_err(io)?;
    if !output.status.success() {
        return Err(Failure::new("build_red", text(&output.stderr)));
    }
    Ok(())
}

fn merge(repo: &Path, tip: &str) -> Res<()> {
    let result = git(
        repo,
        &[
            "-c",
            "user.name=Chronos integration",
            "-c",
            "user.email=chronos@localhost",
            "merge",
            "--no-edit",
            "--no-autostash",
            "--",
            tip,
        ],
    );
    if result.is_err() && !git(repo, &["ls-files", "-u"])?.is_empty() {
        return Err(Failure::new(
            "merge_conflict",
            format!("{tip} needs a local fix and re-validation"),
        ));
    }
    result.map(|_| ())
}

fn clean_checkout(repo: &Path, expected: &str) -> Res<()> {
    if commit(repo, "HEAD")? != expected
        || !git(repo, &["status", "--porcelain", "--untracked-files=all"])?.is_empty()
    {
        return Err(Failure::new(
            "tree_changed",
            "validation changed the candidate checkout",
        ));
    }
    Ok(())
}

fn input_tips(
    store: &Path,
    repo: &Path,
    ctx: &Context,
    unit: &super::Unit,
    units: &[super::Unit],
) -> Res<Vec<String>> {
    let mut tips = Vec::new();
    for input in dag::unit_inputs(store, &unit.id)? {
        let dep = units
            .iter()
            .find(|u| u.id == input)
            .and_then(|u| super::store::standing_unit(units, u))
            .ok_or_else(|| Failure::new("input_unverified", format!("unknown input {input}")))?;
        if dep.track == unit.track {
            continue;
        }
        base::require_slug("input unit", &dep.id)?;
        if dep.state != "verified" || !oid(&dep.sha) {
            return Err(Failure::new(
                "input_unverified",
                format!("no verified commit for {input}"),
            ));
        }
        let tip = commit(repo, &format!("refs/heads/{}", ctx.branch(&dep.id)))?;
        let verified = commit(repo, &dep.sha)?;
        if !ancestor(repo, &verified, &tip)? {
            return Err(Failure::new(
                "input_unverified",
                format!("{input} no longer contains its verified commit"),
            ));
        }
        if !tips.contains(&verified) {
            tips.push(verified);
        }
    }
    Ok(tips)
}

pub fn writer_for(store: &Path, repo: &Path, unit: &str) -> Res<Writer> {
    writer_impl(store, repo, unit, &|checkout, _, target| {
        cargo_check(
            checkout,
            target
                .ok_or_else(|| Failure::new("build_missing", "no Cargo manifest in writer tree"))?,
        )
    })
}

pub fn writer_for_with(
    store: &Path,
    repo: &Path,
    unit: &str,
    build: &dyn Fn(&Path, &str) -> Res<()>,
) -> Res<Writer> {
    writer_impl(store, repo, unit, &|path, tree, _| build(path, tree))
}

fn writer_impl(
    store: &Path,
    repo: &Path,
    unit: &str,
    build: &dyn Fn(&Path, &str, Option<&Path>) -> Res<()>,
) -> Res<Writer> {
    base::require_slug("unit", unit)?;
    let ctx = Context::new(store, repo)?;
    let path = ctx.path(store, unit);
    let lock_path = ctx.lock_dir()?.join(format!("writer-{unit}.lock"));
    let file = lock(&lock_path, "writer_held")?;
    let attempt = current_attempt(store, unit)?;
    let units = super::read_units(store)?;
    let u = units
        .iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    u.refuse_superseded()?;
    let integration = ctx.head(repo)?;
    let tips = input_tips(store, repo, &ctx, u, &units)?;
    let branch = ctx.branch(unit);
    let branch_ref = format!("refs/heads/{branch}");
    let storage = Ledger::open(&ctx.home)?;
    let existing = storage.get(&path)?;
    let lease = storage.lease(&path)?;
    let fresh = !path.exists();
    let new_branch = fresh && commit(repo, &branch_ref).is_err();
    if fresh {
        disk(&path)?;
        fs::create_dir_all(path.parent().ok_or_else(|| io("writer has no parent"))?).map_err(io)?;
        if !new_branch {
            if !existing.is_some_and(|e| e.meta["engine_created"] == true) {
                return Err(Failure::new(
                    "ownership_conflict",
                    "writer branch is not engine-owned",
                ));
            }
            worktree_cmd(repo, &["worktree", "add", "--"], &path, &[&branch])?;
        } else {
            worktree_cmd(
                repo,
                &["worktree", "add", "--no-track", "-b", &branch, "--"],
                &path,
                &[&integration],
            )?;
        }
    } else if !existing.is_some_and(|e| {
        e.state == EntryState::Present && e.meta["engine_created"] == true
    }) || worktree::common_dir(&path)?.as_ref() != Some(&ctx.common)
        || git(&path, &["symbolic-ref", "HEAD"])? != branch_ref
    {
        return Err(Failure::new(
            "ownership_conflict",
            "writer path is not the engine's checkout",
        ));
    }

    let (writer, target) = (|| -> Res<_> {
        let work = worktree::register_engine(&ctx.home, &path, &ctx.owner)?
            .ok_or_else(|| Failure::new("git", "writer is not a linked worktree"))?;
        storage.set_meta(&path, json!({"writer_lock": lock_path}))?;
        let head = commit(&path, "HEAD")?;
        let resumed = work.meta["writer_base"]
            .as_str()
            .filter(|_| !fresh || head != integration);
        let (base, head) = if let Some(base) = resumed {
            if !oid(base) || !ancestor(repo, base, &head)? {
                return Err(Failure::new(
                    "tree_changed",
                    "writer head no longer includes its recorded base",
                ));
            }
            (base.to_owned(), head)
        } else {
            let abort_merge = || {
                if commit(&path, "MERGE_HEAD").is_ok() {
                    git(&path, &["merge", "--abort"])?;
                }
                Ok::<(), Failure>(())
            };
            abort_merge()?;
            clean_checkout(&path, &head)?;
            let compose = || {
                if !ancestor(repo, &integration, &head)? {
                    merge(&path, &integration)?;
                }
                tips.iter().try_for_each(|tip| merge(&path, tip))?;
                commit(&path, "HEAD")
            };
            let base = compose().or_else(|error| {
                abort_merge()?;
                git(&path, &["reset", "--keep", &head])?;
                if fresh {
                    worktree_cmd(repo, &["worktree", "remove", "--"], &path, &[])?;
                    if new_branch {
                        git(repo, &["branch", "-D", "--", &branch])?;
                    }
                    storage.mark_deleted(&path, ledger::now())?;
                }
                Err(error)
            })?;
            storage.set_meta(&path, json!({"writer_base": base}))?;
            (base.clone(), base)
        };
        clean_checkout(&path, &head)?;
        let tree = git(&path, &["rev-parse", "HEAD^{tree}"])?;
        let target = worktree::writer_target(&ctx.home, &path, &ctx.owner)?;
        let target_lease = target.as_deref().map(|p| storage.lease(p)).transpose()?;
        disk(target.as_deref().unwrap_or(&path))?;
        build(&path, &tree, target.as_deref())?;
        clean_checkout(&path, &head)?;
        Ok((
            Writer {
                unit: unit.into(),
                module: u.track.clone(),
                path: path.clone(),
                branch,
                base,
            },
            target_lease,
        ))
    })()?;
    if current_attempt(store, unit)? != attempt {
        return Err(Failure::new(
            "conflict",
            "attempt changed during writer build",
        ));
    }
    held()?.insert(
        path,
        HeldWriter {
            attempt,
            _file: file,
            _storage: lease,
            _target: target,
        },
    );
    Ok(writer)
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Failed,
    Superseded,
    Paused,
}

fn current_attempt(store: &Path, unit: &str) -> Res<Option<String>> {
    Ok(store::read_claims(store)?
        .into_iter()
        .find(|c| c.unit == unit)
        .map(|c| c.attempt))
}

fn owned(ctx: &Context, storage: &Ledger, path: &Path, unit: &str) -> Res<bool> {
    Ok(storage
        .get(path)?
        .is_some_and(|e| e.owner == ctx.owner && e.meta["engine_created"] == true)
        && worktree::common_dir(path)?.as_ref() == Some(&ctx.common)
        && git(path, &["symbolic-ref", "HEAD"])? == format!("refs/heads/{}", ctx.branch(unit)))
}

pub fn settle_writer(
    store: &Path,
    repo: &Path,
    unit: &str,
    attempt: &str,
    end: Disposition,
) -> Res<Value> {
    base::require_slug("unit", unit)?;
    base::require_slug("attempt", attempt)?;
    let ctx = Context::new(store, repo)?;
    let path = ctx.path(store, unit);
    let conflict = || Failure::new("conflict", "writer lease and current attempt must match");
    if current_attempt(store, unit)?.as_deref() != Some(attempt) {
        return Err(conflict());
    }
    let local = {
        let mut writers = held()?;
        if writers.get(&path).and_then(|w| w.attempt.as_deref()) != Some(attempt) {
            return Err(conflict());
        }
        writers.remove(&path).ok_or_else(conflict)?
    };
    let result = (|| {
        let storage = Ledger::open(&ctx.home)?;
        if !owned(&ctx, &storage, &path, unit)? {
            return Err(conflict());
        }
        let dir = ledger::normalize(store).join("writer-attempts");
        fs::create_dir_all(&dir).map_err(io)?;
        let log = dir.join(format!("{unit}.jsonl"));
        let mut branch = ctx.branch(unit);
        let mut location = path.clone();
        let mut head = commit(&path, "HEAD")?;
        let mut row = json!({"v":1,"unit":unit,"attempt_id":attempt,"outcome":end,"head":head,"path":path,"branch":branch});
        if end == Disposition::Paused {
            worktree::checkpoint(&path, attempt)?;
            head = commit(&path, "HEAD")?;
            clean_checkout(&path, &head)?;
        } else {
            branch = format!("preserved/{}/{unit}/{attempt}", ctx.wish);
            let parent = dir.join(unit);
            fs::create_dir_all(&parent).map_err(io)?;
            location = parent.join(attempt);
            if location.try_exists().map_err(io)? {
                return Err(Failure::new("conflict", "archive already exists"));
            }
            row["stage"] = json!("preserving");
            row["archive"] = json!(location);
            append(&log, &row)?;
            git(&path, &["branch", "-m", &branch])?;
            if let Err(error) = run(
                repo,
                &[
                    OsStr::new("worktree"),
                    OsStr::new("move"),
                    OsStr::new("--"),
                    path.as_os_str(),
                    location.as_os_str(),
                ],
            )
            .and_then(checked)
            {
                git(&path, &["branch", "-m", &ctx.branch(unit)])?;
                return Err(error);
            }
            worktree::register(&ctx.home, &location, &ctx.owner)?;
            storage.set_meta(&location, json!({"keep": true}))?;
            storage.mark_deleted(&path, ledger::now())?;
        }
        row["path"] = json!(location);
        row["branch"] = json!(branch);
        row["head"] = json!(head);
        row["stage"] = json!("preserved");
        append(&log, &row)?;
        Ok(row)
    })();
    if result.is_err() {
        held()?.insert(path, local);
    }
    result
}

pub fn release_writer(store: &Path, repo: &Path, unit: &str) -> Res<()> {
    base::require_slug("unit", unit)?;
    let ctx = Context::new(store, repo)?;
    let path = ctx.path(store, unit);
    let local = held()?.remove(&path);
    let Some(_local) = local else {
        let _lock = lock(
            &ctx.lock_dir()?.join(format!("writer-{unit}.lock")),
            "writer_held",
        )?;
        return Ok(());
    };
    let storage = Ledger::open(&ctx.home)?;
    let Some(row) = storage.get(&path)? else {
        return Ok(());
    };
    if !owned(&ctx, &storage, &path, unit)? || storage.kept(&path)? {
        return Ok(());
    }
    let head = commit(&path, "HEAD")?;
    let disposable =
        row.meta["writer_base"].as_str() == Some(&head) || ancestor(repo, &head, &ctx.head(repo)?)?;
    if disposable
        && git(
            &path,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignored=matching",
            ],
        )?
        .is_empty()
    {
        worktree_cmd(repo, &["worktree", "remove", "--"], &path, &[])?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Queued,
    Building,
    Gated,
    Merged,
    Conflict,
    Red,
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

fn append(path: &Path, value: &Value) -> Res<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(io)?;
    file.write_all(format!("{value}\n").as_bytes())
        .map_err(io)?;
    file.sync_data().map_err(io)
}

fn modules(store: &Path) -> Res<Option<super::Map>> {
    match fs::read_to_string(store.join("modules.md")) {
        Ok(text) => super::parse_map(&text)
            .map(Some)
            .map_err(|e| Failure::new("invalid_map", e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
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
    let units = super::read_units(store)?;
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
    if let Some(map) = modules(store)? {
        if !map.modules.iter().any(|m| m.id == module) {
            return Err(Failure::new(
                "not_found",
                format!("module {module} is not in the map"),
            ));
        }
    }
    if let Some(existing) = rows(store)?
        .into_iter()
        .rev()
        .find(|r| r.module == module && r.branch == branch && r.tip == tip)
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
        },
    )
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
            State::Red => row
                .reason
                .as_deref()
                .and_then(|reason| reason.split_once(": "))
                .is_some_and(|(kind, _)| !matches!(kind, "build_red" | "gate_red")),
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
            State::Merged => false,
        };
        if !runnable {
            continue;
        }
        let deps = match &map {
            None => &[][..],
            Some(map) => map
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
                .as_slice(),
        };
        let mut ready = true;
        for dep in deps {
            let latest: HashMap<_, _> = history
                .iter()
                .filter(|r| r.module == *dep)
                .map(|r| (&r.branch, r))
                .collect();
            ready &= !latest.is_empty();
            for previous in latest.into_values() {
                ready &= match (previous.state, &previous.land_commit) {
                    (State::Merged, Some(sha)) => ancestor(repo, sha, current)?,
                    _ => false,
                };
            }
        }
        if ready {
            return Ok(Some(row.clone()));
        }
    }
    Ok(None)
}

pub fn merge_next(store: &Path, repo: &Path) -> Res<Option<Value>> {
    merge_next_with(
        store,
        repo,
        &|path, _| {
            let target = validation::lane_target(0);
            fs::create_dir_all(&target).map_err(io)?;
            let _lock = lock(&target.join("axiom-merge.lock"), "lane_busy")?;
            cargo_check(path, &target)
        },
        &validation::integration_gate,
    )
}

struct Checkout<'a> {
    repo: &'a Path,
    path: PathBuf,
}

impl<'a> Checkout<'a> {
    fn new(store: &Path, repo: &'a Path, current: &str) -> Res<Self> {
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
        if let Err(e) = worktree_cmd(
            repo,
            &["worktree", "add", "--detach", "--"],
            &path,
            &[current],
        ) {
            let _ = fs::remove_dir(parent);
            return Err(e);
        }
        Ok(Self { repo, path })
    }
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        if let Err(e) = worktree_cmd(
            self.repo,
            &["worktree", "remove", "--force", "--"],
            &self.path,
            &[],
        ) {
            eprintln!("merge checkout {}: {e}", self.path.display());
        } else if let Some(parent) = self.path.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
}

pub fn merge_next_with(
    store: &Path,
    repo: &Path,
    build: &dyn Fn(&Path, &str) -> Res<()>,
    gate: &dyn Fn(&Path, &Path, &str) -> Res<()>,
) -> Res<Option<Value>> {
    let ctx = Context::new(store, repo)?;
    let _lock = lock(&ctx.lock_dir()?.join("merge.lock"), "merge_busy")?;
    let history = rows(store)?;
    if history.is_empty() {
        return Ok(None);
    }
    let current = ctx.head(repo)?;
    let land = land_enabled(store)?;
    let Some(mut row) = next_row(store, repo, &current, &history, land)? else {
        return Ok(None);
    };
    if row.state == State::Gated && row.land_commit.as_deref() == Some(&current) {
        row.state = State::Merged;
        return record(store, &row).map(Some);
    }
    disk(store)?;
    let checkout = Checkout::new(store, repo, &current)?;
    row.state = State::Building;
    row.pre_ref = current;
    row.reason = None;
    row.land_commit = None;
    record(store, &row)?;

    let result: Res<String> = (|| {
        merge(&checkout.path, &row.tip)?;
        let head = commit(&checkout.path, "HEAD")?;
        row.candidate_tree = git(&checkout.path, &["rev-parse", "HEAD^{tree}"])?;
        disk(&checkout.path)?;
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
