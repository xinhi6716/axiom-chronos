use super::*;
use std::collections::BTreeSet;

const MERGE_STATES: &[&str] = &[
    "BEHIND",
    "BLOCKED",
    "CLEAN",
    "CONFLICTING",
    "DIRTY",
    "DRAFT",
    "HAS_HOOKS",
    "UNKNOWN",
    "UNSTABLE",
];
pub(super) const ROLLUP_STATES: &[&str] = &["ERROR", "EXPECTED", "FAILURE", "PENDING", "SUCCESS"];
const REVIEW_DECISIONS: &[&str] = &["APPROVED", "CHANGES_REQUESTED", "REVIEW_REQUIRED"];
pub(super) fn missing(path: &str, val: Option<&Value>) -> QueryFailure {
    let raw_value = val.map(|v| serde_json::to_string(v).unwrap_or_default());
    let detail = match &raw_value {
        Some(r) => format!("invalid {path}: {r}"),
        None => format!("missing {path}"),
    };
    QueryFailure {
        kind: "missing-key".into(),
        retryable: true,
        detail,
        code: None,
        raw_value,
    }
}
pub(super) fn first_line(s: &str) -> String {
    s.trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(240)
        .collect()
}
pub(super) fn obj<'a>(
    v: &'a Value,
    path: &str,
) -> Result<&'a serde_json::Map<String, Value>, QueryFailure> {
    v.as_object().ok_or_else(|| missing(path, Some(v)))
}
pub(super) fn arr<'a>(v: &'a Value, path: &str) -> Result<&'a Vec<Value>, QueryFailure> {
    v.as_array().ok_or_else(|| missing(path, Some(v)))
}
pub(super) fn at<'a>(mut v: &'a Value, keys: &[&str]) -> Result<&'a Value, QueryFailure> {
    let joined = keys.join(".");
    for k in keys {
        let m = obj(v, &joined)?;
        v = m.get(*k).ok_or_else(|| missing(&joined, None))?;
    }
    Ok(v)
}
pub(super) fn req_str(v: &Value, path: &str) -> Result<String, QueryFailure> {
    v.as_str()
        .map(str::to_owned)
        .ok_or_else(|| missing(path, Some(v)))
}
pub(super) fn opt_str(v: &Value, path: &str) -> Result<Option<String>, QueryFailure> {
    if v.is_null() {
        Ok(None)
    } else {
        req_str(v, path).map(Some)
    }
}
fn req_enum(v: &Value, allowed: &[&str], path: &str) -> Result<String, QueryFailure> {
    match v.as_str() {
        Some(s) if allowed.contains(&s) => Ok(s.to_owned()),
        _ => Err(missing(path, Some(v))),
    }
}
pub(super) fn opt_enum(
    v: &Value,
    allowed: &[&str],
    path: &str,
) -> Result<Option<String>, QueryFailure> {
    if v.is_null() {
        Ok(None)
    } else {
        req_enum(v, allowed, path).map(Some)
    }
}
fn gate_or(
    kind: &str,
    name: String,
    reported_state: String,
    description: String,
    link: String,
    workflow: String,
) -> Check {
    let kind = if name == "Code Review Gate" {
        "code-review-gate"
    } else {
        kind
    };
    Check {
        kind: kind.into(),
        name,
        reported_state,
        description,
        link,
        workflow,
    }
}
pub fn parse_fast_check(value: &Value) -> Result<Check, QueryFailure> {
    let m = obj(value, "check")?;
    let name = req_str(m.get("name").ok_or_else(|| missing("name", None))?, "name")?;
    let state = req_str(
        m.get("state").ok_or_else(|| missing("check.state", None))?,
        "check.state",
    )?
    .to_ascii_uppercase();
    let bucket = req_str(
        m.get("bucket")
            .ok_or_else(|| missing("check.bucket", None))?,
        "check.bucket",
    )?;
    let desc = m
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let link = m
        .get("link")
        .and_then(Value::as_str)
        .or_else(|| m.get("detailsUrl").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();
    let wf = m
        .get("workflow")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if state == "ACTION_REQUIRED" {
        return Ok(gate_or("failed", name, state, desc, link, wf));
    }
    if bucket == "fail" || matches!(state.as_str(), "FAILURE" | "ERROR") {
        return Ok(Check {
            kind: "failed".into(),
            name,
            reported_state: state,
            description: desc,
            link,
            workflow: wf,
        });
    }
    if bucket == "pending" {
        return Ok(gate_or("pending", name, state, desc, link, wf));
    }
    let kind = match bucket.as_str() {
        "pass" => "passed",
        "skipping" => "skipped",
        _ => "failed",
    };
    Ok(Check {
        kind: kind.into(),
        name,
        reported_state: state,
        description: desc,
        link,
        workflow: wf,
    })
}
pub fn map_rollup_node(value: &Value) -> Result<Option<Check>, QueryFailure> {
    let m = obj(value, "rollup node")?;
    let tn = m.get("__typename").and_then(Value::as_str).unwrap_or("");
    if tn != "CheckRun" && tn != "StatusContext" {
        return Ok(None);
    }
    let name_key = if tn == "CheckRun" { "name" } else { "context" };
    let name = req_str(
        m.get(name_key).ok_or_else(|| missing(name_key, None))?,
        name_key,
    )?;
    let desc = m
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let link = m
        .get("targetUrl")
        .and_then(Value::as_str)
        .or_else(|| m.get("link").and_then(Value::as_str))
        .or_else(|| m.get("detailsUrl").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();
    let wf = m
        .get("workflow")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if tn == "CheckRun" {
        let status = m
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let conc = m
            .get("conclusion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        if status != "COMPLETED" {
            return Ok(Some(gate_or(
                "pending",
                name,
                "PENDING".into(),
                desc,
                link,
                wf,
            )));
        }
        return Ok(Some(match conc.as_str() {
            "SUCCESS" => Check {
                kind: "passed".into(),
                name,
                reported_state: "SUCCESS".into(),
                description: desc,
                link,
                workflow: wf,
            },
            "NEUTRAL" | "SKIPPED" => Check {
                kind: "skipped".into(),
                name,
                reported_state: conc,
                description: desc,
                link,
                workflow: wf,
            },
            "ACTION_REQUIRED" => gate_or("failed", name, conc, desc, link, wf),
            _ => Check {
                kind: "failed".into(),
                name,
                reported_state: "FAILURE".into(),
                description: desc,
                link,
                workflow: wf,
            },
        }));
    }
    let state = m
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    if matches!(state.as_str(), "PENDING" | "EXPECTED") {
        return Ok(Some(gate_or(
            "pending",
            name,
            "PENDING".into(),
            desc,
            link,
            wf,
        )));
    }
    let (kind, rep) = if state == "SUCCESS" {
        ("passed", state)
    } else {
        (
            "failed",
            if state.is_empty() {
                "FAILURE".into()
            } else {
                state
            },
        )
    };
    Ok(Some(Check {
        kind: kind.into(),
        name,
        reported_state: rep,
        description: desc,
        link,
        workflow: wf,
    }))
}
pub fn parse_pull_request(
    value: &Value,
    context: &PrContext,
) -> Result<PullRequestFacts, QueryFailure> {
    let m = obj(value, "pull request")?;
    let get = |k: &str| {
        m.get(k)
            .ok_or_else(|| missing(&format!("pull request.{k}"), None))
    };
    let is_draft = get("isDraft")?
        .as_bool()
        .ok_or_else(|| missing("pull request.isDraft", m.get("isDraft")))?;
    let rd = get("reviewDecision")?;
    let review_decision = if rd.is_null() || rd.as_str() == Some("") {
        None
    } else {
        Some(req_enum(
            rd,
            REVIEW_DECISIONS,
            "pull request.reviewDecision",
        )?)
    };
    Ok(PullRequestFacts {
        context: context.clone(),
        mergeable: req_enum(
            get("mergeable")?,
            &["MERGEABLE", "CONFLICTING", "UNKNOWN"],
            "pull request.mergeable",
        )?,
        merge_state_status: req_enum(
            get("mergeStateStatus")?,
            MERGE_STATES,
            "pull request.mergeStateStatus",
        )?,
        review_decision,
        head_ref_oid: opt_str(get("headRefOid")?, "pull request.headRefOid")?,
        head_ref_name: req_str(get("headRefName")?, "pull request.headRefName")?,
        base_ref_name: req_str(get("baseRefName")?, "pull request.baseRefName")?,
        state: req_enum(
            get("state")?,
            &["OPEN", "CLOSED", "MERGED"],
            "pull request.state",
        )?,
        merged_at: opt_str(get("mergedAt")?, "pull request.mergedAt")?,
        is_draft,
    })
}
fn parse_comment(v: &Value) -> Result<ReviewComment, QueryFailure> {
    let m = obj(v, "review comment")?;
    let get = |k: &str| {
        m.get(k)
            .ok_or_else(|| missing(&format!("review comment.{k}"), None))
    };
    let author = get("author")?;
    let author_login = if author.is_null() {
        None
    } else {
        let am = obj(author, "review comment.author")?;
        opt_str(
            am.get("login")
                .ok_or_else(|| missing("review comment.author.login", None))?,
            "review comment.author.login",
        )?
    };
    let line_v = get("line")?;
    let line = if line_v.is_null() {
        None
    } else {
        Some(
            line_v
                .as_i64()
                .ok_or_else(|| missing("review comment.line", Some(line_v)))?,
        )
    };
    Ok(ReviewComment {
        author_login,
        body: req_str(get("body")?, "review comment.body")?,
        path: opt_str(get("path")?, "review comment.path")?,
        line,
        created_at: req_str(get("createdAt")?, "review comment.createdAt")?,
    })
}
fn is_bugbot(c: Option<&ReviewComment>) -> bool {
    let Some(c) = c else {
        return false;
    };
    let author = c.author_login.as_deref().unwrap_or("").to_ascii_lowercase();
    let body = c.body.to_ascii_lowercase();
    author.contains("bugbot")
        || (author == "cursor"
            && [
                "bugbot",
                "cursor_automation_id",
                "agentic security review",
                "description start",
                "severity",
            ]
            .iter()
            .any(|t| body.contains(t)))
}
fn pass_key(c: Option<&ReviewComment>) -> Option<String> {
    let body = &c?.body;
    for marker in ["RUN_ID:", "CURSOR_AUTOMATION_ID:"] {
        if let Some(pos) = body.find(marker) {
            let tail = body[pos + marker.len()..].trim_start();
            let tok: String = tail
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || "_.:-".contains(*ch))
                .collect();
            if !tok.is_empty() {
                return Some(tok);
            }
        }
    }
    None
}
pub fn parse_review_thread_page(value: &Value) -> Result<ReviewThreadPage, QueryFailure> {
    let rt = obj(
        at(
            value,
            &["data", "repository", "pullRequest", "reviewThreads"],
        )?,
        "reviewThreads",
    )?;
    let nodes = arr(
        rt.get("nodes")
            .ok_or_else(|| missing("reviewThreads.nodes", None))?,
        "reviewThreads.nodes",
    )?;
    let mut threads = Vec::with_capacity(nodes.len());
    for node in nodes {
        let tm = obj(node, "review thread")?;
        let resolved = tm
            .get("isResolved")
            .and_then(Value::as_bool)
            .ok_or_else(|| missing("review thread.isResolved", tm.get("isResolved")))?;
        let id = req_str(
            tm.get("id")
                .ok_or_else(|| missing("review thread.id", None))?,
            "review thread.id",
        )?;
        let comments = arr(
            at(node, &["comments", "nodes"])?,
            "review thread.comments.nodes",
        )?;
        let first_comment = comments.first().map(parse_comment).transpose()?;
        threads.push(RawReviewThread {
            id,
            first_comment,
            resolved,
        });
    }
    let page = obj(
        rt.get("pageInfo")
            .ok_or_else(|| missing("reviewThreads.pageInfo", None))?,
        "reviewThreads.pageInfo",
    )?;
    Ok(ReviewThreadPage {
        threads,
        end_cursor: end_cursor(page)?,
    })
}

pub(super) fn end_cursor(
    page: &serde_json::Map<String, Value>,
) -> Result<Option<String>, QueryFailure> {
    match page.get("hasNextPage").and_then(Value::as_bool) {
        Some(false) => Ok(None),
        Some(true) => page
            .get("endCursor")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|cursor| Some(cursor.to_owned()))
            .ok_or_else(|| missing("pageInfo.endCursor", page.get("endCursor"))),
        None => Err(missing("pageInfo.hasNextPage", page.get("hasNextPage"))),
    }
}
pub fn build_review_threads(threads: &[RawReviewThread]) -> Vec<ReviewThread> {
    let (mut keys, mut keyless) = (BTreeSet::new(), false);
    for t in threads {
        if !is_bugbot(t.first_comment.as_ref()) {
            continue;
        }
        match pass_key(t.first_comment.as_ref()) {
            Some(k) => {
                keys.insert(k);
            }
            None => keyless = true,
        }
    }
    let passes = if !keys.is_empty() {
        keys.len()
    } else if keyless {
        1
    } else {
        0
    };
    threads
        .iter()
        .filter(|t| !t.resolved)
        .map(|t| ReviewThread {
            id: t.id.clone(),
            first_comment: t.first_comment.clone(),
            is_bugbot: is_bugbot(t.first_comment.as_ref()),
            bugbot_review_passes: passes,
        })
        .collect()
}
