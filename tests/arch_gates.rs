mod common;
#[path = "../tools/arch/bypass.rs"]
mod bypass;
#[path = "../tools/arch/validate.rs"]
mod validate;
#[path = "../tools/arch/ratchet.rs"]
mod ratchet;
#[path = "../tools/arch/ratchet_tests.rs"]
mod ratchet_tests;
#[path = "../tools/arch/r4_tests.rs"]
mod r4_tests;
#[path = "../tools/arch/parity_tests.rs"]
mod parity_tests;
#[path = "../tools/arch/protocol.rs"]
mod protocol;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const VIEW_KEYS: [&str; 12] = [
    "version",
    "commit",
    "cycles",
    "sccs",
    "domain_edges",
    "big_files",
    "fan_out",
    "layers",
    "upward",
    "fan_out_targets",
    "presentation_bypass",
    "research_bypass",
];

fn read(path: &Path, rule: &str) -> String {
    assert!(
        path.is_file(),
        "{}: {rule}: required file is missing",
        path.display()
    );
    let result = fs::read_to_string(path);
    assert!(
        result.is_ok(),
        "{}: {rule}: cannot read UTF-8: {result:?}",
        path.display()
    );
    result.expect("file readability was asserted")
}

fn baseline() -> (String, Value) {
    let path = common::repo_root().join("engine/arch/baseline.json");
    let text = read(&path, "baseline view");
    let parsed = serde_json::from_str::<Value>(&text);
    assert!(
        parsed.is_ok(),
        "{}: baseline view: malformed JSON: {parsed:?}",
        path.display()
    );
    (text, parsed.expect("baseline JSON validity was asserted"))
}

