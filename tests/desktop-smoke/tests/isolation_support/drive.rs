use super::keys::key_code;
use axiom::desktop::targets::place::WindowRole;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq)]
pub enum Command {
    Groups,
    Help,
    InspectInfo,
    InspectScreenshot(Option<PathBuf>),
    InspectJourney(PathBuf),
    InspectPrototype { scope: String, label: String, artifact: PathBuf },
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
    pub window_role: WindowRole,
}

pub fn fresh_launch_dir(dir: &Path) -> Result<tempfile::TempDir, String> {
    tempfile::Builder::new().prefix("launch-").tempdir_in(dir)
        .map_err(|error| format!("allocate fresh launch in {}: {error}", dir.display()))
}

pub fn record_journey(
    out: &Path,
    observe: impl FnOnce() -> Result<(u32, u32, Vec<u8>), String>,
) -> Result<String, String> {
    let (width, height, bytes) = observe()?;
    write_new_evidence(out, &bytes)?;
    Ok(json!({
        "end_state": format!("Captured the ready Chronos desktop window ({width}x{height})"),
        "writes": false,
        "side_effects": { "checked": false },
    }).to_string() + "\n")
}

pub fn write_new_evidence(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("stage {}: {error}", path.display()))?;
    staged.write_all(bytes).map_err(|error| format!("stage {}: {error}", path.display()))?;
    staged.persist_noclobber(path).map_err(|error| format!("publish {}: {error}", path.display()))?;
    Ok(())
}

pub const GROUPS: &[(&str, &[(&str, &str)])] = &[
    ("inspect", &[
        ("info", "pid, image path, binary ids and placement of the managed instance"),
        ("screenshot", "[out.png] capture the instance window into evidence/"),
        ("journey", "<out.png> capture the ready desktop and report a read-only journey"),
        ("prototype", "<scope> <label> <artifact> capture one variant from a scoped switcher"),
        ("targets", "list the capture targets the app registers"),
    ]),
    ("navigate", &[("open", "<target> [--state live|empty|error] restart the instance into a view or target")]),
    ("act", &[
        ("click", "<x> <y> posted click at a client-area point"),
        ("wheel", "<delta> posted mouse wheel"),
        ("key", "<name> posted key down and up"),
        ("type", "<text> posted characters"),
    ]),
    ("perf", &[
        ("record", "summarise the perf log"),
        ("wait-ready", "[--timeout secs] wait for first_frame then content_ready"),
    ]),
    ("logs", &[("tail", "[lines] last lines of the app's stderr log")]),
    ("health", &[
        ("doctor", "read-only: process, build identity and window isolation"),
        ("cleanup", "stop the recorded process, keep evidence/"),
        ("relaunch", "[-- app args] start a fresh isolated instance"),
    ]),
];

pub fn groups_text() -> String {
    GROUPS
        .iter()
        .map(|(group, commands)| {
            let names: Vec<&str> = commands.iter().map(|(name, _)| *name).collect();
            format!("{group}: {}\n", names.join(", "))
        })
        .collect()
}

pub fn usage_text() -> String {
    let mut text = String::from("usage: desk-drive [--session DIR] [--exe PATH] <group> <command> [args]\n");
    for (group, commands) in GROUPS {
        for (name, about) in *commands {
            text.push_str(&format!("  {group} {name} {about}\n"));
        }
    }
    text.push_str("  groups   list the six groups\n  help     this text\n");
    text
}

fn usage(command: &str, shape: &str) -> String {
    format!("usage: desk-drive {command} {shape}")
}

fn number<T: std::str::FromStr>(command: &str, shape: &str, value: Option<&String>) -> Result<T, String> {
    value.and_then(|text| text.parse().ok()).ok_or_else(|| usage(command, shape))
}

