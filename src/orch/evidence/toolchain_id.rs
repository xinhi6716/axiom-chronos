use super::{invalid, io};
use crate::base::{self, Res};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fmt::Write as _,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const PROGRAMS: [&str; 2] = ["rustc", "cargo"];
const RECORD: &str = "evidence/toolchain.json";

/// What rustup and the program lookup read to pick `rustc` and `cargo`.
pub(super) struct Inputs {
    pub(super) env: Vec<(&'static str, Option<OsString>)>,
    pub(super) search: Vec<PathBuf>,
    pub(super) rustup_home: Option<PathBuf>,
}

impl Inputs {
    /// The places `std::process::Command` searches for a bare program name, in its order, and rustup's home.
    pub(super) fn current() -> Self {
        let env = ["PATH", "RUSTUP_HOME", "CARGO_HOME", "RUSTUP_TOOLCHAIN"]
            .map(|name| (name, std::env::var_os(name)))
            .into();
        let mut search: Vec<PathBuf> = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_owned))
            .into_iter()
            .collect();
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot").filter(|root| !root.is_empty()) {
            let root = PathBuf::from(root);
            search.extend([root.join("System32"), root]);
        }
        if let Some(path) = std::env::var_os("PATH") {
            search.extend(std::env::split_paths(&path).filter(|dir| !dir.as_os_str().is_empty()));
        }
        let rustup_home = std::env::var_os("RUSTUP_HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".rustup")));
        Self { env, search, rustup_home }
    }
}

/// A digest of every file that can change what `rustc -V` and `cargo -V` print for `repo`.
pub(super) fn stamps(inputs: &Inputs, repo: &Path) -> Res<String> {
    let mut text = String::new();
    for (name, value) in &inputs.env {
        let _ = writeln!(text, "env {name} {value:?}");
    }
    let mut listed = BTreeSet::new();
    for dir in &inputs.search {
        for program in PROGRAMS {
            let path = dir.join(format!("{program}{}", std::env::consts::EXE_SUFFIX));
            if stamp(&mut text, &path)? {
                listed.insert(dir.clone());
            }
        }
    }
    if let Some(home) = &inputs.rustup_home {
        stamp(&mut text, &home.join("settings.toml"))?;
        for toolchain in entries(&home.join("toolchains"))? {
            stamp(&mut text, &toolchain)?;
            listed.insert(toolchain.join("bin"));
        }
    }
    for dir in listed {
        let _ = writeln!(text, "list {}", dir.display());
        for entry in entries(&dir)? {
            stamp(&mut text, &entry)?;
        }
    }
    for dir in std::path::absolute(repo).map_err(io)?.ancestors() {
        for name in ["rust-toolchain", "rust-toolchain.toml"] {
            stamp(&mut text, &dir.join(name))?;
        }
    }
    Ok(format!("{:x}", Sha256::digest(text.as_bytes())))
}

fn stamp(text: &mut String, path: &Path) -> Res<bool> {
    match fs::metadata(path) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .map_err(io)?
                .duration_since(UNIX_EPOCH)
                .map_err(|error| invalid(format!("{}: {error}", path.display())))?
                .as_nanos();
            let _ = writeln!(text, "{} {} {} {modified}", path.display(), meta.is_dir(), meta.len());
            Ok(true)
        }
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            let _ = writeln!(text, "{} absent", path.display());
            Ok(false)
        }
        Err(error) => Err(io(error)),
    }
}

fn entries(dir: &Path) -> Res<Vec<PathBuf>> {
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Vec::new())
        }
        Err(error) => return Err(io(error)),
    };
    let mut paths = read
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    paths.sort();
    Ok(paths)
}

pub(super) enum Lookup {
    Known(String),
    Unknown(Miss),
}

/// The stamps taken before the toolchain is read, so a change during the read is never recorded as current.
pub(super) struct Miss {
    stamps: String,
}

