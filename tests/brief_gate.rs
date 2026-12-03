mod common;
use axiom::orch::{anchor_text, brief_gate, parse, Anchor};
use axiom::seams::contracts::RowKind;
use std::fs;

const MAP: &str = "## component
PURPOSE a component
PATHS src/ tests/
DEPENDS none
CONTRACT `fn run()`
ACCEPT tests/smoke.rs `cargo test --test smoke`
SERVES A01
";

const BASIC: &str = "GOAL implement component
SCOPE tests/smoke.rs
VERIFY cargo test --test smoke
";

#[test]
fn routing_callers_supply_settings_and_brief_data() {
    let bridge = include_str!("../src/bridge/codex_tool.rs");
    let policy = include_str!("../src/engine/policy.rs");
    assert!(
        bridge.contains("brief_gate::for_attempt(")
            && !policy.contains("codex::routing::routed_store"),
        "routing callers must use the orch entry and supply settings"
    );
}

#[test]
fn restore_reads_rules_as_data() {
    assert!(
        !include_str!("../src/orch/restore.rs").contains("crate::engine::FILES"),
        "restore must take dispatcher rules as data"
    );
}

#[test]
fn redispatch_brief_missing_new_evidence_refused() {
    let store = lint_store("src/");
    let p = store.path();
    let _initial = brief_gate::dispatch_evidence(p, "u", BASIC);
    let bytes = "{\"findings\":[{\"rule\":\"scope\"}]}\n";
    fs::write(p.join("reports/u.verdict.json"), bytes).unwrap();
    let path = "reports/u.verdict.json";
    let stale = brief_gate::dispatch_evidence(p, "u", BASIC).err();
    assert!(
        stale.is_some_and(|e| e.kind == "brief_stale_evidence" && e.message.contains(path)),
        "redispatch must name the missing evidence path and SHA"
    );
    let text = format!(
        "{BASIC}CONTEXT\n  EVIDENCE {path} {}\n",
        axiom::seams::sha256_hex(bytes.as_bytes())
    );
    assert!(brief_gate::dispatch_evidence(p, "u", &text).is_ok());
}

fn proof_receipt(unit: &str, tree: &str) -> serde_json::Value {
    serde_json::json!({
        "v": 1,
        "unit": unit,
        "attempt_id": "fixture-attempt",
        "tree": tree,
        "e01_revision": {"status": "PASS", "commit": tree},
        "e02_repro": {"status": "NOT_RUN"},
        "e03_run": [
            {"status": "PASS", "kind": "types", "command": "cargo check", "exit": 0},
            {"status": "PASS", "kind": "lint", "command": "axiom lint --code", "exit": 0},
            {"status": "PASS", "kind": "matrix", "command": "echo ok", "exit": 0}
        ],
        "e04_proof": {"status": "PASS", "kind": "log", "artifact": "fixture.log"},
        "e05_limits": {"status": "PASS", "not_run": []}
    })
}

#[test]
fn redispatch_requires_the_current_proof_receipt() {
    let store = lint_store("src/");
    let p = store.path();
    brief_gate::dispatch_evidence(p, "u", BASIC).unwrap();
    let mut receipt = proof_receipt("u", "tree:fixture");
    axiom::orch::proof::record(p, "u", &receipt).unwrap();
    let path = "evidence/proof.jsonl";
    let row = format!("{path}#L1");
    let digest = || axiom::seams::sha256_hex(&fs::read(p.join(path)).unwrap());
    let first = digest();
    assert!(
        brief_gate::dispatch_evidence(p, "u", BASIC)
            .is_err_and(|e| e.kind == "brief_stale_evidence" && e.message.contains(&format!("{row} {first}"))),
        "redispatch must cite the exact newly recorded proof receipt"
    );
    let with_first = format!("{BASIC}CONTEXT\n  EVIDENCE {row} {first}\n");
    brief_gate::dispatch_evidence(p, "u", &with_first).unwrap();
    receipt["e04_proof"]["artifact"] = "different.log".into();
    axiom::orch::proof::record(p, "u", &receipt).unwrap();
    let next = digest();
    assert!(
        brief_gate::dispatch_evidence(p, "u", &with_first)
            .is_err_and(|e| e.kind == "brief_stale_evidence" && e.message.contains(&format!("{row} {next}"))),
        "replacing a receipt must invalidate the old digest"
    );
    brief_gate::dispatch_evidence(
        p,
        "u",
        &format!("{BASIC}CONTEXT\n  EVIDENCE {row} {next}\n"),
    )
    .unwrap();
}

