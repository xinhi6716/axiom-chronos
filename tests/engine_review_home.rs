mod common;
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;

use axiom::{engine::policy, orch};
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf, process::{Command, Stdio}};

struct Fixture {
    home: tempfile::TempDir,
    repo: PathBuf,
    store: PathBuf,
    log: PathBuf,
    script: PathBuf,
    astra: &'static str,
}

impl Fixture {
    fn new() -> Self {
        let home = common::temp();
        let repo = home.path().join("repo");
        let store = orch::store_for(home.path(), "demo").unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::write(repo.join("src/mod.py"), "fixture\n").unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["add", "src/mod.py"],
            vec!["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "fixture"],
        ] {
            assert!(Command::new("git").args(args).current_dir(&repo).status().unwrap().success());
        }
        let brief = store.join("one.brief");
        let verify = proof_fixture::verify_with_quality(&store, "one", "echo ok");
        fs::write(&brief, format!("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY {verify}\n")).unwrap();
        fs::write(store.join("units.tsv"), format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tm\tpending\t\t\t\t{}\n", brief.display()
        )).unwrap();
        policy::set(&store, "reviewer", "astra-max").unwrap();
        let log = home.path().join("codex.jsonl");
        let script = home.path().join("script.json");
        fs::write(&script, json!([{
            "match":"AXIOM-ENGINE reviewer review",
            "reply":{"verdict":"pass","findings":[]}
        }]).to_string()).unwrap();
        let f = Self { home, repo, store, log, script, astra: "gpt-6.2-astra" };
        // Build before installing settings, so even malformed settings are tested
        // at the new reviewer stage rather than during worker model routing.
        let built = f.run(false);
        assert_eq!(built["status"], "completed", "{built}");
        assert_eq!(built["state"], "built", "{built}");
        assert!(f.review_turns().is_empty());
        f
    }

    fn run(&self, cycle: bool) -> Value {
        let mut codex = common::fake("fake_codex");
        codex.push(format!("--fake-log={}", self.log.display()));
        codex.push(format!("--fake-script={}", self.script.display()));
        let mut child = Command::new(env!("CARGO_BIN_EXE_axiom"))
            .arg("bridge")
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
            .env("AXIOM_HOME", self.home.path())
            .env("AXIOM_CODEX_CMD", serde_json::to_string(&codex).unwrap())
            .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&common::fake("fake_claude")).unwrap())
            .env("FAKE_CODEX_MODELS", format!("gpt-6.2-sol,gpt-6-terra,{}", self.astra))
            .env_remove("ORCH_STORE")
            .env_remove("AXIOM_TEST_CRASH_AT")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"codex_run","arguments":{
                "project":"demo","unit":"one","role":"terra","cwd":self.repo,"cycle":cycle
            }
        }});
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        let response: Value = serde_json::from_str(stdout.lines().last().expect("bridge reply")).unwrap();
        response["result"]["structuredContent"].clone()
    }

    fn global(&self) {
        let mut models = policy::Models::default();
        models.reviewer.tier = "sol".into();
        models.reviewer.effort = "high".into();
        policy::save_global_models(self.home.path(), &models).unwrap();
    }

    fn review_turns(&self) -> Vec<Value> {
        let rows: Vec<Value> = fs::read_to_string(&self.log).unwrap_or_default().lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect();
        rows.iter().enumerate()
            .filter(|(_, row)| row["method"] == "turn/start"
                && row["params"]["input"].to_string().contains("AXIOM-ENGINE reviewer review"))
            .map(|(i, row)| {
                // Codex sets the model on thread/start, effort on turn/start.
                let thread = rows[..i].iter().rev().find(|r| r["method"] == "thread/start").unwrap();
                json!({"model":thread["params"]["model"],"effort":row["params"]["effort"]})
            }).collect()
    }

    fn assert_review(&self, model: &str, effort: &str) {
        let result = self.run(true);
        assert_eq!(result["status"], "completed", "{result}");
        assert_eq!(result["state"], "verified", "{result}");
        let turns = self.review_turns();
        assert_eq!(turns.len(), 1, "one new review: {turns:?}");
        assert_eq!(turns[0]["model"], model);
        assert_eq!(turns[0]["effort"], effort);
    }
}

