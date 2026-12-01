//! Per-module warm build lanes.
//!
//! Every unit of one module, its Codex worker and the engine's VERIFY, TEST_MATRIX, ACCEPT
//! and self-check runs build in that module's lane, `<shared target>/lanes/<module>`. Units
//! of different modules never wait on one Cargo build-directory lock or invalidate each
//! other's feature sets; units of one module run in order and find the lane warm. A new
//! lane is seeded once by copying the repository's shared warm target.
use super::{
    ledger,
    preflight::{self, Kind, Need, NeedSource, Probe},
    worktree, Class, Lease, Ledger, Owner, Policy,
};
use crate::base::{self, Failure, Res};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::Stdio,
};

/// The directory under a repository's shared target that holds its lanes.
pub const LANES: &str = "lanes";
/// Cargo's build-directory lock file, never copied: a copy would claim a lock no one holds.
const CARGO_LOCK: &str = ".cargo-lock";
/// Copied before the rest of `debug`, so a unit a build rewrites during the seed keeps an
/// older fingerprint than its artifact and Cargo rebuilds it instead of trusting it.
const FINGERPRINT: &str = ".fingerprint";
/// Incremental caches are left out of a seed: Cargo recreates them on demand.
const INCREMENTAL: &str = "incremental";

/// One module's leased Cargo target. Retention never deletes a lane while a `Lane` for it
/// lives.
pub struct Lane {
    pub dir: PathBuf,
    /// True when this call created the lane by copying the shared warm target.
    pub seeded: bool,
    _lease: Lease,
}
impl Lane {
    pub fn env(&self) -> Vec<(String, String)> {
        vec![(
            "CARGO_TARGET_DIR".into(),
            self.dir.to_string_lossy().into_owned(),
        )]
    }
}

fn io(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}

/// The lane directory name of `module`: the module id when it is a slug, otherwise a
/// sanitized prefix plus a hash so distinct modules never share a lane.
pub fn lane_name(module: &str) -> String {
    if base::require_slug("module", module).is_ok() {
        return module.to_owned();
    }
    let mut name: String = module
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let hash = format!("{:x}", Sha256::digest(module.as_bytes()));
    name.push('-');
    name.push_str(&hash[..8]);
    name
}

/// The lane of `module` for the repository at `repo_path`, seeded on first use; None when
/// the repository is not an eligible Cargo repository (see `worktree::shared_target`).
pub fn acquire(home: &Path, repo_path: &Path, owner: &Owner, module: &str) -> Res<Option<Lane>> {
    acquire_with_probe(home, repo_path, owner, module, &*preflight::os_probe())
}

pub fn acquire_with_probe(
    home: &Path,
    repo_path: &Path,
    owner: &Owner,
    module: &str,
    probe: &dyn Probe,
) -> Res<Option<Lane>> {
    let Some(shared) = worktree::shared_target(home, repo_path, owner)? else {
        return Ok(None);
    };
    let lanes = shared.join(LANES);
    fs::create_dir_all(&lanes).map_err(io)?;
    let name = lane_name(module);
    let dir = ledger::normalize(&lanes.join(&name));
    let ledger = Ledger::open(home)?;
    // Lease first: retention must not remove the lane while it is seeded or used.
    let lease = ledger.lease(&dir)?;
    let seeded = {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lanes.join(format!("{name}.lock")))
            .map_err(io)?;
        lock.lock().map_err(io)?;
        if dir.is_dir() {
            false
        } else {
            seed(home, probe, &shared, &lanes, &name)?
        }
    };
    let meta = json!({
        "lane": true,
        "module": module,
        "shared_target": shared.to_string_lossy(),
    });
    match ledger.register(&dir, Class::BuildCache, owner, meta.clone()) {
        Err(e) if e.kind == "ownership_conflict" => {
            // A lane outlives a wish: the wish building in it now owns it.
            ledger.reassign(&dir, Class::BuildCache, owner)?;
            ledger.register(&dir, Class::BuildCache, owner, meta)?;
        }
        result => {
            result?;
        }
    }
    Ok(Some(Lane {
        dir,
        seeded,
        _lease: lease,
    }))
}

