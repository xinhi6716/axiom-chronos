use super::{Failure, Res};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub fn is_reserved(text: &str) -> bool {
    use regex::Regex;
    static RESERVED: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RESERVED.get_or_init(|| Regex::new(r"(?i)\b(?:push|publish|merge to main|delete data|pay|order|purchase|credential|login|password|token|licence|license|goal change|scope change|change the goal|change the scope)\b").unwrap()).is_match(text)
}

pub trait DiskProbe: Send + Sync {
    fn volume(&self, path: &Path) -> Res<String>;
    fn free_bytes(&self, path: &Path) -> Res<u64>;
}

pub(crate) const DISK_SPACE_REASON: &str = "disk_space";

pub(crate) fn path(home: &Path, session: &str) -> Res<PathBuf> {
    if session.is_empty()
        || session.len() > 64
        || !session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(Failure::new(
            "invalid_argument",
            format!("not a session id: {session:?}"),
        ));
    }
    Ok(home.join("goals").join(format!("{session}.json")))
}

pub fn load(home: &Path, session: &str) -> Res<Option<Goal>> {
    let file = path(home, session)?;
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| Failure::new("invalid_json", e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}

pub fn accept_hold(home: &Path, project: &str) -> Res<Option<String>> {
    let entries = match std::fs::read_dir(home.join("goals")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(e)),
    };
    let mut newest = None;
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let file = entry.path();
        if file.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = file.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path(home, session).is_err() {
            continue;
        }
        let Some(goal) = load(home, session)? else {
            continue;
        };
        if goal.project.as_deref() != Some(project) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .map_err(io_error)?;
        if newest.as_ref().map_or(true, |(time, _)| modified > *time) {
            newest = Some((modified, goal));
        }
    }
    Ok(newest.and_then(|(_, goal)| {
        if goal.interjection.is_some() {
            Some("amend_pending".into())
        } else if goal.status == "blocked" && goal.reason.as_deref() == Some("user_stop") {
            Some("stopped".into())
        } else if goal.status == "blocked" && goal.reason.as_deref() == Some(DISK_SPACE_REASON) {
            Some(DISK_SPACE_REASON.into())
        } else if goal.status != "active" {
            Some(format!("goal_{}", goal.status))
        } else {
            None
        }
    }))
}

fn io_error(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn is_false(v: &bool) -> bool {
    !v
}
fn is_zero(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Goal {
    pub wish: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wish_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub need_bytes: Option<u64>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub status: String,
    #[serde(default)]
    pub amendments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<Batch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited: Option<Waited>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mode_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub asked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dispatched: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interjection: Option<Interjection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<Interjection>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub interjection_counter: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provenance: Vec<Value>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Interjection {
    #[serde(default)]
    pub id: Option<String>,
    pub prompt: String,
    pub prior_status: String,
    pub prior_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amendment_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub progress_file: String,
    pub marker_file: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchEnd {
    Finished,
    Died,
}

/// What a goal waited on after it stopped waiting; survives crashes and resumes until the wish moves on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waited {
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<Batch>,
    /// `None` when the goal left waiting before the batch was seen to end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<BatchEnd>,
}

