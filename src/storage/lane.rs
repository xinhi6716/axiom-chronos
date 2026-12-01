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
    collections::BTreeSet,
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
            // A new lane holds the shared target's artifacts, not those of the checkout the
            // marker names (see `clean_for`).
            match fs::remove_file(dir.with_extension("checkout")) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                _ => {}
            }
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

/// Makes Cargo rebuild `repo`'s own workspace packages in the target `target` before an
/// evidence build there. Cargo names their artifacts by the package path relative to the
/// workspace and trusts them by modification time, so a target another checkout of the same
/// workspace (or another workspace with a same-named package) built in could otherwise run
/// that checkout's code. Dependency artifacts stay warm. The packages are listed without a
/// resolve (`cargo metadata --no-deps`) and cleaned with `cargo clean -p`; when Cargo cannot
/// clean by package (no current lockfile, an index it lacks offline), their fingerprints are
/// removed instead, which makes Cargo rebuild them the same way. Nothing else in the target is
/// removed. A repository without Cargo.toml is left alone. False, cleaning nothing, when Cargo
/// cannot list the packages (a manifest it cannot load): no build of that workspace runs there
/// either, but the target is not clean for this checkout once the manifest loads again.
pub fn clean_local_packages(repo: &Path, target: &Path) -> Res<bool> {
    if !repo.join("Cargo.toml").try_exists().map_err(io)? {
        return Ok(true);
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
    let metadata = cargo(&["metadata", "--no-deps", "--format-version", "1", "--offline"])?;
    let packages = metadata
        .status
        .success()
        .then(|| serde_json::from_slice::<serde_json::Value>(&metadata.stdout).ok())
        .flatten()
        .and_then(|value| {
            value["packages"]
                .as_array()?
                .iter()
                .map(|p| Some((p["name"].as_str()?.to_owned(), p["version"].as_str()?.to_owned())))
                .collect::<Option<BTreeSet<_>>>()
        });
    let Some(packages) = packages else {
        return Ok(false);
    };
    if packages.is_empty() {
        return Ok(true);
    }
    let specs: Vec<String> = packages.iter().map(|(name, version)| format!("{name}@{version}")).collect();
    let mut args = vec!["clean", "--locked", "--offline"];
    for spec in &specs {
        args.extend(["-p", spec.as_str()]);
    }
    if !cargo(&args)?.status.success() {
        forget_fingerprints(target, &packages.into_iter().map(|(name, _)| name).collect())?;
    }
    Ok(true)
}

/// The subdirectories of `path`; none when it does not exist.
fn subdirs(path: &Path) -> Res<Vec<PathBuf>> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(e)),
    };
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io)?;
        if entry.file_type().map_err(io)?.is_dir() {
            dirs.push(entry.path());
        }
    }
    Ok(dirs)
}

/// Removes the fingerprint directories `<profile>/.fingerprint/<package>-<hash>` (also under a
/// target triple) of `packages` in `target`.
fn forget_fingerprints(target: &Path, packages: &BTreeSet<String>) -> Res<()> {
    let mut profiles = Vec::new();
    for top in subdirs(target)? {
        profiles.extend(subdirs(&top)?);
        profiles.push(top);
    }
    for profile in profiles {
        for unit in subdirs(&profile.join(FINGERPRINT))? {
            let name = unit.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let package = name
                .rsplit_once('-')
                .filter(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|(package, _)| package);
            if package.is_some_and(|package| packages.contains(package)) {
                fs::remove_dir_all(&unit).map_err(io)?;
            }
        }
    }
    Ok(())
}

/// Cleans `repo`'s packages in `target` (see `clean_local_packages`) unless `repo` is the
/// checkout `marker` records as the last evidence run's there; `always` cleans regardless.
/// Then records `repo`, or nothing when its packages could not be listed. The caller holds
/// `target` for its run.
fn clean_for(repo: &Path, target: &Path, marker: &Path, always: bool) -> Res<()> {
    let checkout = fs::canonicalize(repo).map_err(io)?.to_string_lossy().into_owned();
    let last = match fs::read_to_string(marker) {
        Ok(last) => Some(last),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    if always || last.as_deref() != Some(checkout.as_str()) {
        if clean_local_packages(repo, target)? {
            base::atomic_write(marker, checkout.as_bytes()).map_err(io)?;
        } else if last.is_some() {
            fs::remove_file(marker).map_err(io)?;
        }
    }
    Ok(())
}

/// `clean_local_packages` for a target that only evidence runs build in, one at a time under
/// its slot lock (a numbered pool lane): it cleans only when another checkout built there
/// since `repo`'s last run, so one checkout's repeated evidence builds stay warm.
pub fn clean_for_checkout(repo: &Path, target: &Path) -> Res<()> {
    clean_for(repo, target, &target.with_extension("checkout"), false)
}

/// When an evidence run cleans the module lane it holds.
#[derive(Clone, Copy)]
pub enum Clean {
    /// Every time: Codex workers of any checkout build in a module lane without a hold, so a
    /// VERIFY cannot know who built there since.
    Always,
    /// Only when another checkout's evidence run held the lane since this checkout's last one.
    AfterAnotherCheckout,
}

/// One evidence run's hold on a module lane, from its clean through its last build: no other
/// evidence run cleans or builds in the lane meanwhile. Worker builds take no part.
pub struct Hold {
    _lock: fs::File,
}

impl Lane {
    /// Waits for the lane's evidence lock, then cleans for the checkout `repo` as `clean` says.
    pub fn hold(&self, repo: &Path, clean: Clean) -> Res<Hold> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.with_extension("evidence.lock"))
            .map_err(io)?;
        lock.lock().map_err(io)?;
        let marker = self.dir.with_extension("checkout");
        clean_for(repo, &self.dir, &marker, matches!(clean, Clean::Always))?;
        Ok(Hold { _lock: lock })
    }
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
