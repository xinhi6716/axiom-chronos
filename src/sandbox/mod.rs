use crate::base::{Failure, Res};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

mod opt_out;
pub(crate) mod provider;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use linux as platform;

#[cfg(windows)]
#[path = "windows/mod.rs"]
mod platform;

#[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
mod platform {
    use super::*;

    pub(super) enum Child {}

    impl Child {
        pub(super) fn id(&self) -> u32 {
            match *self {}
        }
        pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
            match *self {}
        }
        pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            match *self {}
        }
        pub(super) fn kill(&mut self) -> io::Result<()> {
            match *self {}
        }
    }

    pub(super) fn available() -> Result<String, String> {
        Err("this platform has no supported sandbox".into())
    }

    pub(super) fn spawn(
        _cmd: &mut Command,
        _policy: &Policy,
        _home: &Path,
    ) -> Res<(SandboxChild, Guard)> {
        Err(unavailable("this platform has no supported sandbox"))
    }

    pub(super) fn spawn_unrestricted(_cmd: &mut Command) -> Res<(SandboxChild, Guard)> {
        Err(unavailable("this platform has no managed child launcher"))
    }

    pub(super) fn readonly(_cmd: &mut Command, _policy: &Policy) -> Res<Guard> {
        Err(unavailable(
            "use sandbox::spawn for native process isolation",
        ))
    }
}

pub struct Policy {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub network: bool,
}

pub struct Guard {
    opted_out: Option<String>,
    #[cfg(windows)]
    _lifetime: std::sync::Arc<std::sync::Mutex<Option<platform::Lifetime>>>,
}

impl Guard {
    /// Supplies the opt-out reason for the caller's round evidence.
    pub fn opted_out_reason(&self) -> Option<&str> {
        self.opted_out.as_deref()
    }

    pub(crate) fn staged_path(&self, path: &Path) -> PathBuf {
        #[cfg(windows)]
        if let Some(mapped) = self._lifetime.lock().unwrap().as_ref()
            .and_then(|lifetime| lifetime.staged_path(path))
        {
            return mapped;
        }
        path.to_owned()
    }
}

pub struct LaunchCommand {
    command: Command,
    private_runtime: Option<PathBuf>,
    #[cfg(windows)]
    provider_runtime: Vec<PathBuf>,
}

impl From<Command> for LaunchCommand {
    fn from(command: Command) -> Self {
        Self {
            command,
            private_runtime: None,
            #[cfg(windows)]
            provider_runtime: Vec::new(),
        }
    }
}

pub struct SandboxChild {
    inner: platform::Child,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl SandboxChild {
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.stdin.take();
        self.inner.wait()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.inner.try_wait()
    }

    pub fn kill(&mut self) -> io::Result<()> {
        self.inner.kill()
    }
}

/// Starts a child under the platform policy with stdin, stdout, and stderr piped.
/// On Windows, the child receives Windows runtime variables and explicit command environment entries.
pub fn spawn(cmd: Command, policy: &Policy) -> Res<(SandboxChild, Guard)> {
    spawn_in(cmd, policy, &crate::base::axiom_home()?)
}

/// Starts a managed child using the supplied Axiom home for staging and opt-out evidence.
/// Windows launches stage declared input and output roots and remap the executable,
/// working directory, and standalone absolute argument or environment paths under them.
/// Set `[sandbox] max_input_bytes` in `config.toml` to change the 256 MiB input limit.
/// Successful waits publish output.
pub fn spawn_in(cmd: impl Into<LaunchCommand>, policy: &Policy, home: &Path) -> Res<(SandboxChild, Guard)> {
    spawn_for(cmd.into(), policy, home, Confinement::OwnerOptOut)
}

#[derive(Clone, Copy)]
pub(crate) enum Confinement {
    Required,
    OwnerOptOut,
}

pub(crate) fn spawn_required_in(
    cmd: impl Into<LaunchCommand>,
    policy: &Policy,
    home: &Path,
) -> Res<(SandboxChild, Guard)> {
    spawn_for(cmd.into(), policy, home, Confinement::Required)
}

fn spawn_for(
    cmd: LaunchCommand,
    policy: &Policy,
    home: &Path,
    confinement: Confinement,
) -> Res<(SandboxChild, Guard)> {
    #[cfg(windows)]
    let support = platform::support(policy.network);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let support = platform::support().map(|_| ());
    #[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
    let support = available().map(|_| ());
    spawn_with_probe(cmd, policy, support, home, confinement)
}

fn spawn_with_probe(
    cmd: LaunchCommand,
    policy: &Policy,
    support: Result<(), String>,
    home: &Path,
    confinement: Confinement,
) -> Res<(SandboxChild, Guard)> {
    let LaunchCommand {
        command: mut cmd,
        private_runtime,
        #[cfg(windows)]
        provider_runtime,
    } = cmd;
    match support {
        Ok(()) => {
            #[cfg(windows)]
            {
                platform::spawn(&mut cmd, policy, home, private_runtime.as_deref(), &provider_runtime)
            }
            #[cfg(not(windows))]
            {
                if let Some(runtime) = private_runtime {
                    let mut write = policy.write.clone();
                    write.push(runtime);
                    let policy = Policy { read: policy.read.clone(), write, network: policy.network };
                    platform::spawn(&mut cmd, &policy, home)
                } else {
                    platform::spawn(&mut cmd, policy, home)
                }
            }
        }
        Err(reason) if matches!(confinement, Confinement::Required) => Err(unavailable(reason)),
        Err(reason) => {
            #[cfg(windows)]
            platform::validate_fallback_inputs(policy, home, private_runtime.as_deref())?;
            opt_out::record(home, cmd.get_program(), &reason)?;
            let (child, mut guard) = platform::spawn_unrestricted(&mut cmd)?;
            guard.opted_out = Some(reason);
            Ok((child, guard))
        }
    }
}

