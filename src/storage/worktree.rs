use super::{
    ledger,
    retention::{self, AuditRecord},
    Class, Entry, EntryState, Ledger, Owner, Policy,
};
use crate::base::{self, events, goal::Goal, Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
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

fn io(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
fn git<I, S>(cwd: &Path, args: I) -> Res<(bool, String, String)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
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
pub fn common_dir(path: &Path) -> Res<Option<PathBuf>> {
    if !path.is_dir() {
        return Ok(None);
    }
    let (ok, inside, _) = git(path, ["rev-parse", "--is-inside-work-tree"])?;
    if !ok || inside != "true" {
        return Ok(None);
    }
    Ok(Some(resolve(
        path,
        &required(path, ["rev-parse", "--git-common-dir"])?,
    )))
}
pub fn is_linked_worktree(path: &Path) -> Res<bool> {
    let Some(common) = common_dir(path)? else {
        return Ok(false);
    };
    let dir = resolve(path, &required(path, ["rev-parse", "--git-dir"])?);
    Ok(!same(&dir, &common))
}
fn root(path: &Path) -> Res<PathBuf> {
    Ok(resolve(
        path,
        &required(path, ["rev-parse", "--show-toplevel"])?,
    ))
}
fn branch_head(path: &Path) -> Res<(Option<String>, String)> {
    let (ok, branch, _) = git(path, ["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    Ok((ok.then_some(branch), required(path, ["rev-parse", "HEAD"])?))
}

pub(crate) fn checkpoint(path: &Path, attempt: &str) -> Res<()> {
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
            &format!("wip: {attempt}"),
            "-m",
            "Paused checkpoint; not verified.",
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
) -> Res<Option<Entry>> {
    if !is_linked_worktree(path)? || !same(path, &root(path)?) {
        return Ok(None);
    }
    let repo = common_dir(path)?.unwrap();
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
    register_inner(home, path, owner, true, false)
}
pub fn register_engine(home: &Path, path: &Path, owner: &Owner) -> Res<Option<Entry>> {
    register_inner(home, path, owner, true, true)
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
    let Some(common) = common_dir(repo_path)? else {
        return Ok(None);
    };
    if !same(repo_path, &root(repo_path)?) {
        return Ok(None);
    }
    let main = main_dir(&common, repo_path)?;
    let normalized = path_string(&common);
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
    Ok(writer_target(home, repo_path, owner)?
        .map(|p| vec![("CARGO_TARGET_DIR".into(), p.to_string_lossy().into_owned())])
        .unwrap_or_default())
}
pub fn writer_target(home: &Path, repo_path: &Path, owner: &Owner) -> Res<Option<PathBuf>> {
    if !repo_path.join("Cargo.toml").is_file()
        || common_dir(repo_path)?.is_none()
        || !same(repo_path, &root(repo_path)?)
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
                register_inner(home, &path, &owner, false, false)?;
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
#[derive(Debug)]
pub enum Removal {
    Planned {
        worktree: Worktree,
        caches: Vec<PathBuf>,
    },
    Removed {
        records: Vec<AuditRecord>,
    },
}
#[derive(Debug, Serialize)]
pub struct SpaceChange {
    pub volume: String,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub reclaimed_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct CleanupReport {
    pub space: Vec<SpaceChange>,
    pub pruned: Vec<PathBuf>,
    pub held_back: Vec<(PathBuf, String)>,
}

pub fn cleanup(home: &Path, confirmed: &[PathBuf], now_ms: i64) -> Res<CleanupReport> {
    let trees = scan_inner(home, now_ms, false)?;
    for path in confirmed {
        if !trees.iter().any(|w| same(&w.path, path)) {
            return Err(Failure::new(
                "not_found",
                format!("not a registered worktree: {}", path.display()),
            ));
        }
    }
    let probe = super::preflight::os_probe();
    let mut volumes = std::collections::BTreeMap::new();
    for path in std::iter::once(home).chain(
        trees
            .iter()
            .flat_map(|w| std::iter::once(&w.path).chain(&w.build_caches))
            .map(PathBuf::as_path),
    ) {
        if let std::collections::btree_map::Entry::Vacant(entry) =
            volumes.entry(probe.volume(path)?)
        {
            entry.insert((path.to_owned(), probe.free_bytes(path)?));
        }
    }
    let mut report = CleanupReport {
        space: vec![],
        pruned: vec![],
        held_back: vec![],
    };
    for w in trees {
        if !confirmed.iter().any(|p| same(p, &w.path)) {
            report.held_back.push((w.path, "not confirmed".into()));
            continue;
        }
        match remove_inner(home, &w.path, true, now_ms) {
            Ok((Removal::Removed { records }, root)) => {
                for record in root.into_iter().chain(records) {
                    let path = PathBuf::from(record.path);
                    if record.outcome == "done" {
                        report.pruned.push(path);
                    } else if record.outcome.starts_with("skipped:") {
                        report.held_back.push((path, record.outcome));
                    } else {
                        return Err(Failure::new(
                            "cleanup_failed",
                            format!("{}: {}", path.display(), record.outcome),
                        ));
                    }
                }
            }
            Err(err) if matches!(err.kind.as_str(), "worktree_busy" | "not_engine_worktree") => {
                report.held_back.push((w.path, err.message));
            }
            Err(err) => return Err(err),
            Ok(_) => {
                return Err(Failure::new(
                    "cleanup_failed",
                    "confirmed removal was not executed",
                ))
            }
        }
    }
    for (volume, (path, before_bytes)) in volumes {
        if probe.volume(&path)? != volume {
            return Err(Failure::new("volume_changed", path.display().to_string()));
        }
        let after_bytes = probe.free_bytes(&path)?;
        report.space.push(SpaceChange {
            volume,
            before_bytes,
            after_bytes,
            reclaimed_bytes: after_bytes.saturating_sub(before_bytes),
        });
    }
    Ok(report)
}

pub fn remove(home: &Path, path: &Path, confirmed: bool, now_ms: i64) -> Res<Removal> {
    remove_inner(home, path, confirmed, now_ms).map(|(out, _)| out)
}

fn deletion(home: &Path, entry: &Entry, outcome: &str) -> Res<AuditRecord> {
    let record = AuditRecord {
        ts: base::now_iso(),
        path: entry.path.to_string_lossy().into_owned(),
        class: entry.class,
        size_bytes: entry.size_bytes,
        action: retention::Action::Delete,
        reason: "user_confirmed".into(),
        outcome: outcome.into(),
        project: entry.owner.project.clone(),
        wish: entry.owner.wish.clone(),
    };
    let mut line = serde_json::to_vec(&record).map_err(io)?;
    line.push(b'\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(retention::audit_log(home))
        .map_err(io)?;
    file.lock().map_err(io)?;
    file.write_all(&line)
        .and_then(|()| file.sync_data())
        .map_err(io)?;
    Ok(record)
}

fn remove_inner(
    home: &Path,
    path: &Path,
    confirmed: bool,
    now_ms: i64,
) -> Res<(Removal, Option<AuditRecord>)> {
    let ledger = Ledger::open(home)?;
    let original = ledger
        .get(path)?
        .ok_or_else(|| Failure::new("not_found", "worktree not found"))?;
    let _slot = original.meta["writer_lock"]
        .as_str()
        .map(|p| -> Res<fs::File> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(p)
                .map_err(io)?;
            file.try_lock().map_err(|e| match e {
                fs::TryLockError::WouldBlock => Failure::new("worktree_busy", "leased writer slot"),
                fs::TryLockError::Error(e) => io(e),
            })?;
            Ok(file)
        })
        .transpose()?;
    let worktree = scan_inner(home, now_ms, false)?
        .into_iter()
        .find(|w| same(&w.path, path))
        .ok_or_else(|| Failure::new("not_found", "worktree not found"))?;
    if matches!(
        worktree.state,
        State::Dirty | State::Active | State::Abandoned
    ) {
        return Err(Failure::new(
            "worktree_busy",
            format!("{} worktree", worktree.state.as_str()),
        ));
    }
    if ledger.kept(&worktree.path)? {
        return Err(Failure::new("worktree_busy", "keep policy"));
    }
    if ledger.in_use(&worktree.path)? {
        return Err(Failure::new("worktree_busy", "leased worktree"));
    }
    let entry = ledger
        .get(&worktree.path)?
        .ok_or_else(|| Failure::new("not_found", "worktree disappeared"))?;
    if entry.meta["engine_created"] != true {
        return Err(Failure::new(
            "not_engine_worktree",
            "discovered worktrees are audit-only",
        ));
    }
    let caches = worktree.build_caches.clone();
    if !confirmed {
        let mut eligible = Vec::new();
        for path in caches {
            if !ledger.in_use(&path)? {
                eligible.push(path);
            }
        }
        return Ok((
            Removal::Planned {
                worktree,
                caches: eligible,
            },
            None,
        ));
    }
    let mut nested = Vec::new();
    for cache in &caches {
        if cache.starts_with(&worktree.path) && cache.try_exists().map_err(io)? {
            nested.push(
                ledger
                    .get(cache)?
                    .ok_or_else(|| Failure::new("conflict", "cache registration changed"))?,
            );
        }
    }
    let mut root_record = None;
    if worktree.state != State::Gone {
        let mut args = vec![
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ];
        for (dir, exclude) in [
            ("target", ":(exclude,top)target"),
            (
                "tests/desktop-smoke/target",
                ":(exclude,top)tests/desktop-smoke/target",
            ),
        ] {
            if nested
                .iter()
                .any(|e| e.owner == entry.owner && e.path == worktree.path.join(dir))
            {
                args.push(exclude);
            }
        }
        if !required(&worktree.path, args)?.is_empty() {
            return Err(Failure::new(
                "worktree_busy",
                "ignored files outside registered build caches",
            ));
        }
        let args: [&OsStr; 3] = [
            OsStr::new("worktree"),
            OsStr::new("remove"),
            worktree.path.as_os_str(),
        ];
        let (ok, out, err) = git(&worktree.repo, args)?;
        if !ok {
            return Err(Failure::new(
                "worktree_busy",
                if err.is_empty() { out } else { err },
            ));
        }
        root_record = Some(deletion(home, &entry, "done")?);
    } else if worktree.path.try_exists().map_err(io)? {
        return Err(Failure::new(
            "worktree_busy",
            "unlisted worktree path still exists",
        ));
    }
    let mut records = Vec::new();
    for cache in &caches {
        let Some(cache_entry) = ledger.get(cache)? else {
            return Err(Failure::new("conflict", "cache registration changed"));
        };
        if !own_cache(&cache_entry, &worktree.path) || cache_entry.owner != entry.owner {
            return Err(Failure::new("conflict", "cache ownership changed"));
        }
        if nested.iter().any(|e| e.path == *cache) && !cache.try_exists().map_err(io)? {
            ledger.mark_deleted(cache, now_ms)?;
            records.push(deletion(home, &cache_entry, "done")?);
        } else if ledger.kept(cache)? {
            records.push(deletion(home, &cache_entry, "skipped: keep policy")?);
        } else if cache.try_exists().map_err(io)? {
            records.push(retention::remove_entry(
                home,
                cache,
                "user_confirmed",
                now_ms,
            ));
        } else {
            ledger.mark_deleted(cache, now_ms)?;
        }
    }
    for cache in ledger
        .entries()?
        .into_iter()
        .filter(|e| e.class == Class::BuildCache && e.meta["shared"].as_bool() == Some(true))
    {
        if let Some(users) = cache.meta["users"].as_array() {
            let kept: Vec<_> = users
                .iter()
                .filter(|u| {
                    !u.as_str()
                        .is_some_and(|p| same(Path::new(p), &worktree.path))
                })
                .cloned()
                .collect();
            if kept.len() != users.len() {
                ledger.set_meta(&cache.path, json!({"users": kept}))?;
            }
        }
    }
    ledger.mark_deleted(&worktree.path, now_ms)?;
    Ok((Removal::Removed { records }, root_record))
}
