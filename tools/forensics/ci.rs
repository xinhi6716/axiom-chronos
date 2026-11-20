use super::{event_time, io_error, text, try_lock, FALLBACK_MS, MINUTE, SECOND};
use crate::{
    base::{
        self,
        events::{self, Event},
        Failure, Res,
    },
    orch::forensics::{append, ci_class, json_lines},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

#[doc(hidden)]
pub fn poll_ci_with(store: &Path, now: u64, mut gh: impl FnMut(&[&str]) -> Res<String>) -> Res<()> {
    let events = events::read_events(store, 0)?;
    let Some(armed) = armed_ci(&events, now) else {
        return Ok(());
    };
    let (Some(repo), Some(pr), Some(tree)) = (
        text(&armed.data, "repo"),
        armed.data["pr"].as_u64(),
        text(&armed.data, "tree"),
    ) else {
        return Err(ci_error("watch requires repo, PR and head SHA"));
    };
    let (owner, project) = repo
        .split_once('/')
        .ok_or_else(|| ci_error("expected owner/repository"))?;
    if [owner, project].iter().any(|part| {
        part.is_empty()
            || part.starts_with(['.', '-'])
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    }) || pr == 0
        || pr > i32::MAX as u64
        || tree.len() != 40
        || !tree.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(ci_error("invalid CI watch coordinates"));
    }
    let _lock = try_lock(store, "ci-watch.lock", "ci_busy")?;
    let journal = store.join("ci-watch.jsonl");
    let history = json_lines(&journal)?;
    let key = json!([repo.to_ascii_lowercase(), pr, tree.to_ascii_lowercase()]);
    if let Some(denied) = history
        .iter()
        .rev()
        .find(|r| r["key"][0] == key[0] && r["status"] == "security_403")
    {
        if denied["source_seq"] != armed.seq {
            append(
                &journal,
                &json!({"key":key,"source_seq":armed.seq,"at_ms":now,"status":"security_403","terminal":true}),
            )?;
        }
        return Ok(());
    }
    if let Some(last) = history
        .iter()
        .rev()
        .find(|r| r["key"] == key && r["source_seq"] == armed.seq)
    {
        if last["terminal"] == true || last["next_ms"].as_u64().is_some_and(|at| at > now) {
            return Ok(());
        }
    }
    let (status, terminal, delay) = if now.saturating_sub(event_time(armed)) >= 60 * MINUTE {
        ("deadline_elapsed".to_owned(), true, 0)
    } else {
        match query_pr(&mut gh, owner, project, pr, tree).and_then(|status| {
            if !matches!(status, "merged" | "closed" | "head_changed") {
                observe_runs(
                    store,
                    &mut gh,
                    repo,
                    tree,
                    armed.data["allow_retrigger"] == true,
                )?;
            }
            Ok(status)
        }) {
            Ok(status) => (
                status.to_owned(),
                matches!(status, "ready" | "merged" | "closed" | "head_changed"),
                FALLBACK_MS,
            ),
            Err(e) if e.kind == "security_403" => (e.kind, true, 0),
            Err(e) if e.kind == "rate_limited_429" => (
                e.kind,
                false,
                e.message.parse().unwrap_or(MINUTE).max(SECOND),
            ),
            Err(_) => ("status_unavailable".into(), false, MINUTE),
        }
    };
    append(
        &journal,
        &json!({"key":key,"source_seq":armed.seq,"at_ms":now,"next_ms":now.saturating_add(delay),"status":status,"terminal":terminal}),
    )
}

pub(super) fn armed_ci(events: &[Event], now: u64) -> Option<&Event> {
    events
        .iter()
        .rev()
        .find(|e| {
            matches!(e.kind.as_str(), "ci_watch_started" | "ci_watch_stopped")
                && event_time(e) <= now
        })
        .filter(|e| e.kind == "ci_watch_started")
}

fn ci_error(message: impl Into<String>) -> Failure {
    Failure::new("ci_watch", message)
}

