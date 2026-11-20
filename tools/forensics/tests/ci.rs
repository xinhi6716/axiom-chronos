#[test]
fn ci_failure_recorded_by_engine_without_model() {
    let s = Store::new();
    s.event(
        "ci_result",
        START,
        json!({"run_id":317,"tree":"abc","conclusion":"failure","job_log":"test calc failed"}),
    );
    s.tick(START + 1, true);
    let record = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    assert!(
        record.contains("test calc failed")
            && record.contains("fulltest --external")
            && record.contains("\"run_id\":317"),
        "CI failure preserves external provenance and job log"
    );
}

#[test]
fn infra_failure_classified_before_retrigger() {
    let s = Store::new();
    for attempt in 1..=2 {
        s.event("ci_result", START + attempt, json!({"run_id":317,"run_attempt":attempt,"tree":"abc","conclusion":"startup_failure","job_log":"failed to provision runner"}));
        s.tick(START + attempt, true);
    }
    let file = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    let records: Vec<Value> = file
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        records.len() == 2
            && records[0]["class"] == "infrastructure"
            && records[0]["retrigger"] == true
            && records[1]["retrigger"] == false,
        "only one classified infrastructure failure earns a fresh CI run"
    );
}

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

fn ci_start(s: &Store) {
    s.event(
        "ci_watch_started",
        START,
        json!({"repo":"owner/project","pr":9,"tree":HEAD,"allow_retrigger":true}),
    );
}

#[test]
fn fake_gh_classifies_before_one_fresh_retrigger_and_records_logs() {
    let s = Store::new();
    ci_start(&s);
    let mut retriggers = 0;
    for (i, conclusion) in ["startup_failure", "startup_failure", "failure"]
        .into_iter()
        .enumerate()
    {
        let gh = |argv: &[&str]| {
            match argv {
            ["api", "graphql", ..] => Ok(json!({"data":{"repository":{"pullRequest":{
                "headRefOid":HEAD,"state":"OPEN","isDraft":false,"mergeStateStatus":"BLOCKED","reviewDecision":null,
                "reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":false}},
                "commits":{"nodes":[{"commit":{"oid":HEAD,"statusCheckRollup":{"state":"FAILURE"}}}]}
            }}}}).to_string()),
            ["api", endpoint] if endpoint.contains("/actions/runs?") => Ok(json!({"workflow_runs":[{
                "id":317,"head_sha":HEAD,"run_attempt":i + 1,"status":"completed","conclusion":conclusion
            }]}).to_string()),
            ["run", "view", "317", "--repo", "owner/project", "--attempt", _, "--log-failed"] => Ok(format!("actual log from attempt {}", i + 1)),
            ["run", "rerun", "317", "--repo", "owner/project"] => {
                let journal = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
                assert!(journal.contains("infrastructure") && journal.contains("actual log from attempt 1"), "classification and log must be durable before rerun");
                retriggers += 1;
                Ok(String::new())
            }
            _ => panic!("unexpected fake gh call: {argv:?}"),
        }
        };
        let result = watch::poll_ci_with(s.path(), START + i as u64 * watch::FALLBACK_MS, gh);
        assert!(
            result.is_ok(),
            "watch-pr must consume forge evidence through fake gh: {result:?}"
        );
    }
    assert_eq!(
        retriggers, 1,
        "only one whole-run retrigger for the immutable head"
    );
    let logs = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    assert!(logs.contains("actual log from attempt 3") && logs.contains("test_or_unknown_failure"));
}

#[test]
fn fake_gh_never_retries_forbidden_and_respects_deadline() {
    let s = Store::new();
    ci_start(&s);
    let mut calls = 0;
    for at in [START, START + watch::FALLBACK_MS, START + 3_600_000] {
        let _ = watch::poll_ci_with(s.path(), at, |_| {
            calls += 1;
            Err(axiom::base::Failure::new(
                "security_403",
                "fixture forbidden",
            ))
        });
    }
    assert_eq!(
        calls, 1,
        "403 must latch and never query or rerun the frozen target again"
    );
    let evidence = fs::read_to_string(s.path().join("ci-watch.jsonl")).unwrap_or_default();
    assert!(
        evidence.contains("security_403"),
        "403 must be durable owner-visible evidence"
    );
    let late = Store::new();
    ci_start(&late);
    let _ = watch::poll_ci_with(late.path(), START + 3_600_000, |_| {
        panic!("expired watch queried gh")
    });
    let evidence = fs::read_to_string(late.path().join("ci-watch.jsonl")).unwrap_or_default();
    assert!(
        evidence.contains("deadline_elapsed"),
        "expired watch must never masquerade as green"
    );
}

