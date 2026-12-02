use serde::Serialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub mod arena;
pub(crate) mod clock;
pub mod domain;
pub mod events;
pub mod goal;
pub mod graph_write;
pub mod ipc;
pub mod locks;
pub mod models;
pub mod price;
pub(crate) mod metering;
pub mod proc;
pub mod quote;
pub mod read_view;
pub(crate) mod listing;
pub(crate) mod watch;
pub mod schema;
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Failure {
    pub kind: String,
    pub message: String,
}
impl Failure {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"kind": self.kind, "message": self.message})
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}
impl std::error::Error for Failure {}
pub type Res<T> = Result<T, Failure>;

/// Offline estimate for context budgets. Groups up to five ASCII word bytes and
/// counts punctuation and non-ASCII scalars separately. A single space is
/// absorbed into the neighboring word, and runs of additional spaces are counted.
pub fn estimate_context_tokens(text: &str) -> usize {
    let mut estimate = 0;
    let mut word_bytes = 0usize;
    let mut spaces = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        if ch.is_ascii_alphanumeric() {
            spaces = 0;
            estimate += usize::from(word_bytes == 0);
            word_bytes = (word_bytes + 1) % 5;
        } else if ch == ' ' {
            word_bytes = 0;
            estimate += usize::from(spaces == 1);
            spaces = if spaces == 16 { 1 } else { spaces + 1 };
        } else {
            word_bytes = 0;
            spaces = 0;
            estimate += 1;
        }
    }
    estimate
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub const FABLE_MODEL: &str = "claude-fable-5-2";

#[derive(Clone, Debug, PartialEq)]
pub struct BudgetError {
    pub variable: &'static str,
    pub value: String,
    pub reason: &'static str,
}
impl std::fmt::Display for BudgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} got {:?}: {}", self.variable, self.value, self.reason)
    }
}
impl From<BudgetError> for Failure {
    fn from(e: BudgetError) -> Self {
        Failure::new("invalid_argument", e.to_string())
    }
}

pub fn env_value(key: &str) -> Option<String> {
    std::env::var_os(key).map(|v| v.to_string_lossy().into_owned())
}

pub fn resolve_command(env_name: &str, executable: &str) -> Res<Vec<String>> {
    if let Some(raw) = std::env::var_os(env_name).filter(|v| !v.is_empty()) {
        let parsed = raw
            .to_str()
            .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok());
        return parsed
            .filter(|v| !v.is_empty() && v.iter().all(|s| !s.is_empty()))
            .ok_or_else(|| {
                Failure::new(
                    "config",
                    format!("{env_name} must be a non-empty JSON array of non-empty strings"),
                )
            });
    }
    on_path(executable).map(|path| vec![path]).ok_or_else(|| {
        Failure::new(
            "not_installed",
            format!("{executable} is not on PATH; install it or set {env_name}"),
        )
    })
}
pub fn on_path(executable: &str) -> Option<String> {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&paths) {
        #[cfg(unix)]
        let candidates = vec![dir.join(executable)];
        #[cfg(windows)]
        let candidates = {
            let extensions =
                std::env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
            let extensions = extensions.to_string_lossy();
            let extensions: Vec<_> = extensions.split(';').filter(|x| !x.is_empty()).collect();
            if extensions.iter().any(|ext| {
                executable
                    .to_ascii_lowercase()
                    .ends_with(&ext.to_ascii_lowercase())
            }) {
                vec![dir.join(executable)]
            } else {
                extensions
                    .iter()
                    .map(|ext| dir.join(format!("{executable}{ext}")))
                    .collect()
            }
        };
        for path in candidates {
            if path.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if path
                        .metadata()
                        .map(|m| m.permissions().mode() & 0o111 == 0)
                        .unwrap_or(true)
                    {
                        continue;
                    }
                }
                return Some(path.to_string_lossy().into_owned());
            }
        }
    }
    None
}
#[track_caller]
pub fn axiom_home() -> Res<PathBuf> {
    forbid_data_home_override()?;
    if let Some(home) = std::env::var_os("AXIOM_HOME").filter(|s| !s.is_empty()) {
        return checked_home(home.into());
    }
    if test_home_guard() {
        return Err(forbidden_home("blocked the default Axiom home"));
    }
    Ok(PathBuf::from(
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap_or_default(),
    )
    .join(".axiom"))
}
#[track_caller]
pub fn data_home() -> Res<PathBuf> {
    match configured_data_home()? {
        Some(home) => Ok(home),
        None => axiom_home(),
    }
}
#[track_caller]
pub(crate) fn configured_data_home() -> Res<Option<PathBuf>> {
    forbid_data_home_override()?;
    let configured = std::env::var_os("AXIOM_DATA_HOME")
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var_os("CLAUDE_PLUGIN_DATA").filter(|s| !s.is_empty()));
    match configured {
        Some(home) => Ok(Some(checked_home(home.into())?)),
        None => Ok(None),
    }
}

