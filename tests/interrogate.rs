mod common;

use axiom::{base::{self, events, proc}, engine::{lanes::{self, Confidence, Lane, LaneFinding, ReviewInput, ReviewPacket}, policy}, orch};
use serde_json::{json, Value};
use std::{fs, path::Path};

#[test]
fn review_without_restated_intent_records_the_skipped_lane() {
    let root = common::temp();
    let models = policy::Models::default();
    let input = ReviewInput {
        home: root.path(), repo: root.path(), store: root.path(), unit: "unit",
        author: base::Family::Anthropic, core_model: "opus", models: &models,
        packet: ReviewPacket { intent:"", contract:&[], scope:&[], base_tree:"", verified_tree:"" },
    };
    let result = lanes::run(&input, &[Lane::Adversary]);
    assert!(result.is_err(), "missing intent must prevent the review gate from passing");
    let recorded = events::read_events(root.path(), 0).unwrap();
    assert!(recorded.iter().any(|e| {
        e.kind == "review_lane" && e.data["status"] == "not_run" && e.data["reason"] == "intent missing"
    }), "the unavailable lane must record its reason");
}

#[test]
fn finding_without_command_dropped() {
    let root = common::temp();
    let finding = LaneFinding {
        lane: Lane::Adversary,
        severity: "major".into(),
        location: None,
        command: None,
        output: Some("observed failure".into()),
        expected: Some("pass".into()),
        confidence: Confidence::Inferred,
        text: "Potential issue".into(),
    };
    assert!(
        !lanes::rerun_proof(root.path(), root.path(), &finding).unwrap(),
        "a finding with no reproducer must fail the proof gate"
    );
}

#[test]
fn unavailable_sandbox_leaves_all_requested_lanes_unpassed() {
    let home = common::temp();
    let absent_repo = home.path().join("repo-must-not-be-opened");
    let models = policy::Models::default();
    let input = ReviewInput {
        home: home.path(), repo: &absent_repo, store: home.path(), unit: "unit",
        author: base::Family::Anthropic, core_model: "opus", models: &models,
        packet: ReviewPacket { intent:"verify boundaries", contract:&[], scope:&[], base_tree:"", verified_tree:"" },
    };
    let result = lanes::run_with_probe(
        &input, &[Lane::Adversary, Lane::CommentSicko],
        || Err("fake sandbox failure".into()),
    );
    assert!(matches!(result, Err(error) if error.kind == "sandbox_unavailable"));
    let rows = events::read_events(home.path(), 0).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|e| e.kind == "review_lane"
        && e.data["status"] == "not_run" && e.data["reason"] == "fake sandbox failure"));
    assert!(!absent_repo.exists());
}

#[test]
fn comment_lane_row_snippet_must_match_line() {
    let repo = common::temp();
    fs::write(repo.path().join("lib.rs"), "// actual comment\nfn a() {}\n").unwrap();
    let scope = ["lib.rs".into()];
    assert!(
        matches!(lanes::validate_comment_finding(repo.path(), &scope, "lib.rs:1", "// fabricated"), Err(e) if e.kind == "invalid_comment"),
        "an unrelated snippet cannot authorize deleting a comment"
    );
    assert!(lanes::validate_comment_finding(repo.path(), &scope, "lib.rs:1", "// actual comment").unwrap());
}

#[test]
fn comment_lane_diff_touching_code_refused() {
    let repo = common::temp();
    fs::write(repo.path().join("lib.rs"), "const TEXT: &str = r#\"\n// inside a string\n\"#;\n").unwrap();
    let scope = ["lib.rs".into()];
    assert!(
        matches!(lanes::validate_comment_finding(repo.path(), &scope, "lib.rs:2", "// inside a string"), Err(e) if e.kind == "invalid_comment"),
        "a comment-looking line inside code must not become a deletion"
    );
}

#[test]
fn close_audit_refuses_same_family_record() {
    let store = common::temp();
    fs::write(
        store.path().join("attention.json"),
        r#"{"reviewed_by":"gpt-6.2-astra","core_model":"gpt-6.2-sol","flags":[]}"#,
    ).unwrap();
    assert!(
        matches!(lanes::close_audit(store.path(), store.path()), Err(e) if e.kind == "invalid_audit_record"),
        "a same-family audit cannot satisfy the close gate"
    );
}

