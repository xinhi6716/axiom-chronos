use super::{parse::*, *};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub struct GhGitHubReader {
    pub gh_cmd: String,
}
impl GhGitHubReader {
    pub fn new(gh_cmd: impl Into<String>) -> Self {
        Self {
            gh_cmd: gh_cmd.into(),
        }
    }
}

const REVIEW_THREADS_QUERY: &str = "query ReviewThreads($owner:String!,$repo:String!,$pr:Int!,$after:String){repository(owner:$owner,name:$repo){pullRequest(number:$pr){reviewThreads(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{id isResolved comments(first:10){nodes{body createdAt path line author{login}}}}}}}}";
const PR_COMMIT_STATUS_QUERY: &str = "query PrCommitStatuses($owner:String!,$repo:String!,$pr:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$pr){commits(last:50){nodes{commit{oid statusCheckRollup{state}}}}}}}";
const PR_CHECK_ROLLUP_QUERY: &str = "query PrCheckRollup($owner:String!,$repo:String!,$pr:Int!,$after:String){repository(owner:$owner,name:$repo){pullRequest(number:$pr){commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{__typename ... on CheckRun{name status conclusion detailsUrl} ... on StatusContext{context state targetUrl}}}}}}}}}}";

fn parse_remote(raw: &str) -> Option<Repository> {
    let s = raw.trim();
    let rest = s
        .strip_prefix("git@github.com:")
        .or_else(|| s.strip_prefix("ssh://git@github.com/"))
        .or_else(|| s.strip_prefix("https://github.com/"))?;
    if rest.contains(['?', '#', '@']) {
        return None;
    }
    let parts: Vec<_> = rest
        .trim_end_matches(".git")
        .split('/')
        .filter(|p| !p.is_empty())
        .collect();
    (parts.len() == 2).then(|| Repository {
        owner: parts[0].into(),
        repo: parts[1].into(),
    })
}
fn parse_pr_url(raw: &str) -> Result<PrContext, QueryFailure> {
    let fail = || QueryFailure {
        kind: "invalid-context-url".into(),
        retryable: false,
        raw_value: Some(raw.into()),
        detail: format!("could not infer owner/repo from PR URL: {raw}"),
        code: None,
    };
    let rest = raw.strip_prefix("https://github.com/").ok_or_else(fail)?;
    if rest.contains(['?', '#', '@']) {
        return Err(fail());
    }
    let parts: Vec<_> = rest.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() != 4 || parts[2] != "pull" {
        return Err(fail());
    }
    let number = parts[3]
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(fail)?;
    Ok(PrContext {
        owner: parts[0].into(),
        repo: parts[1].into(),
        number,
    })
}
fn run_cmd(program: &str, args: &[&str]) -> Result<(i32, String, String), QueryFailure> {
    let (code, stdout, stderr) =
        crate::orch::forensics::forge_command::output(program, args, Duration::from_secs(15))
            .map_err(|err| QueryFailure {
                kind: "command-exit".into(),
                retryable: true,
                detail: err.message,
                code: Some(-1),
                raw_value: None,
            })?;
    if code != 0 {
        let message = stderr.to_ascii_lowercase();
        let forbidden = message.contains("http 403");
        if forbidden || message.contains("http 429") {
            let retry_after = stderr
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("retry-after"))
                .map(|(_, v)| v.trim().to_owned());
            return Err(QueryFailure {
                kind: if forbidden {
                    "security-403"
                } else {
                    "rate-limited"
                }
                .into(),
                retryable: !forbidden,
                code: Some(if forbidden { 403 } else { 429 }),
                detail: first_line(&stderr),
                raw_value: retry_after,
            });
        }
    }
    Ok((code, stdout, stderr))
}
fn run_text(program: &str, args: &[&str]) -> Result<String, QueryFailure> {
    let (code, stdout, stderr) = run_cmd(program, args)?;
    if code != 0 {
        let line = first_line(&stderr);
        let detail = if line.is_empty() {
            format!("{program} {} exited {code}", args.join(" "))
        } else {
            line
        };
        return Err(QueryFailure {
            kind: "command-exit".into(),
            retryable: true,
            detail,
            code: Some(code),
            raw_value: None,
        });
    }
    Ok(stdout)
}
fn parse_error(error: serde_json::Error) -> QueryFailure {
    QueryFailure {
        kind: "json-parse".into(),
        retryable: true,
        detail: error.to_string(),
        code: None,
        raw_value: None,
    }
}
fn run_json(program: &str, args: &[&str]) -> Result<Value, QueryFailure> {
    serde_json::from_str(&run_text(program, args)?).map_err(parse_error)
}

