use crate::base::Res;
use std::path::PathBuf;

pub struct Policy {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub network: bool,
}

pub struct Guard {
    _private: (),
}

pub fn readonly(cmd: &mut std::process::Command, p: &Policy) -> Res<Guard> {
    let _ = (cmd, p);
    Ok(Guard { _private: () })
}

pub fn available() -> Result<String, String> {
    Err("not_implemented".to_string())
}