#[test]
fn close_audit_refuses_handwritten_cross_family_record() {
    let store = common::temp();
    fs::write(
        store.path().join("attention.json"),
        r#"{"reviewed_by":"opus","core_model":"gpt-6.2-sol","flags":[]}"#,
    ).unwrap();
    assert!(matches!(lanes::close_audit(store.path(), store.path()), Err(e) if e.kind == "invalid_audit_record"),
        "a cross-family label alone must not satisfy the close audit");
}

fn with_fake_seats(name: &str, models: Value, reply: Value, run: impl FnOnce(&Path)) {
    const FIXTURE: &str = "AXIOM_GATE_TEST_ROOT";
    if let Some(root) = std::env::var_os(FIXTURE) {
        run(Path::new(&root));
        return;
    }
    let root = common::temp();
    let root = root.path();
    let home = root.join("home");
    fs::create_dir_all(home.join("settings")).unwrap();
    fs::write(home.join("settings/models.json"), json!({"version":1,"models":models}).to_string()).unwrap();
    let script = root.join("reply.json");
    fs::write(&script, json!([{"match":"", "reply":reply}]).to_string()).unwrap();
    let mut codex = common::fake("fake_codex");
    if name == "read_only_lane_that_changes_tree_fails" {
        let fixture = root.join("fake_codex.py");
        fs::write(&fixture, r#"import json, sys, time
for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request: continue
    if request.get('method') == 'model/list':
        print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'method': 'model/list'}), file=sys.stderr, flush=True)
        time.sleep(2)
        result = {'data': []}
    else:
        result = {'userAgent': 'fake'}
    print(json.dumps({'id': request['id'], 'result': result}), flush=True)
"#).unwrap();
        codex[2] = fixture.to_string_lossy().into_owned();
    }
    codex.extend([format!("--fake-script={}", script.display()),
        format!("--fake-log={}", root.join("codex.jsonl").display())]);
    let fake_claude = root.join("fake_review.py");
    fs::write(&fake_claude, r#"import json, os, pathlib, sys
def arg(name):
    return sys.argv[sys.argv.index(name) + 1]
assert os.environ.get('AXIOM_FAKE_CONFINED') == '1'
assert json.loads(arg('--json-schema'))['type'] == 'object'
assert sys.stdin.buffer.read().strip()
if '--assert-verified-packet' in sys.argv:
    assert arg('--model') == 'opus' and arg('--effort') == 'high'
    assert pathlib.Path('lib.rs').read_text() == '// actual comment\nfn a() {}\n'
    assert not pathlib.Path('undeclared.txt').exists()
    try:
        pathlib.Path('lib.rs').write_text('must not write')
    except OSError:
        pass
    else:
        raise AssertionError('verified blob was writable')
script = next(arg.split('=', 1)[1] for arg in sys.argv if arg.startswith('--fake-script='))
answer = json.loads(pathlib.Path(script).read_text(encoding='utf-8'))[0]['reply']
print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False,
                  'structured_output': answer, 'total_cost_usd': 0.012,
                  'usage': {'input_tokens': 12, 'cache_creation_input_tokens': 3,
                            'cache_read_input_tokens': 7, 'output_tokens': 5}}))
"#).unwrap();
    let mut claude = vec![common::python(), "-I".into(), fake_claude.to_string_lossy().into_owned(),
        format!("--fake-script={}", script.display())];
    if name == "anthropic_seat_with_confined_launcher_uses_verified_packet" {
        claude.push("--assert-verified-packet".into());
    }
    if name == "missing_anthropic_executable_stays_distinct_from_no_confined_launcher" {
        claude[0] = root.join("absent-provider.exe").to_string_lossy().into_owned();
    }
    let output = common::set_home(&mut proc::cmd(std::env::current_exe().unwrap()), &home)
        .args(["--exact", name, "--nocapture"])
        .env(FIXTURE, root)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("AXIOM_CODEX_CMD", json!(codex).to_string())
        .env("FAKE_CODEX_MODELS", "gpt-6.2-astra,gpt-6.2-sol")
        .env("AXIOM_CLAUDE_CMD", json!(claude).to_string())
        .output().unwrap();
    assert!(output.status.success(), "{name}: {}\n{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
}

fn git(repo: &Path, args: &[&str]) {
    let output = proc::cmd("git").current_dir(repo).args(args).output().unwrap();
    assert!(output.status.success(), "git fixture: {}", String::from_utf8_lossy(&output.stderr));
}

