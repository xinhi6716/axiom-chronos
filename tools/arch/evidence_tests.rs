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
    let rules: Value = serde_json::from_str(include_str!("ruled_r2.json")).unwrap();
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
    git_init_and_commit(repo, "edge 13 fixture");
    dir
}

fn assert_edge_13_gate(owner: &str, files: &[&str]) {
    let fixture = edge_13_fixture();
    let repo = fixture.path();
    let baseline = repo.join("baseline.json");
    let check_owner = || check(repo, &baseline, &[owner], false);
    for (index, file) in files.iter().enumerate() {
        let outcome = check_owner();
        assert_exit(&outcome, 1, owner, "edge 13 with an assigned import");
        let mut reported: Vec<_> = blocks(&outcome.stdout)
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
            reported,
            files[index..],
            "{owner}: report exactly its remaining edge 13 files\n{}",
            outcome.stdout
        );
        fs::write(repo.join(file), "").unwrap();
        git_init_and_commit(repo, "clear edge 13 file");
    }
    assert_exit(
        &check_owner(),
        0,
        owner,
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
    let temp = common::temp();
    copy_tree(&root.join("repo"), temp.path());
    git_init_and_commit(temp.path(), "negative control");
    let outcome = check(temp.path(), &baseline, &[], false);
    assert_exit(&outcome, code, &baseline.to_string_lossy(), rule);
    if code == 1 {
        assert!(
            outcome.stdout.lines().any(|line| line == format!("rule: {rule}")),
            "{}: {rule}: missing rule line\n{}",
            baseline.display(),
            outcome.stdout
        );
        for file in files {
            assert!(
                outcome.stdout.lines().any(|line| line == format!("file: {file}")),
                "{}: {rule}: missing offending file {file}\n{}",
                baseline.display(),
                outcome.stdout
            );
        }
        for prefix in ["why: ", "fix: "] {
            assert!(
                outcome
                    .stdout
                    .lines()
                    .any(|line| line.starts_with(prefix) && line.len() > prefix.len()),
                "{}: {rule}: missing nonempty {prefix} line\n{}",
                baseline.display(),
                outcome.stdout
            );
        }
    } else if code == 2 {
        for file in files {
            assert!(
                outcome.stderr.contains(file),
                "{}: {rule}: missing offending file {file} in stderr\n{}",
                baseline.display(),
                outcome.stderr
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
    value
        .as_array()
        .unwrap_or_else(|| panic!("engine/arch/baseline.json: {rule}: expected array"))
        .iter()
        .map(|item| {
            item.as_str()
                .unwrap_or_else(|| panic!("engine/arch/baseline.json: {rule}: module must be a string"))
                .to_owned()
        })
        .collect()
}

#[test]
fn evidence_doc_matches_baseline() {
    let path = common::repo_root().join("docs/architecture/a20-evidence.md");
    let text = read(&path, "evidence");
    assert!(
        text.lines().any(|line| line == "## Baseline"),
        "docs/architecture/a20-evidence.md: evidence: missing ## Baseline"
    );
    assert!(
        text.contains("整合器與 Linux 佇列必須匯出 `AXIOM_ARCH_BASELINE`"),
        "docs/architecture/a20-evidence.md: E2 must require AXIOM_ARCH_BASELINE for the integrator and Linux queue"
    );
    assert!(
        !text.contains("AXIOM_ARCH_NO_REFERENCE"),
        "docs/architecture/a20-evidence.md: E2 must not advertise the retired reference bypass"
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
    let cycles = data["cycles"].as_array().expect("cycles array");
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
            assert_eq!(names.len(), 2, "S1 pair must have two modules");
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
    let mut sccs: Vec<Vec<String>> = data["sccs"]
        .as_array()
        .expect("sccs array")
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
    assert_eq!(
        actual_sccs, expected_sccs,
        "docs/architecture/a20-evidence.md: S1: every baseline SCC exactly once in descending size order"
    );
}
