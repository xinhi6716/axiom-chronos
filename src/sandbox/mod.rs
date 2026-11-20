use crate::base::{Failure, Res};
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};

mod opt_out;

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

    pub(super) fn spawn(_cmd: &mut Command, _policy: &Policy) -> Res<(SandboxChild, Guard)> {
        Err(unavailable("this platform has no supported sandbox"))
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
    _private: (),
    #[cfg(windows)]
    _lifetime: std::sync::Arc<std::sync::Mutex<Option<platform::Lifetime>>>,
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
pub fn spawn(cmd: &mut Command, policy: &Policy) -> Res<(SandboxChild, Guard)> {
    platform::spawn(cmd, policy)
}

/// Configures the next spawn of a Linux command. Use `spawn` for a managed child.
pub fn readonly(cmd: &mut Command, policy: &Policy) -> Res<Guard> {
    platform::readonly(cmd, policy)
}

pub fn available() -> Result<String, String> {
    platform::available()
}

fn unavailable(reason: impl Into<String>) -> Failure {
    Failure::new("sandbox_unavailable", reason)
}
