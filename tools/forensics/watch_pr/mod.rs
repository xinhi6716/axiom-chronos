use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

mod cli;
mod github;
mod parse;
mod policy;
mod render;

pub use cli::{main_to, main_with, parse_args, run_cli};
pub use github::{
    discover_stack, order_stack, resolve_checks, resolve_context, resolve_review_threads,
    GhGitHubReader,
};
pub use parse::{
    build_review_threads, map_rollup_node, parse_fast_check, parse_pull_request,
    parse_review_thread_page,
};
pub use policy::{
    apply_queue_snapshot, assess_github_merge, classify_pr, create_queue_state, evaluate_queue,
    plan_queue, query_backoff_seconds, read_snapshot, run_queued, run_simple,
    select_tier_major_stack_decision,
};
pub use render::{render_json, render_pretty};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub owner: String,
    pub repo: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrContext {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestFacts {
    pub context: PrContext,
    pub mergeable: String,
    pub merge_state_status: String,
    pub review_decision: Option<String>,
    pub head_ref_oid: Option<String>,
    pub head_ref_name: String,
    pub base_ref_name: String,
    pub state: String,
    pub merged_at: Option<String>,
    pub is_draft: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenPullRequest {
    pub number: u64,
    pub is_cross_repository: bool,
    pub head_ref_name: String,
    pub base_ref_name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    pub author_login: Option<String>,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub created_at: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawReviewThread {
    pub id: String,
    pub first_comment: Option<ReviewComment>,
    pub resolved: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewThread {
    pub id: String,
    pub first_comment: Option<ReviewComment>,
    pub is_bugbot: bool,
    pub bugbot_review_passes: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewThreadPage {
    pub threads: Vec<RawReviewThread>,
    pub end_cursor: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub kind: String,
    pub name: String,
    pub reported_state: String,
    pub description: String,
    pub link: String,
    pub workflow: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksFastPath {
    Checks(Vec<Check>),
    Unusable { exit_code: i32, stderr: String },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRead {
    pub source: String,
    pub checks: Vec<Check>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollupPage {
    pub checks: Vec<Check>,
    pub end_cursor: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRollup {
    pub oid: String,
    pub state: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryFailure {
    pub kind: String,
    pub retryable: bool,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_value: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubMergeAssessment {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    pub merge_state_status: String,
    pub head_rollup_state: Option<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct PollingOptions {
    pub interval: f64,
    pub sweep_interval: f64,
    pub timeout: f64,
    pub max_query_errors: usize,
    pub allow_draft: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub struct CliOptions {
    pub owner: Option<String>,
    pub repo: Option<String>,
    pub pr: Option<u64>,
    pub mode: String,
    pub stack_prs: Vec<u64>,
    pub status_only: bool,
    pub pretty: bool,
    pub polling: PollingOptions,
}
pub trait GitHubReader {
    fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure>;
    fn current_pr(&mut self, pr: Option<u64>) -> Result<PrContext, QueryFailure>;
    fn pull_request(&mut self, context: &PrContext) -> Result<PullRequestFacts, QueryFailure>;
    fn open_pull_requests(
        &mut self,
        repo: &Repository,
    ) -> Result<Vec<OpenPullRequest>, QueryFailure>;
    fn checks_fast_path(&mut self, context: &PrContext) -> Result<ChecksFastPath, QueryFailure>;
    fn check_rollup_page(
        &mut self,
        context: &PrContext,
        after: Option<&str>,
    ) -> Result<RollupPage, QueryFailure>;
    fn review_thread_page(
        &mut self,
        context: &PrContext,
        after: Option<&str>,
    ) -> Result<ReviewThreadPage, QueryFailure>;
    fn commit_rollups(&mut self, context: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure>;
}
pub trait WatchClock {
    fn now(&self) -> f64;
    fn observed_at(&self) -> String;
    fn sleep(&mut self, seconds: f64) -> Result<(), String>;
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueWork {
    WholeStackSweep(Vec<PrContext>),
    FrontierPoll(PrContext),
}
#[derive(Debug, Clone)]
pub struct QueueState {
    pub queue: Vec<PrContext>,
    pub snapshots: BTreeMap<u64, Value>,
    pub work: Option<QueueWork>,
    pub next_sweep_at: f64,
    pub frontier: Option<PrContext>,
    pub last_wait_key: Option<String>,
    pub started_at: f64,
}