fn committed_review(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let store = root.join("store");
    let repo = root.join("repo");
    fs::create_dir_all(store.join("astra")).unwrap();
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("lib.rs"), "// actual comment\nfn a() {}\n").unwrap();
    git(&repo, &["add", "lib.rs"]);
    git(&repo, &["-c", "user.email=fixture@example.invalid", "-c", "user.name=Fixture",
        "-c", "commit.gpgsign=false", "commit", "-qm", "fixture"]);
    fs::write(store.join("astra/plan.json"), r#"{"restated_goal":"verify boundaries"}"#).unwrap();
    let brief = store.join("unit.brief");
    fs::write(&brief, "GOAL build\nSCOPE lib.rs\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nunit\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    let tree = orch::snapshot(&repo, &["lib.rs".into()]);
    orch::append_evidence(&store, "unit", &orch::Evidence {
        kind:"verify".into(), command:"fake checks".into(), exit_code:0,
        commit:tree, ts:axiom::base::now_iso(),
    }).unwrap();
    (store, repo)
}

fn configured_lanes(root: &Path, store: &Path, repo: &Path, lanes: &[Lane]) -> base::Res<Vec<LaneFinding>> {
    let home = root.join("home");
    let models = policy::effective_models(Some(&home), store).unwrap().models;
    let rows = orch::evidence(store, "unit").unwrap();
    let brief = orch::unit_brief(store, "unit").unwrap();
    lanes::run(&ReviewInput {
        home: &home, store, repo, unit: "unit",
        author: base::family_of(&models.core.planning), core_model: &models.core.planning, models: &models,
        packet: ReviewPacket {
            intent: "verify boundaries", contract: &brief.contract, scope: &brief.scope,
            base_tree: "HEAD", verified_tree: &rows.last().unwrap().commit,
        },
    }, lanes)
}

#[test]
fn anthropic_seat_with_confined_launcher_uses_verified_packet() {
    with_fake_seats("anthropic_seat_with_confined_launcher_uses_verified_packet",
        json!({"core":{"planning":"gpt-6.2-sol"}, "reviewer":{"model":"opus","effort":"high"}}),
        json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            fs::write(repo.join("undeclared.txt"), "outside the verified packet").unwrap();
            let result = configured_lanes(root, &store, &repo, &[Lane::Judge]);
            assert!(matches!(result, Ok(ref findings) if findings.is_empty()),
                "a Codex author must reach the independent confined Claude seat: {result:?}");
            assert_eq!(fs::read_to_string(repo.join("lib.rs")).unwrap().replace("\r\n", "\n"),
                "// actual comment\nfn a() {}\n", "the original verified blob must remain unchanged");
            let rows = events::read_events(&store, 0).unwrap();
            assert!(rows.iter().any(|e| e.kind == "review_lane" && e.data["status"] == "completed"
                && e.data["model"] == "opus" && e.data["tree_before"] == e.data["tree_after"]));
            assert!(rows.iter().any(|e| e.data["model"] == "opus" && e.data["call"] == "judge"
                && e.data["input_tokens"] == 22 && e.data["uncached_input_tokens"] == 12
                && e.data["cached_input_tokens"] == 7 && e.data["cache_write_tokens"] == 3
                && e.data["output_tokens"] == 5 && e.data["usd"] == 0.012),
                "the Claude seat must persist its observed usage and cost: {rows:?}");
            assert!(!root.join("codex.jsonl").exists());
        });
}

