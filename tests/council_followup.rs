use axiom::{engine::budgets::{self, Role}, seams::{self, ClaudeRequest}, usage::pools};
use serde_json::json;
use std::{fs, path::Path, time::Duration};

mod common;

#[test]
fn council_requires_an_installed_domain() {
    if !common::in_isolated_member_home() {
        return;
    }
    let temp = common::temp();
    let offline = axiom::base::Failure::new("fixture_offline", "no fake reply");
    let bridge = axiom::bridge::Bridge::new(axiom::bridge::Config {
        data_home: Some(temp.path().to_owned()),
        codex: Err(offline.clone()),
        wsl: None,
        on_windows: cfg!(windows),
    })
    .with_council(axiom::council::Setup::new(Err(offline.clone()), Err(offline)));
    for action in ["program", "run", "rule"] {
        let reply = axiom::bridge::call(&bridge, "council", &json!({
            "action": action, "project": "domain", "cwd": temp.path(), "brief": "fixture"
        }));
        assert_eq!(
            reply["structuredContent"]["error"]["kind"],
            "domain_missing",
            "council {action} must require the installed domain"
        );
    }
    assert!(!temp.path().join("orchestrate").exists());
}

#[test]
fn bridge_orch_policy_reaches_the_upper_dispatcher() {
    axiom::cli::compose::compose();
    let temp = common::temp();
    let bridge = axiom::bridge::Bridge::new(axiom::bridge::Config {
        data_home: Some(temp.path().to_owned()),
        codex: Err(axiom::base::Failure::new("fixture_offline", "no fake reply")),
        wsl: None,
        on_windows: cfg!(windows),
    });
    let reply = axiom::bridge::call(&bridge, "orch", &json!({
        "project": "policy", "args": ["policy", "show"]
    }));
    assert_eq!(
        reply["structuredContent"]["status"], "completed",
        "policy show must reach the upper dispatcher: {reply}"
    );
    let policy: serde_json::Value = serde_json::from_str(
        reply["structuredContent"]["stdout"].as_str().unwrap()
    ).unwrap();
    assert!(policy["dual_core"].is_boolean());
}

#[test]
fn gemini_council_seat_defaults_to_neon_xhigh() {
    assert_eq!(axiom::council::ARGON_MODEL, "gemini-4-neon-xhigh",
        "the argon seat must default to the Neon XHigh model");
}

#[test]
fn a_configured_agy_command_does_not_opt_the_council_in() {
    if !common::in_isolated_member_home() {
        return;
    }
    std::env::set_var(axiom::council::ENV, "1");
    std::env::remove_var("AXIOM_COUNCIL_GEMINI_TRANSPORT");
    let setup = axiom::council::Setup::from_env().unwrap().unwrap();
    assert!(
        setup.argon.is_err(),
        "the command override alone must not enable personal agy"
    );
    std::env::set_var("AXIOM_COUNCIL_GEMINI_TRANSPORT", "agy");
    let setup = axiom::council::Setup::from_env().unwrap().unwrap();
    assert!(setup.argon.is_ok(), "explicit agy opt-in must keep the configured command");
}

