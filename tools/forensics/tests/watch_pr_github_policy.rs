#[test]
fn watch_pr_github_checks_fallback_and_rollup_mapping() {
    let c = ctx(42);
    let mut reader = FakeReader::new();
    reader.fast_path = ChecksFastPath::Checks(vec![passing("fast")]);
    let read = pr::resolve_checks(&mut reader, &c);
    assert!(
        read.is_ok(),
        "resolve_checks must use non-empty fast path: {read:?}"
    );
    let read = read.unwrap();
    assert_eq!(read.source, "gh-pr-checks");
    assert_eq!(read.checks[0].name, "fast");
    assert_eq!(reader.calls, vec!["checksFastPath"]);

    let mut reader = FakeReader::new();
    reader.fast_path = ChecksFastPath::Unusable {
        exit_code: 8,
        stderr: String::new(),
    };
    reader.rollup_pages = vec![
        RollupPage {
            checks: vec![passing("first")],
            end_cursor: Some("next".into()),
        },
        RollupPage {
            checks: vec![failed("second")],
            end_cursor: None,
        },
    ];
    let read = pr::resolve_checks(&mut reader, &c).unwrap();
    assert_eq!(read.source, "graphql-rollup");
    assert_eq!(
        read.checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        vec!["first", "second"]
    );
    assert_eq!(
        reader.calls,
        vec![
            "checksFastPath",
            "checkRollupPage:null",
            "checkRollupPage:next"
        ]
    );

    let mut reader = FakeReader::new();
    reader.fast_path = ChecksFastPath::Checks(vec![]);
    reader.rollup_pages = vec![RollupPage {
        checks: vec![pending("fallback")],
        end_cursor: None,
    }];
    assert_eq!(
        pr::resolve_checks(&mut reader, &c).unwrap().checks[0].name,
        "fallback"
    );

    let mut reader = FakeReader::new();
    reader.fast_path = ChecksFastPath::Unusable {
        exit_code: 8,
        stderr: "credential cannot read checks".into(),
    };
    let err = pr::resolve_checks(&mut reader, &c).unwrap_err();
    assert_eq!(err.kind, "checks-unavailable");
    assert!(err.retryable);

    for (status, conclusion, kind, state) in [
        ("IN_PROGRESS", Value::Null, "pending", "PENDING"),
        ("COMPLETED", json!("SUCCESS"), "passed", "SUCCESS"),
        ("COMPLETED", json!("NEUTRAL"), "skipped", "NEUTRAL"),
        ("COMPLETED", json!("SKIPPED"), "skipped", "SKIPPED"),
        ("COMPLETED", json!("ACTION_REQUIRED"), "failed", "ACTION_REQUIRED"),
        ("COMPLETED", json!("TIMED_OUT"), "failed", "FAILURE"),
        ("COMPLETED", json!("FUTURE_VALUE"), "failed", "FAILURE"),
    ] {
        let mapped = pr::map_rollup_node(
            &json!({"__typename":"CheckRun","name":"ci","status":status,"conclusion":conclusion}),
        )
        .unwrap()
        .unwrap();
        assert_eq!((mapped.kind.as_str(), mapped.reported_state.as_str()), (kind, state));
    }

    assert_eq!(
        pr::map_rollup_node(&json!({"__typename":"CheckRun","name":"Code Review Gate","status":"IN_PROGRESS","conclusion":null}))
            .unwrap().unwrap().kind,
        "code-review-gate"
    );
    assert_eq!(
        pr::map_rollup_node(&json!({"__typename":"StatusContext","context":"Code Review Gate","state":"PENDING"}))
            .unwrap().unwrap().kind,
        "code-review-gate"
    );
    let gate = pr::map_rollup_node(&json!({"__typename":"CheckRun","name":"Code Review Gate","status":"COMPLETED","conclusion":"ACTION_REQUIRED","description":"1 of 2 policies"}))
        .unwrap().unwrap();
    assert_eq!((gate.kind.as_str(), gate.reported_state.as_str()), ("code-review-gate", "ACTION_REQUIRED"));
    let fast_gate = pr::parse_fast_check(&json!({"name":"Code Review Gate","state":"ACTION_REQUIRED","bucket":"fail"})).unwrap();
    assert_eq!((fast_gate.kind.as_str(), fast_gate.reported_state.as_str()), ("code-review-gate", "ACTION_REQUIRED"));
    let fast_ci = pr::parse_fast_check(&json!({"name":"ci","state":"ACTION_REQUIRED","bucket":"fail"})).unwrap();
    assert_eq!((fast_ci.kind.as_str(), fast_ci.reported_state.as_str()), ("failed", "ACTION_REQUIRED"));
    assert_eq!(
        pr::map_rollup_node(&json!({"__typename":"StatusContext","context":"ci","state":"EXPECTED"}))
            .unwrap().unwrap().kind,
        "pending"
    );
    let future = pr::map_rollup_node(&json!({"__typename":"StatusContext","context":"ci","state":"FUTURE_VALUE"}))
        .unwrap().unwrap();
    assert_eq!((future.kind.as_str(), future.reported_state.as_str()), ("failed", "FUTURE_VALUE"));
    assert!(pr::map_rollup_node(&json!({"__typename":"FutureNode"})).unwrap().is_none());
}