#[test]
fn seat_without_confined_launcher_is_not_run() {
    with_fake_seats("seat_without_confined_launcher_is_not_run",
        json!({"adversaries":["gemini-4-neon-high", "gpt-6.2-astra"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            assert!(root.join("home/settings/models.json").is_file());
            let result = configured_lanes(root, &store, &repo, &[Lane::Adversary]);
            assert!(matches!(result, Err(ref e) if e.kind == "no_confined_launcher"),
                "an unsupported launcher must fail the lane even if another seat completes: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            assert!(rows.iter().any(|event| event.kind == "review_lane"
                && event.data["model"] == "gemini-4-neon-high" && event.data["status"] == "not_run"
                && event.data["error_kind"] == "no_confined_launcher"),
                "an unsupported launcher must record its own not-run reason: {rows:?}");
            assert!(rows.iter().any(|e| e.data["model"] == "gpt-6.2-astra" && e.data["status"] == "completed"));
        });
}

#[test]
fn missing_anthropic_executable_stays_distinct_from_no_confined_launcher() {
    with_fake_seats("missing_anthropic_executable_stays_distinct_from_no_confined_launcher",
        json!({"adversaries":["opus", "gpt-6.2-astra"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            let result = configured_lanes(root, &store, &repo, &[Lane::Adversary]);
            assert!(result.is_ok(), "an absent Claude executable must not prevent a different available seat from completing: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            assert!(rows.iter().any(|event| event.kind == "review_lane"
                && event.data["model"] == "opus" && event.data["status"] == "not_run"
                && event.data["error_kind"] == "not_installed"
                && event.data["reason"] == "provider executable is not installed"),
                "a missing Claude executable must record the managed launcher's missing-CLI reason: {rows:?}");
        });
}

#[test]
fn panel_alias_entry_counts_toward_fan_out() {
    with_fake_seats("panel_alias_entry_counts_toward_fan_out",
        json!({"core":{"planning":"gpt-6.2-sol","effort":"xhigh"},"reviewer":{"model":"sonnet","effort":"low"},
            "adversaries":["auto","gpt-6.2-sol"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            let result = configured_lanes(root, &store, &repo, &[Lane::Adversary]);
            assert!(result.is_ok(), "the explicit and inherited seats must run: {result:?}");
            let completed: Vec<_> = events::read_events(&store, 0).unwrap().into_iter()
                .filter(|event| event.kind == "review_lane" && event.data["status"] == "completed")
                .collect();
            assert_eq!(completed.len(), 2, "an inherited seat must count as a separate completed run");
            assert!(completed.iter().any(|event| event.data["alias"] == "auto"
                && event.data["model"] == "gpt-6.2-sol"));
            let log = fs::read_to_string(root.join("codex.jsonl")).unwrap();
            let efforts: Vec<_> = log.lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|row| row["method"] == "turn/start").map(|row| row["params"]["effort"].clone()).collect();
            assert_eq!(efforts, ["xhigh", "low"], "inherited and explicit seats must send their resolved effort");
        });
}

#[test]
fn findings_merged_by_failure_signature() {
    let exe = std::env::current_exe().unwrap();
    let first = json!({"lane":"adversary","location":"lib.rs:1","severity":"major",
        "command":json!([exe,"--exact","fake_proof_child","--nocapture"]).to_string(),
        "output":"fixture assertion failed","expected":"success","confidence":"inferred","text":"same fault"});
    let mut second = first.clone();
    second["location"] = json!("lib.rs:2");
    with_fake_seats("findings_merged_by_failure_signature",
        json!({"adversaries":["gpt-6.2-astra"]}), json!({"findings":[first, second]}), |root| {
            let (store, repo) = committed_review(root);
            fs::write(repo.join("proof-case.txt"), "read-only fixture").unwrap();
            let result = configured_lanes(root, &store, &repo, &[Lane::Adversary]);
            assert!(matches!(result, Ok(ref findings) if findings.len() == 1),
                "confirmed reports of one failure must share one merged entry: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            let kept = rows.iter().find(|event| event.data["status"] == "completed").unwrap();
            assert_eq!(kept.data["kept"].as_array().unwrap().len(), 2, "both reports must retain provenance");
        });
}

#[test]
fn comment_lane_runs_read_only_and_flags_become_findings() {
    let row = json!({"file":"lib.rs","line":1,"snippet":"// actual comment",
        "verdict":"MUST KILL","directive":"Remove the redundant restatement"});
    with_fake_seats("comment_lane_runs_read_only_and_flags_become_findings",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}), json!({"comments":[row]}), |root| {
            let (store, repo) = committed_review(root);
            let result = configured_lanes(root, &store, &repo, &[Lane::CommentSicko]);
            assert!(matches!(result, Ok(ref findings) if findings.len() == 1
                && findings[0].location.as_deref() == Some("lib.rs:1")),
                "a verified comment flag must become a finding: {result:?}");
            assert_eq!(fs::read_to_string(repo.join("lib.rs")).unwrap(), "// actual comment\nfn a() {}\n");
        });
}

#[test]
fn constraint_comment_finding_without_in_scope_encoding_refused() {
    let row = json!({"file":"lib.rs","line":1,"snippet":"// do not remove this constraint",
        "verdict":"MUST KILL","directive":"remove the constraint"});
    with_fake_seats("constraint_comment_finding_without_in_scope_encoding_refused",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}),
        json!({"comments":[row]}), |root| {
            let (store, repo) = committed_review(root);
            fs::write(repo.join("lib.rs"), "// do not remove this constraint\nfn a() {}\n").unwrap();
            let tree = orch::snapshot(&repo, &["lib.rs".into()]);
            orch::append_evidence(&store, "unit", &orch::Evidence {
                kind:"verify".into(), command:"fixture check".into(), exit_code:0,
                commit:tree, ts:axiom::base::now_iso(),
            }).unwrap();
            let result = configured_lanes(root, &store, &repo, &[Lane::CommentSicko]);
            assert!(matches!(result, Err(ref error) if error.kind == "invalid_comment"
                && error.message.contains("encoding")),
                "a constraint comment requires an in-scope encoding: {result:?}");
        });
}

