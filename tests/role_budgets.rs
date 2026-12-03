mod common;

use axiom::{
    codex::AppServer,
    engine::{
        budgets::{self, Role, Spend},
        calls::{self, EngineCall},
        kinds, policy,
    },
    orch::events,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn fake(name: &str, script: &Path, log: &Path) -> Vec<String> {
    let mut command = common::fake(name);
    command.push(format!("--fake-script={}", script.display()));
    command.push(format!("--fake-log={}", log.display()));
    command
}

fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn call(role: Role, cwd: &Path) -> EngineCall<'_> {
    EngineCall {
        role,
        case: "test",
        pack: "evidence".into(),
        cwd,
        schema: json!({
            "type":"object",
            "properties":{"answer":{"type":"string"}},
            "required":["answer"],
            "additionalProperties":false
        }),
        timeout_s: 10,
    }
}

fn script(path: &Path) {
    fs::write(
        path,
        json!([{"match":"AXIOM-ENGINE", "reply":{"answer":"ok"}}]).to_string(),
    )
    .unwrap();
}

fn exceeded(store: &Path, expected: Value) {
    let rows: Vec<_> = events::read_events(store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == kinds::BUDGET_EXCEEDED)
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].data, expected);
}

#[test]
fn spent_budget_never_blocks_a_role() {
    if crate::isolated_home(concat!(module_path!(), "::", "spent_budget_never_blocks_a_role")) { return; }
    axiom::cli::compose::compose();
    let home = std::path::PathBuf::from(std::env::var_os("AXIOM_HOME").unwrap());
    for role in [
        Role::Core,
        Role::Dispatcher,
        Role::Reviewer,
        Role::Verifier,
        Role::Adjudicator,
        Role::CouncilMember,
        Role::CoCore,
        Role::Arbiter,
    ] {
        let temp = common::temp();
        let store = temp.path();
        let script_path = home.join("script.json");
        let codex_log = store.join("codex.jsonl");
        let member_log = home.join("member.jsonl");
        script(&script_path);
        fs::write(&member_log, "").unwrap();
        let server = AppServer::new(fake("fake_codex", &script_path, &codex_log))
            .with_slots_home(store.join("slots"));
        policy::set(store, &format!("budget.{}", role.name()), "0.5").unwrap();
        budgets::record(store, role, "model", Some(0.5), 1, 1, "previous").unwrap();
        let c = call(role, store);
        let invoke = || match role {
            Role::Core => budgets::check(store, role, c.case).map(|()| Value::Null),
            Role::Dispatcher | Role::Verifier => calls::codex_low(&server, store, &c),
            Role::Reviewer | Role::CouncilMember => {
                calls::claude_quick(store, &c, "claude-experimental-x")
            }
            Role::Adjudicator | Role::CoCore | Role::Arbiter => {
                calls::astra_max(&server, store, &c)
            }
        };
        let reply = invoke();
        assert!(reply.is_ok(), "spent role budget must never refuse {role:?}: {reply:?}");
        if role != Role::Core { assert_eq!(reply.unwrap(), json!({"answer":"ok"}), "spent role retains answer"); }
        exceeded(
            store,
            json!({"role":role.name(), "limit_usd":0.5, "spent_usd":0.5, "reason":"spent", "call":"test"}),
        );

        policy::set(store, &format!("budget.{}", role.name()), "none").unwrap();
        if role == Role::Core {
            assert!(invoke().is_ok());
        } else {
            assert_eq!(invoke().unwrap(), json!({"answer":"ok"}));
            if matches!(role, Role::Reviewer | Role::CouncilMember) {
                assert_eq!(lines(&member_log).len(), 2);
            } else {
                assert_eq!(
                    lines(&codex_log)
                        .iter()
                        .filter(|v| v["method"] == "turn/start")
                        .count(),
                    2
                );
            }
        }
    }
}

#[test]
fn unknown_spend_is_reported_without_blocking() {
    if crate::isolated_home(concat!(module_path!(), "::", "unknown_spend_is_reported_without_blocking")) { return; }
    let temp = common::temp();
    let store = temp.path();
    let script_path = store.join("script.json");
    let log = store.join("codex.jsonl");
    script(&script_path);
    let server =
        AppServer::new(fake("fake_codex", &script_path, &log)).with_slots_home(store.join("slots"));
    let c = call(Role::Verifier, store);
    budgets::record(store, Role::Verifier, "unpriced", None, 1, 1, "previous").unwrap();
    policy::set(store, "budget.verifier", "2").unwrap();
    let reply = calls::astra_max(&server, store, &c);
    assert!(reply.is_ok(), "unknown spend must never refuse a role: {reply:?}");
    assert_eq!(reply.unwrap(), json!({"answer":"ok"}), "unknown spend retains answer");
    exceeded(
        store,
        json!({"role":"verifier", "limit_usd":2.0, "spent_usd":null, "reason":"unknown_spend", "call":"test"}),
    );
    policy::set(store, "budget.verifier", "none").unwrap();
    assert_eq!(
        calls::astra_max(&server, store, &c).unwrap(),
        json!({"answer":"ok"})
    );
    assert_eq!(
        lines(&log)
            .iter()
            .filter(|v| v["method"] == "turn/start")
            .count(),
        2
    );
}

