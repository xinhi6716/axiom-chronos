use super::{dag, store};
use crate::base::{self, Failure, Res};
use crate::storage::worktree::{checked_git_output as checked, git_worktree as worktree_cmd, run_git};
use crate::storage::{ledger, preflight, worktree, EntryState, Lease, Ledger, Owner};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions, TryLockError},
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, MutexGuard, OnceLock},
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

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn git(repo: &Path, args: &[&str]) -> Res<String> {
    checked(run_git(repo, args, None)?)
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

const CANDIDATE_MOVED: &str = "candidate_moved";

fn require_direct_ref(repo: &Path, reference: &str, symbolic_kind: &str) -> Res<()> {
    let out = run_git(repo, ["symbolic-ref", "--quiet", reference], None)?;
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
            let out = run_git(repo, ["show-ref", "--exists", reference], None)?;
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

fn advance(
    repo: &Path,
    integration: &str,
    reference: &str,
    tip: &str,
    pre_ref: &str,
    head: &str,
) -> Res<()> {
    require_direct_ref(repo, integration, "integration_ref")?;
    require_direct_ref(repo, reference, CANDIDATE_MOVED)?;
    let commands = format!(
        "option no-deref\nverify {reference} {}\noption no-deref\nupdate {integration} {head} {}\n",
        tip, pre_ref
    );
    if let Err(error) = checked(run_git(repo, ["update-ref", "--stdin"], Some(&commands))?) {
        require_candidate_tip(repo, reference, tip)?;
        return Err(error);
    }
    Ok(())
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ancestor(repo: &Path, a: &str, b: &str) -> Res<bool> {
    let out = run_git(repo, ["merge-base", "--is-ancestor", a, b], None)?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => checked(out).map(|_| false),
    }
}

pub struct Space<'a> {
    pub free: &'a dyn Fn(&Path) -> Res<u64>,
    pub floor: u64,
}

fn os_free(path: &Path) -> Res<u64> {
    #[cfg(windows)]
    let volume = {
        let e = Path::new("E:/");
        if e.is_dir() {
            e
        } else {
            path
        }
    };
    #[cfg(not(windows))]
    let volume = path;
    preflight::os_probe().free_bytes(volume)
}

fn with_os_space<T>(f: impl FnOnce(&Space) -> T) -> T {
    f(&Space {
        free: &os_free,
        floor: if cfg!(windows) { 100_000_000_000 } else { 0 },
    })
}

fn disk(space: &Space, path: &Path) -> Res<()> {
    let free = (space.free)(path)?;
    if free < space.floor {
        return Err(Failure::new(
            "disk_space",
            format!(
                "{} has {free} bytes free; need {}",
                path.display(),
                space.floor
            ),
        ));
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
    fn storage(store_path: &Path, repo: &Path) -> Res<(PathBuf, Owner, String)> {
        let (home, mut owner) = store::storage_context(store_path)?;
        base::require_slug("project", &owner.project)?;
        let wish = owner.wish.clone().unwrap_or_else(|| owner.project.clone());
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
        Ok((home, owner, wish))
    }

    fn new(store_path: &Path, repo: &Path) -> Res<Self> {
        let (home, owner, wish) = Self::storage(store_path, repo)?;
        let common =
            worktree::common_dir(repo)?.ok_or_else(|| Failure::new("git", "not a worktree"))?;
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

    fn branch(&self, unit: &str) -> String {
        format!("w/{}/{unit}", self.wish)
    }
}

fn writer_path(store: &Path, unit: &str) -> PathBuf {
    ledger::normalize(&store.join("writer-worktrees").join(unit))
}

pub(super) fn registered_writer_base(store: &Path, repo: &Path, module: &str) -> Res<Option<String>> {
    let path = ledger::normalize(repo);
    let root = ledger::normalize(&store.join("writer-worktrees"));
    let Ok(relative) = path.strip_prefix(root) else { return Ok(None) };
    let unit = relative.to_str().filter(|unit| base::require_slug("unit", unit).is_ok())
        .ok_or_else(|| Failure::new("registry_base", "repository is not an engine writer root"))?;
    if !super::read_units(store)?.iter().any(|row| row.id == unit && row.track == module && row.superseded_by().is_none()) {
        return Err(Failure::new("registry_base", "the writer must belong to the current module"));
    }
    let (home, _) = store::storage_context(store)?;
    let base = Ledger::open(&home)?.get(&path)?
        .filter(|entry| entry.state == EntryState::Present && entry.meta["engine_created"] == true)
        .and_then(|entry| entry.meta["writer_base"].as_str().filter(|base| oid(base)).map(str::to_owned))
        .ok_or_else(|| Failure::new("registry_base", "restore the engine writer's recorded original base"))?;
    Ok(Some(base))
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

fn cargo_check(repo: &Path, target: &Path, space: &Space) -> Res<()> {
    disk(space, target)?;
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
    with_os_space(|space| {
        writer_impl(store, repo, unit, space, &|checkout, _, target| {
            let target = target
                .ok_or_else(|| Failure::new("build_missing", "no Cargo manifest in writer tree"))?;
            cargo_check(checkout, target, space)
        })
    })
}

pub fn writer_for_space(
    store: &Path,
    repo: &Path,
    unit: &str,
    build: &dyn Fn(&Path, &str) -> Res<()>,
    space: &Space,
) -> Res<Writer> {
    writer_impl(store, repo, unit, space, &|path, tree, _| build(path, tree))
}

pub fn writer_for_with(
    store: &Path,
    repo: &Path,
    unit: &str,
    build: &dyn Fn(&Path, &str) -> Res<()>,
) -> Res<Writer> {
    with_os_space(|space| writer_for_space(store, repo, unit, build, space))
}

fn writer_impl(
    store: &Path,
    repo: &Path,
    unit: &str,
    space: &Space,
    build: &dyn Fn(&Path, &str, Option<&Path>) -> Res<()>,
) -> Res<Writer> {
    base::require_slug("unit", unit)?;
    let ctx = Context::new(store, repo)?;
    let path = writer_path(store, unit);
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
    let fresh = !path.try_exists().map_err(io)?;
    let new_branch = fresh && commit(repo, &branch_ref).is_err();
    if fresh {
        disk(space, &path)?;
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
        worktree::mark_writer(&path, &branch_ref)?;
    } else if !writer_checkout(&ctx, &storage, &path, &branch_ref)?
        || (!worktree::marked_writer(&path, &branch_ref)?
            && !restore_legacy_writer(store, &path, unit, &branch, &branch_ref,
                existing.as_ref().and_then(|entry| entry.meta["writer_base"].as_str()))?)
    {
        return Err(Failure::new(
            "ownership_conflict",
            "writer path is not the engine's checkout",
        ));
    }

    let (writer, target) = (|| -> Res<_> {
        let work = worktree::register_engine(&ctx.home, &path, &ctx.owner)?
            .ok_or_else(|| Failure::new("git", "writer is not a linked worktree"))?;
        let undelivered = new_branch || work.meta["writer_delivered"] == false;
        storage.set_meta(
            &path,
            json!({"writer_lock": lock_path, "writer_delivered": !undelivered}),
        )?;
        let head = commit(&path, "HEAD")?;
        let previous = work.meta["writer_base"].as_str();
        let resumed = previous.filter(|_| !undelivered && (!fresh || head != integration));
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
            if undelivered && head != integration {
                if previous.is_some_and(|old| old != head)
                    || !git(&path, &["status", "--porcelain", "--ignored=matching"])?.is_empty()
                {
                    return Err(Failure::new(
                        "tree_changed",
                        "undelivered writer has unexpected work",
                    ));
                }
                storage.set_meta(&path, json!({"writer_base": null}))?;
                git(&path, &["reset", "--keep", &integration])?;
            }
            let compose = || {
                if !undelivered && !ancestor(repo, &integration, &head)? {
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
        disk(space, target.as_deref().unwrap_or(&path))?;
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
    storage.set_meta(&path, json!({"writer_delivered": true}))?;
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
        .map(|c| super::lifecycle::reservation_identity(&c.attempt).unwrap_or(c.attempt)))
}

fn owned(ctx: &Context, storage: &Ledger, path: &Path, unit: &str) -> Res<bool> {
    let branch_ref = format!("refs/heads/{}", ctx.branch(unit));
    Ok(writer_checkout(ctx, storage, path, &branch_ref)?
        && worktree::marked_writer(path, &branch_ref)?)
}

fn writer_checkout(ctx: &Context, storage: &Ledger, path: &Path, branch_ref: &str) -> Res<bool> {
    Ok(storage.get(path)?.is_some_and(|e| {
        e.state == EntryState::Present && e.owner == ctx.owner && e.meta["engine_created"] == true
    }) && worktree::common_dir(path)?.as_ref() == Some(&ctx.common)
        && git(path, &["symbolic-ref", "HEAD"])? == branch_ref)
}

fn restore_legacy_writer(
    store: &Path,
    path: &Path,
    unit: &str,
    branch: &str,
    branch_ref: &str,
    writer_base: Option<&str>,
) -> Res<bool> {
    let data = match fs::read_to_string(store.join("writer-attempts").join(format!("{unit}.jsonl")))
    {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io(e)),
    };
    let head = commit(path, "HEAD")?;
    let matches = |row: &Value| {
        row["v"] == 1
            && row["unit"] == unit
            && row["outcome"] == "paused"
            && row["stage"] == "preserved"
            && row["branch"] == branch
            && row["path"] == json!(path)
            && row["head"] == head
            && row["attempt_id"].as_str().is_some_and(|id| base::require_slug("attempt", id).is_ok())
    };
    let mut rows = data.lines().rev().map(serde_json::from_str::<Value>);
    let Some(latest) = rows.next().transpose().map_err(io)?.filter(matches) else {
        return Ok(false);
    };
    let reflog = git(path, &["reflog", "show", "--format=%H%x09%gs", "HEAD"])?;
    if let Some(base) = writer_base.filter(|base| oid(base) && *base != head) {
        let mut history = reflog.lines().filter_map(|line| line.split_once('\t'));
        let committed_here = history.by_ref().any(|(sha, action)| {
            sha == head && (action.starts_with("commit: ") || action.starts_with("commit (amend): "))
        });
        if committed_here && history.any(|(sha, _)| sha == base) && ancestor(path, base, &head)? {
            return worktree::mark_writer(path, branch_ref).map(|()| true);
        }
    }
    for row in std::iter::once(Ok(latest)).chain(rows) {
        let row = row.map_err(io)?;
        if !matches(&row) {
            break;
        }
        if row["attempt_id"].as_str().is_some_and(|attempt| {
            let entry = format!("{head}\tcommit: wip: {attempt}");
            reflog.lines().any(|line| line == entry)
        }) {
            worktree::mark_writer(path, branch_ref)?;
            return Ok(true);
        }
    }
    Ok(false)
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
    let path = writer_path(store, unit);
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
            if let Err(error) = worktree::move_checkout(repo, &path, &location) {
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
    let path = writer_path(store, unit);
    if worktree::common_dir(repo)?.is_none() {
        let local = held()?.contains_key(&path);
        if local
            || (path.try_exists().map_err(io)?
                && Ledger::open(&Context::storage(store, repo)?.0)?.leased(&path)?)
        {
            return Err(Failure::new(
                "writer_held",
                format!("repository {} unavailable; retry release after restoring it", repo.display()),
            ));
        }
        return Ok(());
    }
    let ctx = Context::new(store, repo)?;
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
#[cfg(test)]
mod startup_tests;
mod push_target;
mod queue;
mod verified;
pub use push_target::{check_git_write, check_session_git_write};
pub(super) use verified::verified_writer;
pub(crate) use queue::land_policy;
pub(in crate::orch) use queue::supervise_land;
pub use queue::{enqueue, merge_next, merge_next_space, merge_next_with, withdraw};
