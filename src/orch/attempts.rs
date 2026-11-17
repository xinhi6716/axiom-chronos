use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptOpen {
    pub unit: Option<String>,
    pub attempt_id: String,
    pub stage: String,
    pub role: String,
    pub model: String,
    pub effort: String,
    pub reason: String,
    pub claimed_ms: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptEnd {
    Completed,
    Failed,
    Timeout,
    Interrupted,
    Crashed,
}
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_cached: Option<u64>,
    pub input_uncached: Option<u64>,
    pub output: Option<u64>,
    pub usd: Option<f64>,
    pub price_version: Option<String>,
}
pub fn open(store: &Path, a: &AttemptOpen) -> Res<()> {
    let _ = (store, a);
    Ok(())
}
pub fn settle(store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
    let _ = (store, attempt, end, u);
    Ok(())
}
pub fn reconcile(store: &Path) -> Res<Vec<String>> {
    let _ = store;
    Ok(vec![])
}

pub fn record_experiment(
    store: &Path,
    attempt: &str,
    repo: &Path,
    evidence: &serde_json::Value,
) -> Res<()> {
    let _ = (store, attempt, repo, evidence);
    Err(Failure::new("not_implemented", "attempt experiment"))
}
