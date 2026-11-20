mod common;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const VIEW_KEYS: [&str; 10] = [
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

const DEFAULT_BASE_REF: &str = "r13/official";
const LOCAL_REFERENCE_LIMIT: &str = "The local check is weaker because the merge-base fallback can retain debt already removed by the integrator.";

struct ReferencePath {
    path: PathBuf,
    _temp: Option<tempfile::TempDir>,
}

impl ReferencePath {
    fn as_path(&self) -> &Path {
        &self.path
    }
}

fn default_reference(require_integrator_copy: bool) -> Option<ReferencePath> {
    if let Some(path) = std::env::var_os("AXIOM_ARCH_BASELINE") {
        return Some(ReferencePath {
            path: PathBuf::from(path),
            _temp: None,
        });
    }
    assert!(
        !require_integrator_copy,
        "E2: merge and final checks require AXIOM_ARCH_BASELINE pointing to the integrator's current copy. {LOCAL_REFERENCE_LIMIT}"
    );
    if std::env::var("AXIOM_ARCH_NO_REFERENCE").as_deref() == Ok("1") {
        eprintln!("arch_gates: AXIOM_ARCH_NO_REFERENCE=1, the baseline comparison did NOT run. {LOCAL_REFERENCE_LIMIT}");
        return None;
    }
    let repo = common::repo_root();
    let base = std::env::var("AXIOM_ARCH_BASE_REF").unwrap_or_else(|_| DEFAULT_BASE_REF.to_string());
    Some(extract_git_reference(&repo, &base))
}

fn extract_git_reference(repo: &Path, base: &str) -> ReferencePath {
    let git = |args: &[&str]| {
        let output = Command::new("git").current_dir(repo).args(args).output();
        assert!(
            output.as_ref().is_ok_and(|out| out.status.success()),
            "E2: cannot resolve the local reference with `git {}`: {output:?}
{LOCAL_REFERENCE_LIMIT} Set AXIOM_ARCH_BASELINE to the integrator copy, AXIOM_ARCH_BASE_REF to a valid ref, or AXIOM_ARCH_NO_REFERENCE=1 to skip the local comparison.",
            args.join(" ")
        );
        output.expect("git launch was asserted").stdout
    };
    let merge_base = String::from_utf8_lossy(&git(&["merge-base", "HEAD", base])).trim().to_string();
    let content = git(&["show", &format!("{merge_base}:engine/arch/baseline.json")]);
    eprintln!("arch_gates: using merge base {merge_base} with {base}. {LOCAL_REFERENCE_LIMIT}");
    let directory = common::temp();
    let path = directory.path().join("baseline.json");
    fs::write(&path, content).expect("write reference baseline");
    ReferencePath {
        path,
        _temp: Some(directory),
    }
}

fn check(repo: &Path, baseline: &Path, rule: &str, args: &[&str]) -> Output {
    let script = common::repo_root().join("tools/arch/measure.py");
    assert!(
        script.is_file(),
        "{}: {rule}: measure.py is missing",
        script.display()
    );
    let mut command = Command::new(common::python());
    command
        .arg(&script)
        .arg("--check")
        .arg(baseline)
        .arg("--repo")
        .arg(repo)
        .args(args);
    let mut _reference = None;
    if repo == common::repo_root() {
        let merging = std::env::var("AXIOM_ARCH_MERGING_MODULES").unwrap_or_default();
        let owners: Vec<_> = merging.split(',').filter(|owner| !owner.is_empty()).collect();
        let final_check = std::env::var("AXIOM_ARCH_FINAL").as_deref() == Ok("1");
        _reference = default_reference(!owners.is_empty() || final_check);
        if let Some(reference) = &_reference {
            command.arg("--reference").arg(reference.as_path());
        }
        for owner in owners {
            command.arg("--merging").arg(owner);
        }
        if final_check {
            command.arg("--final");
        }
    }
    let result = command.output();
    assert!(
        result.is_ok(),
        "{}: {rule}: could not run measure.py: {result:?}",
        baseline.display()
    );
    result.expect("subprocess launch was asserted")
}

fn assert_exit(output: &Output, expected: i32, file: &str, rule: &str) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{file}: {rule}: expected exit {expected}\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn real_tree_not_worse_than_baseline() {
    let repo = common::repo_root();
    let path = repo.join("engine/arch/baseline.json");
    assert!(
        path.exists(),
        "engine/arch/baseline.json: real-tree ratchet: baseline is missing"
    );
    let output = check(&repo, &path, "real-tree ratchet", &[]);
    assert_exit(&output, 0, "engine/arch/baseline.json", "real-tree ratchet");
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
    let commit = data["commit"].as_str();
    assert!(
        commit.is_some(),
        "engine/arch/baseline.json: known commit must be a string"
    );
    let commit = commit.expect("commit string type was asserted");
    assert!(
        commit.len() == 40
            && commit
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "engine/arch/baseline.json: known commit must be 40 lowercase hex digits: {commit:?}"
    );
    let object = data.as_object();
    assert!(
        object.is_some(),
        "engine/arch/baseline.json: baseline view must be an object"
    );
    assert_eq!(
        object.expect("object type was asserted").len(),
        VIEW_KEYS.len(),
        "engine/arch/baseline.json: baseline view must contain only its ten keys"
    );
}

#[test]
fn ruled_metadata_matches_recorded_evidence() {
    let repo = common::repo_root();
    let rules: Value =
        serde_json::from_str(&read(&repo.join("tools/arch/ruled_r2.json"), "R2 ruling"))
            .expect("R2 ruling must be JSON");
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
    assert_eq!(
        data["fan_out_targets"], proposal["ruling"]["fan_out_targets"],
        "R2-5 fan-out targets include base and seams and cannot be raised"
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

fn blocks(stdout: &str) -> Vec<Vec<&str>> {
    let mut out = Vec::new();
    let mut current = Vec::new();
    for line in stdout.lines() {
        if line.is_empty() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn edge_13_fixture() -> tempfile::TempDir {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src/orch/lifecycle")).unwrap();
    for (path, source) in [
        ("src/lib.rs", "mod engine; mod orch;"),
        ("src/engine.rs", ""),
        (
            "src/orch/mod.rs",
            "mod commands; mod evidence; mod ext; mod lifecycle; mod restore;",
        ),
        ("src/orch/lifecycle/mod.rs", "mod scheduler;"),
        ("src/orch/commands.rs", "use crate::engine;"),
        ("src/orch/evidence.rs", "use crate::engine;"),
        ("src/orch/ext.rs", "use crate::engine;"),
        ("src/orch/lifecycle/scheduler.rs", "use crate::engine;"),
        ("src/orch/restore.rs", "use crate::engine;"),
    ] {
        fs::write(repo.join(path), source).unwrap();
    }
    let rules: Value = serde_json::from_str(include_str!("../tools/arch/ruled_r2.json")).unwrap();
    let edge = rules["upward"]
        .as_array()
        .expect("ruled upward edges")
        .iter()
        .find(|edge| edge["from"] == "orch" && edge["to"] == "engine")
        .expect("R2-3 edge 13 must record the orch -> engine ruling");
    let baseline = serde_json::json!({
        "version": 1, "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [],
        "fan_out": {"orch": ["engine"]},
        "layers": [
            {"layer": 0, "name": "orch", "modules": ["orch"]},
            {"layer": 1, "name": "engine", "modules": ["engine"]}
        ],
        "upward": [edge], "fan_out_targets": {"orch": [], "engine": []}
    });
    fs::write(repo.join("baseline.json"), baseline.to_string()).unwrap();
    dir
}

fn assert_edge_13_gate(owner: &str, files: &[&str]) {
    let fixture = edge_13_fixture();
    let repo = fixture.path();
    let baseline = repo.join("baseline.json");
    let check_owner = || check(repo, &baseline, "edge 13 owner merge", &["--merging", owner]);
    for (index, file) in files.iter().enumerate() {
        let output = check_owner();
        assert_exit(&output, 1, owner, "edge 13 with an assigned import");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut reported: Vec<_> = blocks(&stdout)
            .into_iter()
            .filter(|block| {
                block.contains(&"rule: assigned_upward_edge")
                    && block.contains(&"modules: engine, orch")
            })
            .flatten()
            .filter_map(|line| line.strip_prefix("file: "))
            .collect();
        reported.sort_unstable();
        assert_eq!(
            reported, files[index..],
            "{owner}: report exactly its remaining edge 13 files\n{stdout}"
        );
        fs::write(repo.join(file), "").unwrap();
    }
    assert_exit(
        &check_owner(), 0, owner,
        "edge 13 cleared while co-owners still import engine",
    );
}

#[test]
fn scheduler_merge_is_gated_on_edge_13_file() {
    assert_edge_13_gate("scheduler", &["src/orch/lifecycle/scheduler.rs"]);
}

#[test]
fn briefs_merge_is_gated_on_edge_13_file() {
    assert_edge_13_gate("briefs", &["src/orch/restore.rs"]);
}

#[test]
fn orch_core_merge_is_gated_on_edge_13_ext_file() {
    assert_edge_13_gate("orch-core", &["src/orch/commands.rs", "src/orch/ext.rs"]);
}

#[test]
fn ruled_metadata_has_no_unassigned_files() {
    let repo = common::repo_root();
    let rules: Value =
        serde_json::from_str(&read(&repo.join("tools/arch/ruled_r2.json"), "R3 ruling"))
            .expect("ruled metadata must be JSON");
    let (_, data) = baseline();
    for (name, value) in [("tools/arch/ruled_r2.json", &rules), ("engine/arch/baseline.json", &data)] {
        for edge in value["upward"].as_array().expect("upward list") {
            assert!(
                edge.get("unassigned_files").is_none(),
                "{name}: ruling-r3 item 9: unassigned_files must be empty, found on {} -> {}",
                edge["from"],
                edge["to"]
            );
        }
    }
}

#[test]
fn candidate_baseline_edit_is_caught_without_integrator_variable() {
    let repo = common::repo_root();
    let (_, mut data) = baseline();
    data["upward"][0]["owners"] = serde_json::json!(["nobody"]);
    let dir = common::temp();
    let tampered = dir.path().join("baseline.json");
    fs::write(&tampered, serde_json::to_string_pretty(&data).expect("serialize"))
        .expect("write tampered baseline");
    let output = check(&repo, &tampered, "baseline_growth", &[]);
    assert_exit(&output, 1, "tampered baseline", "baseline_growth");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("rule: baseline_growth"),
        "E2: check() must catch a tampered candidate baseline against the selected reference\nstdout:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn default_reference_uses_isolated_temp_paths() {
    let repo = common::repo_root();
    let first = extract_git_reference(&repo, "HEAD");
    let second = extract_git_reference(&repo, "HEAD");
    assert_ne!(
        first.as_path(),
        second.as_path(),
        "E2: Git reference extractions must use distinct temp paths even with an integrator baseline configured"
    );
}

fn assert_reference_diagnostic(settings: &[(&str, &str)], expected: &str) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "real_tree_not_worse_than_baseline", "--nocapture"])
        .env_remove("AXIOM_ARCH_BASELINE")
        .env_remove("AXIOM_ARCH_MERGING_MODULES")
        .env_remove("AXIOM_ARCH_FINAL")
        .env_remove("AXIOM_ARCH_NO_REFERENCE")
        .env("AXIOM_ARCH_BASE_REF", "invalid ref for fixture")
        .envs(settings.iter().copied())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "{settings:?}: missing reference must fail"
    );
    assert!(
        stderr.contains(expected),
        "{settings:?}: missing reference diagnostic '{expected}'\n{stderr}"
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

#[test]
fn layer_proposal_provenance_and_markdown_match_rules() {
    let repo = common::repo_root();
    let rules_text = read(&repo.join("tools/arch/ruled_r2.json"), "R3 ruling");
    let rules: Value = serde_json::from_str(&rules_text).expect("ruled_r2.json must be JSON");
    let normalized = rules_text.replace("\r\n", "\n");
    let expected_sha = format!("{:x}", Sha256::digest(normalized.as_bytes()));
    let proposal: Value = serde_json::from_str(&read(
        &repo.join("docs/architecture/data/layer-proposal-r2.json"),
        "R2 proposal JSON",
    ))
    .expect("layer-proposal-r2.json must be JSON");
    assert_eq!(
        proposal["inputs"]["rules_sha256"].as_str(),
        Some(expected_sha.as_str()),
        "docs/architecture/data/layer-proposal-r2.json: inputs.rules_sha256 must match tools/arch/ruled_r2.json"
    );
    let rules_source = rules["source"].as_str().expect("rules source string");
    assert_eq!(
        proposal["ruling"]["source"].as_str(),
        Some(rules_source),
        "docs/architecture/data/layer-proposal-r2.json: ruling.source must match tools/arch/ruled_r2.json"
    );
    let markdown = read(
        &repo.join("docs/architecture/data/layer-proposal-r2.md"),
        "R2 proposal markdown",
    );
    assert!(
        markdown.lines().any(|line| line == rules_source),
        "docs/architecture/data/layer-proposal-r2.md: ruling source line must match tools/arch/ruled_r2.json"
    );
    for row in rules["upward"].as_array().expect("rules upward list") {
        let from = row["from"].as_str().expect("from");
        let to = row["to"].as_str().expect("to");
        let side = row["break_side"].as_str().expect("break_side");
        let method = row["method"].as_str().expect("method");
        let owners = row["owners"]
            .as_array()
            .expect("owners")
            .iter()
            .map(|owner| owner.as_str().expect("owner string"))
            .collect::<Vec<_>>()
            .join("; ");
        let expected_prefix = format!(
            "<tr><td>[ruled]</td><td>{from} → {to}</td><td>{owners}</td><td>{side}</td><td>{method}</td>"
        );
        assert!(
            markdown.contains(&expected_prefix),
            "docs/architecture/data/layer-proposal-r2.md: missing ruled row for {from} -> {to}: {expected_prefix}"
        );
    }
}

fn negative_control(case: &str, code: i32, rule: &str, files: &[&str]) {
    let root = common::repo_root()
        .join("tools/arch/testdata/ratchet")
        .join(case);
    let baseline = root.join("baseline.json");
    assert!(
        baseline.is_file(),
        "{}: {rule}: fixture baseline is missing",
        baseline.display()
    );
    let output = check(&root.join("repo"), &baseline, rule, &[]);
    assert_exit(&output, code, &baseline.to_string_lossy(), rule);
    let stdout = String::from_utf8_lossy(&output.stdout);
    if code == 1 {
        assert!(
            stdout.lines().any(|line| line == format!("rule: {rule}")),
            "{}: {rule}: missing rule line\n{stdout}",
            baseline.display()
        );
        for file in files {
            assert!(
                stdout.lines().any(|line| line == format!("file: {file}")),
                "{}: {rule}: missing offending file {file}\n{stdout}",
                baseline.display()
            );
        }
        for prefix in ["why: ", "fix: "] {
            assert!(
                stdout
                    .lines()
                    .any(|line| line.starts_with(prefix) && line.len() > prefix.len()),
                "{}: {rule}: missing nonempty {prefix} line\n{stdout}",
                baseline.display()
            );
        }
    }
}

#[test]
fn negative_control_clean() {
    negative_control("clean", 0, "clean", &[]);
}

#[test]
fn negative_control_new_pair() {
    negative_control("new_pair", 1, "new_pair", &["src/a.rs", "src/b.rs"]);
}

#[test]
fn negative_control_scc_join_three_node() {
    negative_control(
        "scc_join_three_node",
        1,
        "scc_join",
        &["src/a.rs", "src/b.rs", "src/c.rs"],
    );
}

#[test]
fn negative_control_scc_merge() {
    negative_control(
        "scc_merge",
        1,
        "scc_join",
        &["src/b.rs", "src/c.rs", "src/d.rs"],
    );
}

#[test]
fn negative_control_domain_edge() {
    negative_control("domain_edge", 1, "domain_edge", &["src/orch.rs"]);
}

#[test]
fn negative_control_big_file() {
    negative_control("big_file", 1, "big_file", &["src/large.rs"]);
}

#[test]
fn negative_control_fan_out() {
    negative_control("fan_out", 1, "fan_out", &["src/desktop.rs"]);
}

#[test]
fn negative_control_unresolved() {
    negative_control("unresolved", 2, "unresolved path", &["src/a.rs"]);
}

fn section(text: &str, id: &str) -> String {
    let heading = format!("### {id}");
    let mut matches = text.lines().filter(|line| *line == heading);
    assert!(
        matches.next().is_some(),
        "docs/architecture/a20-evidence.md: {id}: missing {heading}"
    );
    assert!(
        matches.next().is_none(),
        "docs/architecture/a20-evidence.md: {id}: duplicate {heading}"
    );
    let start = text
        .lines()
        .position(|line| line == heading)
        .expect("section heading existence was asserted");
    text.lines()
        .skip(start + 1)
        .take_while(|line| !line.starts_with("### ") && !line.starts_with("## "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn string_list(value: &Value, rule: &str) -> Vec<String> {
    let array = value.as_array();
    assert!(
        array.is_some(),
        "engine/arch/baseline.json: {rule}: expected array"
    );
    array
        .expect("array type was asserted")
        .iter()
        .map(|item| {
            assert!(
                item.is_string(),
                "engine/arch/baseline.json: {rule}: module must be a string"
            );
            item.as_str().expect("string type was asserted").to_owned()
        })
        .collect()
}

#[test]
fn evidence_doc_matches_baseline() {
    let path = common::repo_root().join("docs/architecture/a20-evidence.md");
    assert!(
        path.exists(),
        "docs/architecture/a20-evidence.md: evidence: document is missing"
    );
    let text = read(&path, "evidence");
    assert!(
        text.lines().any(|line| line == "## Baseline"),
        "docs/architecture/a20-evidence.md: evidence: missing ## Baseline"
    );
    assert!(
        text.contains("整合器與 Linux 佇列必須匯出 `AXIOM_ARCH_BASELINE`"),
        "docs/architecture/a20-evidence.md: E2 must require AXIOM_ARCH_BASELINE for the integrator and Linux queue"
    );
    for (prefix, count) in [("K", 4), ("P", 7), ("S", 7), ("X", 7)] {
        for number in 1..=count {
            let id = format!("{prefix}{number}");
            let body = section(&text, &id);
            for field in ["Evidence:", "Verdict:", "Pstack:", "Fix:"] {
                assert!(
                    body.lines().any(|line| line.starts_with(field)),
                    "docs/architecture/a20-evidence.md: {id}: missing {field}"
                );
            }
        }
    }
    let (_, data) = baseline();
    let cycles = data["cycles"].as_array();
    assert!(
        cycles.is_some(),
        "engine/arch/baseline.json: S1 pairs: cycles must be an array"
    );
    let cycles = cycles.expect("cycles array type was asserted");
    let s1 = section(&text, "S1");
    let count_line = format!("Pairs (engine/arch/baseline.json): {}", cycles.len());
    let count_lines: Vec<&str> = s1
        .lines()
        .filter(|line| line.starts_with("Pairs (engine/arch/baseline.json):"))
        .collect();
    assert_eq!(
        count_lines,
        vec![count_line.as_str()],
        "docs/architecture/a20-evidence.md: S1: pair count must match engine/arch/baseline.json"
    );
    let mut expected_pairs: Vec<String> = cycles
        .iter()
        .map(|pair| {
            let names = string_list(pair, "S1 pair");
            assert_eq!(
                names.len(),
                2,
                "engine/arch/baseline.json: S1 pair must have two modules"
            );
            format!("- {} <-> {}", names[0], names[1])
        })
        .collect();
    let mut actual_pairs: Vec<String> = s1
        .lines()
        .filter(|line| line.starts_with("- ") && line.contains("<->"))
        .map(str::to_owned)
        .collect();
    expected_pairs.sort();
    actual_pairs.sort();
    assert_eq!(
        actual_pairs, expected_pairs,
        "docs/architecture/a20-evidence.md: S1: every baseline pair exactly once, no extra pairs"
    );
    let sccs = data["sccs"].as_array();
    assert!(
        sccs.is_some(),
        "engine/arch/baseline.json: S1 SCC: sccs must be an array"
    );
    let mut sccs: Vec<Vec<String>> = sccs
        .expect("sccs array type was asserted")
        .iter()
        .map(|value| {
            let mut names = string_list(value, "S1 SCC");
            names.sort();
            names
        })
        .collect();
    sccs.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let sizes = sccs
        .iter()
        .map(|scc| scc.len().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let sizes_line = format!("SCC sizes: {sizes}");
    let sizes_lines: Vec<&str> = s1
        .lines()
        .filter(|line| line.starts_with("SCC sizes:"))
        .collect();
    assert_eq!(
        sizes_lines,
        vec![sizes_line.as_str()],
        "docs/architecture/a20-evidence.md: S1: SCC sizes must match baseline in descending order"
    );
    let expected_sccs: Vec<String> = sccs
        .iter()
        .enumerate()
        .map(|(index, scc)| format!("- SCC {}: {}", index + 1, scc.join(", ")))
        .collect();
    let actual_sccs: Vec<&str> = s1
        .lines()
        .filter(|line| line.starts_with("- SCC "))
        .collect();
    assert_eq!(actual_sccs, expected_sccs,
               "docs/architecture/a20-evidence.md: S1: every baseline SCC exactly once in descending size order");
}