#[test]
fn continuation_ci_observes_workflows_beyond_the_first_page() {
    let s = Store::new();
    ci_start(&s);
    watch::poll_ci_with(s.path(), START, |args| match args {
        ["api","graphql",..] => Ok(json!({"data":{"repository":{"pullRequest":{
            "headRefOid":HEAD,"state":"OPEN","mergeable":"MERGEABLE","isDraft":false,"mergeStateStatus":"CLEAN","reviewDecision":"APPROVED",
            "reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":false}},"commits":{"nodes":[{"commit":{"oid":HEAD,"statusCheckRollup":{"state":"SUCCESS"}}}]}
        }}}}).to_string()),
        ["api", endpoint] if endpoint.contains("page=2") => Ok(json!({"total_count":101,"workflow_runs":[{"id":101,"head_sha":HEAD,"status":"completed","run_attempt":1,"conclusion":"success"}]}).to_string()),
        ["api", _] => Ok(json!({"total_count":101,"workflow_runs":(1..=100).map(|id| json!({"id":id,"head_sha":HEAD,"status":"completed","run_attempt":1,"conclusion":"success"})).collect::<Vec<_>>()} ).to_string()),
        _ => Err(axiom::base::Failure::new("fixture","unexpected gh operation")),
    }).unwrap();
    let records = fs::read_to_string(s.path().join("ci-evidence.jsonl")).unwrap_or_default();
    assert_eq!(
        records.lines().count(),
        101,
        "every matching workflow run, including later pages, must have evidence"
    );
}

#[test]
fn fake_gh_reads_later_review_threads_before_declaring_clean() {
    let s = Store::new();
    ci_start(&s);
    let mut pages = 0;
    watch::poll_ci_with(s.path(), START, |args| match args {
        ["api", "graphql", ..] => {
            pages += 1;
            let nodes = match pages {
                1 => json!([{"isResolved":true}]),
                2 => {
                    assert!(args.contains(&"cursor=second-page"));
                    json!([{"isResolved":false}])
                }
                _ => panic!("queried past the blocked review thread"),
            };
            Ok(json!({"data":{"repository":{"pullRequest":{
                "headRefOid":HEAD,"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":"APPROVED",
                "reviewThreads":{"nodes":nodes,"pageInfo":{"hasNextPage":pages == 1,"endCursor":"second-page"}},
                "commits":{"nodes":[{"commit":{"oid":HEAD,"statusCheckRollup":{"state":"SUCCESS"}}}]}
            }}}}).to_string())
        }
        ["api", endpoint] if endpoint.contains("/actions/runs?") => Ok("{\"workflow_runs\":[]}".into()),
        _ => panic!("unexpected fake gh call: {args:?}"),
    }).unwrap();
    s.tick(START + 1, true);
    assert_eq!(pages, 2, "a clean first review page is not a clean PR");
    assert_eq!(
        s.status()["ci_watch"]["status"],
        "review_threads",
        "unresolved threads outrank passing CI and are visible in status"
    );
}

#[test]
fn fake_gh_honors_retry_after_before_fallback() {
    let s = Store::new();
    ci_start(&s);
    let mut calls = Vec::new();
    for at in [
        START,
        START + watch::FALLBACK_MS,
        START + 89_999,
        START + 90_000,
    ] {
        watch::poll_ci_with(s.path(), at, |_| {
            calls.push(at);
            Err(axiom::base::Failure::new("rate_limited_429", "90000"))
        })
        .unwrap();
    }
    assert_eq!(
        calls, vec![START, START + 90_000],
        "retry-after is a lower bound on the next GitHub query"
    );
}