pub fn parse(args: &[String]) -> Result<Invocation, String> {
    let mut session = None;
    let mut exe = None;
    let mut rest = args;
    while let Some(first) = rest.first() {
        match first.as_str() {
            "--session" | "--exe" => {
                let value = rest.get(1).ok_or_else(|| usage(first, "<value>"))?;
                if first == "--session" {
                    session = Some(PathBuf::from(value));
                } else {
                    exe = Some(PathBuf::from(value));
                }
                rest = &rest[2..];
            }
            _ => break,
        }
    }
    let command = parse_command(rest)?;
    Ok(Invocation { session, exe, command })
}

fn parse_command(args: &[String]) -> Result<Command, String> {
    let group = args.first().ok_or_else(|| usage_text())?;
    match group.as_str() {
        "groups" => return Ok(Command::Groups),
        "help" | "--help" => return Ok(Command::Help),
        _ => {}
    }
    let Some((_, commands)) = GROUPS.iter().find(|(name, _)| name == group) else {
        return Err(format!("unknown group: {group}\n{}", groups_text()));
    };
    let name = args.get(1).ok_or_else(|| format!("usage: desk-drive {group} <command>; commands: {}", commands.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")))?;
    if !commands.iter().any(|(known, _)| known == name) {
        return Err(format!("unknown command: {group} {name}"));
    }
    let rest = &args[2..];
    let path = format!("{group} {name}");
    Ok(match (group.as_str(), name.as_str()) {
        ("inspect", "info") => Command::InspectInfo,
        ("inspect", "screenshot") => Command::InspectScreenshot(rest.first().map(PathBuf::from)),
        ("inspect", "journey") if rest.len() == 1 => Command::InspectJourney(PathBuf::from(&rest[0])),
        ("inspect", "prototype") => {
            let [scope, label, artifact] = rest else {
                return Err(usage(&path, "<scope> <label> <artifact>"));
            };
            Command::InspectPrototype {
                scope: scope.clone(),
                label: label.clone(),
                artifact: PathBuf::from(artifact),
            }
        }
        ("inspect", "targets") => Command::InspectTargets,
        ("navigate", "open") => {
            let target = rest.first().ok_or_else(|| usage(&path, "<target> [--state S]"))?.clone();
            let state = match rest.get(1).map(String::as_str) {
                None => None,
                Some("--state") => Some(rest.get(2).ok_or_else(|| usage(&path, "<target> [--state S]"))?.clone()),
                Some(_) => return Err(usage(&path, "<target> [--state S]")),
            };
            Command::NavigateOpen { target, state }
        }
        ("act", "click") => Command::ActClick {
            x: number(&path, "<x> <y>", rest.first())?,
            y: number(&path, "<x> <y>", rest.get(1))?,
        },
        ("act", "wheel") => Command::ActWheel(number(&path, "<delta -32768..32767>", rest.first())?),
        ("act", "key") => {
            let key = rest.first().ok_or_else(|| usage(&path, "<name>"))?;
            Command::ActKey(key_code(key).ok_or_else(|| format!("unknown key: {key}"))?)
        }
        ("act", "type") => Command::ActType(rest.first().ok_or_else(|| usage(&path, "<text>"))?.clone()),
        ("perf", "record") => Command::PerfRecord,
        ("perf", "wait-ready") => Command::PerfWaitReady {
            timeout_secs: match rest.first().map(String::as_str) {
                None => 30,
                Some("--timeout") => number(&path, "[--timeout secs]", rest.get(1))?,
                Some(_) => return Err(usage(&path, "[--timeout secs]")),
            },
        },
        ("logs", "tail") => Command::LogsTail(match rest.first() {
            None => 40,
            some => number(&path, "[lines]", some)?,
        }),
        ("health", "doctor") => Command::HealthDoctor,
        ("health", "cleanup") => Command::HealthCleanup,
        ("health", "relaunch") => match rest.first().map(String::as_str) {
            None => Command::HealthRelaunch { args: Vec::new() },
            Some("--") => Command::HealthRelaunch { args: rest[1..].to_vec() },
            Some(_) => return Err(usage(&path, "[-- app args]")),
        },
        _ => unreachable!("every listed command is handled"),
    })
}

fn session_file(dir: &Path) -> PathBuf {
    dir.join("session.json")
}
fn no_session(dir: &Path) -> String {
    format!("no desk-drive session in {}; run `desk-drive health relaunch` first", dir.display())
}

pub fn session_lease(dir: &Path) -> Result<fs::File, String> {
    named_lease(dir, ".desk-drive.lock")
}

pub fn named_lease(dir: &Path, name: &str) -> Result<fs::File, String> {
    verify_run_path(dir, name)?;
    let path = dir.join(name);
    let file = fs::File::options().read(true).write(true).create(true).truncate(false)
        .open(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                no_session(dir)
            } else {
                format!("open {}: {error}", path.display())
            }
        })?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(format!("session_busy: {}", dir.display())),
        Err(std::fs::TryLockError::Error(error)) => Err(format!("lock {}: {error}", path.display())),
    }
}

