use super::*;
use std::{
    collections::BTreeSet,
    fs::{File, TryLockError},
    time::{Duration, Instant},
};

const INITIALIZED: &str = "initialized";
const WAIT_TICKS: u32 = 1800;
const POLL: Duration = Duration::from_millis(25);

fn open_lock(path: &Path) -> Res<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(io)
}

/// All build locks use the same deadline. A wait is logged once, with its outcome.
pub(crate) fn wait_for_slot<T>(
    store: Option<&Path>,
    path: &Path,
    mut acquire: impl FnMut() -> Result<T, TryLockError>,
) -> Res<T> {
    let start = Instant::now();
    let deadline = start + base::locks::current_tick() * WAIT_TICKS;
    let event = |kind| -> Res<()> {
        if let Some(store) = store {
            base::events::append_event(
                store,
                kind,
                None,
                None,
                json!({
                    "path": path, "waited_ms": start.elapsed().as_millis(),
                }),
            )?;
        }
        Ok(())
    };
    let mut waited = false;
    loop {
        if waited && Instant::now() >= deadline {
            event("build_lane_timeout")?;
            return Err(Failure::new(
                "lane_timeout",
                format!("timed out waiting for {}", path.display()),
            ));
        }
        match acquire() {
            Ok(value) => {
                if waited {
                    event("build_lane_wait")?;
                }
                return Ok(value);
            }
            Err(TryLockError::Error(e)) => {
                if waited {
                    event("build_lane_wait")?;
                }
                return Err(io(e));
            }
            Err(TryLockError::WouldBlock) => {
                waited = true;
                std::thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
            }
        }
    }
}

pub(crate) fn wait_for_build_lock(store: Option<&Path>, path: &Path, shared: bool) -> Res<File> {
    let file = open_lock(path)?;
    wait_for_slot(store, path, || {
        if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        }
    })?;
    Ok(file)
}

fn touch(path: &Path) -> Res<()> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(io)?;
    Ok(())
}

fn initialize_empty(target: &Path, initialized: &Path) -> Res<()> {
    if !initialized.try_exists().map_err(io)? {
        let mut entries = match fs::read_dir(target) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return touch(initialized),
            Err(e) => return Err(io(e)),
        };
        if entries.next().transpose().map_err(io)?.is_none() {
            touch(initialized)?;
        }
    }
    Ok(())
}

pub(super) fn reset_builders(target: &Path) -> Res<()> {
    match fs::remove_dir_all(target.with_extension("builders")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
    }
}

fn checkout_id(repo: &Path) -> Res<String> {
    let path = fs::canonicalize(repo).map_err(io)?;
    #[cfg(windows)]
    let path = path.to_string_lossy().to_lowercase();
    #[cfg(windows)]
    let bytes = path.as_bytes();
    #[cfg(not(windows))]
    let bytes = path.as_os_str().as_encoded_bytes();
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

/// One file per checkout lets simultaneous shared holders publish without read/modify/write.
/// An absent initialization marker means the lane was seeded, predates this protocol, or
/// lost power during initialization. Treat its artifacts as foreign until a full clean.
pub fn clean_for_checkout(store: &Path, repo: &Path, target: &Path) -> Res<()> {
    let checkout = checkout_id(repo)?;
    let builders = target.with_extension("builders");
    fs::create_dir_all(&builders).map_err(io)?;
    let initialized = builders.join(INITIALIZED);
    initialize_empty(target, &initialized)?;
    let foreign = fs::read_dir(&builders)
        .map_err(io)?
        .filter_map(|entry| match entry {
            Ok(entry)
                if entry.file_name() == checkout.as_str() || entry.file_name() == INITIALIZED =>
            {
                None
            }
            other => Some(other.map(|entry| entry.path()).map_err(io)),
        })
        .collect::<Res<Vec<_>>>()?;
    if !initialized.try_exists().map_err(io)? || !foreign.is_empty() {
        clean_local_packages(store, repo, target)?;
        for path in foreign {
            fs::remove_file(path).map_err(io)?;
        }
        touch(&initialized)?;
    }
    touch(&builders.join(checkout))
}

/// Holds the module evidence lock until the worker turn or the evidence command returns.
pub struct Hold {
    _lock: File,
}

pub fn hold_worker_target(store: &Path, repo: &Path, target: &Path) -> Res<Hold> {
    let lock = wait_for_build_lock(Some(store), &target.with_extension("evidence.lock"), true)?;
    // Cargo may remove the entire build directory. Claims survive that clean.
    let builders = target.with_extension("builders");
    fs::create_dir_all(&builders).map_err(io)?;
    initialize_empty(target, &builders.join(INITIALIZED))?;
    touch(&builders.join(checkout_id(repo)?))?;
    Ok(Hold { _lock: lock })
}

pub fn hold_full(store: &Path, repo: &Path, target: &Path) -> Res<Hold> {
    let lock = wait_for_build_lock(Some(store), &target.with_extension("evidence.lock"), false)?;
    clean_for_checkout(store, repo, target)?;
    Ok(Hold { _lock: lock })
}

impl Lane {
    pub fn hold(&self, store: &Path, repo: &Path) -> Res<Hold> {
        hold_full(store, repo, &self.dir)
    }

    pub fn hold_worker(&self, store: &Path, repo: &Path) -> Res<Hold> {
        hold_worker_target(store, repo, &self.dir)
    }
}

fn cargo(repo: &Path, target: &Path, args: &[&str]) -> Res<base::proc::Captured> {
    let mut command = base::proc::checked_cmd("cargo")?;
    command
        .args(args)
        .current_dir(repo)
        .env("CARGO_TARGET_DIR", target)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = base::proc::spawn_group(&mut command).map_err(io)?;
    base::proc::capture(child, Duration::from_secs(1800))
}

/// Cargo's own generated lockfile lists every resolved path package without a source.
/// This includes patched dependencies omitted by workspace-only metadata.
fn lockfile_packages(repo: &Path, packages: &mut BTreeSet<String>) -> Res<()> {
    let lock = match fs::read_to_string(repo.join("Cargo.lock")) {
        Ok(lock) => lock,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(e)),
    };
    for section in lock.split("\n[[package]]").skip(1) {
        let fields = section
            .lines()
            .map(str::trim)
            .take_while(|line| !line.starts_with('['));
        let mut name = None;
        let mut source = false;
        for line in fields {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "name" => {
                    let mut value = value.trim().chars();
                    name = value
                        .next()
                        .filter(|quote| matches!(quote, '"' | '\''))
                        .and_then(|quote| value.as_str().split_once(quote))
                        .map(|(name, _)| name);
                }
                "source" => source = true,
                _ => {}
            }
        }
        if !source {
            let name = name.filter(|name| valid_package(name)).ok_or_else(|| {
                Failure::new(
                    "lane_packages",
                    "Cargo.lock package listing has an invalid or missing name",
                )
            })?;
            packages.insert(name.to_owned());
        }
    }
    Ok(())
}