impl Miss {
    pub(super) fn record(self, store: &Path, identity: String) -> Res<String> {
        let path = store.join(RECORD);
        fs::create_dir_all(path.parent().unwrap_or(store)).map_err(io)?;
        let record = json!({"v": 1, "stamps": self.stamps, "toolchain": identity});
        base::atomic_write(&path, record.to_string().as_bytes()).map_err(io)?;
        Ok(identity)
    }
}

/// The identity `store` recorded for `repo`'s toolchain, if no stamp changed since.
pub(super) fn lookup(store: &Path, repo: &Path) -> Res<Lookup> {
    let inputs = Inputs::current();
    let stamps = stamps(&inputs, repo)?;
    if chosen_by_path(&inputs, repo)? {
        return Ok(Lookup::Unknown(Miss { stamps }));
    }
    let recorded = match fs::read(store.join(RECORD)) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).ok(),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(io(error)),
    };
    let known = recorded
        .filter(|record| record["v"] == 1 && record["stamps"] == stamps.as_str())
        .and_then(|record| record["toolchain"].as_str().filter(|s| !s.is_empty()).map(str::to_owned));
    Ok(match known {
        Some(identity) => Lookup::Known(identity),
        None => Lookup::Unknown(Miss { stamps }),
    })
}

/// True when rustup may pick the toolchain by a directory path, whose binaries no stamp covers.
/// Any slash in a toolchain value, and any `path` or slash in a toolchain file, counts: a false
/// positive costs one `-V` pair, a miss reuses an identity no stamp guards.
fn chosen_by_path(inputs: &Inputs, repo: &Path) -> Res<bool> {
    let is_path = |value: &str| value.contains(['/', '\\']);
    if inputs.env.iter().any(|(name, value)| {
        *name == "RUSTUP_TOOLCHAIN" && value.as_ref().is_some_and(|v| is_path(&v.to_string_lossy()))
    }) {
        return Ok(true);
    }
    if let Some(home) = &inputs.rustup_home {
        if let Some(settings) = read_optional(&home.join("settings.toml"))? {
            if settings.lines().filter_map(|line| line.rsplit_once('=')).any(|(_, value)| is_path(value)) {
                return Ok(true);
            }
        }
    }
    for dir in std::path::absolute(repo).map_err(io)?.ancestors() {
        for name in ["rust-toolchain", "rust-toolchain.toml"] {
            if read_optional(&dir.join(name))?.is_some_and(|text| text.contains("path") || is_path(&text)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn read_optional(path: &Path) -> Res<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(_) if path.is_dir() => Ok(None),
        Err(error) => Err(io(error)),
    }
}

#[cfg(test)]
fn identify(store: &Path, repo: &Path, read: impl FnOnce() -> Res<String>) -> Res<String> {
    match lookup(store, repo)? {
        Lookup::Known(identity) => Ok(identity),
        Lookup::Unknown(miss) => miss.record(store, read()?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::Failure;
    use std::fs;

    struct World {
        _temp: tempfile::TempDir,
        root: PathBuf,
        inputs: Inputs,
        repo: PathBuf,
    }

    fn exe(name: &str) -> String {
        format!("{name}{}", std::env::consts::EXE_SUFFIX)
    }

    fn world() -> World {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_owned();
        let bin = root.join("rustup/toolchains/stable/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join(exe("rustc")), "rustc 1").unwrap();
        fs::write(bin.join(exe("cargo")), "cargo 1").unwrap();
        fs::write(bin.join("rustc_driver-aaaa.dll"), "driver").unwrap();
        fs::write(root.join("rustup/settings.toml"), "default_toolchain = \"stable\"\n").unwrap();
        for dir in ["early", "proxy"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("proxy").join(exe("rustc")), "proxy").unwrap();
        fs::write(root.join("proxy").join(exe("cargo")), "proxy").unwrap();
        let repo = root.join("work/repo");
        fs::create_dir_all(&repo).unwrap();
        let inputs = Inputs {
            env: vec![("RUSTUP_TOOLCHAIN", None)],
            search: vec![root.join("early"), root.join("proxy")],
            rustup_home: Some(root.join("rustup")),
        };
        World { _temp: temp, root, inputs, repo }
    }

    #[test]
    fn toolchain_stamps_change_with_every_input_that_picks_the_toolchain() {
        let w = world();
        let base = stamps(&w.inputs, &w.repo).expect("stamps of an unchanged toolchain");
        assert_eq!(stamps(&w.inputs, &w.repo).unwrap(), base, "stamps must be stable while nothing changes");
        let bin = w.root.join("rustup/toolchains/stable/bin");
        let changes: Vec<(&str, Box<dyn Fn()>)> = vec![
            ("a rewritten toolchain rustc", Box::new(|| fs::write(bin.join(exe("rustc")), "rustc 2 build").unwrap())),
            ("a new compiler driver", Box::new(|| fs::rename(bin.join("rustc_driver-aaaa.dll"), bin.join("rustc_driver-bbbb.dll")).unwrap())),
            ("an installed toolchain", Box::new(|| fs::create_dir_all(w.root.join("rustup/toolchains/nightly/bin")).unwrap())),
            ("a new rustup default", Box::new(|| fs::write(w.root.join("rustup/settings.toml"), "default_toolchain = \"nightly\"\n").unwrap())),
            ("a repo rust-toolchain.toml", Box::new(|| fs::write(w.repo.join("rust-toolchain.toml"), "[toolchain]\n").unwrap())),
            ("a parent rust-toolchain", Box::new(|| fs::write(w.root.join("work/rust-toolchain"), "stable").unwrap())),
            ("a rustc earlier on the search path", Box::new(|| fs::write(w.root.join("early").join(exe("rustc")), "other").unwrap())),
            ("a rewritten cargo proxy", Box::new(|| fs::write(w.root.join("proxy").join(exe("cargo")), "proxy 2").unwrap())),
        ];
        let mut seen = vec![base];
        for (what, change) in changes {
            change();
            let now = stamps(&w.inputs, &w.repo).unwrap();
            assert!(!seen.contains(&now), "{what} must change the toolchain stamps");
            seen.push(now);
        }
        let mut inputs = world().inputs;
        let before = stamps(&inputs, &w.repo).unwrap();
        inputs.env = vec![("RUSTUP_TOOLCHAIN", Some("nightly".into()))];
        assert_ne!(stamps(&inputs, &w.repo).unwrap(), before, "RUSTUP_TOOLCHAIN must change the toolchain stamps");
    }

    #[test]
    fn current_inputs_cover_the_program_search_path_and_rustup_home() {
        let inputs = Inputs::current();
        let path: Vec<_> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).filter(|d| !d.as_os_str().is_empty()).collect())
            .unwrap_or_default();
        assert!(!path.is_empty(), "the test process has a PATH");
        assert!(
            path.iter().all(|dir| inputs.search.contains(dir)),
            "every PATH directory is a place `rustc` can resolve from"
        );
        let app = std::env::current_exe().unwrap().parent().unwrap().to_owned();
        assert!(inputs.search.contains(&app), "the program lookup searches the application directory first");
        assert!(inputs.rustup_home.is_some(), "rustup home resolves from RUSTUP_HOME or the profile");
        for name in ["PATH", "RUSTUP_HOME", "CARGO_HOME", "RUSTUP_TOOLCHAIN"] {
            assert!(inputs.env.iter().any(|(n, _)| *n == name), "{name} is part of the toolchain stamps");
        }
    }

    #[test]
    fn a_toolchain_chosen_by_path_is_read_every_time() {
        let temp = tempfile::tempdir().unwrap();
        let (store, repo) = (temp.path().join("store"), temp.path().join("repo"));
        fs::create_dir_all(&repo).unwrap();
        fs::write(repo.join("rust-toolchain.toml"), "[toolchain]\npath = \"../custom\"\n").unwrap();
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Ok(format!("rustc custom {}", reads.get()))
        };
        identify(&store, &repo, read).unwrap();
        let second = identify(&store, &repo, read).unwrap();
        assert_eq!(
            (reads.get(), second.as_str()),
            (2, "rustc custom 2"),
            "a path toolchain's binaries are unstamped, so its identity is never cached"
        );
    }

    #[test]
    fn every_path_selection_of_the_toolchain_disables_the_record() {
        let w = world();
        let by_env = Inputs {
            env: vec![("RUSTUP_TOOLCHAIN", Some(w.root.join("custom").into_os_string()))],
            search: vec![],
            rustup_home: None,
        };
        assert!(chosen_by_path(&by_env, &w.repo).unwrap(), "RUSTUP_TOOLCHAIN set to a directory picks an unstamped toolchain");
        assert!(!chosen_by_path(&w.inputs, &w.repo).unwrap(), "a named toolchain stays cacheable");
        let settings = w.root.join("rustup/settings.toml");
        let named = "default_toolchain = \"stable\"\n[overrides]\n\"C:\\\\work\" = \"nightly\"\n";
        fs::write(&settings, named).unwrap();
        assert!(!chosen_by_path(&w.inputs, &w.repo).unwrap(), "an override directory names where it applies, not the toolchain");
        fs::write(&settings, format!("{named}\"C:\\\\other\" = \"C:\\\\rust\\\\stage1\"\n")).unwrap();
        assert!(chosen_by_path(&w.inputs, &w.repo).unwrap(), "a rustup override to a directory picks an unstamped toolchain");
        fs::write(&settings, named).unwrap();
        fs::write(w.root.join("work/rust-toolchain"), "[toolchain]\npath = \"/opt/rust\"\n").unwrap();
        assert!(chosen_by_path(&w.inputs, &w.repo).unwrap(), "a parent rust-toolchain with a path picks an unstamped toolchain");
    }

    #[test]
    fn a_directory_named_like_a_toolchain_file_is_skipped_as_rustup_skips_it() {
        let w = world();
        fs::create_dir_all(w.root.join("work/rust-toolchain")).unwrap();
        fs::create_dir_all(w.repo.join("rust-toolchain.toml")).unwrap();
        assert!(
            !chosen_by_path(&w.inputs, &w.repo)
                .expect("rustup skips a directory named rust-toolchain(.toml), so the toolchain lookup must not fail"),
            "a directory is not a toolchain file"
        );
    }

    #[test]
    fn a_store_reads_the_toolchain_once_until_a_stamp_changes() {
        let temp = tempfile::tempdir().unwrap();
        let (store, repo) = (temp.path().join("store"), temp.path().join("repo"));
        fs::create_dir_all(&repo).unwrap();
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Ok(format!("rustc fixture {}", reads.get()))
        };
        let first = identify(&store, &repo, read).unwrap();
        let second = identify(&store, &repo, read).unwrap();
        assert_eq!((reads.get(), &second), (1, &first), "an unchanged toolchain is read once per store");
        fs::write(repo.join("rust-toolchain.toml"), "[toolchain]\n").unwrap();
        let third = identify(&store, &repo, read).unwrap();
        assert_eq!((reads.get(), third.as_str()), (2, "rustc fixture 2"), "a changed stamp reads the toolchain again");
        fs::write(store.join("evidence/toolchain.json"), "{not json").unwrap();
        identify(&store, &repo, read).unwrap();
        assert_eq!(reads.get(), 3, "an unreadable record is read again, never trusted");
        let failed = identify(&temp.path().join("other"), &repo, || Err(Failure::new("io", "rustc missing")));
        assert!(failed.is_err(), "a failed read is an error, never a cached or empty identity");
    }
}