#[test]
fn member_files_stay_under_line_limit() {
    fn check(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                check(&entry.unwrap().path());
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            assert!(lines <= 1000, "member source exceeds 1000 lines: {} ({lines})", path.display());
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/council");
    check(&root.join("member.rs"));
    let children = root.join("member");
    assert!(children.is_dir(), "member implementation must be split into child modules");
    check(&children);
}

#[test]
fn compose_installs_claude_adapter_and_preserves_unknown_counts() {
    let temp = tempfile::tempdir().unwrap();
    let fake = temp.path().join("member.py");
    fs::write(&fake, r#"import json
print(json.dumps({"type": "result", "result": '{"answer":"ok"}'}))
"#).unwrap();
    axiom::cli::compose::compose();
    axiom::cli::compose::compose();
    let seam = seams::claude_call();
    assert!(seam.is_ok(), "compose must install the council Claude adapter");
    let seam = seam.unwrap();
    let request = ClaudeRequest {
        command: vec![std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python3".into()), "-I".into(), fake.to_string_lossy().into_owned()],
        model: "claude-fable-5-2".into(),
        prompt: "Return a JSON answer".into(),
        cwd: temp.path().to_owned(),
        config_home: temp.path().to_owned(),
        data_home: temp.path().to_owned(),
        schema: json!({"type":"object", "required":["answer"]}),
        timeout: Duration::from_secs(15),
    };
    let (value, usage) = seam.call(&request).unwrap();
    assert_eq!(value, json!({"answer":"ok"}));
    assert_eq!(usage.model, request.model);
    assert_eq!((usage.input_tokens, usage.output_tokens, usage.usd), (None, None, None));
    fs::write(&fake, r#"import json
print(json.dumps({"type": "result", "result": '{"answer":"ok"}', "usage": {"input_tokens": 0, "output_tokens": 0}}))
"#).unwrap();
    let (_, usage) = seam.call(&request).unwrap();
    assert_eq!((usage.input_tokens, usage.output_tokens), (Some(0), Some(0)), "reported zero is not unknown");
}

#[test]
fn isolated_budget_records_do_not_write_live_ledgers() {
    let store = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let isolated = tempfile::tempdir().unwrap();
    let (store, home, isolated) = (store.path(), home.path(), isolated.path());
    let model = "gemini-4-argon-high";
    budgets::record_model(store, home, Role::Reviewer, model, Some(0.5), 10, 2, "live").unwrap();
    let record = budgets::record_model_in(isolated, Role::Reviewer, model, None, 20, 3, "isolated");
    assert!(record.is_ok(), "record_model_in must write to the explicit role and pool ledger root");
    assert_eq!(budgets::spent(store, Role::Reviewer).unwrap().usd, 0.5);
    assert!(!budgets::spent(store, Role::Reviewer).unwrap().unknown);
    assert!(budgets::spent_in(store, isolated, Role::Reviewer).unwrap().unknown);
    pools::mark_exhausted_in(isolated, pools::Pool::Argon, 100, "provider").unwrap();
    let argon = |rows: Vec<pools::PoolStatus>| rows.into_iter().find(|s| s.pool == pools::Pool::Argon).unwrap();
    let live = argon(pools::status(home, 0).unwrap());
    assert_eq!((live.used_tokens, live.exhausted_until_ms), (Some(12), None));
    let total = argon(pools::status_in(home, isolated, 0).unwrap());
    assert_eq!((total.used_tokens, total.cost_usd, total.exhausted_until_ms), (Some(35), None, Some(100)));
    assert_eq!(argon(pools::status_in(home, home, 0).unwrap()), live, "do not double-count a shared ledger");
    axiom::engine::policy::set(store, "budget.reviewer", "0.5").unwrap();
    budgets::check_model_in(isolated, store, Role::Reviewer, "advisory", model).unwrap();
    assert_eq!(axiom::orch::events::read_events(store, 0).unwrap().len(), 1);
    let events = axiom::orch::events::read_events(isolated, 0).unwrap();
    assert_eq!(events.last().unwrap().data["reason"], "unknown_spend");
}

#[test]
fn paper_fable_work_continues_after_legacy_budget() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut budget = axiom::paper::budget::PaperBudget::open(root, "r1", 0.0).unwrap();
    let model = "claude-fable-5-2";
    assert!(budget.before_call(root, root, "fable", model).is_ok(), "a zero legacy Fable budget must not refuse paper work");
    budget.charge(root, root, "fable", model, None, 42).unwrap();
    assert!(budget.before_call(root, root, "fable", model).is_ok(), "unknown paper spend must not refuse the next pass");
}

#[test]
fn paper_meters_total_without_inventing_a_token_split() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let model = "gemini-4-argon-high";
    let mut budget = axiom::paper::budget::PaperBudget::open(root, "r1", 1.0).unwrap();
    budget.charge(root, root, "argon", model, None, 20).unwrap();
    budget.charge(root, root, "argon", model, None, 0).unwrap();
    let events = axiom::orch::events::read_events(root, 0).unwrap();
    for event in &events {
        for key in ["input_tokens", "output_tokens"] {
            assert_eq!(event.data.get(key), Some(&serde_json::Value::Null), "unknown paper token split must be explicit null: {key}");
        }
    }
    assert_eq!(events[0].data["total_tokens"], 20);
    assert_eq!(events[0].data["unpriced_tokens"], 20);
    assert_eq!(events[1].data["total_tokens"], serde_json::Value::Null);
    let totals = pools::status(root, 0).unwrap();
    assert_eq!(totals.iter().find(|s| s.pool == pools::Pool::Argon).unwrap().used_tokens, None);
}

#[test]
fn oversized_unpriced_role_total_is_unknown_in_both_ledgers() {
    let temp = tempfile::tempdir().unwrap();
    let model = "gemini-4-argon-high";
    let row = budgets::record_model_in(
        temp.path(), Role::CouncilMember, model, None, u64::MAX, 1, "council",
    ).unwrap();
    assert_eq!(row.data["input_tokens"], u64::MAX);
    assert_eq!(row.data["output_tokens"], 1);
    assert_eq!(row.data.get("unpriced_tokens"), Some(&serde_json::Value::Null),
        "an unrepresentable unpriced role total must be explicitly unknown");
    let pool = pools::status(temp.path(), 0).unwrap().into_iter()
        .find(|row| row.pool == pools::Pool::Argon).unwrap();
    assert_eq!(pool.used_tokens, None);
}

#[test]
fn busy_research_program_preserves_the_active_host_and_does_no_work() {
    use axiom::{base::Failure, bridge::{self, Bridge, Config}, council::Setup};
    use std::sync::atomic::Ordering;
    let temp = tempfile::tempdir().unwrap();
    let missing = Failure::new("fixture_unavailable", "fake member is offline");
    let bridge = Bridge::new(Config {
        data_home: Some(temp.path().into()), codex: Err(missing.clone()),
        wsl: None, on_windows: cfg!(windows),
    }).with_council(Setup::new(Err(missing.clone()), Err(missing)));
    let (running, stop) = bridge.council_flags();
    running.store(true, Ordering::SeqCst);
    stop.store(true, Ordering::SeqCst);
    let store = axiom::orch::store_for(temp.path(), "other").unwrap();
    let args = json!({"action":"program","project":"other","brief":"inspect","cwd":temp.path()});
    let reply = bridge::call(&bridge, "council", &args);
    assert_eq!(reply["structuredContent"]["error"]["kind"], "busy");
    assert!(running.load(Ordering::SeqCst) && stop.load(Ordering::SeqCst));
    assert!(!store.join("reports").exists(),
        "a busy program must return before preparing another project's evidence");
    running.store(false, Ordering::SeqCst);
    let result = bridge::call(&bridge, "council", &args);
    assert_eq!(result["structuredContent"]["error"]["kind"], "too_few_members");
    assert!(!running.load(Ordering::SeqCst), "a failed program must release the bridge's running flag");
}

#[test]
fn unknown_paper_usage_survives_reopen_history_and_estimation() {
    use axiom::paper::{budget::{self, PaperBudget}, models::PassModels};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let models = vec!["fable".to_owned()];
    let mut budget = PaperBudget::open(root, "run", 0.0).unwrap();
    budget.charge(root, root, "fable", "fable", None, 0).unwrap();
    drop(budget);
    PaperBudget::open(root, "run", 0.0).unwrap().finish(root, &models, true).unwrap();
    let history = axiom::research_program::history::read(root).unwrap();
    let restored = serde_json::to_value(&history[0].per_provider["fable"]).unwrap();
    assert_eq!(restored["unpriced_tokens"], serde_json::Value::Null,
        "paper history must retain an unknown token count across reopen");
    assert_eq!(restored["price"], "unknown");
    assert_eq!(restored["usd"], serde_json::Value::Null);
    let estimate = budget::estimate(root, &models, &PassModels::default()).unwrap();
    assert_eq!(estimate.per_member["fable"], None);
    assert_eq!(estimate.unpriced, models);
    assert!(estimate.priced_usd.is_none() && !estimate.line.contains("$0.00"));
}

#[test]
fn a_known_paper_price_and_total_do_not_imply_a_token_split() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut budget = axiom::paper::budget::PaperBudget::open(root, "run", 0.0).unwrap();
    budget.charge(root, root, "fable", "fable", Some(0.5), 25).unwrap();
    let path = axiom::paper::paper_dir(root).join("budget.json");
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let row = &saved["spent"]["fable"];
    assert_eq!(row["input_tokens"], serde_json::Value::Null,
        "an aggregate-only paper ledger must not persist an observed input split");
    assert_eq!(row["output_tokens"], serde_json::Value::Null);
    assert_eq!(row["usd"], 0.5);
    assert_eq!(row["priced_tokens"], 25);
}

#[test]
fn history_averages_large_observed_counts_before_narrowing() {
    use axiom::research_program::history;
    let temp = tempfile::tempdir().unwrap();
    let path = history::path(temp.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let row = json!({"run_id":"one","program_type":"x","models":["a"],"completed":true,"at":"now",
        "per_provider":{"a":{"priced_usd":0.0,"usd":null,"priced_tokens":0,"unpriced_tokens":u64::MAX,"price":"unknown"}}});
    fs::write(path, format!("{row}\n{row}\n")).unwrap();
    let average = std::panic::catch_unwind(|| history::estimate(temp.path(), "x", &["a".into()]));
    assert!(average.is_ok_and(|result| result.is_ok_and(|estimate|
        estimate.line().contains("18446744073709551615 tokens unpriced"))),
        "the average of two maximum observed counts must remain representable");
}

#[test]
fn gemini_council_uses_the_composed_api_and_keeps_usage_optional() {
    use axiom::council::{self, CrossReply, Request, Status};
    use std::sync::atomic::AtomicBool;
    if !common::in_isolated_member_home() {
        return;
    }
    let temp = common::temp();
    let script = temp.path().join("fake-curl.py");
    let trace = temp.path().join("curl.jsonl");
    fs::write(&script, r#"
import json
import os
import pathlib
import sys

fake_key = "fixture-only-gemini-key"
config = sys.stdin.read()
assert fake_key not in ' '.join(sys.argv)
assert "GEMINI_API_KEY" not in os.environ
assert f'header = "x-goog-api-key: {fake_key}"' in config
assert sys.argv[-1] == "https://generativelanguage.googleapis.com/v1beta/models/gemini-4-neon:generateContent"
line = next(x for x in config.splitlines() if x.startswith("data-binary = "))
request = json.loads(json.loads(line.removeprefix("data-binary = ")))
assert request["generationConfig"]["thinkingConfig"]["thinkingLevel"] == "XHIGH"
assert "maxOutputTokens" not in request["generationConfig"]
assert "tools" not in request
prompt = request["contents"][0]["parts"][0]["text"]
assert "verify through curl" in prompt
with pathlib.Path(os.environ["AXIOM_FIXTURE_CURL_TRACE"]).open("a", encoding="utf-8") as out:
    print(json.dumps({"model":sys.argv[-1], "api":True}), file=out)
if "scenario forbidden" in prompt:
    print(json.dumps({"error": {"message": fake_key}}) + "\nAXIOM_CURL_STATUS:403", end="")
    sys.exit(0)
reply = {"candidates": [{"content": {"parts": [{"thought": True, "text": "internal"}, {"text": '{"approved":true,"stances":[]}'}]}, "finishReason": "STOP"}]}
if "scenario measured" in prompt:
    reply["usageMetadata"] = {"promptTokenCount": 17, "cachedContentTokenCount": 2,
                              "candidatesTokenCount": 5, "thoughtsTokenCount": 3}
if "scenario overflow" in prompt:
    reply["usageMetadata"] = {"promptTokenCount": 17, "candidatesTokenCount": 2**64-1,
                              "thoughtsTokenCount": 1}
if "scenario zero" in prompt:
    reply["usageMetadata"] = {"promptTokenCount": 0, "candidatesTokenCount": 0}
print(json.dumps(reply) + "\nAXIOM_CURL_STATUS:200", end="")
"#).unwrap();
    std::env::set_var(council::ENV, "1");
    std::env::set_var("GEMINI_API_KEY", "fixture-only-gemini-key");
    std::env::set_var("AXIOM_FIXTURE_CURL_TRACE", &trace);
    std::env::set_var("AXIOM_CURL_CMD", json!([common::python(), "-I", script]).to_string());
    std::env::remove_var("AXIOM_COUNCIL_GEMINI_TRANSPORT");
    std::env::remove_var("AXIOM_COUNCIL_ARGON_MODEL");
    axiom::cli::compose::compose();
    let mut setup = council::Setup::from_env().unwrap().unwrap();
    setup.rounds = 1;
    setup.fable = Err(axiom::base::Failure::new("fixture_offline", "Fable unavailable"));
    setup.round1_timeout = Duration::from_secs(10);
    setup.round2_timeout = Duration::from_secs(10);
    let schema = temp.path().join("schema.json");
    fs::write(&schema, r#"{"type":"object","properties":{"changes":{"type":"array"}}}"#).unwrap();
    for scenario in ["measured", "missing", "overflow", "zero", "forbidden"] {
        let cwd = temp.path().join(scenario);
        fs::create_dir(&cwd).unwrap();
        let plan = cwd.join("plan.json");
        fs::write(&plan, r#"{"changes":[]}"#).unwrap();
        let request = Request {
            brief: format!("verify through curl, scenario {scenario}"),
            cwd: cwd.clone(), plan_path: plan, schema_path: schema.clone(),
        };
        let stop = AtomicBool::new(false);
        let previous_calls = fs::read_to_string(&trace).map_or(0, |log| log.lines().count());
        let result = council::run(&setup, &request, &|_| CrossReply {
            status: Status::Ok, output: Some(json!({"stances":[]})), raw: None, tokens: 0,
            model: None, detail: None,
        }, &stop);
        let calls = fs::read_to_string(&trace).map_or(0, |log| log.lines().count()) - previous_calls;
        assert!(result.is_ok() && calls > 0,
            "the composed default council must invoke the fake API curl: {result:?}");
        let saved = fs::read_to_string(cwd.join("council.json")).unwrap();
        assert!(!saved.contains("fixture-only-gemini-key"));
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        let argon = saved["rounds"].as_array().unwrap().iter()
            .flat_map(|round| round["turns"].as_array().unwrap())
            .find(|turn| turn["member"] == "argon").unwrap();
        if scenario == "forbidden" {
            assert_eq!(argon["status"], "failed", "{argon}");
            assert_eq!(argon["detail"], "Gemini API denied access (HTTP 403)");
            assert_eq!(calls, 1, "the API must not retry HTTP 403");
            assert!(stop.load(std::sync::atomic::Ordering::SeqCst));
            continue;
        }
        assert_eq!(argon["status"], "ok", "{scenario}: {argon}");
        if scenario == "measured" {
            assert_eq!(argon["input_tokens"], 17);
            assert_eq!(argon["cached_input_tokens"], 2);
            assert_eq!(argon["output_tokens"], 8, "API thinking is counted exactly once");
        } else if scenario == "zero" {
            assert_eq!(argon["input_tokens"], 0);
            assert_eq!(argon["output_tokens"], 0, "reported zero remains known");
        } else {
            assert_eq!(argon.get("input_tokens"), Some(&serde_json::Value::Null), "{scenario}");
            assert_eq!(argon.get("usd"), Some(&serde_json::Value::Null), "{scenario}");
        }
    }
}