#[test]
fn unit_adding_comments_gets_comment_review() {
    let row = json!({"file":"lib.rs","line":1,"snippet":"// extra explanation",
        "verdict":"MUST KILL","directive":"Remove the redundant restatement"});
    with_fake_seats("unit_adding_comments_gets_comment_review",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}), json!({"comments":[row]}), |root| {
            let (store, repo) = committed_review(root);
            fs::write(repo.join("lib.rs"), "// extra explanation\n// actual comment\nfn a() {}\n").unwrap();
            let home = root.join("home");
            let models = policy::effective_models(Some(&home), &store).unwrap().models;
            let scope = ["lib.rs".to_owned()];
            let tree = orch::snapshot(&repo, &scope);
            orch::append_evidence(&store, "unit", &orch::Evidence {
                kind:"verify".into(), command:"fixture check".into(), exit_code:0,
                commit:tree.clone(), ts:base::now_iso(),
            }).unwrap();
            let result = lanes::run(&ReviewInput {
                home: &home, store: &store, repo: &repo, unit:"unit",
                author: base::Family::Anthropic, core_model: "opus", models: &models,
                packet: ReviewPacket {
                    intent: "verify intent", scope: &scope, contract:&[], base_tree:"HEAD", verified_tree:&tree,
                },
            }, &[]);
            assert!(matches!(result, Ok(ref findings) if findings.len() == 1 && findings[0].lane == Lane::CommentSicko),
                "added comments must select a fresh comment review on the verified diff: {result:?}");
        });
}