/// Configures the next spawn of a Linux command. Use `spawn` for a managed child.
pub fn readonly(cmd: &mut Command, policy: &Policy) -> Res<Guard> {
    platform::readonly(cmd, policy)
}

pub fn available() -> Result<String, String> {
    platform::available()
}

pub(crate) fn opt_out_enabled(home: &Path) -> Res<bool> {
    opt_out::enabled(home).map_err(|err| Failure::new("sandbox_settings", err.to_string()))
}

fn unavailable(reason: impl Into<String>) -> Failure {
    Failure::new("sandbox_unavailable", reason)
}

#[cfg(all(test, any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
mod tests {
    use super::*;
    use std::{fs, io::Read};

    #[cfg(windows)]
    #[test]
    fn strict_launch_refuses_unavailable_even_if_opt_out_changes() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("config.toml"), "[sandbox]\nallow_unsandboxed=true\n").unwrap();
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
        let mut command = crate::base::proc::cmd(exe);
        command.args(["/D", "/C", "echo ran>fake-cli-ran"]).current_dir(home.path());
        let policy = Policy { read: vec![], write: vec![], network: false };
        let result = spawn_with_probe(
            command.into(), &policy, Err("strict fixture".into()), home.path(), Confinement::Required,
        );
        let failure = match result {
            Ok((mut child, _guard)) => {
                let _ = child.wait();
                None
            }
            Err(err) => Some(err.kind),
        };
        assert_eq!(failure.as_deref(), Some("sandbox_unavailable"), "strict launch must refuse despite owner opt-out");
        assert!(!home.path().join("sandbox/events.jsonl").exists());
        assert!(!home.path().join("fake-cli-ran").exists());
    }

    #[cfg(windows)]
    #[test]
    fn unavailable_probe_refuses_over_limit_even_with_owner_opt_out() {
        let home = tempfile::tempdir().unwrap();
        fs::write(
            home.path().join("config.toml"),
            "[sandbox]\nallow_unsandboxed=true\nmax_input_bytes=3\n",
        )
        .unwrap();
        let input = home.path().join("packet");
        fs::write(&input, b"four").unwrap();
        let policy = Policy {
            read: vec![input],
            write: vec![],
            network: false,
        };
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
        let mut command = crate::base::proc::cmd(exe);
        command
            .args(["/D", "/C", "echo ran>fake-cli-ran"])
            .current_dir(home.path())
            .env("AXIOM_HOME", home.path());
        let failure = match spawn_with_probe(
            command.into(),
            &policy,
            Err("probe unavailable".into()),
            home.path(),
            Confinement::OwnerOptOut,
        ) {
            Ok((mut child, _guard)) => {
                child.wait().unwrap();
                None
            }
            Err(err) => Some(err.kind),
        };
        assert_eq!(
            failure.as_deref(),
            Some("sandbox_input_limit_exceeded"),
            "over-limit input refuses the unavailable sandbox opt-out"
        );
        assert!(
            !home.path().join("sandbox/events.jsonl").exists(),
            "refusal records no opt-out event"
        );
        assert!(
            !home.path().join("fake-cli-ran").exists(),
            "refusal starts no fake CLI"
        );
    }

    #[test]
    fn unavailable_probe_refuses_or_runs_with_recorded_owner_opt_out() {
        let home = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
        #[cfg(not(windows))]
        let exe = PathBuf::from("/bin/sh");
        let command = || {
            let mut command = crate::base::proc::cmd(&exe);
            #[cfg(windows)]
            command.args(["/D", "/C", "echo fake-cli"]);
            #[cfg(not(windows))]
            command.args(["-c", "echo fake-cli"]);
            command
                .current_dir(home.path())
                .env("AXIOM_HOME", home.path());
            command
        };
        let policy = Policy {
            read: vec![],
            write: vec![],
            network: false,
        };
        let reason = "fake unavailable mechanism";
        let launch = spawn_with_probe(
            command().into(), &policy, Err(reason.into()), home.path(), Confinement::OwnerOptOut,
        );
        assert_eq!(
            launch.err().map(|err| err.kind).as_deref(),
            Some("sandbox_unavailable"),
            "default policy refuses to launch the fake role"
        );
        assert!(!home.path().join("sandbox").exists());
        fs::write(
            home.path().join("config.toml"),
            "[sandbox]\nallow_unsandboxed=true",
        )
        .unwrap();
        let (mut child, guard) = spawn_with_probe(
            command().into(), &policy, Err(reason.into()), home.path(), Confinement::OwnerOptOut,
        ).unwrap();
        assert_eq!(guard.opted_out_reason(), Some(reason));
        assert!(child.wait().unwrap().success());
        let mut output = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut output)
            .unwrap();
        assert!(output.contains("fake-cli"));
        let rows = crate::base::events::read_events(&home.path().join("sandbox"), 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].data["sandbox"], "opted_out");
    }
}
