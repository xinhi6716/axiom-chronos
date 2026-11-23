mod common;

use axiom::{
    bridge::server::{self, Bridge, Config},
    council,
    engine::{
        budgets::{self, Role},
        kinds, policy,
    },
    orch::{
        self,
        events::{self, Event},
    },
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Fixture {
    _temp: tempfile::TempDir,
    store: PathBuf,
    repo: PathBuf,
    codex_log: PathBuf,
    member_log: PathBuf,
    bridge: Bridge,
}

impl Fixture {
    fn new(limit: Option<&str>) -> Self {
        axiom::cli::compose::compose();
        let temp = common::temp();
        let repo = temp.path().join("repo");
        let store = orch::store_for(temp.path(), "demo").unwrap();
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::create_dir_all(store.join("reports")).unwrap();
        let script = temp.path().join("script.json");
        fs::write(&script, "[]").unwrap();
        let codex_log = temp.path().join("fake.jsonl");
        let member_log = temp.path().join("member.jsonl");
        let mut codex = common::fake("fake_codex");
        codex.push(format!("--fake-script={}", script.display()));
        codex.push(format!("--fake-log={}", codex_log.display()));
        let mut member = common::fake("fake_member");
        member.push(format!("--fake-script={}", script.display()));
        member.push(format!("--fake-log={}", member_log.display()));
        let mut config = Config::from_home(Some(temp.path().into()));
        config.codex = Ok(codex);
        config.wsl = None;
        config.on_windows = false;
        let bridge =
            Bridge::new(config).with_council(council::Setup::new(Ok(member.clone()), Ok(member)));
        bridge.note_project_cwd("demo", repo.to_str().unwrap());
        if let Some(limit) = limit {
            policy::set(&store, "budget.council_member", limit).unwrap();
        }
        Self {
            _temp: temp,
            store,
            repo,
            codex_log,
            member_log,
            bridge,
        }
    }

    fn call(&self) -> Value {
        server::call(
            &self.bridge,
            "council",
            &json!({
                "project":"demo", "action":"program", "brief":"q", "cwd":self.repo
            }),
        )["structuredContent"]
            .clone()
    }

    fn events(&self) -> Vec<Event> {
        events::read_events(&self.store, 0).unwrap()
    }

    fn requests(&self) -> usize {
        lines(&self.member_log)
            + fs::read_to_string(&self.codex_log)
                .unwrap_or_default()
                .lines()
                .filter(|line| {
                    serde_json::from_str::<Value>(line).unwrap()["method"] == "turn/start"
                })
                .count()
    }
}

fn lines(path: &Path) -> usize {
    fs::read_to_string(path).unwrap_or_default().lines().count()
}

#[test]
fn exhausted_budget_never_refuses_a_member() {
    if crate::isolated_home(concat!(module_path!(), "::", "exhausted_budget_never_refuses_a_member")) { return; }
    let f = Fixture::new(Some("0"));
    let result = f.call();
    assert_ne!(result["status"], "refused", "program role budget must never refuse members: {result}");
    assert!(
        f.requests() > 0,
        "an exhausted budget must still run members"
    );
    assert!(f.events().iter().any(|e| e.kind == kinds::ROLE_SPEND));
}

#[test]
fn budget_left_records_program_spend() {
    if crate::isolated_home(concat!(module_path!(), "::", "budget_left_records_program_spend")) { return; }
    let f = Fixture::new(Some("1000"));
    let result = f.call();
    assert_ne!(result["status"], "refused", "program role budget must never refuse members: {result}");
    let spend: Vec<_> = f
        .events()
        .into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND)
        .collect();
    assert!(
        spend
            .iter()
            .any(|e| e.data["call"] == "program" && e.data["role"] == "council_member"),
        "{spend:?}"
    );
    assert!(spend.iter().all(|e| e.data["call"] == "program"));
}

#[test]
fn mid_run_exhaustion_never_stops_requests() {
    if crate::isolated_home(concat!(module_path!(), "::", "mid_run_exhaustion_never_stops_requests")) { return; }
    let temp = common::temp();
    let home = temp.path().join("home");
    for run in ["first-run", "second-run"] {
        let store = temp.path().join(run);
        for role in [Role::CouncilMember, Role::Reviewer] {
            policy::set(&store, &format!("budget.{}", role.name()), "0.50").unwrap();
            let mut requests = Vec::new();
            let mut decisions = Vec::new();
            for request in 0..5 {
                let call = format!("program/{request}");
                let decision = if request % 2 == 0 {
                    budgets::check(&store, role, &call)
                } else {
                    budgets::check_model(&store, &home, role, &call, "gpt-6-astra")
                };
                if decision.is_ok() {
                    requests.push(request);
                    budgets::record(
                        &store,
                        role,
                        "gpt-6-astra",
                        Some(0.75),
                        100 + request,
                        20,
                        &call,
                    )
                    .unwrap();
                }
                decisions.push(decision);
            }
            assert_eq!(
                requests,
                [0, 1, 2, 3, 4],
                "{}: later requests must execute: {decisions:?}",
                role.name()
            );
            assert!(decisions.iter().all(Result::is_ok), "{decisions:?}");
            assert!(
                budgets::check_model(&store, &home, role, "after-program", "gpt-6-astra").is_ok()
            );
            let saved = events::read_events(&store, 0).unwrap();
            let exceeded: Vec<_> = saved
                .iter()
                .filter(|e| e.kind == kinds::BUDGET_EXCEEDED && e.data["role"] == role.name())
                .collect();
            assert_eq!(
                exceeded.len(),
                1,
                "one notification per role per run: {exceeded:?}"
            );
            assert_eq!(exceeded[0].data["call"], "program/1");
            assert_eq!(exceeded[0].data["limit_usd"], 0.5);
            assert_eq!(
                exceeded[0].data["spent_usd"], 0.75,
                "the notification records the first crossing, not the final total"
            );
            let spend: Vec<_> = saved
                .iter()
                .filter(|e| e.kind == kinds::ROLE_SPEND && e.data["role"] == role.name())
                .collect();
            assert_eq!(spend.len(), 5);
            for (request, event) in spend.iter().enumerate() {
                assert_eq!(event.data["call"], format!("program/{request}"));
                assert_eq!(event.data["model"], "gpt-6-astra");
                assert_eq!(event.data["input_tokens"], 100 + request as u64);
                assert_eq!(event.data["output_tokens"], 20);
                assert_eq!(event.data["usd"], 0.75);
            }
            assert!(
                spend[0].seq < exceeded[0].seq && exceeded[0].seq < spend[1].seq,
                "notify at the crossing and still run the next request"
            );
            assert_eq!(budgets::spent(&store, role).unwrap().usd, 3.75);
            assert!(!saved
                .iter()
                .any(|e| e.kind == "budget_cut" || e.data.to_string().contains("budget_cut")));
        }
        assert_eq!(
            events::read_events(&store, 0)
                .unwrap()
                .iter()
                .filter(|e| e.kind == kinds::BUDGET_EXCEEDED)
                .count(),
            2,
            "each run must notify once for each of its two roles"
        );
    }
}


fn isolated_home(full_name: &str) -> bool {
    let name = full_name.split_once("::").unwrap().1;
    if std::env::var("AXIOM_RED_HOME_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    axiom::council::sandbox_guard::set_opt_out(home.path(), true).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_RED_HOME_CHILD", name)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&crate::common::fake("fake_claude")).unwrap())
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
