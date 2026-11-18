use crate::base::{proc::ShellRun, Failure, Res};
use crate::seams::contracts::{Requirement, UnitId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationKey {
    pub tree: String,
    pub command: String,
    pub toolchain: String,
    pub contract_rev: String,
    pub platform: String,
}
pub fn lookup(store: &Path, k: &ValidationKey) -> Res<Option<Value>> {
    let _ = (store, k);
    Ok(None)
}
pub fn lanes() -> usize {
    2
}
pub fn lane_target(lane: usize) -> PathBuf {
    crate::base::data_home()
        .unwrap_or_else(|error| {
            eprintln!("build lane {lane}: {error}; using config home for build-lanes");
            crate::base::axiom_home()
        })
        .join("build-lanes")
        .join(lane.to_string())
}
pub fn integration_gate(store: &Path, repo: &Path, tree: &str) -> Res<()> {
    let _ = (store, repo, tree);
    Ok(())
}
pub fn run_once(
    store: &Path,
    k: &ValidationKey,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    let _ = (store, k);
    run()
}
pub fn run_once_checked(
    store: &Path,
    k: &ValidationKey,
    still_valid: &dyn Fn(&ValidationKey) -> Res<bool>,
    run: &mut dyn FnMut() -> Res<Value>,
) -> Res<Value> {
    if !still_valid(k)? {
        return Err(Failure::new(
            "validation_key_stale",
            "The ACCEPT validation key changed; recompute it before running ACCEPT",
        ));
    }
    run_once(store, k, run)
}
pub fn fulltest(store: &Path, repo: &Path, platform: Option<&str>) -> Res<Value> {
    let _ = (store, repo, platform);
    Err(Failure::new("not_implemented", "not_implemented: fulltest"))
}
pub fn done_gate(store: &Path, repo: &Path) -> Res<()> {
    let _ = (store, repo);
    Ok(())
}
pub fn key_for(store: &Path, module: &str, repo: &Path) -> Res<ValidationKey> {
    let _ = (store, module, repo);
    Ok(ValidationKey {
        tree: String::new(),
        command: String::new(),
        toolchain: String::new(),
        contract_rev: String::new(),
        platform: std::env::consts::OS.to_string(),
    })
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableCommand {
    pub text: String,
    pub steps: Vec<Vec<String>>,
}
pub fn parse_portable(text: &str) -> Res<PortableCommand> {
    Ok(PortableCommand {
        text: text.to_string(),
        steps: Vec::new(),
    })
}
pub fn run_portable(
    cmd: &PortableCommand,
    cwd: &Path,
    timeout: Duration,
    env: &[(String, String)],
) -> Res<ShellRun> {
    crate::base::proc::run_shell_env(&cmd.text, cwd, timeout, env)
}

pub fn requirements(store: &Path, unit: &UnitId) -> Res<Vec<Requirement>> {
    let _ = (store, unit);
    Ok(vec![])
}