#[test]
fn invalid_policies_are_rejected_and_missing_policy_defaults() {
    if crate::isolated_home(concat!(module_path!(), "::", "invalid_policies_are_rejected_and_missing_policy_defaults")) { return; }
    let temp = common::temp();
    let store = temp.path();
    assert_eq!(policy::load(store).unwrap(), policy::Policy::default());
    for (key, value) in [
        ("budget.core", "-1"),
        ("budget.core", "NaN"),
        ("budget.unknown", "1"),
        ("reviewer", "unknown"),
        ("unknown", "on"),
    ] {
        assert_eq!(
            policy::set(store, key, value).unwrap_err().kind,
            "invalid_argument",
            "{key}={value}"
        );
    }
    for invalid in [
        r#"{"budgets":{"core":-1}}"#,
        r#"{"budgets":{"core":"NaN"}}"#,
        r#"{"budgets":{"unknown":1}}"#,
        r#"{"reviewer":"unknown"}"#,
        r#"{"unknown":true}"#,
    ] {
        fs::write(store.join("policy.json"), invalid).unwrap();
        assert_eq!(
            policy::load(store).unwrap_err().kind,
            "invalid_argument",
            "{invalid}"
        );
    }
}

#[test]
fn routing_policy_preserves_read_only_and_role_mapping() {
    if crate::isolated_home(concat!(module_path!(), "::", "routing_policy_preserves_read_only_and_role_mapping")) { return; }
    let temp = common::temp();
    let store = temp.path();
    let script_path = store.join("script.json");
    let log = store.join("codex.jsonl");
    script(&script_path);
    policy::set(store, "reviewer", "astra-max").unwrap();
    policy::set(store, "budget.reviewer", "1").unwrap();
    policy::set(store, "budget.core", "1").unwrap();
    assert_eq!(
        policy::load(store).unwrap().reviewer,
        policy::ReviewerMode::AstraMax
    );
    let server =
        AppServer::new(fake("fake_codex", &script_path, &log)).with_slots_home(store.join("slots"));
    assert_eq!(
        calls::astra_max(&server, store, &call(Role::Reviewer, store)).unwrap(),
        json!({"answer":"ok"})
    );
    let log = lines(&log);
    let starts: Vec<_> = log
        .iter()
        .filter(|v| v["method"] == "thread/start")
        .collect();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0]["params"]["sandbox"], "read-only");
    for (name, role) in [
        ("terra", Role::Dispatcher),
        ("sol", Role::Dispatcher),
        ("astra", Role::Core),
    ] {
        assert_eq!(budgets::role_for_codex(name), role);
    }
    for (name, role) in [
        ("chronos:reviewer", Some(Role::Reviewer)),
        ("chronos:pm-qa", Some(Role::Reviewer)),
        ("chronos:dispatcher", Some(Role::Dispatcher)),
        ("chronos:architect", Some(Role::Core)),
        ("chronos:other", Some(Role::Core)),
        ("other:reviewer", None),
        ("reviewer", None),
    ] {
        assert_eq!(budgets::role_for_agent(name), role, "{name}");
    }
}

#[test]
fn spent_sums_only_the_requested_roles_events() {
    if crate::isolated_home(concat!(module_path!(), "::", "spent_sums_only_the_requested_roles_events")) { return; }
    let temp = common::temp();
    let store = temp.path();
    budgets::record(store, Role::Reviewer, "a", Some(0.25), 1, 2, "first").unwrap();
    budgets::record(store, Role::Core, "b", None, 3, 4, "other").unwrap();
    budgets::record(store, Role::Reviewer, "c", Some(0.5), 5, 6, "second").unwrap();
    events::append_event(
        store,
        "other",
        None,
        None,
        json!({"role":"reviewer", "usd":100}),
    )
    .unwrap();
    assert_eq!(
        budgets::spent(store, Role::Reviewer).unwrap(),
        Spend {
            usd: 0.75,
            unknown: false
        }
    );
    assert_eq!(
        budgets::spent(store, Role::Core).unwrap(),
        Spend {
            usd: 0.0,
            unknown: true
        }
    );
    assert_eq!(
        budgets::spent(store, Role::Arbiter).unwrap(),
        Spend {
            usd: 0.0,
            unknown: false
        }
    );
}


fn isolated_home(full_name: &str) -> bool {
    let name = full_name.split_once("::").unwrap().1;
    if std::env::var("AXIOM_RED_HOME_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_RED_HOME_CHILD", name)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&fake("fake_member", &home.path().join("script.json"), &home.path().join("member.jsonl"))).unwrap())
        .env("AXIOM_AGY_CMD", serde_json::to_string(&crate::common::fake("fake_member")).unwrap())
        .env("AXIOM_CODEX_CMD", serde_json::to_string(&crate::common::fake("fake_codex")).unwrap())
        .env("FAKE_CLAUDE_RECORD", home.path().join("fake-session.json"))
        .env("AXIOM_HOME", home.path())
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .output().unwrap();
    assert!(output.status.success(), "isolated test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}
