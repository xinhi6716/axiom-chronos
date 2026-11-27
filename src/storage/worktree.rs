use super::{ledger, Class, Entry, EntryState, Ledger, Owner, Policy};
use crate::base::{
    self, events, goal::Goal,
    Failure, Res,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Active,
    Dirty,
    Merged,
    Abandoned,
    Gone,
}
impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Dirty => "dirty",
            Self::Merged => "merged",
            Self::Abandoned => "abandoned",
            Self::Gone => "gone",
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub repo: PathBuf,
    pub branch: Option<String>,
    pub head: String,
    pub state: State,
    pub owner: Owner,
    pub build_caches: Vec<PathBuf>,
    pub last_used_ms: i64,
}
#[cfg(test)]
pub(crate) mod git_calls;
fn io(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
fn git<I, S>(cwd: &Path, args: I) -> Res<(bool, String, String)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    #[cfg(test)]
    git_calls::record();
    let child = base::proc::cmd("git")
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    let out = base::proc::capture(child, Duration::from_secs(20))?;
    if out.timed_out {
        return Err(Failure::new(
            "git_timeout",
            "git timed out after 20 seconds",
        ));
    }
    let stdout = if out.stdout.ends_with(&[0]) {
        String::from_utf8(out.stdout).map_err(io)?
    } else {
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    Ok((
        out.exit_code == 0,
        stdout,
        String::from_utf8_lossy(&out.stderr).trim().to_owned(),
    ))
}
fn required<I, S>(cwd: &Path, args: I) -> Res<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let (ok, out, err) = git(cwd, args)?;
    if ok {
        Ok(out)
    } else {
        Err(Failure::new("git", if err.is_empty() { out } else { err }))
    }
}
fn path_string(path: &Path) -> String {
    ledger::normalize(path).to_string_lossy().into_owned()
}
fn same(a: &Path, b: &Path) -> bool {
    let (a, b) = (path_string(a), path_string(b));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}
fn resolve(cwd: &Path, output: &str) -> PathBuf {
    let p = Path::new(output);
    ledger::normalize(&if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    })
}
struct CheckoutPaths {
    common: PathBuf,
    admin: PathBuf,
    root: PathBuf,
}
fn checkout_paths(path: &Path) -> Res<Option<CheckoutPaths>> {
    if !path.is_dir() {
        return Ok(None);
    }
    let (ok, out, error) = git(path, [
        "rev-parse", "--is-inside-work-tree", "--path-format=absolute",
        "--git-common-dir", "--absolute-git-dir", "--show-toplevel",
    ])?;
    let mut lines = out.lines();
    if lines.next() != Some("true") {
        return Ok(None);
    }
    if !ok {
        return Err(Failure::new("git", if error.is_empty() { out } else { error }));
    }
    let paths = match (lines.next(), lines.next(), lines.next(), lines.next()) {
        (Some(common), Some(admin), Some(root), None) => CheckoutPaths {
            common: resolve(path, common.trim()),
            admin: resolve(path, admin.trim()),
            root: resolve(path, root.trim()),
        },
        // Git writes paths verbatim, including newlines on filesystems that allow them.
        _ => CheckoutPaths {
            common: resolve(path, &required(path, ["rev-parse", "--git-common-dir"])?),
            admin: resolve(path, &required(path, ["rev-parse", "--absolute-git-dir"])?),
            root: resolve(path, &required(path, ["rev-parse", "--show-toplevel"])?),
        },
    };
    Ok(Some(paths))
}
pub fn common_dir(path: &Path) -> Res<Option<PathBuf>> {
    Ok(checkout_paths(path)?.map(|paths| paths.common))
}
pub fn is_linked_worktree(path: &Path) -> Res<bool> {
    Ok(checkout_paths(path)?.is_some_and(|paths| !same(&paths.admin, &paths.common)))
}
fn admin_file(path: &Path, name: &str) -> Res<PathBuf> {
    let admin = required(path, ["rev-parse", "--absolute-git-dir"])?;
    Ok(resolve(path, &admin).join(name))
}

