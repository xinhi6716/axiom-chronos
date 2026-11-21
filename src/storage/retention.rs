//! Conservative retention planning, execution and auditing.
use super::{archive, ledger, Class, Entry, EntryState, Ledger, Owner, Policy};
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const SAFE_CLASSES: [Class; 3] = [Class::Scratch, Class::BuildCache, Class::EngineCopy];
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Delete,
    Compress,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Routine,
    Pressure,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Planned {
    pub path: PathBuf,
    pub class: Class,
    pub owner: Owner,
    pub action: Action,
    pub reason: String,
    pub size_bytes: Option<u64>,
    pub last_used_ms: i64,
}
#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub items: Vec<Planned>,
    pub kept: Vec<(PathBuf, String)>,
    pub reclaimable_bytes: u64,
    pub unmeasured: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRecord {
    pub ts: String,
    pub path: String,
    pub class: Class,
    pub size_bytes: Option<u64>,
    pub action: Action,
    pub reason: String,
    pub outcome: String,
    pub project: String,
    pub wish: Option<String>,
}
#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    pub freed_bytes: u64,
    pub records: Vec<AuditRecord>,
}
fn error(e: impl std::fmt::Display) -> Failure {
    Failure::new("storage", e.to_string())
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
fn shared_busy(e: &Entry) -> bool {
    e.meta["shared"].as_bool() == Some(true)
        && !e.meta["users"].as_array().is_some_and(|u| u.is_empty())
}
fn cache_reason(e: &Entry, policy: &Policy, mode: Mode, now_ms: i64) -> Option<&'static str> {
    if shared_busy(e) {
        return None;
    }
    // A build lane belongs to no worktree: it is reclaimable once idle. Planning skips a
    // leased lane and deletion re-checks the lease, so a lane in use is never removed.
    if e.meta["lane"].as_bool() == Some(true) {
        let days = policy
            .build_cache_days
            .saturating_mul(86_400_000)
            .min(i64::MAX as u64) as i64;
        let idle = now_ms.saturating_sub(e.last_used_ms) >= days;
        return (mode == Mode::Pressure || idle).then_some("idle_lane");
    }
    let reason = match e.meta["worktree_state"].as_str()? {
        "merged" => "merged_worktree_cache",
        "abandoned" => "abandoned_worktree_cache",
        "gone" => "gone_worktree_cache",
        _ => return None,
    };
    if mode == Mode::Routine {
        let since = e.meta["state_since_ms"].as_i64()?;
        let days = policy
            .build_cache_days
            .saturating_mul(86_400_000)
            .min(i64::MAX as u64) as i64;
        if now_ms.saturating_sub(since) < days {
            return None;
        }
    }
    Some(reason)
}
pub fn is_reclaimable(e: &Entry, policy: &Policy, now_ms: i64) -> bool {
    if e.state != EntryState::Present {
        return false;
    }
    match e.class {
        Class::Scratch => now_ms.saturating_sub(e.last_used_ms) > 600_000,
        Class::BuildCache => cache_reason(e, policy, Mode::Routine, now_ms).is_some(),
        _ => false,
    }
}
fn same(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}
fn within(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        PathBuf::from(a.to_string_lossy().to_lowercase())
            .starts_with(PathBuf::from(b.to_string_lossy().to_lowercase()))
    }
    #[cfg(not(windows))]
    {
        a.starts_with(b)
    }
}
fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}
// Reject links anywhere in the path, including junctions in its parents.
fn no_links(path: &Path) -> bool {
    for p in path.ancestors() {
        match fs::symlink_metadata(p) {
            Ok(m) if link(&m) => return false,
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return false,
        }
    }
    true
}
fn planned(e: &Entry, path: PathBuf, action: Action, reason: &str, size: Option<u64>) -> Planned {
    Planned {
        path,
        class: e.class,
        owner: e.owner.clone(),
        action,
        reason: reason.into(),
        size_bytes: size,
        last_used_ms: e.last_used_ms,
    }
}
fn add(plan: &mut Plan, item: Planned) {
    if item.action == Action::Delete {
        if let Some(n) = item.size_bytes {
            plan.reclaimable_bytes = plan.reclaimable_bytes.saturating_add(n);
        } else {
            plan.unmeasured += 1;
        }
    }
    plan.items.push(item);
}
fn collect_files(
    e: &Entry,
    path: &Path,
    entries: &[Entry],
    now: SystemTime,
    days: u64,
    plan: &mut Plan,
) -> Res<()> {
    if path.file_name().is_some_and(is_tombstone) {
        return Ok(());
    }
    if !no_links(path) {
        return Ok(());
    }
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(x) if x.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(x) => return Err(error(x)),
    };
    if !same(path, &e.path) && entries.iter().any(|other| same(&other.path, path)) {
        return Ok(());
    }
    if m.is_dir() {
        for child in fs::read_dir(path).map_err(error)? {
            collect_files(e, &child.map_err(error)?.path(), entries, now, days, plan)?;
        }
    } else if m.is_file() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name != "events.jsonl"
            && !name.ends_with(".lock")
            && archive::eligible(path, now, days)
            && archive::can_compress(path).map_err(error)?
        {
            add(
                plan,
                planned(
                    e,
                    path.to_path_buf(),
                    Action::Compress,
                    "aged_30_days",
                    Some(m.len()),
                ),
            );
        }
    }
    Ok(())
}
fn installed_engine_directory(root: &Path, path: &Path) -> Res<Option<fs::Metadata>> {
    if !path.parent().is_some_and(|parent| same(parent, root)) {
        return Ok(None);
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.is_dir().then_some(metadata)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(e)),
    }
}