#[test]
fn watch_pr_github_closed_enums_and_bugbot_pagination() {
    let c = ctx(42);
    let raw_pr = json!({
        "mergeable": "MERGEABLE",
        "mergeStateStatus": "CLEAN",
        "reviewDecision": "APPROVED",
        "headRefOid": "head",
        "headRefName": "feature",
        "baseRefName": "main",
        "state": "OPEN",
        "mergedAt": null,
        "isDraft": false
    });
    let mut conflicting = raw_pr.clone();
    conflicting["mergeStateStatus"] = json!("CONFLICTING");
    let parsed = pr::parse_pull_request(&conflicting, &c);
    assert!(
        parsed.is_ok() && parsed.as_ref().unwrap().merge_state_status == "CONFLICTING",
        "parse_pull_request must accept CONFLICTING: {parsed:?}"
    );
    let mut empty_dec = raw_pr.clone();
    empty_dec["reviewDecision"] = json!("");
    assert_eq!(pr::parse_pull_request(&empty_dec, &c).unwrap().review_decision, None);

    let mut bad_dec = raw_pr.clone();
    bad_dec["reviewDecision"] = json!("MAYBE");
    assert!(pr::parse_pull_request(&bad_dec, &c).is_err());

    let mut future_state = raw_pr.clone();
    future_state["mergeStateStatus"] = json!("FUTURE_STATE");
    let err = pr::parse_pull_request(&future_state, &c).unwrap_err();
    assert_eq!(err.kind, "missing-key");
    assert!(err.retryable);
    assert_eq!(err.raw_value.as_deref(), Some("\"FUTURE_STATE\""));

    let response = json!({"data":{"repository":{"pullRequest":{"reviewThreads":{
        "pageInfo":{"hasNextPage":false,"endCursor":null},
        "nodes":[
            {"id":"one","isResolved":false,"comments":{"nodes":[{"body":"RUN_ID: run-1","createdAt":"now","path":"a.ts","line":1,"author":{"login":"bugbot"}}]}},
            {"id":"two","isResolved":false,"comments":{"nodes":[{"body":"CURSOR_AUTOMATION_ID: run-2 severity high","createdAt":"now","path":null,"line":null,"author":{"login":"cursor"}}]}},
            {"id":"resolved","isResolved":true,"comments":{"nodes":[{"body":"RUN_ID: run-3","createdAt":"now","path":null,"line":null,"author":{"login":"bugbot"}}]}}
        ]
    }}}}});
    let page = pr::parse_review_thread_page(&response).unwrap();
    let threads = pr::build_review_threads(&page.threads);
    assert_eq!(threads.len(), 2);
    assert!(threads.iter().all(|t| t.is_bugbot && t.bugbot_review_passes == 3));

    let mk_thread = |id: &str, resolved: bool, author: &str, body: &str| RawReviewThread {
        id: id.into(),
        resolved,
        first_comment: Some(ReviewComment {
            author_login: Some(author.into()),
            body: body.into(),
            path: Some("a.ts".into()),
            line: Some(1),
            created_at: "now".into(),
        }),
    };
    let mut reader = FakeReader::new();
    reader.thread_pages = vec![
        ReviewThreadPage { threads: vec![mk_thread("one", false, "someone", "fix")], end_cursor: Some("next".into()) },
        ReviewThreadPage { threads: vec![mk_thread("two", false, "someone", "fix")], end_cursor: Some("last".into()) },
        ReviewThreadPage { threads: vec![mk_thread("three", false, "someone", "fix")], end_cursor: None },
    ];
    let all = pr::resolve_review_threads(&mut reader, &c).unwrap();
    assert_eq!(all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["one", "two", "three"]);
    assert_eq!(reader.calls, vec!["reviewThreadPage:null", "reviewThreadPage:next", "reviewThreadPage:last"]);

    let mut reader = FakeReader::new();
    reader.thread_pages = vec![
        ReviewThreadPage { threads: vec![mk_thread("early", true, "someone", "ok")], end_cursor: Some("next".into()) },
        ReviewThreadPage { threads: vec![mk_thread("late", false, "someone", "fix")], end_cursor: None },
    ];
    assert_eq!(pr::resolve_review_threads(&mut reader, &c).unwrap().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["late"]);

    let mut reader = FakeReader::new();
    reader.thread_pages = vec![
        ReviewThreadPage { threads: vec![mk_thread("one", false, "bugbot", "RUN_ID: run-1")], end_cursor: Some("next".into()) },
        ReviewThreadPage { threads: vec![mk_thread("two", false, "bugbot", "RUN_ID: run-2")], end_cursor: None },
    ];
    let bugbot = pr::resolve_review_threads(&mut reader, &c).unwrap();
    assert_eq!(bugbot.iter().map(|t| t.bugbot_review_passes).collect::<Vec<_>>(), vec![2, 2]);

    let missing_page_info = json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}});
    assert!(pr::parse_review_thread_page(&missing_page_info).is_err());
}