#[test]
fn lane_refuses_tree_without_current_verified_receipt() {
    with_fake_seats("lane_refuses_tree_without_current_verified_receipt",
        json!({"adversaries":["gpt-6.2-astra"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            fs::write(repo.join("lib.rs"), "fn changed() {}\n").unwrap();
            let home = root.join("home");
            let models = policy::effective_models(Some(&home), &store).unwrap().models;
            let scope = ["lib.rs".to_owned()];
            let tree = orch::snapshot(&repo, &scope);
            let result = lanes::run(&ReviewInput {
                home: &home, store: &store, repo: &repo, unit:"unit",
                author: base::Family::Anthropic, core_model: "opus", models: &models,
                packet: ReviewPacket {
                    intent: "verify intent", scope: &scope, contract:&[], base_tree:"HEAD", verified_tree:&tree,
                },
            }, &[Lane::Adversary, Lane::Judge]);
            assert!(matches!(result, Err(ref error) if error.kind == "no_review_tree") && !root.join("codex.jsonl").exists(),
                "a matching snapshot without successful verify evidence must refuse before launching: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            for lane in ["adversary", "judge"] {
                assert!(rows.iter().any(|e| e.kind == "review_lane" && e.data["lane"] == lane
                    && e.data["status"] == "not_run" && e.data["error_kind"] == "no_review_tree"),
                    "missing verified evidence must record why {lane} did not run: {rows:?}");
            }
        });
}

#[test]
fn unknown_review_author_never_satisfies_an_independence_gate() {
    with_fake_seats("unknown_review_author_never_satisfies_an_independence_gate",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            let home = root.join("home");
            let models = policy::effective_models(Some(&home), &store).unwrap().models;
            let scope = ["lib.rs".to_owned()];
            let tree = orch::snapshot(&repo, &scope);
            let result = lanes::run(&ReviewInput {
                home: &home, store: &store, repo: &repo, unit:"unit",
                author: base::Family::Unknown, core_model: "opus", models: &models,
                packet: ReviewPacket {
                    intent: "verify intent", scope: &scope, contract:&[], base_tree:"HEAD", verified_tree:&tree,
                },
            }, &[Lane::Judge]);
            assert!(matches!(result, Err(ref error) if error.kind == "unknown_family")
                && !root.join("codex.jsonl").exists(),
                "an unknown author cannot establish an independent judge: {result:?}");
        });
}

#[test]
fn read_only_lane_that_changes_tree_fails() {
    with_fake_seats("read_only_lane_that_changes_tree_fails",
        json!({"adversaries":["gpt-6.2-astra"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            let log = root.join("codex.jsonl");
            let result = std::thread::scope(|scope| {
                let (running, finished) = std::sync::mpsc::channel::<()>();
                let reviewed_repo = &repo;
                let writer = scope.spawn(move || {
                    loop {
                        if fs::read_to_string(&log).is_ok_and(|text| text.contains("model/list")) {
                            fs::write(reviewed_repo.join("lib.rs"), "fn concurrently_changed() {}\n").unwrap();
                            return true;
                        }
                        if !matches!(finished.recv_timeout(std::time::Duration::from_millis(10)),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout))
                        {
                            return false;
                        }
                    }
                });
                let result = configured_lanes(root, &store, &repo, &[Lane::Adversary]);
                drop(running);
                assert!(writer.join().unwrap(), "the fixture never reached model/list: {result:?}");
                result
            });
            assert!(matches!(result, Err(ref error) if error.kind == "review_tree_changed"),
                "a tree change during a lane must discard its output: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            assert!(rows.iter().any(|event| event.kind == "review_lane" && event.data["status"] == "failed"
                && event.data["error_kind"] == "review_tree_changed"),
                "the lane event must preserve the named tree failure");
        });
}

#[test]
fn blast_radius_requires_rerun_backed_safety_fact() {
    with_fake_seats("blast_radius_requires_rerun_backed_safety_fact",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}), json!({"findings":[]}), |root| {
            let (store, repo) = committed_review(root);
            let result = configured_lanes(root, &store, &repo, &[Lane::BlastRadius, Lane::Judge]);
            assert!(matches!(result, Err(ref error) if error.kind == "blast_radius_unproven"),
                "an empty report must not establish blast-radius safety: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            assert!(rows.iter().any(|e| e.kind == "review_lane" && e.data["lane"] == "judge"
                && e.data["status"] == "not_run" && e.data["error_kind"] == "blast_radius_unproven"),
                "a failed blast-radius review must record why the pending judge did not run: {rows:?}");
        });
}

#[test]
fn blast_radius_records_rerun_for_out_of_scope_dependent() {
    let exe = std::env::current_exe().unwrap();
    let safety = json!({"lane":"blast_radius","severity":"cleared","location":"src/client.rs:1",
        "command":json!([exe,"--exact","fake_safety_child","--nocapture"]).to_string(),
        "output":"dependent fixture passes","expected":"dependent fixture passes",
        "confidence":"inferred","text":"the caller ran successfully"});
    with_fake_seats("blast_radius_records_rerun_for_out_of_scope_dependent",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}), json!({"findings":[safety]}), |root| {
            let (store, repo) = committed_review(root);
            fs::create_dir(repo.join("src")).unwrap();
            fs::write(repo.join("src/client.rs"), "fn call() { super::a(); }\n").unwrap();
            fs::write(repo.join("lib.rs"), "// actual comment\npub fn a() {}\n").unwrap();
            fs::write(repo.join("safety-fact.txt"), "dependent can call the changed API").unwrap();
            let tree = orch::snapshot(&repo, &["lib.rs".into()]);
            orch::append_evidence(&store, "unit", &orch::Evidence {
                kind:"verify".into(), command:"fixture check".into(), exit_code:0,
                commit:tree, ts:base::now_iso(),
            }).unwrap();
            let result = configured_lanes(root, &store, &repo, &[Lane::BlastRadius]);
            assert!(matches!(result, Ok(ref findings) if findings.is_empty()),
                "a successful sandboxed dependent check must clear the known dependent: {result:?}");
            let events = events::read_events(&store, 0).unwrap();
            let completed = events.iter().find(|event| event.data["status"] == "completed").unwrap();
            assert_eq!(completed.data["pack"]["out_of_scope_dependents"], json!([["src/client.rs",["a"]]]));
            assert_eq!(completed.data["kept"][0]["safety_fact"]["location"], "src/client.rs:1");
        });
}

