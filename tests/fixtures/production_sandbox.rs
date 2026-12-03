use super::*;

const PROBE: &str = include_str!("production_sandbox_probe.py");
const CODEX: &str = include_str!("../fakes/fake_codex.py");
const MEMBER: &str = include_str!("../fakes/fake_member.py");
const SOURCE: &str = "pub fn fixture() -> u32 { 42 }";

struct Providers {
    python: String,
    home: PathBuf,
}

impl Providers {
    fn new(f: &Fixture) -> Self {
        fs::write(f.repo.join("never-declared.txt"), "outside read probe").unwrap();
        let repo = json!(f.repo).to_string();
        let codex = CODEX.replace("        turn_id = thread_id + '-turn'", &format!(
            "        stage = 'selfcheck' if (params.get('outputSchema') or {{}}).get('title') == 'axiom.self_check.v1' else ('review' if text.startswith('AXIOM-ENGINE reviewer review') else ('countersign' if 'Council ruling for' in text else 'astra'))\n        log_record('sandbox/probe', dict(sandbox_probe({repo}, 'src/lib.rs' if stage in ('review', 'selfcheck') else None), role=stage, packet='council-leaf-marker' in text))\n        turn_id = thread_id + '-turn'"
        ));
        let member = MEMBER.replace("def agy_out(envelope):", &format!(
            "stage = 'arbiter' if 'AXIOM-ENGINE arbiter' in prompt else ('claude-review' if 'AXIOM-ENGINE reviewer' in prompt else role)\nconfig = next((argv[i + 1] for i, arg in enumerate(argv[:-1]) if arg == '--json-schema'), None)\nproof = dict(sandbox_probe({repo}, 'src/lib.rs' if stage == 'claude-review' else None), role=stage, packet='council-leaf-marker' in prompt, schema=bool(config and Path(config).is_file()))\nprint('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({{'method':'sandbox/probe','params':proof}}), file=sys.stderr, flush=True)\n\ndef agy_out(envelope):"
        ));
        for (name, source) in [("codex", codex), ("member", member)] {
            fs::write(f.home.join(format!("{name}.py")), format!("{PROBE}\n{source}")).unwrap();
        }
        Self {
            python: common::compact_python(&f.home.join("fixture-python")),
            home: f.home.clone(),
        }
    }

    fn command(&self, source: &str, transcript: &str, flags: &[&str]) -> String {
        let mut command = vec![
            self.python.clone(), "-I".into(), self.home.join(format!("{source}.py")).display().to_string(),
            format!("--fake-log={}", self.home.join(format!("{transcript}.jsonl")).display()),
            format!("--fake-script={}", self.home.join(format!("{transcript}-answers.json")).display()),
        ];
        command.extend(flags.iter().map(|flag| (*flag).to_owned()));
        json!(command).to_string()
    }

    fn answers(&self, name: &str, value: Value) {
        fs::write(self.home.join(format!("{name}-answers.json")), value.to_string()).unwrap();
    }

    fn checked(&self, name: &str, role: &str, expected_file: Option<&str>) -> Vec<Value> {
        let proofs: Vec<_> = rows(&self.home.join(format!("{name}.jsonl"))).into_iter()
            .filter(|event| event["method"] == "sandbox/probe" && event["params"]["role"] == role)
            .map(|event| event["params"].clone()).collect();
        assert!(!proofs.is_empty(), "{role} must launch a real fixture process");
        for proof in &proofs {
            assert_eq!(proof["app_container"], true, "{role} must launch in AppContainer: {proof}");
            let caps = proof["capabilities"].as_array().unwrap();
            assert!(caps.iter().any(|sid| sid == "S-1-15-3-1")
                && !caps.iter().any(|sid| sid == "S-1-15-3-2" || sid == "S-1-15-3-3"),
                "{role} must have outbound internetClient only: {caps:?}");
            for denied in ["outside_write", "outside_read", "repo_metadata", "undeclared", "staged_write"] {
                assert_eq!(proof[denied], false, "{role} must deny {denied}: {proof}");
            }
            assert_eq!(proof["staged"], json!(expected_file), "{role} declared review file");
        }
        proofs
    }
}

