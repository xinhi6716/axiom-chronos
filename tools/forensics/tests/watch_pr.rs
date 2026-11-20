use super::*;
use axiom::orch::watch::pr::{
    self, Check, ChecksFastPath, CommitRollup, GhGitHubReader, GitHubReader, OpenPullRequest,
    PollingOptions, PrContext, PullRequestFacts, QueryFailure, RawReviewThread, Repository,
    ReviewComment, ReviewThreadPage, RollupPage, WatchClock,
};
use std::collections::BTreeMap;

fn ctx(number: u64) -> PrContext {
    PrContext {
        owner: "owner".into(),
        repo: "repo".into(),
        number,
    }
}

fn http_failure(code: u16) -> (tempfile::TempDir, GhGitHubReader) {
    let dir = tempfile::tempdir().unwrap();
    let gh = dir.path().join(if cfg!(windows) { "gh.cmd" } else { "gh" });
    let script = if cfg!(windows) {
        format!("@echo off\r\necho call>>\"%~dp0calls\"\r\necho HTTP {code} 1>&2\r\necho Retry-After: 123 1>&2\r\nexit /b 1\r\n")
    } else {
        format!("#!/bin/sh\necho call >> \"$(dirname \"$0\")/calls\"\necho 'HTTP {code}' >&2\necho 'Retry-After: 123' >&2\nexit 1\n")
    };
    fs::write(&gh, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    }
    (dir, GhGitHubReader::new(gh.to_string_lossy()))
}

#[test]
fn continuation_denied_fast_path_stops_before_graphql() {
    let (dir, mut gh) = http_failure(403);
    let failure = pr::resolve_checks(&mut gh, &ctx(1)).unwrap_err();
    assert!(
        !failure.retryable
            && fs::read_to_string(dir.path().join("calls"))
                .unwrap()
                .lines()
                .count()
                == 1,
        "a forbidden checks query must stop before a fallback or another poll: {failure:?}"
    );
}

fn file_gh(dir: &Path) -> GhGitHubReader {
    let path = dir.join(if cfg!(windows) { "gh.cmd" } else { "gh" });
    let script = if cfg!(windows) {
        "@echo off\r\necho %* | findstr /C:\"--paginate\" >nul\r\nif errorlevel 1 (type \"%~dp0first.json\") else (type \"%~dp0all.json\")\r\n"
    } else {
        "#!/bin/sh\nfolder=$(dirname \"$0\")\ncase \"$*\" in *--paginate*) cat \"$folder/all.json\";; *) cat \"$folder/first.json\";; esac\n"
    };
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    GhGitHubReader::new(path.to_string_lossy())
}

#[test]
fn transport_discovers_the_stack_beyond_three_hundred_open_prs() {
    let dir = tempfile::tempdir().unwrap();
    let list: Vec<_> = (1..=301)
        .map(|n| {
            json!({"number":n,"isCrossRepository":false,
        "baseRefName":format!("b{}",n-1),"headRefName":format!("b{n}")})
        })
        .collect();
    fs::write(
        dir.path().join("first.json"),
        serde_json::to_vec(&list[..300]).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("all.json"), serde_json::to_vec(&list).unwrap()).unwrap();
    let stack = pr::discover_stack(&mut file_gh(dir.path()), &ctx(1)).unwrap();
    assert_eq!(
        stack.last().map(|p| p.number),
        Some(301),
        "a fixed PR-list limit must not remove the end of a connected stack"
    );
}

#[test]
fn transport_retains_the_first_byte_of_large_forge_output() {
    let dir = tempfile::tempdir().unwrap();
    let v = json!({"number":1,"url":"https://github.com/owner/repo/pull/1","extra":"x".repeat(axiom::base::proc::OUTPUT_CAP+32)});
    fs::write(dir.path().join("first.json"), serde_json::to_vec(&v).unwrap()).unwrap();
    let got = file_gh(dir.path()).current_pr(None);
    assert!(
        got.is_ok_and(|pr| pr == ctx(1)),
        "complete forge evidence must retain its leading bytes beyond the process log-tail limit"
    );
}