fn valid_package(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn clean_local_packages(store: &Path, repo: &Path, target: &Path) -> Res<()> {
    if !repo.join("Cargo.toml").try_exists().map_err(io)? || cargo_profiles(target)?.is_empty() {
        return Ok(());
    }
    let metadata = cargo(
        repo,
        target,
        &[
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ],
    )?;
    if metadata.exit_code != 0 || metadata.timed_out {
        return Err(Failure::new(
            "lane_packages",
            format!(
                "cargo metadata could not list packages: {}",
                String::from_utf8_lossy(&metadata.stderr).trim()
            ),
        ));
    }
    let invalid = || {
        Failure::new(
            "lane_packages",
            "cargo metadata returned an invalid package listing",
        )
    };
    let value: serde_json::Value =
        serde_json::from_slice(&metadata.stdout).map_err(|_| invalid())?;
    let mut packages: BTreeSet<String> = value["packages"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|p| {
            p["name"]
                .as_str()
                .filter(|name| valid_package(name))
                .map(str::to_owned)
                .ok_or_else(invalid)
        })
        .collect::<Res<_>>()?;
    lockfile_packages(repo, &mut packages)?;
    let mut args = vec!["clean", "--locked", "--offline"];
    for package in &packages {
        args.extend(["-p", package]);
    }
    if !packages.is_empty() && repo.join("Cargo.lock").try_exists().map_err(io)? {
        let result = cargo(repo, target, &args)?;
        if result.timed_out {
            return Err(Failure::new(
                "lane_timeout",
                format!("cargo clean timed out in {}", target.display()),
            ));
        }
    }
    // Cargo clean -p covers its selected profile. Clear any remaining fingerprints,
    // including when the checkout has no committed lockfile.
    forget_fingerprints(store, target, &packages)
}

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

fn cargo_profiles(target: &Path) -> Res<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for top in subdirs(target)? {
        dirs.extend(subdirs(&top)?);
        dirs.push(top);
    }
    let mut profiles = Vec::new();
    for dir in dirs {
        if dir.join(FINGERPRINT).try_exists().map_err(io)?
            || dir.join("build").try_exists().map_err(io)?
        {
            profiles.push(dir);
        }
    }
    Ok(profiles)
}

fn forget_fingerprints(store: &Path, target: &Path, packages: &BTreeSet<String>) -> Res<()> {
    for profile in cargo_profiles(target)? {
        let fingerprints = profile.join(FINGERPRINT);
        let _lock = wait_for_build_lock(Some(store), &profile.join(CARGO_LOCK), false)?;
        for unit in subdirs(&fingerprints)? {
            let name = unit.file_name().unwrap_or_default().to_string_lossy();
            let package = name
                .rsplit_once('-')
                .filter(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|(package, _)| package);
            if package.is_some_and(|package| packages.contains(package)) {
                fs::remove_dir_all(&unit).map_err(io)?;
            }
        }
        // Cargo 1.100+ keeps fingerprints under build/<package>/<unit>/.
        for package in subdirs(&profile.join("build"))? {
            if packages.contains(package.file_name().unwrap_or_default().to_string_lossy().as_ref()) {
                for unit in subdirs(&package)? {
                    match fs::remove_dir_all(unit.join("fingerprint")) {
                        Ok(()) => (),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                        Err(e) => return Err(io(e)),
                    }
                }
            }
        }
    }
    Ok(())
}