fn obsolete_engine_copies(entries: &[Entry], root: &Path, current: &Path) -> Res<HashSet<i64>> {
    let mut obsolete = HashSet::new();
    let mut previous = None;
    for entry in entries.iter().filter(|e| e.class == Class::EngineCopy && !same(&e.path, current)) {
        let Some(metadata) = installed_engine_directory(root, &entry.path)? else {
            continue;
        };
        let last_used = if entry.last_used_ms > 0 {
            entry.last_used_ms
        } else {
            let modified = metadata.modified().map_err(error)?;
            let age = modified.duration_since(UNIX_EPOCH).map_err(error)?;
            age.as_millis().min(i64::MAX as u128) as i64
        };
        obsolete.insert(entry.id);
        if previous.is_none_or(|(at, _)| last_used >= at) {
            previous = Some((last_used, entry.id));
        }
    }
    if let Some((_, id)) = previous {
        obsolete.remove(&id);
    }
    Ok(obsolete)
}

pub fn plan(home: &Path, policy: &Policy, mode: Mode, now_ms: i64, build_id: &str) -> Res<Plan> {
    let ledger = Ledger::open(home)?;
    let entries = ledger.entries()?;
    let mut result = Plan::default();
    let root = ledger::normalize(&home.join("engine"));
    let current = ledger::normalize(&root.join(format!(
        "{}-{build_id}",
        env!("CARGO_PKG_VERSION")
    )));
    let obsolete = obsolete_engine_copies(&entries, &root, &current)?;
    let system_time = UNIX_EPOCH
        .checked_add(Duration::from_millis(now_ms.max(0) as u64))
        .unwrap_or(UNIX_EPOCH);
    for e in &entries {
        let used = ledger.in_use(&e.path)?;
        let reason = match e.class {
            Class::Scratch if !used && now_ms.saturating_sub(e.last_used_ms) > 600_000 => {
                Some("orphan_scratch")
            }
            Class::BuildCache if !used => cache_reason(e, policy, mode, now_ms),
            Class::EngineCopy if !used && obsolete.contains(&e.id) => {
                Some("engine_retention")
            }
            _ => None,
        };
        if let Some(reason) = reason {
            add(
                &mut result,
                planned(e, e.path.clone(), Action::Delete, reason, e.size_bytes),
            );
        } else {
            result.kept.push((
                e.path.clone(),
                if used { "in_use" } else { "retained" }.into(),
            ));
            if mode == Mode::Routine && !used && matches!(e.class, Class::Logs | Class::Evidence) {
                collect_files(
                    e,
                    &e.path,
                    &entries,
                    system_time,
                    policy.compress_after_days,
                    &mut result,
                )?;
            }
        }
    }
    Ok(result)
}
pub fn audit_log(home: &Path) -> PathBuf {
    home.join("storage").join("deletions.jsonl")
}
fn audit(home: &Path, record: &AuditRecord) -> Res<()> {
    fs::create_dir_all(home.join("storage")).map_err(error)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(audit_log(home))
        .map_err(error)?;
    file.lock().map_err(error)?;
    let mut line = serde_json::to_vec(record).map_err(error)?;
    line.push(b'\n');
    file.write_all(&line).map_err(error)?;
    file.flush().map_err(error)?;
    Ok(())
}
fn record(item: &Planned, outcome: String) -> AuditRecord {
    AuditRecord {
        ts: base::now_iso(),
        path: item.path.to_string_lossy().into_owned(),
        class: item.class,
        size_bytes: item.size_bytes,
        action: item.action,
        reason: item.reason.clone(),
        outcome,
        project: item.owner.project.clone(),
        wish: item.owner.wish.clone(),
    }
}
fn check(home: &Path, ledger: &Ledger, item: &Planned) -> Res<Option<String>> {
    if !no_links(&item.path) || !same(&ledger::normalize(&item.path), &item.path) {
        return Ok(Some("path changed or contains a link".into()));
    }
    let entries = ledger.entries()?;
    let entry = if item.action == Action::Delete {
        entries.iter().find(|e| same(&e.path, &item.path))
    } else {
        entries
            .iter()
            .filter(|e| within(&item.path, &e.path))
            .max_by_key(|e| e.path.components().count())
    };
    let Some(e) = entry else {
        return Ok(Some("entry is not present".into()));
    };
    if e.class != item.class || e.owner != item.owner {
        return Ok(Some("class or owner changed".into()));
    }
    if e.last_used_ms > item.last_used_ms {
        return Ok(Some("entry used since planning".into()));
    }
    if ledger.in_use(&e.path)? {
        return Ok(Some("in use".into()));
    }
    if item.action == Action::Delete {
        if !SAFE_CLASSES.contains(&item.class) {
            return Ok(Some("class is protected".into()));
        }
        if item.class == Class::EngineCopy
            && installed_engine_directory(&ledger::normalize(&home.join("engine")), &item.path)?.is_none()
        {
            return Ok(Some("entry is not an installed engine directory".into()));
        }
        if item.class == Class::BuildCache && shared_busy(e) {
            return Ok(Some("shared cache has users".into()));
        }
        if entries
            .iter()
            .any(|other| other.id != e.id && within(&other.path, &item.path))
        {
            return Ok(Some("registered descendant".into()));
        }
        let root = ledger::normalize(home);
        let allowed = !within(&root, &item.path)
            && (within(&item.path, &root)
                || (e.class == Class::Scratch
                    && e.path
                        .ancestors()
                        .skip(1)
                        .any(|p| p.file_name().is_some_and(|name| name == "scratch")))
                || entries.iter().any(|r| {
                    matches!(r.class, Class::Worktree | Class::BuildCache)
                        && within(&item.path, &r.path)
                }));
        if !allowed {
            return Ok(Some("outside permitted roots".into()));
        }
    } else {
        if !matches!(item.class, Class::Logs | Class::Evidence) {
            return Ok(Some("compression outside permitted roots".into()));
        }
        let name = item.path.file_name().unwrap_or_default().to_string_lossy();
        if name == "events.jsonl" || name.ends_with(".lock") {
            return Ok(Some("protected file or archive exists".into()));
        }
        let archived = archive::archived_path(&item.path);
        if !archive::can_compress(&item.path).map_err(error)? {
            return Ok(Some("protected file or archive exists".into()));
        }
        if ledger.in_use(&archived)? {
            return Ok(Some("in use".into()));
        }
    }
    Ok(None)
}
const TOMBSTONE_PREFIX: &str = ".axiom-retention-";