pub(crate) fn test_home_guard() -> bool {
    std::env::var_os("AXIOM_TEST_FORBID_DEFAULT_HOME").is_some_and(|value| value == "1")
}

#[track_caller]
fn forbid_data_home_override() -> Res<()> {
    if test_home_guard() && std::env::var_os("AXIOM_DATA_HOME").is_some() {
        return Err(forbidden_home("refused AXIOM_DATA_HOME"));
    }
    Ok(())
}

#[track_caller]
fn forbidden_home(reason: &str) -> Failure {
    Failure::new(
        "default_home_forbidden",
        format!(
            "AXIOM_TEST_FORBID_DEFAULT_HOME {reason} at {}. Set AXIOM_HOME to a temporary directory.",
            std::panic::Location::caller()
        ),
    )
}

#[track_caller]
fn checked_home(home: PathBuf) -> Res<PathBuf> {
    if !test_home_guard() {
        return Ok(home);
    }
    let unreadable = "could not verify the Axiom home path";
    let Some(resolved) = canonical_home(&home) else {
        return Err(forbidden_home(unreadable));
    };
    let profiles = [
        std::env::var_os("USERPROFILE").filter(|p| !p.is_empty()).map(PathBuf::from),
        std::env::var_os("HOME").filter(|p| !p.is_empty()).map(PathBuf::from),
        std::env::home_dir(),
    ];
    for profile in profiles.into_iter().flatten() {
        let Some(real_profile) = canonical_home(&profile) else {
            return Err(forbidden_home(unreadable));
        };
        let Some(default_home) = canonical_home(&profile.join(".axiom")) else {
            return Err(forbidden_home(unreadable));
        };
        if resolved == real_profile || home_starts_with(&resolved, &default_home) {
            return Err(forbidden_home("blocked a path to the user's real home"));
        }
    }
    Ok(home)
}

fn canonical_home(path: &Path) -> Option<PathBuf> {
    use std::{io::ErrorKind, path::Component};
    let absolute = std::path::absolute(path).ok()?;
    let mut missing = Vec::new();
    for ancestor in absolute.ancestors() {
        match ancestor.canonicalize() {
            Ok(mut path) => {
                for component in missing.into_iter().rev() {
                    match component {
                        Component::ParentDir => {
                            path.pop();
                        }
                        _ => path.push(component.as_os_str()),
                    }
                }
                return Some(path);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                missing.push(ancestor.components().next_back()?);
            }
            Err(_) => return None,
        }
    }
    None
}

