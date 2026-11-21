use axiom::base::proc::cmd;
use std::{fs, path::Path, process::Output};
use tempfile::TempDir;

pub(super) struct Repo(TempDir);

impl Repo {
    pub(super) fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        repo.git(&["init", "-q"]);
        repo.git(&["config", "user.name", "Slop fixture"]);
        repo.git(&["config", "user.email", "slop@example.invalid"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    pub(super) fn path(&self) -> &Path {
        self.0.path()
    }

    pub(super) fn write(&self, path: &str, text: &str) {
        let path = self.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub(super) fn git(&self, args: &[&str]) -> String {
        let output = cmd("git")
            .args(args)
            .current_dir(self.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture git {args:?}: {:?}",
            output
        );
        String::from_utf8(output.stdout).unwrap().trim().into()
    }

    pub(super) fn commit(&self) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "-qm", "fixture", "--allow-empty"]);
        self.git(&["rev-parse", "HEAD"])
    }

    pub(super) fn cli(&self, args: &[&str]) -> Output {
        let home = tempfile::tempdir().unwrap();
        let fake = home.path().join("fake-model");
        cmd(env!("CARGO_BIN_EXE_axiom"))
            .args(["lint", "--code"])
            .args(args)
            .current_dir(self.path())
            .env("AXIOM_HOME", home.path())
            .env("AXIOM_CLAUDE_CMD", &fake)
            .env("AXIOM_AGY_CMD", &fake)
            .env("AXIOM_CODEX_CMD", &fake)
            .output()
            .unwrap()
    }

    pub(super) fn diff(&self, file: &str, before: &str, after: &str) -> (String, String) {
        self.write(file, before);
        let base = self.commit();
        self.write(file, after);
        (base, self.commit())
    }
}