pub(super) fn is_tombstone(name: &OsStr) -> bool {
    name.as_encoded_bytes().strip_prefix(TOMBSTONE_PREFIX.as_bytes()).is_some_and(|token| {
        token.len() == 32 && token.iter().all(u8::is_ascii_hexdigit)
    })
}

struct Claim {
    token: String,
    item: Planned,
}

impl Claim {
    fn tombstone(&self) -> PathBuf {
        self.item.path.with_file_name(format!("{TOMBSTONE_PREFIX}{}", self.token))
    }

    fn try_lock(&self, ledger: &Ledger) -> Res<Option<File>> {
        let file = OpenOptions::new().create(true).truncate(false).read(true).write(true)
            .open(ledger.retention_lock_path(&self.token)).map_err(error)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(error(e)),
        }
    }

    fn overlaps(&self, path: &Path) -> bool {
        let overlaps = |other: &Path| within(other, path) || within(path, other);
        overlaps(&self.item.path) || match self.item.action {
            Action::Delete => overlaps(&self.tombstone()),
            Action::Compress => overlaps(&archive::archived_path(&self.item.path)),
        }
    }
}

fn claims(ledger: &Ledger) -> Res<Vec<Claim>> {
    let mut stmt = ledger.conn().prepare("SELECT token, item FROM ledger_retention").map_err(error)?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(error)?;
    rows.map(|row| {
        let (token, item) = row.map_err(error)?;
        if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(error("invalid retention token"));
        }
        Ok(Claim { token, item: serde_json::from_str(&item).map_err(error)? })
    }).collect()
}