#[test]
fn transport_cli_help_exposes_the_status_entry_and_options() {
    let dir = tempfile::tempdir().unwrap();
    let help = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args(["status", "--help"])
        .env("AXIOM_HOME", dir.path())
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&help.stdout).contains("watch-pr"),
        "status help must expose its PR watcher entry point"
    );
    let (_, text) = pr::parse_args(&["--help"]).unwrap_err();
    for flag in [
        "--pr",
        "--repo",
        "--owner",
        "--stack",
        "--queued-stack",
        "--stack-prs",
        "--interval",
        "--sweep-interval",
        "--timeout",
        "--max-query-errors",
        "--allow-draft",
        "--status-only",
        "--pretty",
    ] {
        assert!(text.contains(flag), "watch-pr help must document {flag}");
    }
}

#[test]
fn continuation_retry_after_respects_the_server_and_deadline() {
    for (timeout, sleep, calls, verdict) in [(0.0, 123.0, 2, "BLOCKER"), (5.0, 5.0, 1, "TIMEOUT")] {
        let (dir, mut gh) = http_failure(429);
        let mut clock = FakeClock::stepping(None, "");
        let opts = PollingOptions {
            timeout,
            max_query_errors: 2,
            ..default_opts()
        };
        let got = pr::run_simple(
            &mut gh,
            &mut clock,
            &mut |_| {},
            &[ctx(1)],
            "single",
            false,
            &opts,
        )
        .unwrap();
        assert_eq!(
            clock.sleeps,
            vec![sleep],
            "the PR CLI must honor Retry-After even when its default backoff is shorter"
        );
        assert_eq!(got["kind"], verdict);
        assert_eq!(
            fs::read_to_string(dir.path().join("calls"))
                .unwrap()
                .lines()
                .count(),
            calls,
            "an expired deadline must not send an early rate-limited request"
        );
    }
}

#[test]
fn continuation_incomplete_pages_cannot_publish_ready() {
    let bad = json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":true,"endCursor":null}}}}}});
    assert!(
        pr::parse_review_thread_page(&bad).is_err(),
        "a promised review page needs a usable cursor"
    );
    let mut reader = FakeReader::new();
    reader.fast_path = ChecksFastPath::Checks(vec![]);
    reader.rollup_pages = vec![
        RollupPage {
            checks: vec![passing("ci")],
            end_cursor: Some("same".into())
        };
        2
    ];
    assert!(
        pr::resolve_checks(&mut reader, &ctx(1)).is_err(),
        "a repeated rollup cursor cannot certify readiness"
    );
    reader.thread_pages = vec![
        ReviewThreadPage {
            threads: vec![],
            end_cursor: Some("same".into())
        };
        2
    ];
    assert!(
        pr::resolve_review_threads(&mut reader, &ctx(1)).is_err(),
        "a repeated review cursor cannot certify readiness"
    );
}

#[test]
fn continuation_pr_progress_reaches_stdout_before_the_wait() {
    struct Observer<'a>(&'a std::cell::Cell<bool>);
    impl WatchClock for Observer<'_> {
        fn now(&self) -> f64 {
            0.0
        }
        fn observed_at(&self) -> String {
            "2026-11-20T00:00:00Z".into()
        }
        fn sleep(&mut self, _: f64) -> Result<(), String> {
            assert!(
                self.0.get(),
                "the queued PR verdict must reach stdout before polling sleeps"
            );
            Err("fixture stop".into())
        }
    }
    let observed = std::cell::Cell::new(false);
    let code = pr::main_to(
        &[
            "--queued-stack",
            "--stack-prs",
            "1",
            "--owner",
            "o",
            "--repo",
            "r",
        ],
        &mut FakeReader::new(),
        &mut Observer(&observed),
        &mut |line| {
            if serde_json::from_str::<Value>(line).unwrap()["kind"] == "WAITING" {
                observed.set(true);
            }
        },
        &mut |_| {},
    );
    assert!(
        code == 1 && observed.get(),
        "a nonterminal verdict must stream from the CLI"
    );
}

#[test]
fn continuation_pretty_verdicts_identify_frontier_and_blocker_evidence() {
    let showing = |value| pr::render_pretty(&value);
    assert_eq!(
        showing(json!({"kind":"QUEUE","queue":[ctx(20),ctx(21)]})),
        "QUEUE: captured 2 PRs bottom-to-top: #20,#21\n",
        "pretty queue output must identify the frozen stack"
    );
    assert_eq!(
        showing(
            json!({"kind":"WAITING","frontier":ctx(20),"reason":{"kind":"pending-checks","pending":[{}]}})
        ),
        "WAITING: frontier=#20; 1 check pending\n"
    );
    let blocker = showing(
        json!({"kind":"BLOCKER","blocker":{"kind":"failing-checks","pr":ctx(20),"ci":{"kind":"ci-github-rejected","github":{"mergeStateStatus":"BLOCKED","headRollupState":"FAILURE"}}}}),
    );
    assert!(blocker.contains("pr=20") && blocker.contains("headRollupState=FAILURE"));
    assert_eq!(
        showing(json!({"kind":"TIMEOUT","reason":{"kind":"status-unavailable"}})),
        "TIMEOUT: GitHub status remained unavailable\n"
    );
}