pub(crate) fn run_git(
    repo: &Path,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    input: Option<&str>,
) -> Res<Output> {
    #[cfg(test)]
    git_calls::record();
    let mut cmd = base::proc::cmd("git");
    cmd.args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(repo);
    let Some(input) = input else {
        return cmd.stdin(Stdio::null()).output().map_err(io);
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    let sent = child
        .stdin
        .take()
        .ok_or_else(|| io("Git stdin unavailable"))
        .and_then(|mut pipe| pipe.write_all(input.as_bytes()).map_err(io));
    let output = child.wait_with_output().map_err(io)?;
    if output.status.success() {
        sent?;
    }
    Ok(output)
}

fn uncapped_git_text<S: AsRef<OsStr>>(
    repo: &Path,
    args: impl IntoIterator<Item = S>,
) -> Res<String> {
    checked_git_output(run_git(repo, args, None)?)
}

pub(crate) fn checked_git_output(output: Output) -> Res<String> {
    if !output.status.success() {
        return Err(Failure::new(
            "git",
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(crate) fn git_worktree(
    repo: &Path,
    before: &[&str],
    path: &Path,
    after: &[&str],
) -> Res<String> {
    #[cfg(test)]
    git_calls::inject_worktree_add_failure(repo, before, after)?;
    let args = before
        .iter()
        .map(OsStr::new)
        .chain(std::iter::once(path.as_os_str()))
        .chain(after.iter().map(OsStr::new));
    uncapped_git_text(repo, args)
}

fn worktree_lock(repo: &Path, path: &Path, identity: Option<&str>) -> Res<(bool, bool)> {
    let listed = uncapped_git_text(repo, ["worktree", "list", "--porcelain", "-z"])?;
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

pub(crate) fn move_checkout(repo: &Path, from: &Path, to: &Path) -> Res<String> {
    uncapped_git_text(
        repo,
        [
            "worktree".as_ref(),
            "move".as_ref(),
            "--".as_ref(),
            from.as_os_str(),
            to.as_os_str(),
        ],
    )
}

pub(crate) fn mark_writer(path: &Path, branch_ref: &str) -> Res<()> {
    write_writer_marker(&admin_file(path, "axiom-writer")?, branch_ref)
}
fn write_writer_marker(path: &Path, branch_ref: &str) -> Res<()> {
    let mut marker = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io)?;
    marker.write_all(branch_ref.as_bytes()).map_err(io)?;
    marker.sync_data().map_err(io)
}

pub(crate) fn marked_writer(path: &Path, branch_ref: &str) -> Res<bool> {
    match fs::read(admin_file(path, "axiom-writer")?) {
        Ok(marker) => Ok(marker == branch_ref.as_bytes()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(io(err)),
    }
}

pub(crate) fn validation_identity(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(admin_file(path, "locked")?) {
        Ok(marker) => Ok(Some(marker.trim_end().to_owned())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io(err)),
    }
}

pub(crate) fn remove_validation_checkout(
    common: &Path,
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
        owned = common_dir(path)?.as_deref() == Some(common)
            && validation_identity(path)?.as_deref() == identity;
    }
    if !owned && (exists || registered) {
        storage.set_meta(
            path,
            json!({"engine_created": false, "validation_checkout_id": null}),
        )?;
        return Ok(());
    }
    if owned {
        git_worktree(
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

pub(crate) fn validation_checkout_parent(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix("merge-"))
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(pid, n)| {
            [pid, n]
                .into_iter()
                .all(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn branch_head(path: &Path) -> Res<(Option<String>, String)> {
    let (ok, branch, _) = git(path, ["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    Ok((ok.then_some(branch), required(path, ["rev-parse", "HEAD"])?))
}

pub(crate) fn checkpoint(path: &Path, attempt: &str) -> Res<()> {
    checkpoint_with_message(path, &format!("wip: {attempt}"), "Paused checkpoint; not verified.")
}

pub(crate) fn checkpoint_verified(path: &Path, unit: &str) -> Res<()> {
    checkpoint_with_message(path, &format!("Verify {unit}"), "Chronos engine writer.")
}

fn checkpoint_with_message(path: &Path, subject: &str, message: &str) -> Res<()> {
    if !required(path, ["ls-files", "-u"])?.is_empty() {
        return Err(Failure::new(
            "unmerged_index",
            "resolve the index before checkpointing",
        ));
    }
    if required(path, ["status", "--porcelain", "--untracked-files=all"])?.is_empty() {
        return Ok(());
    }
    let files = |args: &[&str]| -> Res<Vec<u8>> {
        let output = base::proc::cmd("git")
            .current_dir(path)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(io)?;
        if !output.status.success() {
            return Err(Failure::new("git", String::from_utf8_lossy(&output.stderr)));
        }
        Ok(output.stdout)
    };
    let staged = files(&["diff", "--cached", "--name-only", "--no-renames", "-z"])?;
    let changed = files(&["diff", "--name-only", "--no-renames", "-z"])?;
    let staged: std::collections::HashSet<_> = staged
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .collect();
    if changed.split(|&b| b == 0).any(|p| staged.contains(p)) {
        return Err(Failure::new(
            "mixed_index",
            "checkpoint would overwrite a staged version; reconcile the index first",
        ));
    }
    required(path, ["add", "-A", "--", "."])?;
    required(
        path,
        [
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=Chronos writer",
            "-c",
            "user.email=chronos@localhost",
            "commit",
            "-m",
            subject,
            "-m",
            message,
        ],
    )?;
    Ok(())
}
fn register_inner(
    home: &Path,
    path: &Path,
    owner: &Owner,
    record_head: bool,
    engine_created: bool,
    writer_marker: Option<&str>,
) -> Res<Option<Entry>> {
    let Some(paths) = checkout_paths(path)? else {
        return Ok(None);
    };
    if same(&paths.admin, &paths.common) || !same(path, &paths.root) {
        return Ok(None);
    }
    if let Some(branch_ref) = writer_marker {
        write_writer_marker(&paths.admin.join("axiom-writer"), branch_ref)?;
    }
    let repo = paths.common;
    let (branch, head) = branch_head(path)?;
    let ledger = Ledger::open(home)?;
    let existing = ledger.get(path)?;
    let mut meta = json!({"repo": path_string(&repo), "branch": branch, "head": head});
    if existing
        .as_ref()
        .is_none_or(|e| e.state == EntryState::Deleted)
    {
        meta["worktree_state"] = json!("active");
        meta["engine_created"] = json!(engine_created);
        if record_head {
            meta["registered_head"] = json!(head);
        }
    }
    if engine_created {
        meta["engine_created"] = json!(true);
    }
    let entry = ledger.take_over(path, Class::Worktree, owner, meta)?;
    register_caches(&ledger, path, owner, true)?;
    Ok(Some(entry))
}
fn register_caches(ledger: &Ledger, path: &Path, owner: &Owner, touch: bool) -> Res<()> {
    for target in [path.join("target"), path.join("tests/desktop-smoke/target")] {
        if !target.is_dir() {
            continue;
        }
        let worktree = path_string(path);
        if touch
            || ledger.get(&target)?.is_none_or(|e| {
                e.state == EntryState::Deleted
                    || e.class != Class::BuildCache
                    || e.owner != *owner
                    || !e.meta["worktree"]
                        .as_str()
                        .is_some_and(|p| same(Path::new(p), path))
            })
        {
            ledger.take_over(
                &target,
                Class::BuildCache,
                owner,
                json!({"worktree": worktree}),
            )?;
        }
    }
    Ok(())
}
pub fn register(home: &Path, path: &Path, owner: &Owner) -> Res<Option<Entry>> {
    register_inner(home, path, owner, true, false, None)
}
pub fn register_engine(home: &Path, path: &Path, owner: &Owner) -> Res<Option<Entry>> {
    register_writer(home, path, owner, None)
}
pub(crate) fn register_writer(home: &Path, path: &Path, owner: &Owner, marker: Option<&str>) -> Res<Option<Entry>> {
    register_inner(home, path, owner, true, true, marker)
}
fn main_dir(common: &Path, repo: &Path) -> Res<PathBuf> {
    if common.file_name().is_some_and(|n| n == ".git") {
        return Ok(common.parent().unwrap_or(common).to_path_buf());
    }
    let list = listed(repo)?;
    Ok(list.first().cloned().unwrap_or_else(|| repo.to_path_buf()))
}
pub fn shared_target(home: &Path, repo_path: &Path, owner: &Owner) -> Res<Option<PathBuf>> {
    if !repo_path.join("Cargo.toml").is_file() {
        return Ok(None);
    }
    let Some(paths) = checkout_paths(repo_path)? else {
        return Ok(None);
    };
    if !same(repo_path, &paths.root) {
        return Ok(None);
    }
    let main = main_dir(&paths.common, repo_path)?;
    let normalized = path_string(&paths.common);
    let hash_input = if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized.clone()
    };
    let hash = format!("{:x}", Sha256::digest(hash_input.as_bytes()));
    let target = ledger::normalize(&home.join("build-cache").join(format!(
        "{}-{}",
        base::slug_for_dir(&main),
        &hash[..12]
    )));
    fs::create_dir_all(&target).map_err(io)?;
    let ledger = Ledger::open(home)?;
    let existing = ledger.get(&target)?;
    let mut users = existing
        .as_ref()
        .and_then(|e| e.meta["users"].as_array())
        .cloned()
        .unwrap_or_default();
    if !users
        .iter()
        .any(|u| u.as_str().is_some_and(|s| same(Path::new(s), repo_path)))
    {
        users.push(json!(path_string(repo_path)));
    }
    let cache_owner = existing.as_ref().map(|e| &e.owner).unwrap_or(owner);
    ledger.register(
        &target,
        Class::BuildCache,
        cache_owner,
        json!({"shared": true, "repo": normalized, "users": users}),
    )?;
    Ok(Some(target))
}
pub fn worker_env(home: &Path, repo_path: &Path, owner: &Owner) -> Res<Vec<(String, String)>> {
    Ok(shared_target(home, repo_path, owner)?
        .map(|p| vec![("CARGO_TARGET_DIR".into(), p.to_string_lossy().into_owned())])
        .unwrap_or_default())
}
pub fn writer_target(home: &Path, repo_path: &Path, owner: &Owner) -> Res<Option<PathBuf>> {
    if !repo_path.join("Cargo.toml").is_file()
        || checkout_paths(repo_path)?.is_none_or(|paths| !same(repo_path, &paths.root))
    {
        return Ok(None);
    }
    let mut identity = path_string(repo_path);
    if cfg!(windows) {
        identity.make_ascii_lowercase();
    }
    let hash = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let target = ledger::normalize(&home.join("build-cache").join(format!("writer-{hash}")));
    fs::create_dir_all(&target).map_err(io)?;
    Ledger::open(home)?.take_over(
        &target,
        Class::BuildCache,
        owner,
        json!({"worktree": path_string(repo_path), "worktree_state": "active"}),
    )?;
    Ok(Some(target))
}
fn listed(repo: &Path) -> Res<Vec<PathBuf>> {
    let output = required(repo, ["worktree", "list", "--porcelain"])?;
    Ok(output
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(|p| ledger::normalize(Path::new(p)))
        .collect())
}
fn goal_done(home: &Path, owner: &Owner) -> Res<bool> {
    let Some(wish) = owner.wish.as_ref() else {
        return Ok(false);
    };
    let files = match fs::read_dir(home.join("goals")) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io(e)),
    };
    for f in files {
        let path = f.map_err(io)?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let bytes = fs::read(path).map_err(io)?;
        if let Ok(g) = serde_json::from_slice::<Goal>(&bytes) {
            if g.project.as_deref() == Some(&owner.project)
                && g.wish_id.as_ref() == Some(wish)
                && matches!(g.status.as_str(), "done" | "blocked")
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
fn own_cache(e: &Entry, path: &Path) -> bool {
    e.class == Class::BuildCache
        && e.meta["shared"].as_bool() != Some(true)
        && e.meta["worktree"]
            .as_str()
            .is_some_and(|p| same(Path::new(p), path))
}
fn scan_inner(home: &Path, now_ms: i64, persist: bool) -> Res<Vec<Worktree>> {
    let ledger = Ledger::open(home)?;
    let mut entries = ledger.entries()?;
    if persist {
        for e in entries.iter().filter(|e| e.class == Class::Worktree) {
            register_caches(&ledger, &e.path, &e.owner, false)?;
        }
        entries = ledger.entries()?;
    }
    let policy = Policy::load(home)?;
    let mut result = Vec::new();
    for e in entries.iter().filter(|e| e.class == Class::Worktree) {
        let repo = PathBuf::from(e.meta["repo"].as_str().unwrap_or(""));
        let caches: Vec<_> = entries
            .iter()
            .filter(|c| own_cache(c, &e.path))
            .map(|c| c.path.clone())
            .collect();
        let mut branch = e.meta["branch"].as_str().map(str::to_owned);
        let mut head = e.meta["head"].as_str().unwrap_or("").to_owned();
        let present =
            e.path.is_dir() && repo.is_dir() && listed(&repo)?.iter().any(|p| same(p, &e.path));
        let state = if !present {
            State::Gone
        } else {
            (branch, head) = branch_head(&e.path)?;
            if !required(&e.path, ["status", "--porcelain"])?.is_empty() {
                State::Dirty
            } else {
                let mut tip = None;
                let integration = e
                    .owner
                    .wish
                    .as_deref()
                    .map(|wish| format!("refs/heads/integration/{wish}"));
                for name in integration.as_deref().into_iter().chain([
                    "refs/remotes/origin/HEAD",
                    "refs/heads/main",
                    "refs/heads/master",
                ]) {
                    let (ok, output, _) = git(&e.path, ["rev-parse", "--verify", name])?;
                    if ok {
                        tip = Some(output);
                        break;
                    }
                }
                let merged = if let Some(tip) = tip {
                    let changed = e.meta["registered_head"]
                        .as_str()
                        .map_or(head != tip, |initial| head != initial);
                    changed && git(&e.path, ["merge-base", "--is-ancestor", &head, &tip])?.0
                } else {
                    false
                };
                let age = policy
                    .build_cache_days
                    .saturating_mul(86_400_000)
                    .min(i64::MAX as u64) as i64;
                if merged {
                    State::Merged
                } else if now_ms.saturating_sub(e.last_used_ms) > age && goal_done(home, &e.owner)?
                {
                    State::Abandoned
                } else {
                    State::Active
                }
            }
        };
        if persist {
            let mut meta =
                json!({"worktree_state": state.as_str(), "branch": branch, "head": head});
            let since = if e.meta["worktree_state"].as_str() != Some(state.as_str()) {
                Some(now_ms)
            } else {
                e.meta["state_since_ms"].as_i64()
            };
            if let Some(since) = since {
                meta["state_since_ms"] = json!(since);
            }
            ledger.set_meta(&e.path, meta)?;
            for cache in &caches {
                let mut meta = json!({"worktree_state": state.as_str()});
                if let Some(since) = since {
                    meta["state_since_ms"] = json!(since);
                }
                ledger.set_meta(cache, meta)?;
            }
        }
        result.push(Worktree {
            path: e.path.clone(),
            repo,
            branch,
            head,
            state,
            owner: e.owner.clone(),
            build_caches: caches,
            last_used_ms: e.last_used_ms,
        });
    }
    if persist {
        for cache in entries
            .iter()
            .filter(|e| e.class == Class::BuildCache && e.meta["shared"].as_bool() == Some(true))
        {
            if let Some(users) = cache.meta["users"].as_array() {
                let kept: Vec<_> = users
                    .iter()
                    .filter(|u| {
                        !u.as_str().is_some_and(|p| {
                            result.iter().any(|w| {
                                matches!(w.state, State::Gone | State::Merged)
                                    && same(Path::new(p), &w.path)
                            })
                        })
                    })
                    .cloned()
                    .collect();
                if kept.len() != users.len() {
                    ledger.set_meta(&cache.path, json!({"users": kept}))?;
                }
            }
        }
    }
    Ok(result)
}
pub fn scan(home: &Path, now_ms: i64) -> Res<Vec<Worktree>> {
    scan_inner(home, now_ms, true)
}
pub fn adopt(home: &Path, repo: &Path) -> Res<Vec<Worktree>> {
    let Some(common) = common_dir(repo)? else {
        return Ok(Vec::new());
    };
    let main = main_dir(&common, repo)?;
    let owner = Owner {
        project: base::slug_for_dir(&main),
        wish: None,
    };
    let mut paths = Vec::new();
    for path in listed(repo)? {
        if !same(&path, &main) && is_linked_worktree(&path)? {
            let ledger = Ledger::open(home)?;
            if ledger.get(&path)?.is_none() {
                register_inner(home, &path, &owner, false, false, None)?;
            }
            paths.push(path);
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64;
    Ok(scan(home, now)?
        .into_iter()
        .filter(|w| paths.iter().any(|p| same(p, &w.path)))
        .collect())
}
pub const EVENT_CLEANUP_AVAILABLE: &str = "worktree_cleanup_available";
pub fn announce_merged(home: &Path, now_ms: i64) -> Res<Vec<Worktree>> {
    let ledger = Ledger::open(home)?;
    let mut announced = Vec::new();
    for w in scan(home, now_ms)?
        .into_iter()
        .filter(|w| w.state == State::Merged)
    {
        let entry = ledger.get(&w.path)?.unwrap();
        if entry.meta["announced_head"].as_str() == Some(&w.head) {
            continue;
        }
        let data = json!({"path": w.path, "branch": w.branch, "build_caches": w.build_caches});
        if let Some(wish) = &w.owner.wish {
            let store = base::wish_store(home, &w.owner.project, Some(wish))?;
            if store.is_dir() {
                events::append_event(&store, EVENT_CLEANUP_AVAILABLE, None, None, data.clone())?;
            }
        }
        fs::create_dir_all(super::dir(home)).map_err(io)?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(super::dir(home).join("events.jsonl"))
            .map_err(io)?;
        writeln!(file, "{}", json!({"ts": base::now_iso(), "kind": EVENT_CLEANUP_AVAILABLE, "path": w.path, "branch": w.branch, "build_caches": w.build_caches})).map_err(io)?;
        ledger.set_meta(&w.path, json!({"announced_head": w.head}))?;
        announced.push(w);
    }
    Ok(announced)
}

mod removal;
pub use removal::{cleanup, remove, CleanupReport, Removal, SpaceChange};