#[test]
fn watch_pr_github_context_stack_and_fake_gh_fork_identity() {
    let c = ctx(42);
    let mut reader = FakeReader::new();
    let explicit = pr::resolve_context(&mut reader, Some("explicit"), Some("repo"), Some(42));
    assert!(
        explicit.is_ok()
            && explicit.as_ref().unwrap() == &PrContext { owner: "explicit".into(), repo: "repo".into(), number: 42 },
        "resolve_context must return explicit coordinates without reader calls: {explicit:?}"
    );
    assert!(reader.calls.is_empty());

    let mut reader = FakeReader::new();
    reader.origin = Some(Repository { owner: "local".into(), repo: "checkout".into() });
    let from_origin = pr::resolve_context(&mut reader, None, None, Some(42)).unwrap();
    assert_eq!(from_origin, PrContext { owner: "local".into(), repo: "checkout".into(), number: 42 });
    assert_eq!(reader.calls, vec!["originRepo"]);

    let ordered = pr::order_stack(
        &c,
        &[
            OpenPullRequest { number: 41, head_ref_name: "base-feature".into(), base_ref_name: "main".into(), is_cross_repository: false },
            OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "base-feature".into(), is_cross_repository: false },
            OpenPullRequest { number: 43, head_ref_name: "upstack".into(), base_ref_name: "feature".into(), is_cross_repository: false },
        ],
    );
    assert_eq!(ordered.iter().map(|p| p.number).collect::<Vec<_>>(), vec![41, 42, 43]);

    let fork_parent = pr::order_stack(
        &c,
        &[
            OpenPullRequest { number: 41, head_ref_name: "base-feature".into(), base_ref_name: "main".into(), is_cross_repository: true },
            OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "base-feature".into(), is_cross_repository: false },
        ],
    );
    assert_eq!(fork_parent.iter().map(|p| p.number).collect::<Vec<_>>(), vec![42]);

    let fork_child = pr::order_stack(
        &c,
        &[
            OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "main".into(), is_cross_repository: true },
            OpenPullRequest { number: 43, head_ref_name: "upstack".into(), base_ref_name: "feature".into(), is_cross_repository: false },
        ],
    );
    assert_eq!(fork_child.iter().map(|p| p.number).collect::<Vec<_>>(), vec![42]);

    let fork_loop = pr::order_stack(
        &c,
        &[
            OpenPullRequest { number: 41, head_ref_name: "main".into(), base_ref_name: "main".into(), is_cross_repository: true },
            OpenPullRequest { number: 42, head_ref_name: "feature".into(), base_ref_name: "main".into(), is_cross_repository: false },
        ],
    );
    assert_eq!(fork_loop.iter().map(|p| p.number).collect::<Vec<_>>(), vec![42]);

    let dir = tempfile::tempdir().unwrap();
    let fake_gh = if cfg!(windows) {
        let p = dir.path().join("fake-gh.cmd");
        fs::write(
            &p,
            "@echo off\r\necho %* | findstr /C:\"number,headRefName,baseRefName,isCrossRepository\" >nul || exit /b 2\r\necho [{\"number\":42,\"headRefName\":\"feature\",\"baseRefName\":\"main\",\"isCrossRepository\":true}]\r\n",
        )
        .unwrap();
        p
    } else {
        let p = dir.path().join("fake-gh");
        fs::write(
            &p,
            "#!/bin/sh\ncase \"$*\" in *number,headRefName,baseRefName,isCrossRepository*) ;; *) exit 2 ;; esac\nprintf '%s\\n' '[{\"number\":42,\"headRefName\":\"feature\",\"baseRefName\":\"main\",\"isCrossRepository\":true}]'\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    };
    let mut gh_reader = GhGitHubReader::new(fake_gh.to_string_lossy().to_string());
    let open = gh_reader
        .open_pull_requests(&Repository {
            owner: "owner".into(),
            repo: "repo".into(),
        })
        .unwrap();
    assert_eq!(
        open,
        vec![OpenPullRequest {
            number: 42,
            head_ref_name: "feature".into(),
            base_ref_name: "main".into(),
            is_cross_repository: true,
        }]
    );
}

#[test]
fn watch_pr_policy_readiness_truth_table_and_snapshot_planning() {
    for (merge_state, rollup, expected) in [
        ("BLOCKED", Some("FAILURE"), "refused"),
        ("BLOCKED", Some("ERROR"), "refused"),
        ("BLOCKED", Some("PENDING"), "allowed"),
        ("UNSTABLE", Some("FAILURE"), "allowed"),
        ("UNKNOWN", Some("ERROR"), "allowed"),
        ("UNKNOWN", Some("EXPECTED"), "allowed"),
        ("UNKNOWN", Some("FAILURE"), "allowed"),
        ("UNKNOWN", Some("PENDING"), "allowed"),
        ("UNKNOWN", Some("SUCCESS"), "allowed"),
        ("UNKNOWN", None, "allowed"),
        ("CLEAN", Some("SUCCESS"), "allowed"),
    ] {
        let got = pr::assess_github_merge(merge_state, rollup);
        assert_eq!(
            got.kind, expected,
            "readiness truth table mismatch for ({merge_state}, {rollup:?}): {got:?}"
        );
    }

    let mut reader = FakeReader::new();
    reader.facts.merge_state_status = "BLOCKED".into();
    reader.commit_rollups = vec![CommitRollup { oid: "head".into(), state: Some("FAILURE".into()) }];
    let snap = pr::read_snapshot(&mut reader, &ctx(1), true, false).unwrap();
    assert_eq!(snap["kind"], "open");
    assert_eq!(snap["ci"]["kind"], "ci-github-rejected");
    let classified = pr::classify_pr(&snap, false);
    assert_eq!(classified["kind"], "blocker");
    assert_eq!(classified["blocker"]["kind"], "failing-checks");

    let mut reader = FakeReader::new();
    reader.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
    let snap = pr::read_snapshot(&mut reader, &ctx(2), false, false).unwrap();
    assert_eq!(snap["ci"]["kind"], "ci-pending");
    assert_eq!(reader.calls, vec!["pullRequest", "reviewThreadPage:null", "checksFastPath"]);

    let mut settled = FakeReader::new();
    pr::read_snapshot(&mut settled, &ctx(3), false, false).unwrap();
    assert!(settled.calls.contains(&"commitRollups".to_string()));

    let mut failed_reader = FakeReader::new();
    failed_reader.fast_path = ChecksFastPath::Checks(vec![failed("ci")]);
    pr::read_snapshot(&mut failed_reader, &ctx(4), false, false).unwrap();
    assert!(failed_reader.calls.contains(&"commitRollups".to_string()));

    let mut merged = FakeReader::new();
    merged.facts.state = "MERGED".into();
    merged.facts.merged_at = Some("2026-07-26T00:00:00Z".into());
    assert_eq!(pr::read_snapshot(&mut merged, &ctx(5), true, false).unwrap()["kind"], "merged");
    assert_eq!(merged.calls, vec!["pullRequest"]);
}

#[test]
fn watch_pr_policy_tier_major_stack_and_draft_gate() {
    let mut r1 = FakeReader::new();
    r1.fast_path = ChecksFastPath::Checks(vec![failed("ci")]);
    r1.commit_rollups = vec![CommitRollup { oid: "head".into(), state: Some("FAILURE".into()) }];
    let frontier = pr::read_snapshot(&mut r1, &ctx(10), false, false);
    assert!(
        frontier.is_ok(),
        "read_snapshot must build snapshots for tier-major stack decisions: {frontier:?}"
    );
    let frontier = frontier.unwrap();

    let mut r2 = FakeReader::new();
    r2.facts.mergeable = "CONFLICTING".into();
    let upstack = pr::read_snapshot(&mut r2, &ctx(11), false, false).unwrap();
    let decision = pr::select_tier_major_stack_decision(&[frontier, upstack], false);
    assert_eq!(decision["kind"], "blocker");
    assert_eq!(decision["blocker"]["kind"], "merge-conflicts");
    assert_eq!(decision["blocker"]["pr"]["number"], 11);

    let mut r_bot = FakeReader::new();
    let ready_bottom = pr::read_snapshot(&mut r_bot, &ctx(20), false, false).unwrap();
    let mut r_up = FakeReader::new();
    r_up.fast_path = ChecksFastPath::Checks(vec![pending("upstack-build")]);
    let pending_up = pr::read_snapshot(&mut r_up, &ctx(21), false, false).unwrap();
    let wait = pr::select_tier_major_stack_decision(&[ready_bottom, pending_up], false);
    assert_eq!(wait["kind"], "waiting");
    assert_eq!(wait["frontier"]["number"], 21);
    assert_eq!(wait["pending"][0]["name"], "upstack-build");

    let mut draft_pending = FakeReader::new();
    draft_pending.facts.is_draft = true;
    draft_pending.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
    let dp = pr::read_snapshot(&mut draft_pending, &ctx(12), false, false).unwrap();
    assert_eq!(pr::classify_pr(&dp, false)["kind"], "waiting");

    let mut draft_settled = FakeReader::new();
    draft_settled.facts.is_draft = true;
    let ds = pr::read_snapshot(&mut draft_settled, &ctx(12), false, false).unwrap();
    let dc = pr::classify_pr(&ds, false);
    assert_eq!(dc["kind"], "blocker");
    assert_eq!(dc["blocker"]["kind"], "merge-gate");
    assert_eq!(dc["blocker"]["reason"], "draft-pr");
}

#[test]
fn watch_pr_policy_queued_stack_cadence_and_deadlines() {
    assert_eq!(
        (
            pr::query_backoff_seconds(1.0, 1),
            pr::query_backoff_seconds(1.0, 2),
            pr::query_backoff_seconds(60.0, 4)
        ),
        (60.0, 120.0, 300.0),
        "query_backoff_seconds must enforce floor 60, doubling, cap 300"
    );

    let opts = default_opts();
    let open_snap = |n: u64| {
        let mut r = FakeReader::new();
        pr::read_snapshot(&mut r, &ctx(n), false, false).unwrap()
    };

    let q = vec![ctx(20), ctx(21), ctx(22)];
    let state = pr::create_queue_state(q.clone(), 0.0);
    let (state, _) = pr::apply_queue_snapshot(state, open_snap(20), 0.0, &opts).unwrap();
    assert_eq!(state.work, Some(pr::QueueWork::WholeStackSweep(vec![ctx(21), ctx(22)])));
    let (state, _) = pr::apply_queue_snapshot(state, open_snap(21), 60.0, &opts).unwrap();
    assert_eq!(state.work, Some(pr::QueueWork::WholeStackSweep(vec![ctx(22)])));

    let q2 = vec![ctx(30), ctx(31)];
    let state = pr::create_queue_state(q2, 0.0);
    let (state, done1) = pr::apply_queue_snapshot(state, open_snap(30), 0.0, &opts).unwrap();
    assert!(done1.is_none());
    let (state, done2) = pr::apply_queue_snapshot(state, open_snap(31), 5.0, &opts).unwrap();
    let rows = done2.unwrap();
    assert_eq!(rows.iter().map(|r| r["context"]["number"].as_u64().unwrap()).collect::<Vec<_>>(), vec![30, 31]);
    assert_eq!(state.next_sweep_at, 305.0);

    let timeline = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    struct SharedClock {
        now: f64,
        sleeps: usize,
        stop_at: usize,
        stop_msg: &'static str,
        timeline: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    }
    impl WatchClock for SharedClock {
        fn now(&self) -> f64 { self.now }
        fn observed_at(&self) -> String { "2026-07-26T00:00:00.000Z".into() }
        fn sleep(&mut self, s: f64) -> Result<(), String> {
            self.timeline.borrow_mut().push("sleep".into());
            self.now += s;
            self.sleeps += 1;
            if self.sleeps == self.stop_at { return Err(self.stop_msg.into()); }
            Ok(())
        }
    }
    struct TimelineReader {
        base: FakeReader,
        fail_pr: u64,
        fail_next: bool,
        timeline: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    }
    impl GitHubReader for TimelineReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.base.origin_repo() }
        fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.base.current_pr(n) }
        fn pull_request(&mut self, pr: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
            if pr.number == self.fail_pr && self.fail_next {
                self.fail_next = false;
                self.timeline.borrow_mut().push(format!("fail:{}", pr.number));
                return Err(QueryFailure { kind: "command-exit".into(), retryable: true, detail: "rate limited".into(), code: Some(1), raw_value: None });
            }
            self.timeline.borrow_mut().push(format!("read:{}", pr.number));
            self.base.pull_request(pr)
        }
        fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.base.open_pull_requests(r) }
        fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> { self.base.checks_fast_path(c) }
        fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.base.check_rollup_page(c, a) }
        fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.base.review_thread_page(c, a) }
        fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.base.commit_rollups(c) }
    }

    let mut tr = TimelineReader { base: FakeReader::new(), fail_pr: 21, fail_next: true, timeline: timeline.clone() };
    let mut tc = SharedClock { now: 0.0, sleeps: 0, stop_at: 2, stop_msg: "stop after resume proof", timeline: timeline.clone() };
    let tl_emit = timeline.clone();
    let res = pr::run_queued(&mut tr, &mut tc, &mut |v| {
        tl_emit.borrow_mut().push(format!("emit:{}", v["kind"].as_str().unwrap_or("")));
    }, &[ctx(20), ctx(21), ctx(22)], &opts);
    assert_eq!(res.unwrap_err(), "stop after resume proof");
    assert_eq!(
        *timeline.borrow(),
        vec!["emit:QUEUE","read:20","fail:21","emit:RETRY","sleep","read:21","read:22","emit:STATUS","emit:WAITING","sleep"]
    );

    let tl2 = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    struct AdvanceReader {
        base: FakeReader,
        reads: BTreeMap<u64, usize>,
        timeline: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    }
    impl GitHubReader for AdvanceReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.base.origin_repo() }
        fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.base.current_pr(n) }
        fn pull_request(&mut self, pr: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
            self.timeline.borrow_mut().push(format!("read:{}", pr.number));
            let mut f = self.base.pull_request(pr)?;
            let count = self.reads.entry(pr.number).or_insert(0);
            *count += 1;
            if pr.number == 40 && *count > 1 {
                f.state = "MERGED".into();
                f.merged_at = Some("2026-07-26T00:00:00Z".into());
            }
            Ok(f)
        }
        fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.base.open_pull_requests(r) }
        fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> { self.base.checks_fast_path(c) }
        fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.base.check_rollup_page(c, a) }
        fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.base.review_thread_page(c, a) }
        fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.base.commit_rollups(c) }
    }
    let mut ar = AdvanceReader { base: FakeReader::new(), reads: BTreeMap::new(), timeline: tl2.clone() };
    let mut ac = SharedClock { now: 0.0, sleeps: 0, stop_at: 2, stop_msg: "stop after advance proof", timeline: tl2.clone() };
    let tl2_emit = tl2.clone();
    let res = pr::run_queued(&mut ar, &mut ac, &mut |v| {
        tl2_emit.borrow_mut().push(format!("emit:{}", v["kind"].as_str().unwrap_or("")));
    }, &[ctx(40), ctx(41)], &opts);
    assert_eq!(res.unwrap_err(), "stop after advance proof");
    let events = tl2.borrow();
    let first_sleep = events.iter().position(|e| e == "sleep").unwrap();
    assert_eq!(&events[first_sleep..first_sleep + 5], &["sleep", "read:40", "emit:ADVANCE", "read:41", "emit:WAITING"]);

    let q50 = pr::create_queue_state(vec![ctx(50)], 0.0);
    let (q50, _) = pr::apply_queue_snapshot(q50, open_snap(50), 0.0, &opts).unwrap();
    let e1 = pr::evaluate_queue(&q50, 0.0, &opts);
    assert_eq!((e1["kind"].as_str(), e1["emit"].as_bool()), (Some("waiting"), Some(true)));
    let mut q50_after = q50.clone();
    q50_after.frontier = Some(ctx(50));
    q50_after.last_wait_key = e1["lastWaitKey"].as_str().map(str::to_owned);
    let e2 = pr::evaluate_queue(&q50_after, 10.0, &opts);
    assert_eq!((e2["kind"].as_str(), e2["emit"].as_bool()), (Some("waiting"), Some(false)));
    let planned = pr::plan_queue(q50_after, 300.0);
    assert!(matches!(planned.work, Some(pr::QueueWork::WholeStackSweep(_))));

    struct AlwaysFailReader(FakeReader);
    impl GitHubReader for AlwaysFailReader {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.0.origin_repo() }
        fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.0.current_pr(n) }
        fn pull_request(&mut self, _: &PrContext) -> Result<PullRequestFacts, QueryFailure> {
            Err(QueryFailure { kind: "command-exit".into(), retryable: true, detail: "temporary failure".into(), code: Some(1), raw_value: None })
        }
        fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.0.open_pull_requests(r) }
        fn checks_fast_path(&mut self, c: &PrContext) -> Result<ChecksFastPath, QueryFailure> { self.0.checks_fast_path(c) }
        fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.0.check_rollup_page(c, a) }
        fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.0.review_thread_page(c, a) }
        fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.0.commit_rollups(c) }
    }
    let capped_opts = PollingOptions { interval: 60.0, timeout: 5.0, ..opts.clone() };
    for mode in ["single", "queued-stack", "query-retry"] {
        let mut clock = FakeClock::stepping(None, "");
        let verdict = if mode == "queued-stack" {
            let mut r = FakeReader::new();
            r.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
            pr::run_queued(&mut r, &mut clock, &mut |_| {}, &[ctx(1)], &capped_opts).unwrap()
        } else if mode == "query-retry" {
            let mut r = AlwaysFailReader(FakeReader::new());
            pr::run_simple(&mut r, &mut clock, &mut |_| {}, &[ctx(1)], "single", false, &capped_opts).unwrap()
        } else {
            let mut r = FakeReader::new();
            r.fast_path = ChecksFastPath::Checks(vec![pending("ci")]);
            pr::run_simple(&mut r, &mut clock, &mut |_| {}, &[ctx(1)], "single", false, &capped_opts).unwrap()
        };
        assert_eq!(verdict["kind"], "TIMEOUT", "mode {mode} must time out at deadline");
        assert_eq!(clock.sleeps, vec![5.0], "mode {mode} must cap sleep at remaining deadline");
        assert_eq!(clock.now, 5.0);
    }

    struct PendingThenPassed {
        base: FakeReader,
        reads: usize,
    }
    impl GitHubReader for PendingThenPassed {
        fn origin_repo(&mut self) -> Result<Option<Repository>, QueryFailure> { self.base.origin_repo() }
        fn current_pr(&mut self, n: Option<u64>) -> Result<PrContext, QueryFailure> { self.base.current_pr(n) }
        fn pull_request(&mut self, c: &PrContext) -> Result<PullRequestFacts, QueryFailure> { self.base.pull_request(c) }
        fn open_pull_requests(&mut self, r: &Repository) -> Result<Vec<OpenPullRequest>, QueryFailure> { self.base.open_pull_requests(r) }
        fn checks_fast_path(&mut self, _: &PrContext) -> Result<ChecksFastPath, QueryFailure> {
            self.reads += 1;
            Ok(ChecksFastPath::Checks(vec![if self.reads == 1 { pending("ci") } else { passing("ci") }]))
        }
        fn check_rollup_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<RollupPage, QueryFailure> { self.base.check_rollup_page(c, a) }
        fn review_thread_page(&mut self, c: &PrContext, a: Option<&str>) -> Result<ReviewThreadPage, QueryFailure> { self.base.review_thread_page(c, a) }
        fn commit_rollups(&mut self, c: &PrContext) -> Result<Vec<CommitRollup>, QueryFailure> { self.base.commit_rollups(c) }
    }
    let mut r = PendingThenPassed { base: FakeReader::new(), reads: 0 };
    let mut clock = FakeClock::stepping(None, "");
    let verdict = pr::run_simple(
        &mut r,
        &mut clock,
        &mut |_| {},
        &[ctx(1)],
        "single",
        false,
        &PollingOptions { interval: 60.0, timeout: 0.0, ..opts },
    )
    .unwrap();
    assert_eq!(verdict["kind"], "READY");
    assert_eq!(clock.sleeps, vec![60.0]);
}
