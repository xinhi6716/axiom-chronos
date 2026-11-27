mod common;

#[test]
fn no_cap_variables_change_nothing() {
    if crate::isolated_home(concat!(module_path!(), "::", "no_cap_variables_change_nothing")) { return; }
    use axiom::council::budgets::Budgets;
    const OLD: [&str; 3] = [
        "AXIOM_FABLE_CAP_USD",
        "AXIOM_ASTRA_TOKEN_CAP",
        "AXIOM_ARGON_TOKEN_CAP",
    ];
    if std::env::var_os("AXIOM_TEST_NO_CAP_CHILD").is_none() {
        let home = common::temp();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "no_cap_variables_change_nothing", "--nocapture"])
            .env("AXIOM_TEST_NO_CAP_CHILD", "1")
            .env("AXIOM_HOME", home.path())
            .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    for key in OLD {
        std::env::remove_var(key);
    }
    for rounds in [None, Some("2")] {
        for key in OLD {
            std::env::remove_var(key);
        }
        match rounds {
            Some(value) => std::env::set_var("AXIOM_COUNCIL_ROUNDS", value),
            None => std::env::remove_var("AXIOM_COUNCIL_ROUNDS"),
        }
        let baseline = Budgets::parse(|key| {
            (key == "AXIOM_COUNCIL_ROUNDS")
                .then(|| rounds.map(String::from))
                .flatten()
        })
        .unwrap();
        assert_eq!(Budgets::from_env().unwrap(), baseline);
        for mask in 0..8 {
            for (i, key) in OLD.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    std::env::set_var(key, "NaN");
                } else {
                    std::env::remove_var(key);
                }
            }
            let parsed = Budgets::parse(|key| {
                if key == "AXIOM_COUNCIL_ROUNDS" {
                    rounds.map(String::from)
                } else {
                    OLD.iter()
                        .position(|old| *old == key)
                        .filter(|i| mask & (1 << i) != 0)
                        .map(|_| "NaN".into())
                }
            });
            for (context, result) in [
                ("parse", parsed.map_err(|e| e.to_string())),
                ("from_env", Budgets::from_env().map_err(|e| e.to_string())),
            ] {
                assert!(
                    result.is_ok(),
                    "{context}, ROUNDS={rounds:?}, mask={mask}: {result:?}"
                );
                assert_eq!(
                    result.unwrap(),
                    baseline,
                    "{context}, ROUNDS={rounds:?}, mask={mask}"
                );
            }
            for notice in [baseline.notice(), baseline.notice_for(true)] {
                assert!(!notice.to_lowercase().contains("capped"), "{notice}");
            }
        }
    }
    assert!(Budgets::parse(|key| {
        assert_eq!(key, "AXIOM_COUNCIL_ROUNDS", "legacy variable was read");
        Some("2".into())
    })
    .is_ok());
    for key in OLD {
        std::env::set_var(key, "NaN");
    }
    for invalid in ["NaN", "0", "-1", "", "18446744073709551616"] {
        std::env::set_var("AXIOM_COUNCIL_ROUNDS", invalid);
        assert!(Budgets::from_env().is_err(), "ROUNDS={invalid:?}");
        assert!(
            Budgets::parse(|key| (key == "AXIOM_COUNCIL_ROUNDS").then(|| invalid.into())).is_err()
        );
    }
}

