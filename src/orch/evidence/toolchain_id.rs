use crate::base::{Failure, Res};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// What rustup and the program lookup read to pick `rustc` and `cargo`.
pub(super) struct Inputs {
    pub(super) env: Vec<(&'static str, Option<OsString>)>,
    pub(super) search: Vec<PathBuf>,
    pub(super) rustup_home: Option<PathBuf>,
}

impl Inputs {
    pub(super) fn current() -> Self {
        Self { env: Vec::new(), search: Vec::new(), rustup_home: None }
    }
}

/// A digest of every file that can change what `rustc -V` and `cargo -V` print for `repo`.
pub(super) fn stamps(_inputs: &Inputs, _repo: &Path) -> Res<String> {
    Ok(String::new())
}

pub(super) enum Lookup {
    Known(String),
    Unknown(Miss),
}

pub(super) struct Miss;

impl Miss {
    pub(super) fn record(self, _store: &Path, identity: String) -> Res<String> {
        Ok(identity)
    }
}

/// The identity `store` recorded for `repo`'s toolchain, if no stamp changed since.
pub(super) fn lookup(_store: &Path, _repo: &Path) -> Res<Lookup> {
    Ok(Lookup::Unknown(Miss))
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