impl GitHubReader for GhGitHubReader {
    fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> {
        let (code, out, _) = run_cmd("git", &["remote", "get-url", "origin"])?;
        Ok((code == 0).then(|| parse_remote(&out)).flatten())
    }
    fn current_pr(&mut self, pr: Option<u64>) -> Result<PrContext, QueryFailure> {
        let mut args = vec!["pr".to_owned(), "view".to_owned()];
        if let Some(n) = pr {
            args.push(n.to_string());
        }
        args.extend(["--json".into(), "number,url".into()]);
        let refs: Vec<_> = args.iter().map(String::as_str).collect();
        let v = run_json(&self.gh_cmd, &refs)?;
        let m = obj(&v, "current PR")?;
        let parsed = parse_pr_url(&req_str(
            m.get("url")
                .ok_or_else(|| missing("current PR.url", None))?,
            "current PR.url",
        )?)?;
        let num = pr
            .or_else(|| m.get("number").and_then(Value::as_u64).filter(|n| *n > 0))
            .ok_or_else(|| missing("current PR.number", m.get("number")))?;
        Ok(PrContext {
            number: num,
            ..parsed
        })
    }
    fn pull_request(&mut self, c: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
        let (num, repo) = (c.number.to_string(), format!("{}/{}", c.owner, c.repo));
        let v = run_json(&self.gh_cmd, &["pr", "view", &num, "--repo", &repo, "--json", "mergeable,mergeStateStatus,reviewDecision,headRefOid,headRefName,baseRefName,state,mergedAt,isDraft"])?;
        parse_pull_request(&v, c)
    }
    fn open_pull_requests(
        &mut self,
        repo: &Repository,
    ) -> Result<Vec<OpenPullRequest>, QueryFailure> {
        const QUERY: &str = "query($owner:String!,$repo:String!,$endCursor:String){repository(owner:$owner,name:$repo){pullRequests(states:OPEN,first:100,after:$endCursor){nodes{number,headRefName,baseRefName,isCrossRepository} pageInfo{hasNextPage endCursor}}}}";
        let raw = run_text(
            &self.gh_cmd,
            &[
                "api",
                "graphql",
                "--paginate",
                "-f",
                &format!("query={QUERY}"),
                "-f",
                &format!("owner={}", repo.owner),
                "-f",
                &format!("repo={}", repo.repo),
                "--jq",
                ".data.repository.pullRequests.nodes",
            ],
        )?;
        let mut rows = Vec::new();
        let mut pages = serde_json::Deserializer::from_str(&raw)
            .into_iter::<Value>()
            .peekable();
        if pages.peek().is_none() {
            return Err(missing("open PR page", None));
        }
        for page in pages {
            let page = page.map_err(parse_error)?;
            if let Value::Array(mut batch) = page {
                rows.append(&mut batch);
            } else {
                return Err(missing("open PR page", Some(&page)));
            }
        }
        rows.iter()
            .enumerate()
            .map(|(i, item)| {
                let m = obj(item, &format!("open PRs[{i}]"))?;
                let get = |k: &str| {
                    m.get(k)
                        .ok_or_else(|| missing(&format!("open PRs[{i}].{k}"), None))
                };
                let is_cross_repository = get("isCrossRepository")?.as_bool().ok_or_else(|| {
                    missing(
                        &format!("open PRs[{i}].isCrossRepository"),
                        m.get("isCrossRepository"),
                    )
                })?;
                let number = get("number")?
                    .as_u64()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| missing(&format!("open PRs[{i}].number"), m.get("number")))?;
                Ok(OpenPullRequest {
                    number,
                    is_cross_repository,
                    head_ref_name: req_str(
                        get("headRefName")?,
                        &format!("open PRs[{i}].headRefName"),
                    )?,
                    base_ref_name: req_str(
                        get("baseRefName")?,
                        &format!("open PRs[{i}].baseRefName"),
                    )?,
                })
            })
            .collect()
    }
    fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> {
        let (num, repo) = (c.number.to_string(), format!("{}/{}", c.owner, c.repo));
        let (code, stdout, stderr) = run_cmd(
            &self.gh_cmd,
            &[
                "pr",
                "checks",
                &num,
                "--repo",
                &repo,
                "--json",
                "name,state,description,link,workflow,bucket",
            ],
        )?;
        if matches!(code, 0 | 1 | 8) && !stdout.trim().is_empty() {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&stdout) {
                if let Ok(checks) = items
                    .iter()
                    .map(parse_fast_check)
                    .collect::<Result<Vec<_>, _>>()
                {
                    return Ok(ChecksFastPath::Checks(checks));
                }
            }
        }
        Ok(ChecksFastPath::Unusable {
            exit_code: code,
            stderr,
        })
    }
    fn check_rollup_page(
        &mut self,
        c: &PrContext,
        after: Option<&str>,
    ) -> Result<RollupPage, QueryFailure> {
        let (q, o, r, p) = (
            format!("query={PR_CHECK_ROLLUP_QUERY}"),
            format!("owner={}", c.owner),
            format!("repo={}", c.repo),
            format!("pr={}", c.number),
        );
        let mut args = vec!["api", "graphql", "-f", &q, "-f", &o, "-f", &r, "-F", &p];
        let extra = after.map(|a| format!("after={a}"));
        if let Some(e) = &extra {
            args.extend(["-f", e]);
        }
        let v = run_json(&self.gh_cmd, &args)?;
        let commits = arr(
            at(
                &v,
                &["data", "repository", "pullRequest", "commits", "nodes"],
            )?,
            "commits.nodes",
        )?;
        let Some(last) = commits.last() else {
            return Ok(RollupPage {
                checks: vec![],
                end_cursor: None,
            });
        };
        let commit = at(last, &["commit"])?;
        if commit.get("statusCheckRollup").is_none_or(Value::is_null) {
            return Ok(RollupPage {
                checks: vec![],
                end_cursor: None,
            });
        }
        let ctxs = obj(at(commit, &["statusCheckRollup", "contexts"])?, "contexts")?;
        let mut checks = Vec::new();
        for n in arr(
            ctxs.get("nodes")
                .ok_or_else(|| missing("contexts.nodes", None))?,
            "contexts.nodes",
        )? {
            if let Some(ch) = map_rollup_node(n)? {
                checks.push(ch);
            }
        }
        let page = obj(
            ctxs.get("pageInfo")
                .ok_or_else(|| missing("contexts.pageInfo", None))?,
            "contexts.pageInfo",
        )?;
        Ok(RollupPage {
            checks,
            end_cursor: end_cursor(page)?,
        })
    }
    fn review_thread_page(
        &mut self,
        c: &PrContext,
        after: Option<&str>,
    ) -> Result<ReviewThreadPage, QueryFailure> {
        let (q, o, r, p) = (
            format!("query={REVIEW_THREADS_QUERY}"),
            format!("owner={}", c.owner),
            format!("repo={}", c.repo),
            format!("pr={}", c.number),
        );
        let mut args = vec!["api", "graphql", "-f", &q, "-f", &o, "-f", &r, "-F", &p];
        let extra = after.map(|a| format!("after={a}"));
        if let Some(e) = &extra {
            args.extend(["-f", e]);
        }
        parse_review_thread_page(&run_json(&self.gh_cmd, &args)?)
    }
    fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> {
        let (q, o, r, p) = (
            format!("query={PR_COMMIT_STATUS_QUERY}"),
            format!("owner={}", c.owner),
            format!("repo={}", c.repo),
            format!("pr={}", c.number),
        );
        let v = run_json(
            &self.gh_cmd,
            &["api", "graphql", "-f", &q, "-f", &o, "-f", &r, "-F", &p],
        )?;
        arr(
            at(
                &v,
                &["data", "repository", "pullRequest", "commits", "nodes"],
            )?,
            "commits.nodes",
        )?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let cm = obj(at(item, &["commit"])?, &format!("commits[{i}].commit"))?;
            let oid = req_str(
                cm.get("oid")
                    .ok_or_else(|| missing(&format!("commits[{i}].oid"), None))?,
                &format!("commits[{i}].oid"),
            )?;
            let rollup = cm
                .get("statusCheckRollup")
                .ok_or_else(|| missing(&format!("commits[{i}].statusCheckRollup"), None))?;
            let state = if rollup.is_null() {
                None
            } else {
                opt_enum(
                    at(rollup, &["state"])?,
                    ROLLUP_STATES,
                    &format!("commits[{i}].statusCheckRollup.state"),
                )?
            };
            Ok(CommitRollup { oid, state })
        })
        .collect()
    }
}
pub fn resolve_checks(
    reader: &mut dyn GitHubReader,
    c: &PrContext,
) -> Result<CheckRead, QueryFailure> {
    let fast = reader.checks_fast_path(c)?;
    if let ChecksFastPath::Checks(checks) = &fast {
        if !checks.is_empty() {
            return Ok(CheckRead {
                source: "gh-pr-checks".into(),
                checks: checks.clone(),
            });
        }
    }
    let (mut checks, mut after) = (Vec::new(), None::<String>);
    let mut seen = BTreeSet::new();
    loop {
        let page = reader.check_rollup_page(c, after.as_deref())?;
        checks.extend(page.checks);
        after = page.end_cursor;
        if after.as_ref().is_some_and(|c| !seen.insert(c.clone())) {
            return Err(missing("repeated checks cursor", None));
        }
        if after.is_none() {
            break;
        }
    }
    if !checks.is_empty() {
        return Ok(CheckRead {
            source: "graphql-rollup".into(),
            checks,
        });
    }
    let suffix = match fast {
        ChecksFastPath::Unusable { exit_code, stderr } => {
            let line = first_line(&stderr);
            if line.is_empty() {
                format!("fast path exit={exit_code}; GraphQL rollup was empty")
            } else {
                format!("fast path exit={exit_code}; GraphQL rollup was empty; {line}")
            }
        }
        ChecksFastPath::Checks(_) => "fast path and GraphQL rollup were empty".into(),
    };
    Err(QueryFailure {
        kind: "checks-unavailable".into(),
        retryable: true,
        detail: format!("could not read PR checks: {suffix}"),
        code: None,
        raw_value: None,
    })
}
pub fn resolve_review_threads(
    reader: &mut dyn GitHubReader,
    c: &PrContext,
) -> Result<Vec<ReviewThread>, QueryFailure> {
    let (mut all, mut after) = (Vec::new(), None::<String>);
    let mut seen = BTreeSet::new();
    loop {
        let page = reader.review_thread_page(c, after.as_deref())?;
        all.extend(page.threads);
        after = page.end_cursor;
        if after.as_ref().is_some_and(|c| !seen.insert(c.clone())) {
            return Err(missing("repeated review cursor", None));
        }
        if after.is_none() {
            break;
        }
    }
    Ok(build_review_threads(&all))
}
pub fn resolve_context(
    reader: &mut dyn GitHubReader,
    owner: Option<&str>,
    repo: Option<&str>,
    pr: Option<u64>,
) -> Result<PrContext, QueryFailure> {
    if let (Some(o), Some(r), Some(n)) = (owner, repo, pr) {
        return Ok(PrContext {
            owner: o.into(),
            repo: r.into(),
            number: n,
        });
    }
    if let Some(n) = pr {
        if let Some(origin) = reader.origin_repo()? {
            return Ok(PrContext {
                owner: owner.unwrap_or(&origin.owner).into(),
                repo: repo.unwrap_or(&origin.repo).into(),
                number: n,
            });
        }
    }
    let inf = reader.current_pr(pr)?;
    Ok(PrContext {
        owner: owner.unwrap_or(&inf.owner).into(),
        repo: repo.unwrap_or(&inf.repo).into(),
        number: pr.unwrap_or(inf.number),
    })
}
pub fn order_stack(context: &PrContext, open: &[OpenPullRequest]) -> Vec<PrContext> {
    let by_num: BTreeMap<u64, &OpenPullRequest> = open.iter().map(|p| (p.number, p)).collect();
    let by_head: BTreeMap<&str, &OpenPullRequest> = open
        .iter()
        .filter(|p| !p.is_cross_repository)
        .map(|p| (p.head_ref_name.as_str(), p))
        .collect();
    let mut children: BTreeMap<&str, Vec<&OpenPullRequest>> = BTreeMap::new();
    for p in open {
        children
            .entry(p.base_ref_name.as_str())
            .or_default()
            .push(p);
    }
    for v in children.values_mut() {
        v.sort_by_key(|p| p.number);
    }
    let Some(&start) = by_num.get(&context.number) else {
        return vec![context.clone()];
    };
    let (mut down, mut seen, mut cur) = (Vec::new(), BTreeSet::from([start.number]), start);
    while let Some(&parent) = by_head.get(cur.base_ref_name.as_str()) {
        if !seen.insert(parent.number) {
            break;
        }
        down.push(parent);
        cur = parent;
    }
    let mut up = Vec::new();
    let mut pending = vec![start];
    while let Some(next) = pending.pop() {
        if next.number != start.number {
            if !seen.insert(next.number) {
                continue;
            }
            up.push(next);
        }
        if !next.is_cross_repository {
            if let Some(list) = children.get(next.head_ref_name.as_str()) {
                pending.extend(
                    list.iter()
                        .rev()
                        .copied()
                        .filter(|p| !seen.contains(&p.number)),
                );
            }
        }
    }
    down.reverse();
    down.into_iter()
        .chain(std::iter::once(start))
        .chain(up)
        .map(|p| PrContext {
            number: p.number,
            ..context.clone()
        })
        .collect()
}
pub fn discover_stack(
    reader: &mut dyn GitHubReader,
    context: &PrContext,
) -> Result<Vec<PrContext>, QueryFailure> {
    Ok(order_stack(
        context,
        &reader.open_pull_requests(&Repository {
            owner: context.owner.clone(),
            repo: context.repo.clone(),
        })?,
    ))
}