mod council {
    use super::common;
    use axiom::{base::domain::{CrossReply, CrossRequest}, council::{self, Setup, Status}};
    use regex::Regex;
    use serde_json::{json, Value};
    use std::{
        fs,
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Mutex,
        },
    };
    const BRIEF: &str = "GOAL the changes that carry out the wish\nWISH make it faster";
    use axiom::council::{
        budgets::Budgets,
        settings::{self, CouncilSettings},
    };

    #[test]
    fn settings_round_trip_and_override_parsing() {
    if crate::isolated_home(concat!(module_path!(), "::", "settings_round_trip_and_override_parsing")) { return; }
        let dir = tempfile::tempdir().unwrap();
        assert!(settings::load(dir.path()).unwrap().argon_every_round);
        settings::save(
            dir.path(),
            &CouncilSettings {
                argon_every_round: false,
            },
        )
        .unwrap();
        assert!(!settings::load(dir.path()).unwrap().argon_every_round);
        assert_eq!(
            settings::parse_argon_every_round(Some("1".into())).unwrap(),
            Some(true)
        );
        assert_eq!(
            settings::parse_argon_every_round(Some("0".into())).unwrap(),
            Some(false)
        );
        assert!(settings::parse_argon_every_round(Some("yes".into())).is_err());
        assert!(Budgets::default()
            .notice_for(true)
            .contains("reviews every round"), "every-round notice must describe Argon reviewing every round");
    }

    struct Case {
        temp: tempfile::TempDir,
        plan: PathBuf,
        schema: PathBuf,
        log: PathBuf,
    }
    impl Case {
        fn new() -> Self {
            let temp = common::temp();
            let dir = temp.path().join("orchestrate/project/astra");
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir_all(temp.path().join("orchestrate/project/reports")).unwrap();
            fs::create_dir_all(temp.path().join("storage")).unwrap();
            fs::write(
                temp.path().join("storage/policy.json"),
                r#"{"reserve_bytes":0}"#,
            )
            .unwrap();
            let plan = dir.join("plan.json");
            fs::write(
            &plan,
            serde_json::to_vec(&json!({
                "summary":"astra", "coverage":{"read":[],"not_read":[]}, "out_of_scope":[],
                "changes":[
                    {"id":"a1","area":"design","location":"src/a.py","evidence":"astra evidence one","problem":"slow","change":"cache it","verify":"time it","tier":"sol","effort":"high","risk":"standard","reason":"Bounded cache change"},
                    {"id":"a2","area":"tests","location":"src/b.py","evidence":"astra evidence two","problem":"flaky","change":"pin it","verify":"run it","tier":"sol","effort":"high","risk":"standard","reason":"Bounded test change"}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
            let schema = common::repo_root().join("engine/research/audit.schema.json");
            let log = temp.path().join("calls.jsonl");
            Self {
                temp,
                plan,
                schema,
                log,
            }
        }
        fn member(&self, scenario: &str) -> axiom::base::Res<Vec<String>> {
            let mut argv = common::fake("fake_member");
            argv.push(format!("--fake-scenario={scenario}"));
            argv.push(format!("--fake-log={}", self.log.display()));
            Ok(argv)
        }
        fn setup(&self, fable: &str, argon: &str) -> Setup {
            let mut setup = Setup::new(self.member(fable), self.member(argon));
            setup.argon_every_round = false;
            setup
        }
        fn request(&self) -> council::Request {
            council::Request {
                brief: BRIEF.into(),
                cwd: self.temp.path().to_path_buf(),
                plan_path: self.plan.clone(),
                schema_path: self.schema.clone(),
            }
        }
        fn calls(&self) -> Vec<Value> {
            fs::read_to_string(&self.log)
                .unwrap_or_default()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }
        fn run(&self, setup: &Setup, astra: &Astra) -> axiom::base::Res<Value> {
            let cross = |r: &CrossRequest| astra.answer(r);
            council::run(setup, &self.request(), &cross, &AtomicBool::new(false))
        }
    }

    struct Astra {
        status: Status,
        calls: AtomicUsize,
        prompt: Mutex<String>,
    }
    impl Astra {
        fn with(status: Status) -> Self {
            Self {
                status,
                calls: AtomicUsize::new(0),
                prompt: Mutex::new(String::new()),
            }
        }
        fn ok() -> Self {
            Self::with(Status::Ok)
        }
        fn answer(&self, request: &CrossRequest) -> CrossReply {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.prompt.lock().unwrap() = request.prompt.clone();
            let ids = Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
            let stances: Vec<Value> = ids
                .captures_iter(&request.prompt)
                .map(|c| json!({"claim":c[1].to_string(),"stance":"agree","evidence":""}))
                .collect();
            CrossReply {
                status: self.status,
                raw: None,
                output: (self.status == Status::Ok).then(|| json!({ "stances": stances })),
                tokens: 321,
                model: Some("gpt-6-astra".into()),
                detail: (self.status != Status::Ok).then(|| "not this time".to_string()),
            }
        }
    }

    fn every_round(on: bool) {
        let case = Case::new();
        let mut setup = case.setup("disagree,resolve-a", "disagree");
        setup.argon_every_round = on;
        let reply = case.run(&setup, &Astra::ok()).unwrap();
        let rounds = reply["rounds"].as_array().unwrap();
        for phase in ["A", "B", "C"] {
            assert!(
                rounds.iter().any(|r| r["phase"] == phase),
                "phase {phase} ran"
            );
        }
        assert!(rounds.iter().filter(|r| r["phase"] == "A").count() >= 2);
        let calls = case.calls();
        let stored: Value =
            serde_json::from_slice(&fs::read(case.plan.with_file_name("council.json")).unwrap())
                .unwrap();
        for round in rounds {
            let phase = round["phase"].as_str().unwrap();
            let n = round["n"].as_u64().unwrap();
            let saved = stored["rounds"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["phase"] == phase && r["n"] == n)
                .unwrap();
            assert!(
                saved["turns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["member"] == "argon"),
                "argon recorded turn in {phase} {n}"
            );
            assert!(
                round["speakers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s == "argon"),
                "argon turn in {phase} {n}"
            );
            assert!(
                calls
                    .iter()
                    .any(|c| c["role"] == "argon" && c["phase"] == phase && c["round"] == n),
                "argon call in {phase} {n}"
            );
        }
    }
    #[test]
    fn argon_speaks_in_every_a_b_c_round() {
    if crate::isolated_home(concat!(module_path!(), "::", "argon_speaks_in_every_a_b_c_round")) { return; }
        every_round(true);
    }
    #[test]
    #[should_panic]
    fn every_round_negative_control() {
        if crate::isolated_home(concat!(module_path!(), "::every_round_negative_control")) { return; }
        every_round(false);
    }

    fn usage(on: bool) {
        use axiom::usage::pools::{self, Pool};
        let case = Case::new();
        std::env::set_var(council::ENV, "1");
        std::env::set_var("AXIOM_COUNCIL_GEMINI_TRANSPORT", "agy");
        std::env::set_var("AXIOM_COUNCIL_ARGON_MODEL", "gemini-4-argon-high");
        let mut setup = Setup::from_env().unwrap().unwrap();
        setup.fable = case.member("ok");
        setup.argon = case.member("ok");
        setup.argon_every_round = on;
        case.run(&setup, &Astra::ok()).unwrap();
        let statuses = pools::status(case.temp.path(), 0).unwrap();
        let used = |pool| {
            statuses
                .iter()
                .find(|s| s.pool == pool)
                .unwrap()
                .used_tokens
                .unwrap()
        };
        assert_eq!(used(Pool::HydrogenFlash), 0);
        assert!(statuses.iter().filter(|s| s.pool.id() == "neon")
            .all(|s| s.used_tokens == Some(0)), "Argon cannot debit Neon");
        assert!(
            used(Pool::Argon) > 1234,
            "argon usage includes every-round calls"
        );
    }
    #[test]
    fn argon_usage_is_charged_to_the_argon_pool_only() {
    if crate::isolated_home(concat!(module_path!(), "::", "argon_usage_is_charged_to_the_argon_pool_only")) { return; }
        usage(true);
    }

    #[test]
    fn neon_agy_debits_only_the_neon_pool() {
        if crate::isolated_home(concat!(module_path!(), "::", "neon_agy_debits_only_the_neon_pool")) { return; }
        let case = Case::new();
        let mut setup = case.setup("ok", "ok");
        setup.argon_every_round = true;
        case.run(&setup, &Astra::ok()).unwrap();
        let statuses = axiom::usage::pools::status(case.temp.path(), 0).unwrap();
        assert!(statuses.iter().any(|status| status.pool.id() == "neon"
            && status.used_tokens.is_some_and(|tokens| tokens > 1234)),
            "Neon agy turns must debit their own pool: {statuses:?}");
        assert!(statuses.iter().any(|status| status.pool.id() == "neon" && status.cost_usd.is_none()),
            "aggregate-only Neon quota tokens must not fabricate a USD charge: {statuses:?}");
        assert!(statuses.iter().filter(|status| status.pool.id() != "neon")
            .all(|status| status.used_tokens == Some(0)), "{statuses:?}");
    }
    #[test]
    #[should_panic]
    fn usage_negative_control() {
        if crate::isolated_home(concat!(module_path!(), "::usage_negative_control")) { return; }
        usage(false);
    }

    #[test]
    fn off_keeps_old_protocol() {
    if crate::isolated_home(concat!(module_path!(), "::", "off_keeps_old_protocol")) { return; }
        let case = Case::new();
        let result = case
            .run(&case.setup("disagree,resolve-a", "disagree"), &Astra::ok())
            .unwrap();
        assert_eq!(
            case.calls().iter().filter(|c| c["role"] == "argon").count(),
            1
        );
        for r in result["rounds"].as_array().unwrap() {
            assert_eq!(
                r["speakers"],
                if r["phase"] == "B" {
                    json!(["argon"])
                } else {
                    json!(["astra", "fable"])
                }
            );
        }
    }
    #[test]
    fn setting_changes_cache_key() {
    if crate::isolated_home(concat!(module_path!(), "::", "setting_changes_cache_key")) { return; }
        let case = Case::new();
        let mut setup = case.setup("ok", "ok");
        case.run(&setup, &Astra::ok()).unwrap();
        assert_eq!(case.run(&setup, &Astra::ok()).unwrap()["reused"], true);
        setup.argon_every_round = true;
        assert_eq!(case.run(&setup, &Astra::ok()).unwrap()["reused"], false);
    }
    fn malformed(on: bool, phase: &str) {
        for twice in [false, true] {
            let case = Case::new();
            let source =
                fs::read_to_string(common::repo_root().join("tests/fakes/fake_member.py")).unwrap();
            let source = source.replace("\r\n", "\n");
            let injected = format!("if {} and not is_fable and phase == '{phase}' and round_n == 1 and ({} or 'REPAIR: The previous review failed validation:' not in prompt):\n    print('not JSON')\n    sys.exit(0)\n\n", if on { "True" } else { "False" }, if twice { "True" } else { "False" });
            let script = case.temp.path().join("member.py");
            fs::write(
                &script,
                source.replace(
                    "if not is_fable:\n    repair =",
                    &(injected + "if not is_fable:\n    repair ="),
                ),
            )
            .unwrap();
            let mut setup = case.setup("disagree,resolve-a", "disagree");
            setup.argon_every_round = true;
            setup.argon = Ok(vec![
                common::python(),
                "-I".into(),
                script.to_string_lossy().into_owned(),
                "--fake-scenario=disagree".into(),
                format!("--fake-log={}", case.log.display()),
            ]);
            let events = Mutex::new(Vec::<Value>::new());
            let astra = Astra::ok();
            let result = council::run_with_events(
                &setup,
                &case.request(),
                &|r| astra.answer(r),
                &AtomicBool::new(false),
                &|event| events.lock().unwrap().push(event.clone()),
            )
            .unwrap();
            let calls = case.calls();
            assert!(
                calls
                    .iter()
                    .any(|c| c["role"] == "argon" && c["phase"] == "A"),
                "argon participates in A"
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| c["role"] == "argon" && c["phase"] == phase && c["round"] == 1)
                    .count(),
                2,
                "one repair in {phase}"
            );
            if twice {
                assert!(events
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|e| e["subtype"] == "member_degraded"
                        && e["member"] == "argon"
                        && e["phase"] == phase));
                let work = case.plan.parent().unwrap().join("council");
                assert!(work.join(format!("{phase}-r1-argon.raw.txt")).exists());
                assert!(work
                    .join(format!("{phase}-r1-argon.repair.raw.txt"))
                    .exists());
                assert!(result["degraded_members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["member"] == "argon" && d["phase"] == phase));
            } else {
                assert!(!result["degraded_members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["member"] == "argon" && d["phase"] == phase));
            }
        }
    }
    #[test]
    fn malformed_a() {
    if crate::isolated_home(concat!(module_path!(), "::", "malformed_a")) { return; }
        malformed(true, "A");
    }
    #[test]
    #[should_panic(expected = "one repair in")]
    fn malformed_a_negative() {
        if crate::isolated_home(concat!(module_path!(), "::malformed_a_negative")) { return; }
        malformed(false, "A");
    }
    #[test]
    fn malformed_b() {
    if crate::isolated_home(concat!(module_path!(), "::", "malformed_b")) { return; }
        malformed(true, "B");
    }
    #[test]
    #[should_panic(expected = "one repair in")]
    fn malformed_b_negative() {
        if crate::isolated_home(concat!(module_path!(), "::malformed_b_negative")) { return; }
        malformed(false, "B");
    }
    #[test]
    fn malformed_c() {
    if crate::isolated_home(concat!(module_path!(), "::", "malformed_c")) { return; }
        malformed(true, "C");
    }
    #[test]
    #[should_panic(expected = "one repair in")]
    fn malformed_c_negative() {
        if crate::isolated_home(concat!(module_path!(), "::malformed_c_negative")) { return; }
        malformed(false, "C");
    }
}


/// A failed should_panic child must return without panicking in its parent, or the
/// parent's harness could mistake an isolation failure for a successful control.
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
    if matches!(name.rsplit("::").next().unwrap(), "every_round_negative_control" | "usage_negative_control"
        | "malformed_a_negative" | "malformed_b_negative" | "malformed_c_negative") {
        if output.status.success() { panic!("isolated negative control passed: one repair in child"); }
        eprintln!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        return true;
    }
    assert!(output.status.success(), "isolated test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}