pub(super) fn check_claim(ledger: &Ledger, path: &Path) -> Res<()> {
    for claim in claims(ledger)?.into_iter().filter(|claim| claim.overlaps(path)) {
        if claim.item.action == Action::Compress {
            if let Some(lock) = claim.try_lock(ledger)? {
                forget_claim(ledger, &claim, lock)?;
                continue;
            }
        }
        return Err(Failure::new("retention_in_progress", format!("retention owns {}", path.display())));
    }
    Ok(())
}

fn metadata(path: &Path) -> Res<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(e)),
    }
}

fn forget_claim(ledger: &Ledger, claim: &Claim, lock: File) -> Res<()> {
    drop(lock);
    match fs::remove_file(ledger.retention_lock_path(&claim.token)) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(error(e)),
    }
    ledger.conn().execute("DELETE FROM ledger_retention WHERE token=?1", [&claim.token]).map_err(error)?;
    Ok(())
}

fn finish_claim(
    ledger: &Ledger,
    claim: &Claim,
    lock: File,
) -> Res<(String, u64)> {
    let result = match claim.item.action {
        Action::Delete => remove_tombstone(claim),
        Action::Compress => archive::compress(&claim.item.path)
            .map(|c| c.original_bytes.saturating_sub(c.archived_bytes)),
    };
    if result.is_ok() || claim.item.action == Action::Compress {
        let _paths = ledger.lock_paths()?;
        forget_claim(ledger, claim, lock)?;
    }
    result.map(|bytes| ("done".into(), bytes))
}

fn remove_tombstone(claim: &Claim) -> Res<u64> {
    let tombstone = claim.tombstone();
    let payload = tombstone.join("payload");
    if !no_links(&tombstone) {
        return Err(error("retention tombstone contains a link"));
    }
    if let Some(m) = metadata(&payload)? {
        if m.is_dir() && !link(&m) {
            fs::remove_dir_all(&payload).map_err(error)?;
        } else {
            fs::remove_file(&payload).map_err(error)?;
        }
    }
    fs::remove_dir(&tombstone).map_err(error)?;
    Ok(claim.item.size_bytes.unwrap_or(0))
}

fn perform(
    home: &Path,
    ledger: &Ledger,
    item: &Planned,
    now_ms: i64,
    cancelled: &dyn Fn() -> bool,
    before_io: impl FnOnce(),
) -> (AuditRecord, u64) {
    let run = || -> Res<(String, u64)> {
        if cancelled() {
            return Ok(("cancelled".into(), 0));
        }
        let paths = ledger.lock_paths()?;
        if cancelled() {
            return Ok(("cancelled".into(), 0));
        }
        if let Some(why) = check(home, ledger, item)? {
            return Ok((format!("skipped: {why}"), 0));
        }
        check_claim(ledger, &item.path)?;
        if item.action == Action::Compress {
            check_claim(ledger, &archive::archived_path(&item.path))?;
        }
        let claim = Claim { token: base::unique(), item: item.clone() };
        let description = serde_json::to_string(item).map_err(error)?;
        ledger.conn().execute(
            "INSERT INTO ledger_retention(token,item) VALUES(?1,?2)",
            rusqlite::params![claim.token, description],
        ).map_err(error)?;
        let lock = claim.try_lock(ledger)?.ok_or_else(|| error("new retention claim is locked"))?;
        if item.action == Action::Delete {
            let tombstone = claim.tombstone();
            if let Err(e) = fs::create_dir(&tombstone) {
                forget_claim(ledger, &claim, lock)?;
                return Err(error(e));
            }
            if let Err(e) = fs::rename(&item.path, tombstone.join("payload")) {
                fs::remove_dir(&tombstone).map_err(error)?;
                forget_claim(ledger, &claim, lock)?;
                return Err(error(e));
            }
            ledger.mark_deleted(&item.path, now_ms)?;
        }
        drop(paths);
        before_io();
        finish_claim(ledger, &claim, lock)
    };
    let (outcome, freed) = run().unwrap_or_else(|e| (format!("failed: {e}"), 0));
    (record(item, outcome), freed)
}