fn with_active_store() -> Fixture {
    let mut f = Fixture::new();
    let g = axiom::goal::open(&f.home, "fixture", "sandbox fixture", f.repo.to_str()).unwrap();
    axiom::goal::set_mode(&f.home, "fixture", "change").unwrap();
    f.store = orch::store_for_goal(&f.home, &g).unwrap();
    fs::create_dir_all(f.store.join("inbox")).unwrap();
    fs::write(f.store.join("units.tsv"), HEADER).unwrap();
    f
}

#[test]
fn council_and_countersign_launches_use_declared_inputs_and_native_sandbox() {
    let f = with_active_store();
    let providers = Providers::new(&f);
    providers.answers("astra", json!([
        {"match":"Council ruling for","reply":{"choice":"narrowed","reason":"Check the scope"}},
        {"match":"COUNCIL PHASE","reply":{"stances":[],"approved":false}}
    ]));
    providers.answers("fable", json!([
        {"match":"AXIOM-ENGINE arbiter","reply":{"uphold":"core","reason":"The original scope applies"}}
    ]));
    providers.answers("argon", json!([]));
    let cli = || {
        let mut cli = f.cli();
        cli.env_remove("CLAUDE_PLUGIN_DATA")
            .env("AXIOM_ADVANCED_RESEARCH", "1")
            .env("AXIOM_COUNCIL_GEMINI_TRANSPORT", "agy")
            .env("AXIOM_COUNCIL_ARGON_EVERY_ROUND", "0")
            .env("AXIOM_COUNCIL_ROUNDS", "2")
            .env("AXIOM_CODEX_CMD", providers.command("codex", "astra", &[&common::tested_codex_flag()]))
            .env("AXIOM_CLAUDE_CMD", providers.command("member", "fable", &["--fake-scenario=disagree"]))
            .env("AXIOM_AGY_CMD", providers.command("member", "argon", &["--fake-scenario=disagree"]));
        cli
    };
    let plan = f.store.join("plan.json");
    let schema = f.store.join("plan.schema.json");
    fs::write(&plan, r#"{"claims":[{"claim":"Preserve cache checks","evidence":"src/lib.rs:1"}]}"#).unwrap();
    fs::write(&schema, r#"{"type":"object","properties":{"claims":{"type":"array"}},"required":["claims"]}"#).unwrap();
    let leaf = f.repo.join("SKILL.md");
    fs::write(&leaf, "council-leaf-marker").unwrap();
    let project = g_project(&f);
    let result = f.bridge_with(cli(), "council", json!({
        "action":"run","project":project,"plan_path":plan,"schema_path":schema,"cwd":f.repo,
        "brief":format!("Use the declared principle in `{}`.", leaf.display())
    }));
    assert!(f.store.join("council.json").is_file(), "the production council must persist its debate: {result}");
    for role in ["astra", "fable", "argon"] {
        let proofs = providers.checked(role, role, None);
        assert!(proofs.iter().all(|p| p["packet"] == true), "{role} must receive the declared packet");
        if role == "argon" {
            assert!(proofs.iter().all(|p| p["schema"] == true), "Argon must receive the staged turn schema");
        }
    }
    let council: Value = serde_json::from_slice(&fs::read(f.store.join("council.json")).unwrap()).unwrap();
    let claim = council["claims"].as_array().unwrap().iter()
        .find(|c| c["status"] != "consensus").expect("the fixture must leave an open claim");
    axiom::engine::policy::set(&f.store, "dual_core", "on").unwrap();
    let ruled = f.bridge_with(cli(), "council", json!({
        "action":"rule","project":project,"plan_path":plan,
        "rulings":[{"id":claim["id"],"decision":"upheld","reason":"Preserve coverage"}]
    }));
    providers.checked("astra", "countersign", None);
    providers.checked("fable", "arbiter", None);
    assert!(ruled["dual_core"][0]["verdict"].as_str().is_some_and(|v| v.starts_with("Upheld")), "{ruled}");
}

fn g_project(f: &Fixture) -> String {
    f.store.parent().unwrap().file_name().unwrap().to_str().unwrap().to_owned()
}

#[test]
fn bridge_review_and_selfcheck_launch_with_only_the_verified_scope() {
    use axiom::codex::routing::{write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier};

    axiom::cli::compose::compose();
    let f = with_active_store();
    let providers = Providers::new(&f);
    providers.answers("codex", json!([
        {"match":"AXIOM-ENGINE reviewer review","reply":{"verdict":"pass","findings":[]}}
    ]));
    fs::create_dir(f.repo.join("tests")).unwrap();
    fs::write(f.repo.join("tests/probe.py"),
        "from pathlib import Path\nimport unittest\nclass Probe(unittest.TestCase):\n    def test_scope(self):\n        self.assertIn('42', Path('src/lib.rs').read_text())\nunittest.main(verbosity=2)\n").unwrap();
    f.git(&["add", "tests/probe.py"]);
    f.git(&["commit", "-qm", "fixture matrix"]);
    let verify = proof_fixture::verify_with_quality(&f.store, "one", "echo ok");
    let python = common::python();
    #[cfg(windows)]
    let python = python.replace('\\', "/");
    f.map(&block("m", "src/lib.rs tests/probe.py", "none", "echo ok"));
    f.unit("one", "m", "pending", &format!(
        "GOAL check the staged change\nRISK trivial\nSCOPE src/lib.rs tests/probe.py\nVERIFY {verify}\nCONTRACT read the verified scope\nTEST_MATRIX\na | behaviour | tests/probe.py::test_scope | checked source | \"{}\" tests/probe.py\nCONTEXT\nFAKE_SELFCHECK {}\n",
        python, json!({"status":"pass","changed":false,"fixed":0,"findings":[]})
    ));
    let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&f.store, "one", "sol", &f.repo, false).unwrap()
        else { panic!("fixture must begin a real attempt") };
    write_snapshot(&f.store, &RoutingSnapshot {
        unit: "one".into(), attempt_id: attempt_id.clone(), role: "worker".into(),
        tier: Some(Tier::Sol), effort: Some(Effort::High), risk: Some(Risk::Trivial),
        model: "gpt-6.2-sol".into(), rule: Rule::Brief, reason: "sandbox fixture".into(),
        settings_version: None,
    }).unwrap();
    orch::record_red(&f.store, "one", &attempt_id, &f.repo).unwrap();
    let base_tree = orch::snapshot(&f.repo, &["src/lib.rs".into(), "tests/probe.py".into()]);
    fs::write(f.repo.join("src/lib.rs"), SOURCE).unwrap();
    orch::append_evidence(&f.store, "one", &orch::Evidence {
        kind: "run".into(), command: "gpt-6.2-sol".into(), exit_code: 0,
        commit: base_tree, ts: base::now_iso(),
    }).unwrap();
    orch::release_claim(&f.store, "one", &attempt_id).unwrap();
    assert_eq!(orch::record_verify(&f.store, "one", &f.repo).unwrap().exit_code, 0);
    proof_fixture::proof_for_verify(&f.store, "one", &f.git(&["rev-parse", "HEAD"]));
    axiom::engine::policy::set(&f.store, "reviewer", "astra-max").unwrap();
    let call = |args: Value| {
        let mut cli = f.cli();
        cli.env_remove("CLAUDE_PLUGIN_DATA")
            .env("AXIOM_CODEX_CMD", providers.command("codex", "codex",
            &[&common::tested_codex_flag(), "--fake-models=gpt-6.2-sol,gpt-6.2-astra"]));
        f.bridge_with(cli, "orch", json!({"project":g_project(&f),"args":args}))
    };
    let selfcheck = call(json!(["selfcheck", "one", "--repo", f.repo]));
    assert_eq!(selfcheck["status"], "completed", "production Bridge self-check: {selfcheck}");
    providers.checked("codex", "selfcheck", Some(SOURCE));
    orch::review_pack(&f.store, "one", &f.repo).unwrap();
    let review = call(json!(["review", "one", "--repo", f.repo, "--reviewer", "engine-astra:"]));
    assert_eq!(review["status"], "completed", "production Bridge reviewer: {review}");
    providers.checked("codex", "review", Some(SOURCE));
}