/// Creates the lane `name`, copying the shared target's `debug` when it has one. The copy
/// takes no Cargo lock: a build running on the shared target is never blocked, and the
/// fingerprint-first order lets Cargo rebuild anything that build rewrote meanwhile.
fn seed(home: &Path, probe: &dyn Probe, shared: &Path, lanes: &Path, name: &str) -> Res<bool> {
    let dir = lanes.join(name);
    if !shared.join("debug").is_dir() {
        fs::create_dir_all(&dir).map_err(io)?;
        return Ok(false);
    }
    let partial = lanes.join(format!("{name}.partial"));
    if partial.exists() {
        fs::remove_dir_all(&partial).map_err(io)?;
    }
    let bytes = seed_bytes(shared)?;
    let policy = Policy::load(home)?;
    let mut floor = policy.clone();
    floor.reserve_bytes = policy.reserve_bytes.max(policy.lane_floor_bytes);
    let need = Need {
        bytes: bytes.max(1),
        source: NeedSource::Override,
    };
    let reservation = match preflight::reserve(
        home,
        probe,
        &floor,
        lanes,
        Kind::CacheBuild,
        need,
        std::process::id(),
        &format!("build lane {name}"),
    )? {
        Ok(reservation) => reservation,
        Err(check) => {
            return Err(Failure::new(
                preflight::REASON,
                format!(
                    "build lane {name} not seeded: copying the shared target would leave less free space than the build floor (lane_floor_bytes in storage/policy.json); {}",
                    check.line()
                ),
            ))
        }
    };
    let copied = copy_target(shared, &partial).and_then(|()| publish(&partial, &dir));
    if copied.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    drop(reservation);
    copied.map(|()| true)
}

/// Renames the finished copy into place. On Windows a scanner briefly holding a freshly
/// copied file makes the rename fail with a sharing error, so it is retried for a few
/// seconds before the seed fails.
fn publish(partial: &Path, dir: &Path) -> Res<()> {
    let mut attempts = 0;
    loop {
        match fs::rename(partial, dir) {
            Ok(()) => return Ok(()),
            // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
            Err(e)
                if attempts < 25
                    && cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(e) => {
                return Err(Failure::new(
                    "lane_seed",
                    format!("{} -> {}: {e}", partial.display(), dir.display()),
                ))
            }
        }
    }
}

fn skipped_dir(name: &std::ffi::OsStr, exclude: &[&str]) -> bool {
    exclude.iter().any(|x| name == *x)
}

/// Bytes a seed copies, measured with the copy's own exclusions.
fn seed_bytes(shared: &Path) -> Res<u64> {
    fn walk(path: &Path, exclude: &[&str]) -> Res<u64> {
        let mut total = 0u64;
        for entry in fs::read_dir(path).map_err(io)? {
            let entry = entry.map_err(io)?;
            let kind = entry.file_type().map_err(io)?;
            if kind.is_dir() {
                if !skipped_dir(&entry.file_name(), exclude) {
                    total = total.saturating_add(walk(&entry.path(), &[])?);
                }
            } else if kind.is_file() && entry.file_name() != CARGO_LOCK {
                total = total.saturating_add(entry.metadata().map_err(io)?.len());
            }
        }
        Ok(total)
    }
    let mut total = walk(&shared.join("debug"), &[INCREMENTAL])?;
    for entry in fs::read_dir(shared).map_err(io)? {
        let entry = entry.map_err(io)?;
        if entry.file_type().map_err(io)?.is_file() && entry.file_name() != CARGO_LOCK {
            total = total.saturating_add(entry.metadata().map_err(io)?.len());
        }
    }
    Ok(total)
}