pub(super) fn github(argv: &[&str], deadline: std::time::Instant) -> Res<String> {
    use std::process::Stdio;
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return Err(ci_error("GitHub query deadline elapsed"));
    }
    let mut cmd = base::proc::cmd("gh");
    cmd.args(argv)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_HOST", "github.com")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let result = base::proc::capture(
        base::proc::spawn_group(&mut cmd).map_err(io_error)?,
        remaining,
    )?;
    if result.exit_code == 0 && !result.holders_ended {
        return String::from_utf8(result.stdout).map_err(|e| ci_error(e.to_string()));
    }
    let stderr = String::from_utf8_lossy(&result.stderr);
    if stderr.contains("HTTP 403") {
        return Err(Failure::new("security_403", "GitHub refused access"));
    }
    if stderr.contains("HTTP 429") {
        let ms = stderr
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
            .unwrap_or(60)
            .saturating_mul(SECOND);
        return Err(Failure::new("rate_limited_429", ms.to_string()));
    }
    Err(ci_error("gh command failed or exceeded deadline"))
}

fn query_pr(
    gh: &mut impl FnMut(&[&str]) -> Res<String>,
    owner: &str,
    project: &str,
    pr: u64,
    tree: &str,
) -> Res<&'static str> {
    const QUERY: &str = "query($owner:String!,$repo:String!,$pr:Int!,$cursor:String){repository(owner:$owner,name:$repo){pullRequest(number:$pr){headRefOid state isDraft mergeable mergeStateStatus reviewDecision commits(last:1){nodes{commit{oid statusCheckRollup{state}}}} reviewThreads(first:100,after:$cursor){nodes{isResolved} pageInfo{hasNextPage endCursor}}}}}";
    let (owner, repo, pr) = (
        format!("owner={owner}"),
        format!("repo={project}"),
        format!("pr={pr}"),
    );
    let query = format!("query={QUERY}");
    let mut cursor = None::<String>;
    let mut cursors = BTreeSet::new();
    loop {
        let mut args = vec![
            "api", "graphql", "-f", &query, "-F", &owner, "-F", &repo, "-F", &pr,
        ];
        let extra = cursor.as_ref().map(|s| format!("cursor={s}"));
        if let Some(extra) = &extra {
            args.extend(["-f", extra]);
        }
        let page: Value = serde_json::from_str(&gh(&args)?).map_err(|e| ci_error(e.to_string()))?;
        let p = &page["data"]["repository"]["pullRequest"];
        if page.get("errors").is_some() || p["headRefOid"].as_str().is_none() {
            return Err(ci_error("missing PR facts"));
        }
        if !text(p, "headRefOid").is_some_and(|head| head.eq_ignore_ascii_case(tree)) {
            return Ok("head_changed");
        }
        match p["state"].as_str() {
            Some("MERGED") => return Ok("merged"),
            Some("CLOSED") => return Ok("closed"),
            Some("OPEN") => (),
            _ => return Err(ci_error("unknown PR state")),
        }
        if p["mergeable"] == "CONFLICTING"
            || matches!(
                p["mergeStateStatus"].as_str(),
                Some("DIRTY" | "CONFLICTING")
            )
        {
            return Ok("merge_conflicts");
        }
        let threads = &p["reviewThreads"];
        let nodes = threads["nodes"]
            .as_array()
            .ok_or_else(|| ci_error("missing review threads"))?;
        if nodes.iter().any(|n| n["isResolved"] == false) {
            return Ok("review_threads");
        }
        if nodes.iter().any(|n| !n["isResolved"].is_boolean()) {
            return Err(ci_error("invalid review thread"));
        }
        if threads["pageInfo"]["hasNextPage"] == false {
            let commit = &p["commits"]["nodes"][0]["commit"];
            if !text(commit, "oid").is_some_and(|oid| oid.eq_ignore_ascii_case(tree)) {
                return Ok("checks_unavailable");
            }
            return Ok(match commit["statusCheckRollup"]["state"].as_str() {
                Some("FAILURE" | "ERROR") => "failing_checks",
                Some("PENDING" | "EXPECTED") => "pending_checks",
                Some("SUCCESS")
                    if p["isDraft"] == true || p["reviewDecision"] == "CHANGES_REQUESTED" =>
                {
                    "merge_gate"
                }
                Some("SUCCESS")
                    if p["mergeStateStatus"] == "CLEAN"
                        && p["isDraft"] == false
                        && p["mergeable"] == "MERGEABLE"
                        && (p["reviewDecision"].is_null() || p["reviewDecision"] == "APPROVED") =>
                {
                    "ready"
                }
                Some("SUCCESS") => "merge_gate",
                _ => "checks_unavailable",
            });
        }
        cursor = text(&threads["pageInfo"], "endCursor")
            .filter(|c| threads["pageInfo"]["hasNextPage"] == true && cursors.insert(c.to_string()))
            .map(str::to_owned);
        if cursor.is_none() {
            return Err(ci_error("invalid review-thread pagination"));
        }
    }
}