#[test]
fn global_reviewer_setting_reaches_new_review() {
    let f = Fixture::new();
    f.global();
    f.assert_review("gpt-6.2-sol", "high");
}

#[test]
fn wish_reviewer_override_beats_global() {
    let f = Fixture::new();
    f.global();
    policy::set(&f.store, "models.reviewer", "terra/medium").unwrap();
    f.assert_review("gpt-6-terra", "medium");
}

#[test]
fn absent_settings_keep_default_reviewer() {
    let f = Fixture::new();
    assert!(!f.home.path().join("settings/models.json").exists());
    assert!(policy::load(&f.store).unwrap().models.is_none());
    f.assert_review("gpt-6.2-astra", "max");
}

#[test]
fn malformed_global_uses_effective_models_error() {
    let f = Fixture::new();
    fs::create_dir_all(f.home.path().join("settings")).unwrap();
    fs::write(f.home.path().join("settings/models.json"), "{broken").unwrap();
    let expected = policy::effective_models(Some(f.home.path()), &f.store).err().unwrap();
    let result = f.run(true);
    assert_eq!(result["status"], "bridge_error", "{result}");
    assert_eq!(result["error"], expected.to_json());
    assert!(f.review_turns().is_empty(), "invalid settings must not start a review");
}

#[test]
fn review_receipts_price_each_request_and_keep_known_counters() {
    for (scenario, model, usd) in [
        ("meter-split", "gpt-6.2-astra", Some(2.052)),
        ("meter-single", "gpt-6.2-astra", Some(4.088)),
        ("meter-aggregate", "gpt-6.2-astra", None),
    ] {
        let mut f = Fixture::new();
        f.astra = model;
        common::tiered_usage_script(&f.script);
        let cases: Vec<Value> = serde_json::from_slice(&fs::read(&f.script).unwrap()).unwrap();
        let mut review = cases.into_iter().find(|row| row["match"] == scenario).unwrap();
        review["match"] = json!("AXIOM-ENGINE reviewer review");
        review["reply"] = json!({"verdict":"pass","findings":[]});
        fs::write(&f.script, json!([review]).to_string()).unwrap();
        f.assert_review(model, "max");
        let receipts = axiom::base::events::read_events(&f.store, 0).unwrap();
        let receipt = receipts.iter().find(|event| event.kind == "role_spend"
            && event.data["role"] == "reviewer" && event.data["call"] == "review")
            .expect("engine review must persist a reviewer spend receipt");
        let data = &receipt.data;
        assert_eq!(data["input_tokens"], 300000, "{scenario}");
        assert_eq!(data["cached_input_tokens"], 50000, "{scenario}");
        assert_eq!(data["uncached_input_tokens"], 250000, "{scenario}");
        assert_eq!(data["output_tokens"], 800, "{scenario}");
        assert!(match usd {
            Some(expected) => data["usd"].as_f64().is_some_and(|actual| (actual - expected).abs() < 1e-9),
            None => data["usd"].is_null(),
        }, "review spend prices each observed request: {scenario}, expected {usd:?}, got {}", data["usd"]);
        assert_eq!(data["unpriced_tokens"], if usd.is_some() { 0 } else { 300800 });
    }
}

#[test]
fn retired_astra_alone_is_refused_not_silently_picked() {
    let mut f = Fixture::new();
    f.astra = "gpt-6-astra";
    let result = f.run(true);
    assert_eq!(result["status"], "bridge_error", "{result}");
    assert_eq!(result["error"]["kind"], "model_not_found", "{result}");
    assert!(f.review_turns().is_empty(), "no review may start on a model other than the default Astra");
}