impl Session {
    pub fn load_optional(dir: &Path) -> Result<Option<Session>, String> {
        let file = session_file(dir);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return match fs::symlink_metadata(&file) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    _ => Err(format!("cannot read {}", file.display())),
                };
            }
            Err(error) => return Err(format!("read {}: {error}", file.display())),
        };
        Self::decode(dir, &file, &text).map(Some)
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let record = json!({
            "pid": self.pid, "start": self.start, "exe": self.exe, "home": self.home,
            "perf_log": self.perf_log, "stderr_log": self.stderr_log, "place": self.place,
            "window_role": self.window_role.key(),
        });
        let text = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())?;
        axiom::base::atomic_write(&session_file(dir), (text + "\n").as_bytes())
            .map_err(|e| format!("write session.json: {e}"))
    }
    pub fn load(dir: &Path) -> Result<Session, String> {
        Self::load_optional(dir)?.ok_or_else(|| no_session(dir))
    }

    fn decode(dir: &Path, file: &Path, text: &str) -> Result<Session, String> {
        let record: Value = serde_json::from_str(text).map_err(|e| format!("{} is not valid JSON: {e}", file.display()))?;
        let text_of = |key: &str| record[key].as_str().map(PathBuf::from).ok_or_else(|| format!("session.json has no {key}"));
        let owned = |key: &str, name: &str| {
            let recorded = text_of(key)?;
            let expected = dir.join(name);
            let recorded_path = std::path::absolute(&recorded).map_err(|e| e.to_string())?;
            let expected_path = std::path::absolute(&expected).map_err(|e| e.to_string())?;
            if recorded_path.file_name() != expected_path.file_name()
                || !same_directory(recorded_path.parent(), expected_path.parent()) {
                return Err(format!("session.json {key} is outside the session directory"));
            }
            verify_run_path(dir, name)?;
            Ok(recorded)
        };
        verify_run_path(dir, "session.json")?;
        let perf_log = text_of("perf_log")?;
        let (perf_log, stderr_log) = if let Some(name) = launch_name(dir, &perf_log)? {
            verify_run_path(dir, &name)?;
            let stderr_log = owned("stderr_log", &format!("{name}/stderr.log"))?;
            (owned("perf_log", &format!("{name}/perf.jsonl"))?, stderr_log)
        } else {
            (owned("perf_log", "perf.jsonl")?, owned("stderr_log", "stderr.log")?)
        };
        let window_role = match record.get("window_role") {
            None => WindowRole::Main,
            Some(value) => value.as_str().and_then(WindowRole::from_key)
                .ok_or("session.json has an invalid window_role")?,
        };
        Ok(Session {
            pid: record["pid"].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("session.json has no pid")?,
            start: record["start"].as_u64().ok_or("session.json has no start")?,
            exe: text_of("exe")?,
            home: owned("home", "home")?,
            perf_log,
            stderr_log,
            place: record["place"].as_str().ok_or("session.json has no place")?.to_owned(),
            window_role,
        })
    }

    pub fn launch_dir(&self, dir: &Path) -> Result<Option<PathBuf>, String> {
        Ok(launch_name(dir, &self.perf_log)?.map(|name| dir.join(name)))
    }
}