/// Copies the shared target's top-level files and `debug` into `to`: `debug/.fingerprint`
/// first, then the rest of `debug` without `incremental`. Other directories (`lanes`,
/// `release`, ad-hoc targets) stay behind.
fn copy_target(shared: &Path, to: &Path) -> Res<()> {
    let debug = shared.join("debug");
    fs::create_dir_all(to.join("debug")).map_err(io)?;
    for entry in fs::read_dir(shared).map_err(io)? {
        let entry = entry.map_err(io)?;
        if entry.file_type().map_err(io)?.is_file() && entry.file_name() != CARGO_LOCK {
            copy_file(&entry.path(), &to.join(entry.file_name()))?;
        }
    }
    if debug.join(FINGERPRINT).is_dir() {
        copy_tree(
            &debug.join(FINGERPRINT),
            &to.join("debug").join(FINGERPRINT),
            &[],
        )?;
    }
    copy_tree(&debug, &to.join("debug"), &[FINGERPRINT, INCREMENTAL])
}

/// Recursive copy of `from` into `to`, preserving modification times (Cargo compares them),
/// skipping Cargo lock files and the top-level directories named in `exclude`. Windows uses
/// `robocopy /E /MT`; elsewhere a std copy.
pub fn copy_tree(from: &Path, to: &Path, exclude: &[&str]) -> Res<()> {
    if cfg!(windows) {
        robocopy(from, to, exclude)
    } else {
        std_copy(from, to, exclude)
    }
}

fn robocopy(from: &Path, to: &Path, exclude: &[&str]) -> Res<()> {
    let mut command = base::proc::cmd("robocopy");
    command.arg(from).arg(to).args([
        "/E", "/MT", "/R:2", "/W:1", "/NFL", "/NDL", "/NJH", "/NJS", "/NP", "/XF", CARGO_LOCK,
    ]);
    if !exclude.is_empty() {
        command.arg("/XD");
        for name in exclude {
            command.arg(from.join(name));
        }
    }
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Failure::new("lane_seed", format!("robocopy: {e}")))?;
    // robocopy exit codes below 8 report success (with or without copied files).
    match out.status.code() {
        Some(code) if code < 8 => Ok(()),
        code => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let text = text.trim();
            let start = text.char_indices().rev().nth(999).map_or(0, |(i, _)| i);
            let tail = &text[start..];
            Err(Failure::new(
                "lane_seed",
                format!(
                    "robocopy {} -> {} failed with exit {}: {tail}",
                    from.display(),
                    to.display(),
                    code.map_or("none".into(), |c| c.to_string())
                ),
            ))
        }
    }
}

pub fn std_copy(from: &Path, to: &Path, exclude: &[&str]) -> Res<()> {
    fs::create_dir_all(to).map_err(io)?;
    for entry in fs::read_dir(from).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name();
        let kind = entry.file_type().map_err(io)?;
        let (source, target) = (entry.path(), to.join(&name));
        if kind.is_dir() {
            if !skipped_dir(&name, exclude) {
                std_copy(&source, &target, &[])?;
            }
        } else if kind.is_file() {
            if name != CARGO_LOCK {
                copy_file(&source, &target)?;
            }
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(&source).map_err(io)?, &target).map_err(io)?;
        }
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path) -> Res<()> {
    fs::copy(from, to).map_err(io)?;
    let modified = fs::metadata(from).and_then(|m| m.modified()).map_err(io)?;
    OpenOptions::new()
        .write(true)
        .open(to)
        .and_then(|f| f.set_modified(modified))
        .map_err(io)
}