#[test]
fn architecture_groups_run_on_candidate_before_review() {
    if std::env::var_os("P5_FIXTURE_CHILD").is_none() {
        let home = tempfile::tempdir().unwrap();
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "architecture_groups_run_on_candidate_before_review",
                "--nocapture",
            ])
            .env("P5_FIXTURE_CHILD", "1")
            .env("AXIOM_HOME", home.path())
            .env("CARGO_BUILD_BUILD_DIR", home.path().join("intermediates"))
            .env("CARGO_TARGET_DIR", home.path().join("target"))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        return;
    }
    let store = lint_store("src/");
    let repo = tempfile::tempdir().unwrap();
    let p = repo.path();
    let git = |args: &[&str]| {
        let output = axiom::base::proc::cmd("git").current_dir(p).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "--allow-empty", "-qm", "base"]);
    fs::create_dir(p.join("tests")).unwrap();
    fs::write(
        p.join("Cargo.toml"),
        "[package]\nname='p5_fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        p.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = 'p5_fixture'\nversion = '0.1.0'\n",
    )
    .unwrap();
    fs::write(p.join("tests/desktop_architecture.rs"), format!(r#"
mod deps {{
    #[test]
    #[ignore]
    fn panels() {{
        if std::path::Path::new("bad").exists() {{ panic!("src/desktop/usage.rs:7: view dependency"); }}
    }}
}}
mod tokens {{
    #[test]
    fn panels() {{
        let lock = std::process::Command::new({:?})
            .args(["orch", "--store", {:?}, "unit", "set", "u", "--state", "pending"])
            .output().unwrap();
        assert!(lock.status.success(), "P5 must let a separate process take the D1 store lock: {{lock:?}}");
        if std::path::Path::new("bad").exists() {{ panic!("src/desktop/usage.rs:9: token literal"); }}
    }}
}}
#[test]
fn unrelated() {{ panic!(); }}
"#, env!("CARGO_BIN_EXE_axiom"), store.path().to_str().unwrap())).unwrap();
    fs::write(p.join("bad"), "").unwrap();
    fs::write(store.path().join("modules.md"), MAP.replace("cargo test --test smoke", "cargo test --locked --offline --test desktop_architecture -- deps::panels tokens::panels --include-ignored && never-run-this")).unwrap();
    let tree = axiom::orch::snapshot(p, &["src/".into()]);
    let mut receipt = proof_receipt("u", &tree);
    receipt["e01_revision"]["commit"] = serde_json::json!(git(&["rev-parse", "HEAD"]));
    axiom::orch::proof::record(store.path(), "u", &receipt).unwrap();
    let rows = axiom::orch::hooks::before_review(store.path(), "u", p).unwrap();
    for (rule, line) in [("view dependency", 7), ("token literal", 9)] {
        assert!(rows.iter().any(|r| r["rule"] == rule && r["line"] == line && r["path"] == "src/desktop/usage.rs" && r["cause"] == "engine" && r["message"].as_str().is_some_and(|m| m.contains("Use "))), "pre-review must run the selected normal and ignored groups with actionable diagnostics: {rows:?}");
    }
    fs::remove_file(p.join("bad")).unwrap();
    assert!(axiom::orch::hooks::before_review(store.path(), "u", p)
        .unwrap()
        .is_empty());
}

fn verified_review_fixture() -> (tempfile::TempDir, tempfile::TempDir, String) {
    axiom::cli::compose::compose();
    use axiom::orch::{self, Evidence};
    let store = lint_store("src/");
    let repo = tempfile::tempdir().unwrap();
    let p = repo.path();
    assert!(axiom::base::proc::cmd("git").args(["init", "-q"]).current_dir(p).status().unwrap().success());
    fs::create_dir(p.join("src")).unwrap();
    let scope = ["src/".into()];
    let base = orch::snapshot(p, &scope);
    fs::write(p.join("src/unlisted.md"), "# new\n").unwrap();
    let tree = orch::snapshot(p, &scope);
    for (kind, commit) in [("run", base), ("verify", tree.clone())] {
        orch::append_evidence(store.path(), "u", &Evidence {
            kind: kind.into(), command: "echo ok".into(), exit_code: 0,
            commit, ts: "fixture".into(),
        }).unwrap();
    }
    orch::proof::record(store.path(), "u", &proof_receipt("u", &tree)).unwrap();
    fs::write(store.path().join("reports/u.verify.txt"), "ok\n").unwrap();
    (store, repo, tree)
}

#[test]
fn review_pack_command_rejects_lint_before_publishing() {
    let (store, repo, _) = verified_review_fixture();
    let pack = axiom::orch::pack_path(store.path(), "u");
    let args = ["review-pack", "u", "--repo", repo.path().to_str().unwrap()].map(str::to_owned);
    let rejected = axiom::orch::run(store.path(), &args, false, false);
    assert!(
        rejected.exit_code != 0 && rejected.stderr.contains("pre_review_lint")
            && rejected.stderr.contains("src/unlisted.md") && !pack.exists(),
        "review-pack must refuse a violating tree before publishing a pack: {rejected:?}"
    );
    fs::write(store.path().join("unit.brief"), "GOAL lint fixture\nSCOPE src/unlisted.md\nVERIFY echo ok\n").unwrap();
    let allowed = axiom::orch::run(store.path(), &args, false, false);
    assert_eq!(allowed.exit_code, 0, "{allowed:?}");
    assert!(pack.is_file());
}

#[test]
fn direct_reviewer_rechecks_lint_with_an_existing_pack() {
    use axiom::{codex::AppServer, engine::policy, orch, review::roles};
    let (store, repo, tree) = verified_review_fixture();
    let p = store.path();
    policy::set(p, "reviewer", "astra-max").unwrap();
    fs::write(orch::pack_path(p, "u"), format!("# Review pack for unit u\n\nTree reviewed: {tree}\n")).unwrap();
    let log = p.join("fake.jsonl");
    let fake = AppServer::new(common::fake_codex(&[&format!("--fake-log={}", log.display())]))
        .with_slots_home(p.join("slots"));
    let review = roles::engine_review_with_home(&fake, Some(p), p, "u", repo.path());
    assert!(
        review.is_err_and(|e| e.kind == "pre_review_lint" && e.message.contains("src/unlisted.md"))
            && !log.exists(),
        "direct reviewer must recheck the current tree before opening a fake model connection"
    );
}

#[test]
fn matrix_evidence_cannot_deserialize_an_unknown_kind() {
    let invalid = serde_json::json!({
        "id":"row", "kind":"typo", "file":"tests/smoke.rs", "case":"test",
        "assertion":"expected outcome", "command":"cargo test --test smoke"
    });
    assert!(
        serde_json::from_value::<parse::MatrixRow>(invalid).is_err(),
        "persisted TEST_MATRIX rows must reject unknown kinds instead of treating them as new"
    );
}

fn seed_bridge_review_proof(store: &std::path::Path) {
    let repo = std::env::current_dir().unwrap();
    let scope = axiom::orch::unit_brief(store, "u").unwrap().scope;
    let tree = axiom::orch::snapshot(&repo, &scope);
    let mut proof = proof_receipt("u", &tree);
    proof["attempt_id"] = axiom::orch::current_attempt(store, "u").unwrap().unwrap().into();
    axiom::orch::proof::record(store, "u", &proof).unwrap();
}

#[test]
fn fresh_and_resumed_bridge_do_not_dispatch_lint_failures() {
    if let Some(store) = std::env::var_os("AXIOM_TEST_BRIEFS_PROOF_STORE") {
        seed_bridge_review_proof(std::path::Path::new(&store));
        return;
    }
    bridge_lint(BridgeLintCase::FreshAndResumed);
}

#[test]
fn fresh_bridge_preserves_lint_with_a_pending_module_unit() {
    bridge_lint(BridgeLintCase::PendingSibling);
}

#[test]
fn bridge_preserves_lint_found_at_reviewer_dispatch() {
    if std::env::var_os("AXIOM_TEST_BRIEFS_LATE_LINT").is_some() {
        bridge_lint(BridgeLintCase::DuringDispatch);
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let output = axiom::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", "bridge_preserves_lint_found_at_reviewer_dispatch", "--nocapture"])
        .env("AXIOM_TEST_BRIEFS_LATE_LINT", "1")
        .env("AXIOM_HOME", home.path())
        .env("CARGO_BUILD_BUILD_DIR", home.path().join("intermediates"))
        .env("CARGO_TARGET_DIR", home.path().join("target"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

enum BridgeLintCase {
    FreshAndResumed,
    PendingSibling,
    DuringDispatch,
}

fn bridge_lint(case: BridgeLintCase) {
    use axiom::{bridge::{call, Bridge, Config}, engine::policy, orch};
    use serde_json::json;
    axiom::cli::compose::compose();
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    let p = repo.as_path();
    let store = orch::store_for(home.path(), "fixture").unwrap();
    let pending = matches!(case, BridgeLintCase::PendingSibling);
    let late = matches!(case, BridgeLintCase::DuringDispatch);
    fs::create_dir_all(p.join("src")).unwrap();
    fs::create_dir_all(&store).unwrap();
    assert_eq!(orch::run(&store, &["init".into()], false, false).exit_code, 0);
    write_lint_store(&store, "src/");
    if late {
        fs::create_dir(p.join("tests")).unwrap();
        fs::write(p.join("Cargo.toml"),
            "[package]\nname='late_p5_fixture'\nversion='0.1.0'\nedition='2021'\n").unwrap();
        fs::write(p.join("Cargo.lock"),
            "version = 4\n[[package]]\nname = 'late_p5_fixture'\nversion = '0.1.0'\n").unwrap();
        fs::write(p.join("tests/desktop_architecture.rs"), r#"
mod deps {
    #[test]
    fn panels() {
        let config = std::fs::read_to_string(".git/config").unwrap();
        assert!(!config.contains("late-lint"), "src/mod.py:7: view dependency");
    }
}
"#).unwrap();
        fs::write(store.join("modules.md"), MAP.replace(
            "cargo test --test smoke",
            "cargo test --locked --offline --test desktop_architecture -- deps::panels && git config fixture.late-lint true",
        )).unwrap();
    }
    if pending {
        let units = store.join("units.tsv");
        let rows = fs::read_to_string(&units).unwrap();
        let sibling = store.join("sibling.brief");
        fs::write(&sibling, "GOAL sibling\nSCOPE tests/\nVERIFY echo ok\n").unwrap();
        fs::write(units, format!("{rows}sibling\tcomponent\tpending\t\t\t\t{}\n", sibling.display())).unwrap();
    }
    let exe = std::env::current_exe().unwrap();
    let store_arg = store.to_str().unwrap();
    let exe = exe.to_str().unwrap();
    let command = format!("\"{exe}\" --exact fresh_and_resumed_bridge_do_not_dispatch_lint_failures");
    let verify = if cfg!(windows) {
        format!("set \"AXIOM_TEST_BRIEFS_PROOF_STORE={store_arg}\" && {command}")
    } else {
        format!("AXIOM_TEST_BRIEFS_PROOF_STORE=\"{store_arg}\" {command}")
    };
    let changes = match case {
        BridgeLintCase::FreshAndResumed => "FAKE_WRITE src/unlisted.md\n",
        BridgeLintCase::PendingSibling => "FAKE_WRITE src/unlisted.md\nFAKE_WRITE src/unlisted-second-document-that-needs-explicit-scope.md\n",
        BridgeLintCase::DuringDispatch => "FAKE_WRITE src/mod.py\n",
    };
    fs::write(store.join("unit.brief"), format!(
        "GOAL lint fixture\nRISK trivial\nSCOPE src/\nVERIFY {verify}\nCONTEXT\n{changes}"
    )).unwrap();
    let git = |args: &[&str]| {
        assert!(axiom::base::proc::cmd("git").args(args).current_dir(p).status().unwrap().success());
    };
    git(&["init", "-q"]);
    fs::write(p.join("src/mod.py"), "baseline\n").unwrap();
    git(&["add", "src/mod.py"]);
    git(&["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "base"]);
    policy::set(&store, "reviewer", "both").unwrap();
    policy::set(&store, "pm_qa", "on").unwrap();
    let log = home.path().join("fake.jsonl");
    let mut config = Config::from_home(Some(home.path().to_path_buf()));
    config.codex = Ok(common::fake_codex(&[&format!("--fake-log={}", log.display())]));
    config.wsl = None;
    config.on_windows = false;
    let bridge = Bridge::new(config);
    let cycle = || call(&bridge, "codex_run", &json!({
        "project":"fixture", "unit":"u", "role":"terra", "cwd":p, "cycle":true
    }))["structuredContent"].clone();
    let assert_blocked = |reply: &serde_json::Value, stage: &str| {
        assert!(
            reply["error"]["kind"] == "pre_review_lint"
                && reply["error"]["message"].as_str().is_some_and(|s| s.contains("src/unlisted.md"))
                && reply["review"].as_array().is_none_or(Vec::is_empty)
                && !fs::read_to_string(&log).unwrap().contains("AXIOM-ENGINE reviewer review"),
            "{stage} bridge must return the lint finding without launching Astra or dispatching Claude/PM QA: {reply}, evidence: {:?}",
            orch::evidence(&store, "u").unwrap_or_default()
        );
    };
    let fresh = cycle();
    if late {
        assert!(
            fresh["error"]["kind"] == "pre_review_lint"
                && fresh["next"] == "fix"
                && fresh["verify_exit"] == 0
                && fresh["accept"]["exit_code"] == 0
                && fresh["changed"]["sample"] == json!(["src/mod.py"])
                && fresh["usage"].is_object(),
            "dispatch-time lint must preserve the verified unit reply and send it to fix: {fresh}"
        );
        let findings: serde_json::Value =
            serde_json::from_str(fresh["error"]["message"].as_str().unwrap()).unwrap();
        assert_eq!(findings[0]["rule"], "view dependency");
        assert_eq!(findings[0]["path"], "src/mod.py");
        assert_eq!(findings[0]["line"], 7);
        assert!(fresh["pack"].is_null() && fresh["paths"].get("pack").is_none());
        assert_eq!(fresh["review"], json!([]));
        assert!(!fs::read_to_string(&log).unwrap().contains("AXIOM-ENGINE reviewer review"));
        return;
    }
    if pending {
        assert!(
            fresh["verify_exit"] == 0
                && fresh["accept"]["ran"] == false
                && orch::read_units(&store).unwrap().iter()
                    .any(|u| u.id == "sibling" && u.state == "pending"),
            "fixture must reach VERIFY with another module unit still pending: {fresh}"
        );
        assert!(
            fresh["error"]["kind"] == "pre_review_lint" && fresh["next"] == "fix",
            "fresh bridge must send a typed lint failure to fix while another unit is pending: {fresh}"
        );
        let findings: Vec<serde_json::Value> =
            serde_json::from_str(fresh["error"]["message"].as_str().unwrap()).unwrap();
        let paths = findings.iter().map(|r| r["path"].as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(paths, ["src/unlisted.md", "src/unlisted-second-document-that-needs-explicit-scope.md"].into());
        assert!(findings.iter().all(|r| r["kind"] == "scope"
            && r["message"] == "new Markdown file must be named explicitly in unit SCOPE"));
        assert_eq!(fresh["changed"]["count"], 2);
        assert!(fresh["usage"].is_object(), "fresh bridge must preserve worker usage: {fresh}");
    }
    assert_blocked(&fresh, "fresh");
    if !pending {
        assert_eq!(fresh["changed"]["sample"], json!(["src/unlisted.md"]));
    }
    assert!(fresh["pack"].is_null());
    let rows = orch::evidence(&store, "u").unwrap();
    let verify = rows.iter().rfind(|r| r.kind == "verify").unwrap();
    assert_eq!(verify.exit_code, 0);
    orch::proof::gate_with_repo(&store, "u", Some(p)).unwrap();
    let pack_path = orch::pack_path(&store, "u");
    assert!(!pack_path.exists(), "fresh lint failure must not publish a pack");
    if pending {
        return;
    }
    orch::append_evidence(&store, "u", &orch::Evidence {
        kind: "accept".into(), command: "echo prior acceptance".into(), exit_code: 0,
        commit: verify.commit.clone(), ts: "fixture".into(),
    }).unwrap();
    fs::write(&pack_path, format!("# Review pack for unit u\n\nTree reviewed: {}\n", verify.commit)).unwrap();
    let before = fs::read_to_string(&log).unwrap();
    let resumed = cycle();
    assert_blocked(&resumed, "resumed");
    assert_eq!(resumed["changed"]["sample"], fresh["changed"]["sample"]);
    assert!(resumed["pack"].is_null());
    assert_eq!(fs::read_to_string(&log).unwrap(), before, "resumed lint must not open a model turn");
}

#[test]
fn slop_finding_preserves_ruled_layers_and_worker_text() {
    let store = lint_store("src/");
    let p = store.path();
    let repo = tempfile::tempdir().unwrap();
    let r = repo.path();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(r)
        .status()
        .unwrap()
        .success());
    fs::create_dir(r.join("src")).unwrap();
    fs::write(r.join("src/lib.rs"), "pub fn before() {}\n").unwrap();
    let base = axiom::orch::snapshot(r, &["src/".into()]);
    fs::write(r.join("src/lib.rs"), "pub fn after() {}\n").unwrap();
    fs::write(p.join("reports/u.changed.json"), "[\"src/lib.rs\"]").unwrap();
    fs::write(
        p.join("reports/u.evidence.tsv"),
        format!("kind\tcommand\texit_code\tcommit\tts\nrun\tfake\t0\t{base}\tfixture\n"),
    )
    .unwrap();
    let layers = serde_json::json!([{"name":"base","modules":["a"]}]);
    fs::create_dir_all(r.join("docs/investigation/council")).unwrap();
    fs::write(
        r.join("docs/investigation/council/record.json"),
        serde_json::json!({"structure":{"layers":layers}}).to_string(),
    )
    .unwrap();
    let result = brief_gate::pre_review_lint_with(p, "u", r, |repo, b, h, l| {
        assert_eq!(l, Some(&layers));
        assert_eq!(repo, r);
        assert_ne!(b, h);
        Ok(vec![serde_json::json!({
            "kind": "slop",
            "path": "src/lib.rs",
            "line": 1,
            "rule": "S03",
            "why": "ruled reason",
            "how": "allowed primitive",
            "message": "[RULE S03] at src/lib.rs:1\nWHY: ruled reason\nHOW TO FIX: allowed primitive\nEXAMPLE: use the existing seam\n",
        })])
    });
    assert!(result.is_ok_and(|rows| rows.iter().any(|r| r["kind"]=="slop" && r["message"]=="[RULE S03] at src/lib.rs:1\nWHY: ruled reason\nHOW TO FIX: allowed primitive\nEXAMPLE: use the existing seam\n")), "pre-review must pass the ruled layers and preserve the violation for the worker");
}

#[test]
fn new_allow_of_correctness_lint_refused_with_reason() {
    let store = lint_store("src/");
    let repo = tempfile::tempdir().unwrap();
    let p = repo.path();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(p)
        .status()
        .unwrap()
        .success());
    fs::create_dir(p.join("src")).unwrap();
    let file = p.join("src/lib.rs");
    let old = "#[allow(unused_must_use)]\nfn old() {}\n";
    fs::write(&file, old).unwrap();
    let tree = axiom::orch::snapshot(p, &["src/".into()]);
    fs::write(
        store.path().join("reports/u.evidence.tsv"),
        format!("kind\tcommand\texit_code\tcommit\tts\nrun\tfake\t0\t{tree}\tfixture\n"),
    )
    .unwrap();
    fs::write(&file, format!("{old}#[allow(\n unused_must_use, reason = \"noise\")]\nfn bad() {{}}\n#[allow(dead_code)]\nfn unexplained() {{}}\n#[allow(dead_code, reason = \"fixture\")]\nfn fine() {{}}\n")).unwrap();
    fs::write(
        store.path().join("reports/u.changed.json"),
        "[\"src/lib.rs\"]",
    )
    .unwrap();
    let rows = brief_gate::pre_review_lint(store.path(), "u", p).unwrap();
    assert!(
        rows.iter().any(|r| r["line"] == 3
            && r["severity"] == "major"
            && r["message"]
                .as_str()
                .unwrap_or("")
                .contains("unused_must_use")),
        "a reason cannot waive a new correctness suppression: {rows:?}"
    );
    assert_eq!(
        rows.iter().filter(|r| r["kind"] == "suppression").count(),
        2
    );
}

fn lint_store(scope: &str) -> tempfile::TempDir {
    axiom::cli::compose::compose();
    let store = tempfile::tempdir().unwrap();
    write_lint_store(store.path(), scope);
    store
}

fn write_lint_store(path: &std::path::Path, scope: &str) {
    fs::create_dir_all(path.join("reports")).unwrap();
    let brief = path.join("unit.brief");
    fs::write(
        &brief,
        format!("GOAL lint fixture\nSCOPE {scope}\nVERIFY echo ok\n"),
    )
    .unwrap();
    fs::write(path.join("modules.md"), MAP).unwrap();
    fs::write(
        path.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tcomponent\tpending\t\t\t\t{}\n",
            brief.display()
        ),
    )
    .unwrap();
}

#[test]
fn diff_outside_paths_yields_scope_finding() {
    let store = lint_store("src/ fixed/");
    let changed = store.path().join("reports/u.changed.json");
    fs::write(
        &changed,
        r#"["src/ok.rs","fixed/outside.rs","tests/outside.rs"]"#,
    )
    .unwrap();
    let rows = brief_gate::pre_review_lint(store.path(), "u", store.path()).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r["kind"] == "scope")
            .map(|r| r["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["fixed/outside.rs", "tests/outside.rs"],
        "scope lint must enforce both PATHS and SCOPE independently"
    );
    fs::write(&changed, r#"["src/ok.rs"]"#).unwrap();
    assert!(
        brief_gate::pre_review_lint(store.path(), "u", store.path())
            .unwrap()
            .is_empty(),
        "changes inside both fences must pass"
    );
}

#[test]
fn verified_diff_finds_new_markdown_omitted_from_changed_report() {
    let store = lint_store("src/");
    let repo = tempfile::tempdir().unwrap();
    let p = store.path();
    let r = repo.path();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(r)
        .status()
        .unwrap()
        .success());
    fs::create_dir(r.join("src")).unwrap();
    fs::write(r.join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
    let scope = ["src/".into()];
    let base = axiom::orch::snapshot(r, &scope);
    fs::write(r.join("src/unlisted.md"), "unlisted\n").unwrap();
    let head = axiom::orch::snapshot(r, &scope);
    assert_ne!(base, head);
    fs::write(
        p.join("reports/u.evidence.tsv"),
        format!("kind\tcommand\texit_code\tcommit\tts\nrun\tfake\t0\t{base}\tfixture\nverify\techo ok\t0\t{head}\tfixture\n"),
    )
    .unwrap();
    axiom::orch::proof::record(p, "u", &proof_receipt("u", &head)).unwrap();
    let rows = axiom::orch::hooks::before_review(p, "u", r).unwrap();
    assert!(
        rows.iter().any(|row| row["kind"] == "scope" && row["path"] == "src/unlisted.md"),
        "the verified diff must be linted even when the changed-path report is missing: {rows:?}"
    );
    fs::write(
        p.join("unit.brief"),
        "GOAL lint fixture\nSCOPE src/ src/unlisted.md\nVERIFY echo ok\n",
    )
    .unwrap();
    assert!(axiom::orch::hooks::before_review(p, "u", r).unwrap().is_empty());
}

#[test]
fn new_md_file_not_named_in_scope_refused() {
    let store = lint_store("src/");
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .current_dir(repo.path())
            .args(args)
            .output()
            .unwrap()
            .status
            .success());
    };
    git(&["init", "-q"]);
    fs::create_dir(repo.path().join("src")).unwrap();
    fs::write(repo.path().join("src/old.md"), "existing\n").unwrap();
    git(&["add", "src/old.md"]);
    let base = axiom::orch::base_snapshot(repo.path(), &["src/".into()]);
    assert!(base.starts_with("tree:"));
    fs::write(
        store.path().join("reports/u.evidence.tsv"),
        format!("kind\tcommand\texit_code\tcommit\tts\nrun\tfake\t0\t{base}\tfixture\n"),
    )
    .unwrap();
    fs::write(repo.path().join("src/new.md"), "new\n").unwrap();
    fs::write(
        store.path().join("reports/u.changed.json"),
        r#"["src/old.md","src/new.md"]"#,
    )
    .unwrap();
    let rows = brief_gate::pre_review_lint(store.path(), "u", repo.path()).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r["kind"] == "scope")
            .map(|r| r["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["src/new.md"],
        "only new Markdown requires explicit SCOPE"
    );
    fs::write(
        store.path().join("unit.brief"),
        "GOAL lint fixture\nSCOPE src/ src/new.md\nVERIFY echo ok\n",
    )
    .unwrap();
    assert!(
        brief_gate::pre_review_lint(store.path(), "u", repo.path())
            .unwrap()
            .is_empty(),
        "explicitly scoped Markdown must pass"
    );
}

#[test]
fn unit_add_without_contract_refused() {
    let store = tempfile::tempdir().unwrap();
    fs::write(store.path().join("modules.md"), MAP).unwrap();
    let failure = axiom::orch::hooks::on_unit_add(store.path(), "component", BASIC).err();
    assert!(
        failure.is_some_and(|f| f.kind == "brief_incomplete" && f.message.contains("CONTRACT")),
        "mapped units without CONTRACT must be refused at registration"
    );
}

fn complete_brief(contract: &str) -> String {
    format!("{BASIC}SERVES A01\nCONTRACT {contract}\nTEST_MATRIX\n  primary | new | tests/smoke.rs::smoke | expected | cargo test --test smoke\nCONTEXT\n  GRAPH_PACKET unavailable\n  PATHS src/ tests/\n  FILE_MAP src/ tests/\n")
}

#[test]
fn race_briefs_never_register() {
    let store = tempfile::tempdir().unwrap();
    let root = store.path();
    assert_eq!(axiom::orch::run(root, &["init".into()], false, false).exit_code, 0);
    let before = fs::read(root.join("units.tsv")).unwrap();
    let file = root.join("race.brief");
    for directive in ["RACE first_pass 1", "RACE_ARM sol high"] {
        fs::write(&file, format!("{BASIC}{directive}\n")).unwrap();
        let args = ["unit", "add", "racer", "--track", "component", "--brief", file.to_str().unwrap()]
            .map(str::to_owned);
        let result = axiom::orch::run(root, &args, false, true);
        assert!(
            result.exit_code != 0
                && result.stderr.contains("RACE dispatch is planned (3.1) by race-dispatch"),
            "{directive} must be refused with the planned feature reason: {result:?}"
        );
        assert!(!result.stderr.contains("panicked"), "{result:?}");
        assert_eq!(fs::read(root.join("units.tsv")).unwrap(), before, "a race brief must never register");
    }
}

#[test]
fn brief_without_restated_wish_goal_refused() {
    let store = tempfile::tempdir().unwrap();
    let p = store.path();
    assert_eq!(axiom::orch::run(p, &["init".into()], false, false).exit_code, 0);
    fs::write(p.join("modules.md"), MAP).unwrap();
    fs::create_dir_all(p.join("astra")).unwrap();
    fs::write(
        p.join("astra/plan.json"),
        r#"{"restated_goal":"Let users find saved work."}"#,
    )
    .unwrap();
    let file = p.join("unit.brief");
    let add = |text: &str| {
        fs::write(&file, text).unwrap();
        let args = ["unit", "add", "u", "--track", "component", "--brief", file.to_str().unwrap()]
            .map(str::to_owned);
        axiom::orch::run(p, &args, false, true)
    };
    let brief = complete_brief("fn run()");
    for candidate in [
        brief.clone(),
        format!("RESTATED_GOAL Let users delete all work.\n{brief}"),
        format!("{brief}RESTATED_GOAL Let users find saved work.\n"),
    ] {
        let result = add(&candidate);
        assert!(
            result.exit_code != 0 && result.stderr.contains("RESTATED_GOAL"),
            "unit add must refuse a missing, different, or pasted wish restatement: {}",
            result.stderr
        );
    }
    let result = add(&format!("RESTATED_GOAL Let users find saved work.\n{brief}"));
    assert_eq!(result.exit_code, 0, "plan restatement must pass: {}", result.stderr);
    let saved = axiom::orch::unit_brief(p, "u").unwrap();
    assert!(saved.text.starts_with("RESTATED_GOAL Let users find saved work.\nGOAL "));
}

#[test]
fn unit_add_warns_on_contract_file_outside_scope() {
    if let Some(root) = std::env::var_os("BRIEF_WARNING_STORE") {
        let p = std::path::Path::new(&root);
        let file = p.join("unit.brief");
        let args = [
            "unit",
            "add",
            "u",
            "--track",
            "component",
            "--brief",
            file.to_str().unwrap(),
        ]
        .map(str::to_owned);
        let out = axiom::orch::run(p, &args, false, false);
        assert_eq!(out.exit_code, 0, "{}", out.stderr);
        return;
    }
    let store = tempfile::tempdir().unwrap();
    let p = store.path();
    assert_eq!(
        axiom::orch::run(p, &["init".into()], false, false).exit_code,
        0
    );
    fs::write(p.join("modules.md"), MAP).unwrap();
    let file = p.join("unit.brief");
    fs::write(
        &file,
        complete_brief("`fn run()` in `src/lib.rs` and tests/smoke.rs"),
    )
    .unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env("BRIEF_WARNING_STORE", p)
        .env("AXIOM_HOME", p)
        .args([
            "--exact",
            "unit_add_warns_on_contract_file_outside_scope",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "fixture registration: {stderr}");
    assert!(
        stderr.contains("src/lib.rs") && stderr.contains("outside SCOPE"),
        "unit-add must warn without refusing an out-of-scope contract path: {stderr}"
    );
}

#[test]
fn invariant_without_negative_control_refused() {
    let store = tempfile::tempdir().unwrap();
    fs::write(store.path().join("modules.md"), MAP).unwrap();
    let text = complete_brief("fn run(): INVARIANT only legal inputs pass");
    let check = |t: &str| brief_gate::check_brief(store.path(), "component", t);
    assert!(
        check(&text)
            .err()
            .is_some_and(|e| e.message.contains("negative control")),
        "an invariant needs a separate negative control in its matrix"
    );
    let with_control = text.replace("CONTEXT\n", "  negative | failure | tests/smoke.rs::invalid | rejects invalid input | cargo test --test smoke\nCONTEXT\n");
    assert!(check(&with_control).is_ok());
}

#[test]
fn state_machine_brief_without_state_type_refused() {
    let store = tempfile::tempdir().unwrap();
    fs::write(store.path().join("modules.md"), MAP).unwrap();
    let text = complete_brief("fn run()").replace(
        "GOAL implement component\n",
        "GOAL implement component\nRISK state_machine\n",
    );
    assert!(
        brief_gate::check_brief(store.path(), "component", &text)
            .err()
            .is_some_and(|e| e.message.contains("transition")),
        "state-machine CONTRACT must name its state and transitions"
    );
}

#[test]
fn nine_kb_contract_kept_by_reference() {
    let store = tempfile::tempdir().unwrap();
    let map = format!(
        "{}AMENDMENT First\n  keep first\nAMENDMENT Second\n  {}\nAMENDMENT Third\n  keep third\n",
        MAP,
        "α".repeat(4608)
    );
    fs::write(store.path().join("modules.md"), &map).unwrap();
    let anchor = anchor_text(
        store.path(),
        &Anchor {
            rules: false,
            wish: None,
            wish_file: None,
            module: Some("component"),
        },
    );
    assert!(
        anchor.contains("CONTRACT_BUDGET"),
        "oversized CONTRACT needs a reference marker"
    );
    assert!(
        anchor.contains(&axiom::seams::sha256_hex(map.as_bytes())),
        "reference must digest the file bytes"
    );
    for heading in ["AMENDMENT First", "AMENDMENT Second", "AMENDMENT Third"] {
        assert!(
            anchor.contains(heading),
            "missing amendment heading: {heading}"
        );
    }
    assert!(
        !anchor.contains("αα"),
        "a reference replaces rather than truncates a section"
    );
}

#[test]
fn test_matrix_preserves_scaffold_row_kinds() {
    let text = format!("{BASIC}CONTRACT `fn run()`\nTEST_MATRIX\n  legacy | behaviour | tests/smoke.rs::smoke | expected | cargo test --test smoke\n{}",
        RowKind::ALL.iter().map(|kind| {
            format!("  {} | {} | tests/smoke.rs::smoke | expected | cargo test --test smoke\n", kind.as_str(), kind.as_str())
        }).collect::<String>());
    let parsed = parse::parse_brief(&text);
    assert!(
        parsed.is_ok(),
        "brief parser must accept all six scaffold row kinds: {parsed:?}"
    );
    let rows = brief_gate::matrix_rows(&parsed.unwrap());
    assert_eq!(rows[0].class, "behaviour");
    assert_eq!(rows[0].kind, RowKind::New);
    assert_eq!(
        rows.iter().skip(1).map(|row| row.kind).collect::<Vec<_>>(),
        RowKind::ALL
    );
}

#[test]
fn accept_and_full_test_require_portable_commands() {
    for windows in [false, true] {
        for cmd in [
            "CARGO_HOME=x cargo test --test smoke",
            "cargo test | tee log",
            "cd tests && cargo test",
            "cargo test $NAME",
            "cargo test %NAME%",
            "export NAME=x",
            "set NAME=x",
            "cargo test > log",
            "cargo test; echo ok",
            "cargo test &",
        ] {
            let map = MAP.replace("cargo test --test smoke", cmd) + &format!("FULL TEST `{cmd}`\n");
            for module in [Some("component"), None] {
                assert!(
                    parse::lint_map_for_os(&map, None, None, windows)
                        .iter()
                        .any(|problem| problem.kind == "accept_shell"
                            && problem.module.as_deref() == module),
                    "nonportable command must be refused on either platform: {cmd}, {module:?}"
                );
            }
        }
        let cmd =
            "cargo test --test smoke && python -m unittest discover -s tools/ab -p \"test_*.py\"";
        let map = MAP.replace("cargo test --test smoke", cmd) + &format!("FULL TEST `{cmd}`\n");
        assert!(
            !parse::lint_map_for_os(&map, None, None, windows)
                .iter()
                .any(|problem| problem.kind == "accept_shell"),
            "portable command chain must pass"
        );
    }
}

#[test]
fn prototype_brief_without_decision_refused() {
    let store = tempfile::tempdir().unwrap();
    let text = format!("{BASIC}KIND prototype\n");
    let result = brief_gate::check_brief(store.path(), "component", &text);
    assert!(matches!(&result, Err(error) if error.kind == "prototype_decision_required"),
        "prototype requires DECISION even without modules.md: {result:?}");
}

#[test]
fn prototype_scope_outside_scratch_refused() {
    let store = tempfile::tempdir().unwrap();
    let scratch = axiom::base::arena::scratch_root(store.path()).unwrap();
    let check = |scope: &std::path::Path| {
        let text = format!("GOAL prototype\nKIND prototype\nSCOPE {}\nVERIFY echo ok\nDECISION pick using the result\n", scope.display());
        brief_gate::check_brief(store.path(), "component", &text)
    };
    let result = check(&store.path().join("outside"));
    assert!(matches!(&result, Err(error) if error.kind == "prototype_scope"),
        "prototype scope must be confined to scratch: {result:?}");
    assert!(check(&scratch.join("candidate/../..")).is_err(), "scope cannot escape through parent components");
    assert!(check(&scratch.join("candidate")).is_ok(), "scratch scope is accepted");
}
