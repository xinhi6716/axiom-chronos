use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub enum Command {
    Groups,
    Help,
    InspectInfo,
    InspectScreenshot(Option<PathBuf>),
    InspectTargets,
    NavigateOpen { target: String, state: Option<String> },
    ActClick { x: i32, y: i32 },
    ActWheel(i16),
    ActKey(u16),
    ActType(String),
    PerfRecord,
    PerfWaitReady { timeout_secs: u64 },
    LogsTail(usize),
    HealthDoctor,
    HealthCleanup,
    HealthRelaunch { args: Vec<String> },
}
#[derive(Debug, PartialEq)]
pub struct Invocation {
    pub session: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub command: Command,
}
#[derive(Debug, PartialEq)]
pub struct Session {
    pub pid: u32,
    pub start: u64,
    pub exe: PathBuf,
    pub home: PathBuf,
    pub perf_log: PathBuf,
    pub stderr_log: PathBuf,
    pub place: String,
}
pub const GROUPS: &[(&str, &[(&str, &str)])] = &[];
pub fn groups_text() -> String {
    String::new()
}
pub fn parse(_args: &[String]) -> Result<Invocation, String> {
    Err("not_implemented".into())
}
impl Session {
    pub fn save(&self, _dir: &Path) -> Result<(), String> {
        Ok(())
    }
    pub fn load(_dir: &Path) -> Result<Session, String> {
        Err("not_implemented".into())
    }
}
pub fn tail(_path: &Path, _lines: usize) -> Result<String, String> {
    Err("not_implemented".into())
}
pub fn perf_summary(_log: &str) -> String {
    String::new()
}
pub fn cleanup_session(
    _dir: &Path,
    _stop: &dyn Fn(u32, u64) -> Result<(), String>,
) -> Result<Vec<PathBuf>, String> {
    Err("not_implemented".into())
}
pub fn run_tool(_exe: &Path, _args: &[&str]) -> Result<(i32, String, String), String> {
    Ok((1, String::new(), "not_implemented".into()))
}