/// Removes the artifacts of `repo`'s own packages (workspace members and other path packages)
/// from the Cargo target `target` before an evidence build there. Cargo names those artifacts
/// by the package path relative to the workspace and trusts them by modification time, so a
/// lane another checkout of the same workspace built in could otherwise run that checkout's
/// code. Dependency artifacts stay warm. When Cargo cannot list or clean the packages (a
/// manifest it cannot read, a missing lockfile), everything in the target is removed instead;
/// a repository without Cargo.toml is left alone.
pub fn clean_local_packages(repo: &Path, target: &Path) -> Res<()> {
    if !repo.join("Cargo.toml").try_exists().map_err(io)? {
        return Ok(());
    }
    let cargo = |args: &[&str]| {
        base::proc::checked_cmd("cargo")?
            .args(args)
            .current_dir(repo)
            .env("CARGO_TARGET_DIR", target)
            .stdin(Stdio::null())
            .output()
            .map_err(io)
    };
    let metadata = cargo(&["metadata", "--format-version", "1", "--all-features", "--locked", "--offline"])?;
    let names = metadata
        .status
        .success()
        .then(|| serde_json::from_slice::<serde_json::Value>(&metadata.stdout).ok())
        .flatten()
        .and_then(|value| {
            value["packages"].as_array().map(|packages| {
                packages
                    .iter()
                    .filter(|p| p["source"].is_null())
                    .filter_map(|p| Some(format!("{}@{}", p["name"].as_str()?, p["version"].as_str()?)))
                    .collect::<std::collections::BTreeSet<_>>()
            })
        })
        .filter(|names| !names.is_empty());
    if let Some(names) = names {
        let mut args = vec!["clean", "--locked", "--offline"];
        for name in &names {
            args.extend(["-p", name.as_str()]);
        }
        if cargo(&args)?.status.success() {
            return Ok(());
        }
    }
    let entries = match fs::read_dir(target) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(e)),
    };
    for entry in entries {
        let entry = entry.map_err(io)?;
        if entry.file_type().map_err(io)?.is_dir() {
            fs::remove_dir_all(entry.path()).map_err(io)?;
        } else {
            fs::remove_file(entry.path()).map_err(io)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn tree(root: &Path) {
        for (path, body) in [
            ("debug/.fingerprint/a/lib-a", "fp"),
            ("debug/deps/liba.rlib", "rlib"),
            ("debug/.cargo-lock", ""),
            ("debug/incremental/a/s", "inc"),
            ("debug/build/a/out/gen.rs", "gen"),
            (".rustc_info.json", "{}"),
            ("release/deps/x", "x"),
            ("lanes/m/debug/deps/y", "y"),
        ] {
            let p = root.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
        }
    }

    #[test]
    fn lane_names_are_slugs_and_distinct() {
        assert_eq!(lane_name("orch-core"), "orch-core");
        let a = lane_name("Orch Core");
        let b = lane_name("orch/core");
        assert_ne!(a, b);
        for n in [&a, &b] {
            assert!(
                n.bytes().all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || c == b'-'
                    || c == b'_'),
                "{n}"
            );
        }
    }

    #[test]
    fn seed_copies_debug_and_top_files_only_preserving_times() {
        for std_only in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let shared = t.path().join("shared");
            tree(&shared);
            let old = SystemTime::now() - Duration::from_secs(86_400);
            OpenOptions::new()
                .write(true)
                .open(shared.join("debug/deps/liba.rlib"))
                .unwrap()
                .set_modified(old)
                .unwrap();
            let to = t.path().join("lane");
            if std_only {
                fs::create_dir_all(to.join("debug")).unwrap();
                std_copy(&shared.join("debug"), &to.join("debug"), &[INCREMENTAL]).unwrap();
                copy_file(
                    &shared.join(".rustc_info.json"),
                    &to.join(".rustc_info.json"),
                )
                .unwrap();
            } else {
                copy_target(&shared, &to).unwrap();
            }
            for kept in [
                "debug/.fingerprint/a/lib-a",
                "debug/deps/liba.rlib",
                "debug/build/a/out/gen.rs",
                ".rustc_info.json",
            ] {
                assert!(
                    to.join(kept).is_file(),
                    "{kept} missing (std_only={std_only})"
                );
            }
            for left in ["debug/.cargo-lock", "debug/incremental", "release", "lanes"] {
                assert!(
                    !to.join(left).exists(),
                    "{left} copied (std_only={std_only})"
                );
            }
            let copied = fs::metadata(to.join("debug/deps/liba.rlib"))
                .unwrap()
                .modified()
                .unwrap();
            let delta = copied.duration_since(old).unwrap_or_else(|e| e.duration());
            assert!(
                delta < Duration::from_secs(2),
                "mtime not preserved: {delta:?}"
            );
        }
    }

    #[test]
    fn seed_bytes_match_the_copy() {
        let t = tempfile::tempdir().unwrap();
        let shared = t.path().join("shared");
        tree(&shared);
        // fp + rlib + gen + {} ; lock, incremental, release and lanes excluded
        assert_eq!(seed_bytes(&shared).unwrap(), (2 + 4 + 3 + 2) as u64);
    }
}