fn check(kind: &str, name: &str, state: &str) -> Check {
    Check {
        kind: kind.into(),
        name: name.into(),
        reported_state: state.into(),
        description: String::new(),
        link: String::new(),
        workflow: String::new(),
    }
}

fn passing(name: &str) -> Check {
    check("passed", name, "SUCCESS")
}
fn pending(name: &str) -> Check {
    check("pending", name, "PENDING")
}
fn failed(name: &str) -> Check {
    check("failed", name, "FAILURE")
}

fn default_opts() -> PollingOptions {
    PollingOptions {
        interval: 10.0,
        sweep_interval: 300.0,
        timeout: 0.0,
        max_query_errors: 5,
        allow_draft: false,
    }
}

fn default_facts(c: &PrContext) -> PullRequestFacts {
    PullRequestFacts {
        context: c.clone(),
        mergeable: "MERGEABLE".into(),
        merge_state_status: "CLEAN".into(),
        review_decision: Some("APPROVED".into()),
        head_ref_oid: Some("head".into()),
        head_ref_name: "feature".into(),
        base_ref_name: "main".into(),
        state: "OPEN".into(),
        merged_at: None,
        is_draft: false,
    }
}

struct FakeReader {
    calls: Vec<String>,
    origin: Option<Repository>,
    current: PrContext,
    facts: PullRequestFacts,
    open_prs: Vec<OpenPullRequest>,
    fast_path: ChecksFastPath,
    rollup_pages: Vec<RollupPage>,
    rollup_idx: usize,
    thread_pages: Vec<ReviewThreadPage>,
    thread_idx: usize,
    commit_rollups: Vec<CommitRollup>,
}

impl FakeReader {
    fn new() -> Self {
        let current = ctx(1);
        Self {
            calls: Vec::new(),
            origin: Some(Repository {
                owner: "owner".into(),
                repo: "repo".into(),
            }),
            facts: default_facts(&current),
            current,
            open_prs: Vec::new(),
            fast_path: ChecksFastPath::Checks(vec![passing("ci")]),
            rollup_pages: Vec::new(),
            rollup_idx: 0,
            thread_pages: vec![ReviewThreadPage {
                threads: Vec::new(),
                end_cursor: None,
            }],
            thread_idx: 0,
            commit_rollups: vec![CommitRollup {
                oid: "head".into(),
                state: Some("SUCCESS".into()),
            }],
        }
    }
}