fn resume_delete(ledger: &Ledger, claim: &Claim, now_ms: i64) -> Res<Option<(String, u64)>> {
    let paths = ledger.lock_paths()?;
    let pending: bool = ledger.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM ledger_retention WHERE token=?1)",
        [&claim.token], |r| r.get(0),
    ).map_err(error)?;
    if !pending {
        return Ok(None);
    }
    let Some(lock) = claim.try_lock(ledger)? else {
        return Ok(None);
    };
    let tombstone = claim.tombstone();
    if !no_links(&tombstone) {
        return Err(error("retention tombstone contains a link"));
    }
    if metadata(&tombstone.join("payload"))?.is_none() {
        if metadata(&tombstone)?.is_some() {
            fs::remove_dir(&tombstone).map_err(error)?;
        }
        forget_claim(ledger, claim, lock)?;
        return Ok(None);
    }
    if metadata(&claim.item.path)?.is_none() {
        ledger.mark_deleted(&claim.item.path, now_ms)?;
    }
    drop(paths);
    finish_claim(ledger, claim, lock).map(Some)
}

fn recover(ledger: &Ledger, claim: &Claim, now_ms: i64) -> Option<(AuditRecord, u64)> {
    let result = resume_delete(ledger, claim, now_ms)
        .unwrap_or_else(|e| Some((format!("failed: {e}"), 0)));
    result.map(|(outcome, bytes)| (record(&claim.item, outcome), bytes))
}