#[test]
fn blast_radius_proof_error_records_pending_judge() {
    let safety = json!({"lane":"blast_radius","severity":"cleared","location":null,
        "command":r#"["./absent-reproducer"]"#,"output":null,"expected":"safety confirmed",
        "confidence":"inferred","text":"proposed safety check"});
    with_fake_seats("blast_radius_proof_error_records_pending_judge",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}), json!({"findings":[safety]}), |root| {
            let (store, repo) = committed_review(root);
            let result = configured_lanes(root, &store, &repo, &[Lane::BlastRadius, Lane::Judge]);
            assert!(matches!(result, Err(ref error) if error.kind == "io"),
                "failure to resolve a safety reproducer must fail closed: {result:?}");
            let rows = events::read_events(&store, 0).unwrap();
            assert!(rows.iter().any(|e| e.kind == "review_lane" && e.data["lane"] == "blast_radius"
                && e.data["status"] == "failed" && e.data["error_kind"] == "io")
                && rows.iter().any(|e| e.kind == "review_lane" && e.data["lane"] == "judge"
                    && e.data["status"] == "not_run" && e.data["error_kind"] == "io"),
                "a safety proof IO failure must record the failed lane and pending judge: {rows:?}");
        });
}

#[test]
fn fake_safety_child() {
    let Ok(fact) = fs::read_to_string("safety-fact.txt") else { return; };
    assert_eq!(fact, "dependent can call the changed API");
    eprintln!("dependent fixture passes");
}

#[test]
fn close_audit_adds_rows_for_unlogged_waivers() {
    with_fake_seats("close_audit_adds_rows_for_unlogged_waivers",
        json!({"cross_judge_pool":["gpt-6.2-astra"]}),
        json!({"flags":[{"row":2,"event":null,"why":"inspect recovered waiver"}]}), |root| {
            let store = root.join("store");
            fs::create_dir(&store).unwrap();
            let waiver = events::append_event(&store, "waive", None, Some("unit"), json!({"finding":1})).unwrap();
            let home = root.join("caller-home");
            let settings = home.join("settings");
            fs::create_dir_all(&settings).unwrap();
            fs::rename(root.join("home/settings/models.json"), settings.join("models.json")).unwrap();
            fs::write(root.join("home/settings/models.json"), "malformed ambient configuration").unwrap();
            let first = lanes::close_audit(&home, &store);
            assert!(first.is_ok(), "an audit must recover the unlogged waiver before resolving row 2: {first:?}");
            let first = first.unwrap();
            let path = store.join("decisions.tsv");
            assert_eq!(fs::read_to_string(&path).unwrap().matches(&format!("event:{}", waiver.seq)).count(), 1);
            fs::remove_file(store.join("attention.json")).unwrap();
            assert_eq!(lanes::close_audit(&home, &store).unwrap(), first,
                "restart after the completed event must recover the same audit");
            events::append_event(&store, "waive", None, Some("unit"), json!({"finding":2})).unwrap();
            let second = lanes::close_audit(&home, &store).unwrap();
            assert_ne!(second["trail_digest"], first["trail_digest"], "a new decision must invalidate close attention");
            fs::create_dir(store.join("receipts")).unwrap();
            fs::write(store.join("receipts/runs.jsonl"), "{}\n").unwrap();
            let third = lanes::close_audit(&home, &store).unwrap();
            assert_ne!(third["trail_digest"], second["trail_digest"], "a changed receipt must invalidate close attention");
            let rows = fs::read_to_string(path).unwrap();
            assert_eq!(rows.lines().count(), 3, "audit retries must recover each waiver once");
        });
}