fn observe_runs(
    store: &Path,
    gh: &mut impl FnMut(&[&str]) -> Res<String>,
    repo: &str,
    tree: &str,
    allow: bool,
) -> Res<()> {
    let path = store.join("ci-evidence.jsonl");
    let mut records = json_lines(&path)?;
    let endpoint = format!("repos/{repo}/actions/runs?head_sha={tree}&per_page=100");
    let mut runs = Vec::new();
    let mut seen = BTreeSet::new();
    for page in 1_u64.. {
        let url = format!("{endpoint}&page={page}");
        let data: Value =
            serde_json::from_str(&gh(&["api", &url])?).map_err(|e| ci_error(e.to_string()))?;
        let batch = data["workflow_runs"]
            .as_array()
            .ok_or_else(|| ci_error("missing workflow runs"))?;
        let before = runs.len();
        for row in batch {
            let id = row["id"]
                .as_u64()
                .ok_or_else(|| ci_error("missing workflow run id"))?;
            if seen.insert(id) {
                runs.push(row.clone());
            }
        }
        if data["total_count"]
            .as_u64()
            .is_some_and(|n| n == runs.len() as u64)
        {
            break;
        }
        if batch.len() < 100 {
            if data["total_count"]
                .as_u64()
                .is_some_and(|n| n > runs.len() as u64)
            {
                return Err(ci_error("workflow run listing incomplete"));
            }
            break;
        }
        if before == runs.len() {
            return Err(ci_error("repeated workflow run page"));
        }
    }
    for run in runs
        .iter()
        .filter(|r| r["head_sha"] == tree && r["status"] == "completed")
    {
        let (Some(id), Some(attempt), Some(conclusion)) = (
            run["id"].as_u64(),
            run["run_attempt"].as_u64(),
            text(run, "conclusion"),
        ) else {
            continue;
        };
        if id == 0
            || attempt == 0
            || records
                .iter()
                .any(|r| same_repo(r, repo) && r["run_id"] == id && r["run_attempt"] == attempt)
        {
            continue;
        }
        let class = ci_class(conclusion);
        let retry = allow
            && class == "infrastructure"
            && attempt == 1
            && !records
                .iter()
                .any(|r| same_repo(r, repo) && r["tree"] == tree && r["retrigger"] == true);
        let run_id = id.to_string();
        let log = if class == "passed" {
            None
        } else {
            Some(gh(&[
                "run",
                "view",
                &run_id,
                "--repo",
                repo,
                "--attempt",
                &attempt.to_string(),
                "--log-failed",
            ])?)
        };
        let row = json!({"repo":repo,"run_id":id,"tree":tree,"run_attempt":attempt,"conclusion":conclusion,"job_log":log,"command":"fulltest --external","provenance":"ci","class":class,"retrigger":retry});
        append(&path, &row)?;
        records.push(row);
        if retry {
            gh(&["run", "rerun", &run_id, "--repo", repo])?;
        }
    }
    Ok(())
}

fn same_repo(row: &Value, repo: &str) -> bool {
    text(row, "repo").is_some_and(|old| old.eq_ignore_ascii_case(repo))
}
