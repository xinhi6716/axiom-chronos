use super::{
    git, io, marked_writer, own_cache, required, same, scan_inner, validation_checkout_parent,
    validation_identity, State, Worktree,
};
use crate::base::{self, Failure, Res};
use crate::storage::{
    preflight,
    retention::{self, AuditRecord},
    Class, Entry, Ledger,
};
use serde::Serialize;
use serde_json::json;
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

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
    let probe = preflight::os_probe();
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
    if worktree.state != State::Gone {
        let matches = if let Some(identity) = entry.meta["validation_checkout_id"].as_str() {
            validation_identity(path)?.as_deref() == Some(identity)
        } else if entry.meta["writer_lock"].is_string() {
            let (direct, reference, _) = git(path, ["symbolic-ref", "--quiet", "HEAD"])?;
            direct && marked_writer(path, &reference)?
        } else {
            !(path.ends_with("checkout")
                && path
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(validation_checkout_parent))
        };
        if !matches {
            return Err(Failure::new(
                "not_engine_worktree",
                "the checkout no longer matches its engine registration",
            ));
        }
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
