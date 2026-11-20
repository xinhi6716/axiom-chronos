use crate::base::{Failure, Res};
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};

pub struct Policy {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub network: bool,
}

pub struct Guard {
    _private: (),
}

pub struct SandboxChild {
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl SandboxChild {
    pub fn id(&self) -> u32 {
        0
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        Err(io::Error::other("not_implemented"))
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Err(io::Error::other("not_implemented"))
    }

    pub fn kill(&mut self) -> io::Result<()> {
        Err(io::Error::other("not_implemented"))
    }
}

pub fn spawn(_cmd: &mut Command, _policy: &Policy) -> Res<(SandboxChild, Guard)> {
    Err(Failure::new("not_implemented", "sandbox spawn"))
}

pub fn readonly(cmd: &mut std::process::Command, p: &Policy) -> Res<Guard> {
    let _ = (cmd, p);
    Ok(Guard { _private: () })
}

pub fn available() -> Result<String, String> {
    Err("not_implemented".to_string())
}