#[test]
fn sandbox_rerun_requires_matching_failure_and_preserves_the_tree() {
    let repo = common::temp();
    let store = common::temp();
    let git = |args: &[&str]| {
        let output = axiom::base::proc::cmd("git").args(args).current_dir(repo.path()).output().unwrap();
        assert!(output.status.success(), "git fixture: {}", String::from_utf8_lossy(&output.stderr));
    };
    git(&["init", "-q"]);
    fs::write(repo.path().join("proof-case.txt"), "read-only fixture").unwrap();
    git(&["add", "proof-case.txt"]);
    git(&["-c", "user.email=fixture@example.invalid", "-c", "user.name=Fixture",
        "-c", "commit.gpgsign=false", "commit", "-qm", "fixture"]);
    let exe = std::env::current_exe().unwrap();
    let command = serde_json::to_string(&[
        exe.to_str().unwrap(), "--exact", "fake_proof_child", "--nocapture",
    ]).unwrap();
    let mut f = LaneFinding {
        lane: Lane::Adversary, severity: "major".into(),
        location: Some("proof-case.txt:1".into()),
        command: Some(command), output: Some("fixture assertion failed".into()),
        expected: Some("success".into()), confidence: Confidence::Inferred,
        text: "read-only fixture".into(),
    };
    let proof = lanes::rerun_proof(store.path(), repo.path(), &f);
    assert!(matches!(proof, Ok(true)), "sandbox must reproduce the failure: {proof:?}");
    assert_eq!(fs::read_to_string(repo.path().join("proof-case.txt")).unwrap(), "read-only fixture");
    f.output = Some("different assertion failed".into());
    assert!(!lanes::rerun_proof(store.path(), repo.path(), &f).unwrap(),
        "a different failing assertion is not the claimed reproduction");
}

#[test]
fn fake_proof_child() {
    let Ok(text) = fs::read_to_string("proof-case.txt") else { return; };
    assert_eq!(text, "read-only fixture");
    assert!(fs::write("proof-case.txt", "unexpected write").is_err());
    eprintln!("fixture assertion failed");
    std::process::exit(38);
}

#[test]
fn sandbox_proof_stops_timed_out_child() {
    let root = common::temp();
    let (store, repo) = committed_review(root.path());
    fs::write(repo.join("slow-proof-case.txt"), "enable finite fixture").unwrap();
    let exe = std::env::current_exe().unwrap();
    let proof = LaneFinding {
        lane: Lane::Adversary, severity: "major".into(), location: Some("lib.rs:1".into()),
        command: Some(json!([exe, "--exact", "fake_slow_proof_child", "--nocapture"]).to_string()),
        output: Some("fixture failed".into()), expected: Some("passed".into()),
        confidence: Confidence::Inferred, text: "finite slow child".into(),
    };
    let result = lanes::rerun_proof_with_timeout(&store, &repo, &proof, std::time::Duration::from_millis(200));
    assert!(matches!(result, Err(ref error) if error.kind == "proof_timeout"),
        "a reproducer exceeding its deadline must fail with proof_timeout: {result:?}");
}

#[test]
fn failure_signature_normalizes_addresses_numbers_and_temporary_paths() {
    let root = common::temp();
    let (store, repo) = committed_review(root.path());
    fs::write(repo.join("volatile-proof-case.txt"), "enable fixture").unwrap();
    let exe = std::env::current_exe().unwrap();
    let finding = LaneFinding {
        lane: Lane::Adversary, severity: "major".into(), location: Some("lib.rs:1".into()),
        command: Some(json!([exe, "--exact", "fake_volatile_proof_child", "--nocapture"]).to_string()),
        output: Some("lib.rs:1 assertion failed for request 99 address 0xABCD commit 1234abcd5678ef90 at /tmp/other-proof/file.log".into()),
        expected: Some("passed".into()), confidence: Confidence::Inferred, text: "volatile failure details".into(),
    };
    let proof = lanes::rerun_proof(&store, &repo, &finding);
    assert!(matches!(proof, Ok(true)), "volatile request, address, commit and temp path must not hide a reproduced assertion: {proof:?}");
}

#[test]
fn fake_volatile_proof_child() {
    if !Path::new("volatile-proof-case.txt").is_file() { return; }
    eprintln!(r"lib.rs:1 assertion failed for request 7 address 0xFE4D commit abcd1234ef906789 at C:\Users\fixture\AppData\Local\Temp\x\file.log");
    std::process::exit(38);
}

#[test]
fn fake_slow_proof_child() {
    if !Path::new("slow-proof-case.txt").is_file() { return; }
    std::thread::sleep(std::time::Duration::from_secs(2));
    eprintln!("fixture failed");
    std::process::exit(38);
}