fn home_starts_with(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut parts = path.components();
        root.components().all(|root| {
            parts.next().is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(root.as_os_str()))
        })
    }
    #[cfg(not(windows))]
    path.starts_with(root)
}
pub fn require_slug(name: &str, value: &str) -> Res<()> {
    let b = value.as_bytes();
    if !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
    {
        Ok(())
    } else {
        Err(Failure::new(
            "invalid_argument",
            format!("invalid {name}: {value}"),
        ))
    }
}
pub fn slug_for_dir(dir: &Path) -> String {
    let name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut s = String::new();
    for c in name.chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
            c
        } else {
            '-'
        };
        if c != '-' || !s.ends_with('-') {
            s.push(c);
        }
    }
    let s = s.trim_start_matches(['-', '_']).trim_end_matches('-');
    let s = &s[..s.len().min(64)];
    let s = s.trim_end_matches('-');
    if s.is_empty() {
        "project".into()
    } else {
        s.into()
    }
}
pub fn require_directory(path: &str) -> Res<PathBuf> {
    let p = PathBuf::from(path);
    if p.is_absolute() && p.is_dir() {
        Ok(p)
    } else {
        Err(Failure::new(
            "invalid_argument",
            format!("not an absolute directory: {path}"),
        ))
    }
}
static COUNTER: AtomicU64 = AtomicU64::new(0);
pub fn unique() -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .to_le_bytes(),
    );
    h.update(std::process::id().to_le_bytes());
    h.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    h.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn atomic_write(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    read_view::forget(path);
    let parent = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing filename"))?
        .to_string_lossy();
    let temp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), unique()));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        f.write_all(contents)?;
        drop(f);
        replace(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
/// On Windows a file open elsewhere refuses replacement until it is closed.
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32))
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}
pub fn now_iso() -> String {
    iso_ms(clock::wall_ms())
}
pub(crate) fn iso_ms(ms: i64) -> String {
    let sec = ms / 1000;
    let (y, m, d) = civil(sec / 86400);
    let t = sec % 86400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        t / 3600,
        t % 3600 / 60,
        t % 60,
        ms % 1000
    )
}
pub fn today() -> String {
    now_iso()[..10].to_string()
}
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Family {
    OpenAi,
    Google,
    Anthropic,
    Unknown,
}
pub fn family_of(model: &str) -> Family {
    if model.starts_with("gpt-")
        || model.starts_with("codex-")
        || (model.as_bytes().first() == Some(&b'o')
            && model.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
    {
        Family::OpenAi
    } else if model.starts_with("gemini-") {
        Family::Google
    } else if model.starts_with("claude-")
        || model.starts_with("chronos:")
        || ["opus", "sonnet", "haiku"].contains(&model)
    {
        Family::Anthropic
    } else {
        Family::Unknown
    }
}
pub mod progress;

pub(crate) fn parse_timestamp(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 24
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'.'
        || b[23] != b'Z'
    {
        return None;
    }
    let number = |start: usize, end: usize| -> Option<i64> {
        b[start..end].iter().try_fold(0_i64, |n, c| {
            if c.is_ascii_digit() {
                Some(n * 10 + i64::from(c - b'0'))
            } else {
                None
            }
        })
    };
    let (y, m, d, h, min, sec, ms) = (
        number(0, 4)?,
        number(5, 7)?,
        number(8, 10)?,
        number(11, 13)?,
        number(14, 16)?,
        number(17, 19)?,
        number(20, 23)?,
    );
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let mdays = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if d < 1 || d > mdays || h > 23 || min > 59 || sec > 59 {
        return None;
    }
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    Some(((days * 24 + h) * 60 * 60 + min * 60 + sec) * 1000 + ms)
}

pub fn is_wish_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 22
        && &bytes[..2] == b"w-"
        && bytes[2..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'-'
        && bytes[16..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}
pub fn wish_store(home: &Path, project: &str, wish_id: Option<&str>) -> Res<PathBuf> {
    require_slug("project", project)?;
    let store = home.join("orchestrate").join(project);
    match wish_id {
        Some(id) if is_wish_id(id) => Ok(store.join(id)),
        Some(id) => Err(Failure::new(
            "invalid_argument",
            format!("invalid wish id: {id:?}"),
        )),
        None => Ok(store),
    }
}

pub fn wish_of_store(store: &Path) -> String {
    store
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub(crate) const MAX_READ_LINES: u64 = 500;

pub fn laya_dir(home: &Path) -> PathBuf {
    home.join("laya")
}

pub(crate) fn comma(n: u64) -> String {
    let t = n.to_string();
    let mut x = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i) % 3 == 0 {
            x.push(',');
        }
        x.push(c);
    }
    x
}

pub mod verify;
