use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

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

