use super::{dag, store};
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

fn worktree_lock(repo: &Path, path: &Path, identity: Option<&str>) -> Res<(bool, bool)> {
    let listed = git(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let mut entries = listed.split("\0\0").filter(|entry| {
        entry
            .split('\0')
            .next()
            .and_then(|field| field.strip_prefix("worktree "))
            .is_some_and(|dir| ledger::normalize(Path::new(dir)) == path)
    });
    let Some(entry) = entries.next() else {
        return Ok((false, false));
    };
    let matches = identity.is_some_and(|id| {
        entry
            .split('\0')
            .any(|field| field.strip_prefix("locked ") == Some(id))
    });
    Ok((true, matches && entries.next().is_none()))
}

fn checkout_marker(path: &Path) -> Res<Option<String>> {
    let dir = git(path, &["rev-parse", "--absolute-git-dir"])?;
    match fs::read_to_string(Path::new(&dir).join("locked")) {
        Ok(marker) => Ok(Some(marker.trim_end().to_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io(error)),
    }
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
        tip, pre_ref
    );
    let sent = git
        .stdin
        .take()
        .ok_or_else(|| io("git update-ref stdin is unavailable"))
        .and_then(|mut pipe| pipe.write_all(commands.as_bytes()).map_err(io));
    if let Err(error) = checked(git.wait_with_output().map_err(io)?) {
        require_candidate_tip(repo, reference, tip)?;
        return Err(error);
    }
    sent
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

fn real_gate(store: &Path, repo: &Path, tree: &str) -> Res<()> {
    crate::orch::validation::integration_gate(store, repo, tree).map_err(|error| {
        let ci_failure = error
            .message
            .strip_prefix("CI failure for ")
            .and_then(|message| message.split_once(" on "))
            .is_some_and(|(candidate, _)| {
                candidate.strip_prefix("tree:").unwrap_or(candidate) == tree
            });
        if error.kind == "integration_gate" && ci_failure {
            Failure::new("gate_red", error.message)
        } else {
            error
        }
    })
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
    let fresh = !path.exists();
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
    } else if !existing
        .is_some_and(|e| e.state == EntryState::Present && e.meta["engine_created"] == true)
        || worktree::common_dir(&path)?.as_ref() != Some(&ctx.common)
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

mod queue;
pub use queue::{enqueue, merge_next, merge_next_space, merge_next_with, withdraw};