pub(crate) fn git_init_and_commit(repo: &Path, message: &str) {
    let run = |args: &[&str]| {
        let out = axiom::base::proc::cmd("git")
            .current_dir(repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    if !repo.join(".git").exists() {
        run(&["init", "-b", "main"]);
        run(&["config", "user.email", "test@axiom.invalid"]);
        run(&["config", "user.name", "Axiom Test"]);
    }
    run(&["add", "-A"]);
    run(&["commit", "-m", message]);
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn check(repo: &Path, baseline: &Path, merging: &[&str], final_check: bool) -> ratchet::GateOutcome {
    let root = common::repo_root();
    if repo == root {
        let mut env = ratchet::GateEnv::from_process();
        if !merging.is_empty() {
            env.merging = merging.iter().map(|s| (*s).to_owned()).collect();
        }
        if final_check {
            env.final_check = true;
        }
        ratchet::check_repo_with_env_cached(repo, baseline, &env, Some(&root))
    } else {
        let opts = ratchet::CheckOptions {
            reference: None,
            merging: merging.iter().map(|s| (*s).to_owned()).collect(),
            final_check,
        };
        ratchet::check_repo(repo, baseline, &opts)
    }
}

fn assert_exit(outcome: &ratchet::GateOutcome, expected: i32, file: &str, rule: &str) {
    assert_eq!(
        outcome.code, expected,
        "{file}: {rule}: expected exit {expected}\nstdout:\n{}\nstderr:\n{}",
        outcome.stdout, outcome.stderr
    );
}

#[test]
fn real_tree_resolves_chronos_entry_points() {
    let metrics = axiom::slop::edges(&common::repo_root()).expect("measure current architecture");
    let calls = metrics["bin_uses"].as_array().expect("binary call occurrences");
    for (module, symbol) in [
        ("cli", "cli::main"),
        ("desktop", "desktop::parse_options"),
        ("desktop", "desktop::run"),
    ] {
        assert!(
            calls.iter().any(|call| call["file"] == "src/bin/chronos.rs"
                && call["module"] == module && call["symbol"] == symbol),
            "Q4: the Chronos binary must resolve {symbol}"
        );
    }
}

#[test]
fn real_tree_not_worse_than_baseline() {
    let repo = common::repo_root();
    let path = repo.join("engine/arch/baseline.json");
    assert!(
        path.exists(),
        "engine/arch/baseline.json: real-tree ratchet: baseline is missing"
    );
    let outcome = check(&repo, &path, &[], false);
    assert_exit(&outcome, 0, "engine/arch/baseline.json", "real-tree ratchet");
}

#[test]
fn rust_tool_matches_measure_py_on_deddcbde() {
    let repo = common::repo_root();
    let measured = ratchet::measure_commit(&repo, "deddcbde6f8935f15b71820280b9488f14b70e75");
    assert!(
        measured.is_ok(),
        "Q4 parity: slop::edges must measure deddcbde without error: {measured:?}"
    );
    let rust = measured.unwrap();
    let recorded: Value = serde_json::from_str(&read(
        &repo.join("docs/architecture/data/metrics-r2-deddcbde.json"),
        "deddcbde recorded measure.py output",
    ))
    .expect("recorded metrics-r2-deddcbde.json must be JSON");
    for key in [
        "version",
        "commit",
        "top_modules",
        "edges",
        "cycles",
        "fan_out",
        "domain_edges",
        "pub_mods",
        "group_skips",
        "line_comments",
        "sccs",
        "bin_uses",
        "reexports",
    ] {
        assert_eq!(
            rust[key], recorded[key],
            "Q4 parity: slop::edges[{key}] must match measure.py on deddcbde"
        );
    }
    parity_tests::assert_ignored_parity(&rust["ignored"], &recorded["ignored"]);
    parity_tests::assert_background_parity(
        &rust["private_service_background"],
        &recorded["private_service_background"],
    );
    let rust_big = rust["big_files"].as_array().expect("rust big_files");
    let rust_big_1000: Vec<&Value> = rust_big
        .iter()
        .filter(|row| row["lines"].as_u64().unwrap_or(0) > 1000)
        .collect();
    let py_big_1000: Vec<&Value> = recorded["big_files"]
        .as_array()
        .expect("py big_files")
        .iter()
        .collect();
    assert_eq!(
        rust_big_1000, py_big_1000,
        "Q4 parity: slop::edges big_files (>1000) must match measure.py on deddcbde"
    );
    assert!(
        rust_big
            .iter()
            .all(|row| row["lines"].as_u64().unwrap_or(0) > 800),
        "Q4 PD8: every slop::edges big_files entry must exceed 800 lines"
    );
    let normalize_uses = |value: &Value| {
        let mut rows: Vec<(String, String, String, u64, String)> = value["uses"]
            .as_array()
            .expect("uses array")
            .iter()
            .map(|u| {
                (
                    u["from"].as_str().unwrap().to_owned(),
                    u["to"].as_str().unwrap().to_owned(),
                    u["file"].as_str().unwrap().to_owned(),
                    u["line"].as_u64().unwrap(),
                    u["symbol"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        rows.sort();
        rows
    };
    assert_eq!(
        normalize_uses(&rust),
        normalize_uses(&recorded),
        "Q4 parity: all 5,664 slop::edges uses (from, to, file, line, symbol) must match measure.py on deddcbde"
    );
    let test_flags = |value: &Value| {
        let mut map = std::collections::BTreeMap::new();
        for u in value["uses"].as_array().expect("uses array") {
            let key = (
                u["from"].as_str().unwrap().to_owned(),
                u["to"].as_str().unwrap().to_owned(),
                u["file"].as_str().unwrap().to_owned(),
                u["line"].as_u64().unwrap(),
                u["symbol"].as_str().unwrap().to_owned(),
            );
            map.insert(key, u["test_only"].as_bool().unwrap());
        }
        map
    };
    let rust_flags = test_flags(&rust);
    let py_flags = test_flags(&recorded);
    let mut flag_diffs: Vec<(String, u64, bool, bool)> = rust_flags
        .iter()
        .filter_map(|(k, &rv)| {
            let pv = py_flags[k];
            (rv != pv).then(|| (k.2.clone(), k.3, rv, pv))
        })
        .collect();
    flag_diffs.sort();
    assert_eq!(
        flag_diffs,
        vec![
            ("src/desktop/live/quota.rs".into(), 43, false, true),
            ("src/desktop/live/quota.rs".into(), 46, false, true),
            ("src/desktop/live/quota.rs".into(), 48, false, true),
            ("src/desktop/live/quota.rs".into(), 49, false, true),
            ("src/desktop/ux/real/sessions.rs".into(), 45, false, true),
            ("src/desktop/ux/real/sessions.rs".into(), 49, false, true),
        ],
        "Q4 parity: only the 6 lexical #[cfg(test)] struct-field leak sites in measure.py may differ on test_only"
    );
}

#[test]
fn rust_tool_matches_ruled_baseline() {
    let repo = common::repo_root();
    let measured = ratchet::measure_commit(&repo, "deddcbde6f8935f15b71820280b9488f14b70e75");
    assert!(
        measured.is_ok(),
        "Q4 ruled baseline: slop::edges must measure deddcbde: {measured:?}"
    );
    let rules: Value =
        serde_json::from_str(&read(&repo.join("tools/arch/ruled_r2.json"), "R2 ruling"))
            .expect("ruled_r2.json must be JSON");
    let summary = ratchet::ruled_summary(&measured.unwrap(), &rules);
    assert!(
        summary.is_ok(),
        "Q4 ruled baseline: summary computation failed: {summary:?}"
    );
    let summary = summary.unwrap();
    assert_eq!(summary.upward_edges, 24, "R2 ruled baseline has 24 upward edges");
    assert_eq!(
        summary.upward_uses, 88,
        "R2 ruled baseline has 88 upward uses after Fable B1 alias resolution"
    );
    assert_eq!(
        summary.same_layer_edges, 12,
        "R2 ruled baseline has 12 same-layer edges"
    );
    assert_eq!(
        summary.same_layer_sccs, 0,
        "R2 ruled baseline has no same-layer SCC"
    );
}

#[test]
fn gate_rejects_same_layer_scc_already_allowed_by_e1() {
    let dir = common::temp();
    let repo = dir.path();
    let src = repo.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("lib.rs"), "pub mod a; pub mod b; pub mod c;").unwrap();
    fs::write(src.join("a.rs"), "pub struct A; use crate::b::B;").unwrap();
    fs::write(src.join("b.rs"), "pub struct B; use crate::c::C;").unwrap();
    fs::write(src.join("c.rs"), "pub struct C;").unwrap();
    let baseline = repo.join("engine/arch/baseline.json");
    fs::create_dir_all(baseline.parent().unwrap()).unwrap();
    fs::write(&baseline, serde_json::json!({
        "version": 1, "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [["a", "b", "c"]], "domain_edges": [],
        "big_files": [], "fan_out": {},
        "layers": [{"layer": 1, "name": "same", "modules": ["a", "b", "c"]}],
        "upward": [], "fan_out_targets": {"a": ["b"], "b": ["c"], "c": ["a"]},
        "presentation_bypass": [], "research_bypass": []
    }).to_string()).unwrap();
    git_init_and_commit(repo, "reference permits an existing E1 component");
    let env = ratchet::GateEnv { base_ref: Some("HEAD^".into()), ..Default::default() };

    fs::write(src.join("c.rs"), "pub struct C; use crate::a::A;").unwrap();
    git_init_and_commit(repo, "form the E1-approved same-layer component");
    let bad = ratchet::check_repo_with_env(repo, &baseline, &env);
    assert!(
        bad.code == 1 && bad.stdout.contains("rule: same_layer_scc\n"),
        "E2: same_layer_scc must independently reject a cycle allowed by E1: {bad:?}"
    );
    for file in ["src/a.rs", "src/b.rs", "src/c.rs"] {
        assert!(bad.stdout.contains(&format!("file: {file}\n")), "E2: missing cycle importer {file}: {bad:?}");
    }
    assert_eq!(bad.stdout.matches("rule: ").count(), 1, "E2: E1 must allow the fixture: {bad:?}");

    fs::write(src.join("c.rs"), "pub struct C;").unwrap();
    git_init_and_commit(repo, "break the same-layer cycle");
    let clean = ratchet::check_repo_with_env(repo, &baseline, &env);
    assert_eq!(clean.code, 0, "E2: the same-layer DAG must pass: {clean:?}");
}

#[test]
fn gate_reads_base_tree_baseline_without_env() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::create_dir_all(repo.join("engine/arch")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub mod a; pub mod b;").unwrap();
    fs::write(repo.join("src/a.rs"), "").unwrap();
    fs::write(repo.join("src/b.rs"), "pub fn f() {}").unwrap();
    let strict = serde_json::json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [],
        "sccs": [],
        "domain_edges": [],
        "big_files": [],
        "fan_out": {},
        "layers": [
            {"layer": 0, "name": "low", "modules": ["a"]},
            {"layer": 1, "name": "high", "modules": ["b"]}
        ],
        "upward": [],
        "fan_out_targets": {"a": [], "b": []},
        "presentation_bypass": [],
        "research_bypass": []
    });
    fs::write(
        repo.join("engine/arch/baseline.json"),
        serde_json::to_string_pretty(&strict).unwrap(),
    )
    .unwrap();
    git_init_and_commit(repo, "base");
    let tag_base = axiom::base::proc::cmd("git")
        .current_dir(repo)
        .args(["branch", "r13/official"])
        .output()
        .unwrap();
    assert!(tag_base.status.success());

    fs::write(repo.join("src/a.rs"), "pub fn call() { crate::b::f(); }").unwrap();
    let mut tampered = strict.clone();
    tampered["fan_out"] = serde_json::json!({"a": ["b"]});
    tampered["upward"] = serde_json::json!([{
        "from": "a",
        "to": "b",
        "owners": ["owner-a"],
        "break_side": "from",
        "method": "pass data"
    }]);
    fs::write(
        repo.join("engine/arch/baseline.json"),
        serde_json::to_string_pretty(&tampered).unwrap(),
    )
    .unwrap();
    git_init_and_commit(repo, "tampered candidate");

    let outcome = ratchet::check_repo_with_env(
        repo,
        &repo.join("engine/arch/baseline.json"),
        &ratchet::GateEnv::default(),
    );
    assert_exit(
        &outcome,
        1,
        "tampered candidate",
        "gate_reads_base_tree_baseline_without_env",
    );
    assert!(
        outcome.stdout.contains("rule: baseline_growth"),
        "Q4: gate must catch tampered candidate baseline via git show <base>:engine/arch/baseline.json without env\nstdout:\n{}",
        outcome.stdout
    );

    let no_ref_dir = common::temp();
    let no_ref = no_ref_dir.path();
    fs::create_dir_all(no_ref.join("src")).unwrap();
    fs::create_dir_all(no_ref.join("engine/arch")).unwrap();
    fs::write(no_ref.join("src/lib.rs"), "pub mod a; pub mod b;").unwrap();
    fs::write(no_ref.join("src/a.rs"), "").unwrap();
    fs::write(no_ref.join("src/b.rs"), "").unwrap();
    fs::write(
        no_ref.join("engine/arch/baseline.json"),
        serde_json::to_string_pretty(&strict).unwrap(),
    )
    .unwrap();
    git_init_and_commit(no_ref, "no base ref");
    let missing = ratchet::check_repo_with_env(
        no_ref,
        &no_ref.join("engine/arch/baseline.json"),
        &ratchet::GateEnv::default(),
    );
    assert_exit(&missing, 2, "missing base ref", "fail closed without env");
}

#[test]
fn baseline_has_potato_edge_classes_with_owners_and_lowered_targets() {
    let (_, data) = baseline();
    assert!(
        data.get("presentation_bypass").is_some(),
        "R4: engine/arch/baseline.json must contain presentation_bypass"
    );
    assert!(
        data.get("research_bypass").is_some(),
        "R4: engine/arch/baseline.json must contain research_bypass"
    );
    let validation = bypass::validate_bypass_classes(&data);
    assert!(
        validation.is_ok(),
        "R4: baseline Potato edge classes must validate cleanly: {validation:?}"
    );
    assert_eq!(
        data["fan_out_targets"]["desktop"],
        serde_json::json!(["base", "seams", "service"]),
        "R4: desktop fan_out_targets must be lowered to base, seams, service"
    );
    assert_eq!(
        data["fan_out_targets"]["cli"],
        serde_json::json!(["base", "seams", "service"]),
        "R4: cli fan_out_targets must be lowered to base, seams, service"
    );
    assert_eq!(
        data["fan_out_targets"]["paper"],
        serde_json::json!(["base", "research_program", "seams"]),
        "R4: paper fan_out_targets must be lowered to base, research_program, seams"
    );
    assert_eq!(
        data["fan_out_targets"]["research_program"],
        serde_json::json!(["base", "seams"]),
        "R4: research_program fan_out_targets must be lowered to base, seams"
    );
}

#[test]
fn no_python_tools_remain_in_tools_arch() {
    let dir = common::repo_root().join("tools/arch");
    let mut py_files = Vec::new();
    for entry in fs::read_dir(&dir).expect("read tools/arch") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("py") {
            py_files.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    py_files.sort();
    assert!(
        py_files.is_empty(),
        "Q4: tools/arch/*.py must be deleted after parity, found: {py_files:?}"
    );
}

#[test]
fn council_metering_has_no_research_program_dependency() {
    let repo = common::repo_root();
    let offenders: Vec<_> = ["src/council/mod.rs", "src/council/member.rs"]
        .into_iter()
        .filter(|file| read(&repo.join(file), "R2-1 council metering").contains("research_program::"))
        .collect();
    assert!(
        offenders.is_empty(),
        "R2-1: council metering must not depend on research_program: {offenders:?}"
    );
}

#[test]
fn baseline_has_known_commit_and_view_keys() {
    let (text, data) = baseline();
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("  \""))
        .filter_map(|line| line.split_once('"').map(|(key, _)| key))
        .collect();
    assert_eq!(
        keys, VIEW_KEYS,
        "engine/arch/baseline.json: baseline view keys and order"
    );
    assert_eq!(
        data["version"], 1,
        "engine/arch/baseline.json: baseline view version"
    );
    let commit = data["commit"].as_str().expect("commit must be a string");
    assert!(
        commit.len() == 40
            && commit
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "engine/arch/baseline.json: known commit must be 40 lowercase hex digits: {commit:?}"
    );
    assert_eq!(
        data.as_object().expect("baseline object").len(),
        VIEW_KEYS.len(),
        "engine/arch/baseline.json: baseline view must contain only its twelve keys"
    );
}

#[test]
fn ruled_metadata_matches_recorded_evidence() {
    let repo = common::repo_root();
    let rules: Value =
        serde_json::from_str(&read(&repo.join("tools/arch/ruled_r2.json"), "R2 ruling"))
            .expect("R2 ruling must be JSON");
    let rules_r4: Value =
        serde_json::from_str(&read(&repo.join("tools/arch/ruled_r4.json"), "R4 ruling"))
            .expect("R4 ruling must be JSON");
    let proposal: Value = serde_json::from_str(&read(
        &repo.join("docs/architecture/data/layer-proposal-r2.json"),
        "R2 evidence",
    ))
    .expect("R2 proposal must be JSON");
    let (_, data) = baseline();
    assert_eq!(
        rules["upward"].as_array().map(Vec::len),
        Some(24),
        "R2-3 records exactly 24 ruled upward edges"
    );
    assert_eq!(
        data["layers"], rules["layers"],
        "R2-1 layer order cannot drift"
    );
    let r2_targets = proposal["ruling"]["fan_out_targets"]
        .as_object()
        .expect("R2 fan_out_targets");
    let lowered = rules_r4["lowered_fan_out_targets"]
        .as_object()
        .expect("R4 lowered_fan_out_targets");
    for (module, targets) in data["fan_out_targets"]
        .as_object()
        .expect("baseline fan_out_targets")
    {
        let expected = lowered
            .get(module)
            .unwrap_or_else(|| r2_targets.get(module).expect("R2 target for module"));
        assert_eq!(
            targets, expected,
            "R2-5/R4 fan-out target mismatch for {module}"
        );
        let cur_set: BTreeSet<&str> = targets
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let r2_set: BTreeSet<&str> = r2_targets[module]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            cur_set.is_subset(&r2_set),
            "R4 fan-out target for {module} may only lower R2-5 target"
        );
    }
    let mut refresh: Value = serde_json::from_str(&read(
        &repo.join("tools/arch/refresh_am169.json"),
        "AM-169 integrator refresh",
    ))
    .expect("AM-169 refresh must be JSON");
    // AM-179 approves the nine CLI session uses measured on 64cee35e.
    let cli_session = refresh["presentation_bypass"]
        .as_array_mut()
        .expect("AM-169 presentation bypasses")
        .iter_mut()
        .find(|entry| entry["from"] == "cli" && entry["to"] == "session")
        .expect("AM-169 CLI session allowance");
    cli_session["owner_files"]["arch-layers"]
        .as_array_mut()
        .expect("arch-layers CLI session files")
        .push("src/cli/sessions.rs".into());
    cli_session["rows"]
        .as_array_mut()
        .expect("CLI session bypass rows")
        .push(serde_json::json!({
            "file": "src/cli/sessions.rs",
            "from": "cli",
            "owner": "arch-layers",
            "test_only": false,
            "to": "session",
            "uses": 9
        }));
    let am180: Value = serde_json::from_str(&read(
        &repo.join("tools/arch/refresh_am180.json"),
        "AM-180 integrator refresh",
    ))
    .expect("AM-180 refresh must be JSON");
    for class in ["presentation_bypass", "research_bypass"] {
        let history = refresh[class].as_array_mut().expect("historical bypass edges");
        for row in am180[class].as_array().expect("AM-180 measured rows") {
            let edge = history.iter_mut()
                .find(|edge| edge["from"] == row["from"] && edge["to"] == row["to"])
                .expect("AM-180 refresh applies to an existing edge");
            let rows = edge["rows"].as_array_mut().expect("historical bypass rows");
            if let Some(prior) = rows.iter_mut().find(|prior| prior["file"] == row["file"]) {
                assert_eq!(prior["owner"], row["owner"], "AM-180 preserves the owner");
                *prior = row.clone();
            } else {
                rows.push(row.clone());
                let owner = row["owner"].as_str().expect("AM-180 row owner");
                edge["owner_files"][owner].as_array_mut().expect("existing edge owner")
                    .push(row["file"].clone());
            }
        }
    }
    bypass::validate_bypass_classes(&refresh).expect("ruled bypass evidence must remain valid");
    assert!(
        bypass::bypass_reference_ok(&data, &refresh, None),
        "R4 bypass allowances may only shrink from the AM-169, AM-179 and AM-180 integrator refreshes"
    );
    let allowed = rules["upward"].as_array().expect("R2 upward list");
    for edge in data["upward"].as_array().expect("baseline upward list") {
        assert!(
            allowed.contains(edge),
            "R2 upward debt only shrinks, with unchanged importer owners: {edge}"
        );
    }
    assert_eq!(
        proposal["summary"]["upward_edges"], 24,
        "R2 full-symbol proposal upward edge count"
    );
    assert_eq!(
        proposal["ruling"]["upward"], rules["upward"],
        "R2 proposal ruling.upward must match tools/arch/ruled_r2.json"
    );
    for edge in proposal["upward"].as_array().expect("proposal upward list") {
        assert!(
            edge["symbols"]
                .as_array()
                .is_some_and(|symbols| !symbols.is_empty()),
            "R2-5 every upward edge needs its complete measured symbols"
        );
        assert!(
            allowed.contains(&edge["ruling"]),
            "R2 proposal retains the ruled method and importer owners"
        );
    }
}

#[test]
fn ruled_metadata_has_no_unassigned_files() {
    let repo = common::repo_root();
    let rules: Value =
        serde_json::from_str(&read(&repo.join("tools/arch/ruled_r2.json"), "R3 ruling"))
            .expect("ruled metadata must be JSON");
    let (_, data) = baseline();
    for (name, value) in [
        ("tools/arch/ruled_r2.json", &rules),
        ("engine/arch/baseline.json", &data),
    ] {
        for edge in value["upward"].as_array().expect("upward list") {
            assert!(
                edge.get("unassigned_files").is_none(),
                "{name}: ruling-r3 item 9: unassigned_files must be empty, found on {} -> {}",
                edge["from"],
                edge["to"]
            );
        }
    }
    for key in ["presentation_bypass", "research_bypass"] {
        for edge in data[key].as_array().expect("bypass list") {
            assert!(
                edge.get("unassigned_files").is_none(),
                "engine/arch/baseline.json: {key} unassigned_files must be empty"
            );
        }
    }
}

#[test]
fn default_reference_uses_isolated_temp_paths() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("engine/arch")).unwrap();
    fs::write(repo.join("engine/arch/baseline.json"), "{\"v\":1}\n").unwrap();
    git_init_and_commit(repo, "first");
    assert!(axiom::base::proc::cmd("git")
        .current_dir(repo)
        .args(["branch", "ref-one"])
        .output()
        .unwrap()
        .status
        .success());
    fs::write(repo.join("engine/arch/baseline.json"), "{\"v\":2}\n").unwrap();
    git_init_and_commit(repo, "second");
    assert!(axiom::base::proc::cmd("git")
        .current_dir(repo)
        .args(["branch", "ref-two"])
        .output()
        .unwrap()
        .status
        .success());
    let first = ratchet::extract_git_reference(repo, "ref-one").expect("extract ref-one");
    let second = ratchet::extract_git_reference(repo, "ref-two").expect("extract ref-two");
    assert_ne!(
        first.as_path(),
        second.as_path(),
        "E2: Git reference extractions must use distinct temp paths"
    );
    assert_eq!(
        fs::read_to_string(first.as_path()).unwrap(),
        "{\"v\":1}\n",
        "E2: first extraction payload must remain intact"
    );
    assert_eq!(
        fs::read_to_string(second.as_path()).unwrap(),
        "{\"v\":2}\n",
        "E2: second extraction payload must remain distinct"
    );
}

fn assert_reference_diagnostic(settings: &[(&str, &str)], expected: &str) {
    let output = axiom::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", "real_tree_not_worse_than_baseline", "--nocapture"])
        .env_remove("AXIOM_ARCH_BASELINE")
        .env_remove("AXIOM_ARCH_MERGING_MODULES")
        .env_remove("AXIOM_ARCH_FINAL")
        .env_remove("AXIOM_ARCH_NO_REFERENCE")
        .env("AXIOM_ARCH_BASE_REF", "invalid ref for fixture")
        .envs(settings.iter().copied())
        .output()
        .unwrap();
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "{settings:?}: missing reference must fail"
    );
    assert!(
        combined.contains(expected),
        "{settings:?}: missing reference diagnostic '{expected}'\n{combined}"
    );
}

#[test]
fn local_reference_diagnostic_explains_merge_base_limit() {
    assert_reference_diagnostic(
        &[],
        "merge-base fallback can retain debt already removed by the integrator",
    );
}

#[test]
fn merge_reference_diagnostic_requires_integrator_copy() {
    assert_reference_diagnostic(
        &[
            ("AXIOM_ARCH_MERGING_MODULES", "arch-metrics"),
            ("AXIOM_ARCH_BASE_REF", "HEAD"),
        ],
        "merge and final checks require AXIOM_ARCH_BASELINE",
    );
}

#[test]
fn final_reference_diagnostic_requires_integrator_copy() {
    assert_reference_diagnostic(
        &[("AXIOM_ARCH_FINAL", "1")],
        "merge and final checks require AXIOM_ARCH_BASELINE",
    );
}

include!("../tools/arch/evidence_tests.rs");