impl GitHubReader for FakeReader {
    fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> {
        self.calls.push("originRepo".into());
        Ok(self.origin.clone())
    }
    fn current_pr(&mut self, number: Option<u64>) -> Result<PrContext, QueryFailure> {
        self.calls.push("currentPr".into());
        Ok(PrContext {
            number: number.unwrap_or(self.current.number),
            ..self.current.clone()
        })
    }
    fn pull_request(&mut self, requested: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
        self.calls.push("pullRequest".into());
        let mut f = self.facts.clone();
        f.context = requested.clone();
        Ok(f)
    }
    fn open_pull_requests(
        &mut self,
        _: &Repository,
    ) -> Result<Vec<OpenPullRequest>, QueryFailure> {
        self.calls.push("openPullRequests".into());
        Ok(self.open_prs.clone())
    }
    fn checks_fast_path(&mut self, _: &PrContext) -> Result<ChecksFastPath, QueryFailure> {
        self.calls.push("checksFastPath".into());
        Ok(self.fast_path.clone())
    }
    fn check_rollup_page(
        &mut self,
        _: &PrContext,
        after: Option<&str>,
    ) -> Result<RollupPage, QueryFailure> {
        self.calls
            .push(format!("checkRollupPage:{}", after.unwrap_or("null")));
        let page = self
            .rollup_pages
            .get(self.rollup_idx)
            .cloned()
            .unwrap_or(RollupPage {
                checks: Vec::new(),
                end_cursor: None,
            });
        self.rollup_idx += 1;
        Ok(page)
    }
    fn review_thread_page(
        &mut self,
        _: &PrContext,
        after: Option<&str>,
    ) -> Result<ReviewThreadPage, QueryFailure> {
        self.calls
            .push(format!("reviewThreadPage:{}", after.unwrap_or("null")));
        let page = self
            .thread_pages
            .get(self.thread_idx)
            .cloned()
            .unwrap_or(ReviewThreadPage {
                threads: Vec::new(),
                end_cursor: None,
            });
        self.thread_idx += 1;
        Ok(page)
    }
    fn commit_rollups(&mut self, _: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> {
        self.calls.push("commitRollups".into());
        Ok(self.commit_rollups.clone())
    }
}

struct FakeClock {
    now: f64,
    sleeps: Vec<f64>,
    fail_on_sleep: Option<usize>,
    stop_msg: &'static str,
    timeline: Option<Vec<String>>,
}

impl FakeClock {
    fn fixed() -> Self {
        Self {
            now: 0.0,
            sleeps: Vec::new(),
            fail_on_sleep: Some(1),
            stop_msg: "test unexpectedly slept",
            timeline: None,
        }
    }
    fn stepping(fail_on_sleep: Option<usize>, stop_msg: &'static str) -> Self {
        Self {
            now: 0.0,
            sleeps: Vec::new(),
            fail_on_sleep,
            stop_msg,
            timeline: None,
        }
    }
}

impl WatchClock for FakeClock {
    fn now(&self) -> f64 {
        self.now
    }
    fn observed_at(&self) -> String {
        "2026-07-26T00:00:00.000Z".into()
    }
    fn sleep(&mut self, seconds: f64) -> Result<(), String> {
        if let Some(t) = self.timeline.as_mut() {
            t.push("sleep".into());
        }
        self.sleeps.push(seconds);
        self.now += seconds;
        if self.fail_on_sleep == Some(self.sleeps.len()) {
            return Err(self.stop_msg.into());
        }
        Ok(())
    }
}

#[test]
fn watch_pr_cli_parse_args_defaults_and_queued_stack() {
    let parsed = pr::parse_args(&[]);
    assert!(
        parsed.is_ok(),
        "watch-pr parse_args must accept empty args with defaults: {parsed:?}"
    );
    let parsed = parsed.unwrap();
    assert_eq!(parsed.mode, "single");
    assert_eq!(parsed.polling.interval, 60.0);
    assert_eq!(parsed.polling.sweep_interval, 300.0);
    assert_eq!(parsed.polling.timeout, 0.0);
    assert_eq!(parsed.polling.max_query_errors, 5);
    assert!(!parsed.polling.allow_draft);

    let queued = pr::parse_args(&[
        "--queued-stack",
        "--stack-prs",
        "#10, 11,#12",
        "--interval",
        "2.5",
        "--sweep-interval",
        "30",
        "--timeout",
        "0",
        "--max-query-errors",
        "3",
        "--allow-draft",
        "--pretty",
    ])
    .unwrap();
    assert_eq!(queued.mode, "queued-stack");
    assert_eq!(queued.stack_prs, vec![10, 11, 12]);
    assert_eq!(queued.polling.interval, 2.5);
    assert_eq!(queued.polling.sweep_interval, 30.0);
    assert_eq!(queued.polling.max_query_errors, 3);
    assert!(queued.polling.allow_draft);
    assert!(queued.pretty);

    for argv in [
        &["--unknown"][..],
        &["--interval", "0"],
        &["--sweep-interval", "-1"],
        &["--timeout", "-1"],
        &["--max-query-errors", "1.5"],
        &["--stack", "--queued-stack"],
        &["--stack-prs", "1,2"],
        &["--queued-stack", "--stack-prs", "1,1"],
    ] {
        let mut reader = FakeReader::new();
        let mut clock = FakeClock::fixed();
        let (code, stdout, stderr) = pr::main_with(argv, &mut reader, &mut clock);
        assert_eq!(
            code, 64,
            "invalid watch-pr argv must exit EX_USAGE 64: {argv:?}"
        );
        assert!(stdout.is_empty(), "usage errors must not write stdout");
        assert!(
            stderr.join("").contains("error:"),
            "usage errors must include error: on stderr for {argv:?}: {stderr:?}"
        );
    }
}

#[test]
fn watch_pr_cli_rendering_and_main_behaviors() {
    let status = json!({
        "schemaVersion": 1,
        "sequence": 1,
        "observedAt": "2026-07-26T00:00:00.000Z",
        "mode": "single",
        "kind": "STATUS",
        "terminal": true,
        "exitCode": 0,
        "reason": "status-only",
        "rows": [{
            "kind": "merged",
            "context": ctx(1),
            "facts": {
                "context": ctx(1),
                "mergeable": "MERGEABLE",
                "mergeStateStatus": "CLEAN",
                "reviewDecision": "APPROVED",
                "headRefOid": "head",
                "headRefName": "feature",
                "baseRefName": "main",
                "state": "MERGED",
                "mergedAt": "now",
                "isDraft": false
            }
        }]
    });
    let rendered_json = pr::render_json(&status);
    assert!(
        rendered_json.ends_with('\n')
            && serde_json::from_str::<Value>(&rendered_json).ok().as_ref() == Some(&status),
        "render_json must emit compact valid JSON ending in newline"
    );
    let rendered_pretty = pr::render_pretty(&status);
    assert!(
        rendered_pretty.contains("| PR | CI | Review | Merge |")
            && rendered_pretty.contains(
                "| [#1](https://github.com/owner/repo/pull/1) | \u{2014} | \u{2014} | \u{2705} merged |"
            ),
        "render_pretty must render the Markdown status table: {rendered_pretty}"
    );

    let mut reader = FakeReader::new();
    let mut clock = FakeClock::fixed();
    let (code, stdout, stderr) = pr::main_with(&["--interval", "0"], &mut reader, &mut clock);
    assert_eq!(code, 64);
    assert!(stdout.is_empty());
    assert!(stderr
        .join("")
        .contains("option '--interval <seconds>' argument '0' is invalid"));

    let mut reader = FakeReader::new();
    let mut clock = FakeClock::fixed();
    let (code, stdout, _) = pr::main_with(
        &[
            "--owner",
            "owner",
            "--repo",
            "repo",
            "--queued-stack",
            "--stack-prs",
            "1",
            "--status-only",
        ],
        &mut reader,
        &mut clock,
    );
    assert_eq!(code, 0, "queued-stack status-only must exit 0");
    assert_eq!(stdout.len(), 1);
    let v: Value = serde_json::from_str(&stdout[0]).unwrap();
    assert_eq!(v["kind"], "STATUS");
    assert_eq!(v["terminal"], true);
    assert_eq!(v["exitCode"], 0);
    assert_eq!(v["mode"], "queued-stack");
    assert!(!stdout[0].contains("\"kind\":\"QUEUE\""));

    let mut reader = FakeReader::new();
    reader.facts.merge_state_status = "BLOCKED".into();
    reader.commit_rollups = vec![CommitRollup {
        oid: "head".into(),
        state: Some("FAILURE".into()),
    }];
    let mut clock = FakeClock::fixed();
    let (code, stdout, _) = pr::main_with(
        &["--owner", "owner", "--repo", "repo", "--pr", "1"],
        &mut reader,
        &mut clock,
    );
    assert_eq!(code, 4, "hidden GitHub-side CI refusal must return exit 4");
    let v: Value = serde_json::from_str(&stdout[0]).unwrap();
    assert_eq!(v["kind"], "BLOCKER");
    assert_eq!(v["blocker"]["kind"], "failing-checks");
    assert_eq!(v["blocker"]["ci"]["kind"], "ci-github-rejected");

    let mut reader = FakeReader::new();
    let mut clock = FakeClock::fixed();
    let (code, stdout, _) = pr::main_with(&["--help"], &mut reader, &mut clock);
    assert_eq!(code, 0);
    assert!(stdout.join("").contains("JSON (NDJSON while polling)"));
    assert!(reader.calls.is_empty());

    let home = tempfile::tempdir().unwrap();
    let cli = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .env("AXIOM_HOME", home.path())
        .args(["status", "watch-pr", "--help"])
        .output()
        .unwrap();
    assert!(
        cli.status.success()
            && String::from_utf8_lossy(&cli.stdout).contains("JSON (NDJSON while polling)"),
        "axiom status watch-pr --help must delegate to watch-pr CLI"
    );
}

include!("watch_pr_github_policy.rs");