fn launch_name(dir: &Path, perf: &Path) -> Result<Option<String>, String> {
    let root = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let path = std::path::absolute(perf).map_err(|e| e.to_string())?;
    Ok(path.parent().filter(|parent| same_directory(parent.parent(), Some(&root)))
        .and_then(Path::file_name).and_then(|name| name.to_str())
        .filter(|name| name.starts_with("launch-")).map(str::to_owned))
}

fn same_directory(first: Option<&Path>, second: Option<&Path>) -> bool {
    match (first, second) {
        (Some(first), Some(second)) => first == second
            || first.canonicalize().is_ok_and(|first| second.canonicalize().is_ok_and(|second| first == second)),
        _ => false,
    }
}

pub fn verify_run_path(dir: &Path, name: &str) -> Result<(), String> {
    let path = dir.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let root = dir.canonicalize().map_err(|e| format!("read {}: {e}", dir.display()))?;
            let found = path.canonicalize().map_err(|e| format!("read {}: {e}", path.display()))?;
            if found != root.join(name.replace('/', std::path::MAIN_SEPARATOR_STR)) {
                return Err(format!("{} escapes the session directory", path.display()));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("read {}: {error}", path.display())),
    }
    Ok(())
}

pub fn tail(path: &Path, lines: usize) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let all: Vec<&str> = text.lines().collect();
    let from = all.len().saturating_sub(lines);
    Ok(all[from..].iter().map(|line| format!("{line}\n")).collect())
}

pub fn perf_summary(log: &str) -> String {
    let (mut frames, mut first_frame, mut ready, mut latency) = (0u64, false, false, None);
    for record in log.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        match record["t"].as_str() {
            Some("frame") => frames += 1,
            Some("first_frame") => first_frame = true,
            Some("content_ready") if first_frame => ready = true,
            Some("pixel") => latency = latency.max(record["latency_us"].as_u64()),
            _ => {}
        }
    }
    let yes = |flag: bool| if flag { "yes" } else { "no" };
    let latency = latency.map_or_else(|| "unknown".into(), |sample| sample.to_string());
    format!(
        "frames: {frames}\nfirst_frame: {}\ncontent_ready: {}\npixel_latency_max_us: {latency}\n",
        yes(first_frame),
        yes(ready)
    )
}

pub fn cleanup_session(dir: &Path, stop: &dyn Fn(u32, u64) -> Result<(), String>) -> Result<Vec<PathBuf>, String> {
    let session = Session::load(dir)?;
    verify_run_path(dir, "evidence")?;
    stop(session.pid, session.start)?;
    let evidence = dir.join("evidence");
    fs::create_dir_all(&evidence).map_err(|e| format!("create {}: {e}", evidence.display()))?;
    let mut kept = Vec::new();
    let session_path = session_file(dir);
    for (name, source) in [
        ("perf.jsonl", session.perf_log.as_path()),
        ("stderr.log", session.stderr_log.as_path()),
        ("session.json", session_path.as_path()),
    ] {
        match fs::symlink_metadata(source) {
            Ok(metadata) if metadata.is_file() => {
                verify_run_path(&evidence, name)?;
                let target = evidence.join(name);
                fs::copy(source, &target).map_err(|e| format!("keep {}: {e}", source.display()))?;
                kept.push(target);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && name != "session.json" => {}
            Err(error) => return Err(format!("read {}: {error}", source.display())),
            Ok(_) => return Err(format!("{} is not a regular file", source.display())),
        }
    }
    for source in [&session.perf_log, &session.stderr_log] {
        let _ = fs::remove_file(source);
    }
    if session.home.exists() {
        fs::remove_dir_all(&session.home).map_err(|e| format!("remove {}: {e}", session.home.display()))?;
    }
    fs::remove_file(session_file(dir)).map_err(|e| format!("remove session.json: {e}"))?;
    Ok(kept)
}

pub fn run_tool(exe: &Path, args: &[&str]) -> Result<(i32, String, String), String> {
    let output = axiom::base::proc::cmd(exe)
        .args(args)
        .output()
        .map_err(|e| format!("run {}: {e}", exe.display()))?;
    Ok((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}