pub fn execute(home: &Path, plan: &Plan, now_ms: i64, cancel: &AtomicBool) -> Res<Outcome> {
    let ledger = Ledger::open(home)?;
    let mut out = Outcome::default();
    let mut resumed = HashSet::new();
    for claim in claims(&ledger)?.into_iter().filter(|c| c.item.action == Action::Delete) {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        if let Some((rec, bytes)) = recover(&ledger, &claim, now_ms) {
            audit(home, &rec)?;
            out.freed_bytes = out.freed_bytes.saturating_add(bytes);
            out.records.push(rec);
            resumed.insert((claim.item.path, claim.item.action));
        }
    }
    for item in &plan.items {
        if resumed.contains(&(item.path.clone(), item.action)) {
            continue;
        }
        let (rec, bytes) = perform(home, &ledger, item, now_ms, &|| cancel.load(Ordering::SeqCst), || {});
        audit(home, &rec)?;
        out.freed_bytes = out.freed_bytes.saturating_add(bytes);
        out.records.push(rec);
    }
    Ok(out)
}
pub fn remove_entry(home: &Path, path: &Path, reason: &str, now_ms: i64) -> AuditRecord {
    remove_one(home, path, None, reason, now_ms, false)
}
pub fn remove_scratch(
    home: &Path,
    path: &Path,
    owner: &Owner,
    reason: &str,
    cancelled: bool,
) -> AuditRecord {
    remove_one(home, path, Some(owner), reason, now(), cancelled)
}
fn remove_one(
    home: &Path,
    path: &Path,
    owner: Option<&Owner>,
    reason: &str,
    now_ms: i64,
    cancelled: bool,
) -> AuditRecord {
    let result = (|| -> Res<AuditRecord> {
        let ledger = Ledger::open(home)?;
        if !cancelled && no_links(path) {
            let normalized = ledger::normalize(path);
            if let Some(claim) = claims(&ledger)?.into_iter().find(|claim| {
                claim.item.action == Action::Delete
                    && same(&claim.item.path, &normalized)
                    && owner.is_none_or(|o| claim.item.class == Class::Scratch && claim.item.owner == *o)
            }) {
                if let Some((rec, _)) = recover(&ledger, &claim, now_ms) {
                    return Ok(rec);
                }
            }
        }
        let entry = ledger.entries()?.into_iter().find(|e| {
            same(&e.path, path) || (no_links(path) && same(&e.path, &ledger::normalize(path)))
        });
        let Some(e) = entry else {
            return Ok(AuditRecord {
                ts: base::now_iso(),
                path: path.to_string_lossy().into_owned(),
                class: Class::Scratch,
                size_bytes: None,
                action: Action::Delete,
                reason: reason.into(),
                outcome: if cancelled {
                    "cancelled".into()
                } else {
                    "skipped: entry is not present".into()
                },
                project: owner.map(|o| o.project.clone()).unwrap_or_default(),
                wish: owner.and_then(|o| o.wish.clone()),
            });
        };
        let mut item = planned(&e, e.path.clone(), Action::Delete, reason, e.size_bytes);
        if let Some(o) = owner {
            item.owner = o.clone();
            item.class = Class::Scratch;
        }
        Ok(perform(home, &ledger, &item, now_ms, &|| cancelled, || {}).0)
    })();
    let mut rec = result.unwrap_or_else(|e| AuditRecord {
        ts: base::now_iso(),
        path: path.to_string_lossy().into_owned(),
        class: Class::Scratch,
        size_bytes: None,
        action: Action::Delete,
        reason: reason.into(),
        outcome: format!("failed: {e}"),
        project: owner.map(|o| o.project.clone()).unwrap_or_default(),
        wish: owner.and_then(|o| o.wish.clone()),
    });
    if let Err(e) = audit(home, &rec) {
        rec.outcome = format!("failed: audit: {e}");
    }
    rec
}
pub fn pressure_cleanup(home: &Path, policy: &Policy, now_ms: i64, build_id: &str) -> Res<Outcome> {
    let mut plan = plan(home, policy, Mode::Pressure, now_ms, build_id)?;
    plan.items.retain(|i| i.action == Action::Delete);
    execute(home, &plan, now_ms, &AtomicBool::new(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread};

    #[test]
    fn unrelated_lease_does_not_wait_for_deletion() {
        check_lease_during_io(Class::Scratch, Action::Delete);
    }

    #[test]
    fn unrelated_lease_does_not_wait_for_compression() {
        check_lease_during_io(Class::Logs, Action::Compress);
    }

    fn check_lease_during_io(class: Class, action: Action) {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let parent = root.join("target");
        let child = parent.join("payload.txt");
        fs::create_dir(&parent).unwrap();
        fs::write(&child, b"payload").unwrap();
        let owner = Owner { project: "test".into(), wish: None };
        let ledger = Ledger::open(root).unwrap();
        let entry = ledger.register(&parent, class, &owner, serde_json::json!({})).unwrap();
        let path = if action == Action::Delete { &parent } else { &child };
        let item = planned(&entry, path.to_path_buf(), action, "test", Some(7));
        let (paused, pause) = mpsc::channel();
        let (continue_io, resume) = mpsc::channel::<()>();
        let (leased, lease) = mpsc::channel();
        thread::scope(|scope| {
            let cleanup = scope.spawn(move || {
                let ledger = Ledger::open(root).unwrap();
                perform(root, &ledger, &item, 42, &|| false, || {
                    paused.send(()).unwrap();
                    let _ = resume.recv();
                }).0
            });
            pause.recv().unwrap();
            let parent = &parent;
            let child = &child;
            scope.spawn(move || {
                let ledger = Ledger::open(root).unwrap();
                let unrelated = ledger.lease(&root.join("elsewhere"));
                let overlaps = [parent, child].map(|p| ledger.lease(p).err().map(|e| e.kind));
                let _ = leased.send((unrelated, overlaps));
            });
            let results = lease.recv_timeout(Duration::from_secs(3));
            drop(continue_io);
            assert!(matches!(results, Ok((Ok(_), _))),
                "an unrelated lease must be granted while {action:?} I/O is paused");
            let (_, overlaps) = results.unwrap();
            assert!(overlaps.iter().all(|kind| kind.as_deref() == Some("retention_in_progress")),
                "an overlapping lease must fail while {action:?} owns the path: {overlaps:?}");
            assert_eq!(cleanup.join().unwrap().outcome, "done");
        });
        assert!(ledger.lease(path).is_ok(), "the path claim must be released after {action:?}");
    }
}
