use crate::{bypass, common, git_init_and_commit, ratchet, read};
use serde_json::{json, Value};
use std::fs;

const MEASURED_COMMIT: &str = "9e991c9c59b54fdd7c78a7b4d175f131a7a16815";

fn desktop_owner(file: &str) -> &str {
    if file.starts_with("composer/") {
        return "desk-overlays";
    }
    if file.starts_with("research/") {
        return "research-fixes";
    }
    if file.starts_with("model/") {
        return "desk-gates";
    }
    if file.starts_with("doctor/") {
        return "desk-panels";
    }
    if file.starts_with("shell/modes/") {
        return "desk-modes";
    }
    match file {
        "demo.rs" => "visual-shared",
        "mod.rs" | "model.rs" => "desk-gates",
        "doctor.rs" | "memory.rs" | "quota.rs" | "usage.rs" => "desk-panels",
        "ux/real/modes.rs" | "ux/real/modes_accept.rs" | "ux/real/routines.rs" => "desk-modes",
        "ux/real/paper_accept.rs" => "research-fixes",
        _ => "arch-live",
    }
}

fn r4_owner(from: &str, to: &str, file: &str) -> Result<String, String> {
    let owner = match (from, to, file) {
        ("desktop", _, _) => desktop_owner(
            file.strip_prefix("src/desktop/")
                .ok_or_else(|| format!("desktop importer is outside src/desktop/: {file}"))?,
        ),
        ("cli", _, "src/cli/doctor.rs") => "arch-core-cycles",
        ("cli", _, "src/cli/compose.rs") => "arch-layers",
        ("cli", "research_program", _) | ("cli", _, "src/cli/research_budget.rs") => "council-followup",
        ("cli", _, _) => "arch-layers",
        ("paper" | "research_program", _, _) => "council-followup",
        ("research_workspace", _, _) => "research-fixes",
        ("bridge", "paper" | "research_program", "src/bridge/council_tool.rs" | "src/bridge/paper_tool.rs")
        | ("council", "paper" | "research_program", "src/council/paper_member.rs")
        | ("modes", "paper", "src/modes/runners.rs") => "council-followup",
        ("orch", "research_program", "src/orch/evidence.rs") => "accept-gate",
        _ => return Err(format!("R4 has no owner for {from} -> {to} in {file}")),
    };
    Ok(owner.to_owned())
}

#[test]
fn r4_evidence_rebuilds_from_measured_commit_and_owner_rules() {
    let repo = common::repo_root();
    let recorded: Value = serde_json::from_str(&read(&repo.join("tools/arch/ruled_r4.json"), "R4 evidence"))
        .expect("R4 evidence JSON");
    assert_eq!(
        recorded["measured_commit"], MEASURED_COMMIT,
        "R4 evidence must name the reviewed measurement commit"
    );
    let metrics = ratchet::measure_commit(&repo, MEASURED_COMMIT).expect("measure R4 commit");
    assert_eq!(metrics["commit"], MEASURED_COMMIT, "R4 must measure the recorded tree");
    let measured = bypass::classify_bypasses_with(&repo, &metrics, bypass::Reach::DirectOnly).expect("classify R4 measurement");
    for (key, class) in [
        ("presentation_bypass", &measured.presentation),
        ("research_bypass", &measured.research),
    ] {
        let rebuilt = bypass::build_bypass_entries(class, r4_owner).expect("assign R4 owners");
        let rebuilt = rebuilt.as_array().expect("rebuilt R4 bypass list");
        let recorded = recorded[key].as_array().expect("recorded R4 bypass list");
        assert_eq!(rebuilt.len(), recorded.len(), "R4 {key}: measured edge count must match");
        for (actual, expected) in rebuilt.iter().zip(recorded) {
            assert_eq!(
                actual, expected,
                "R4 {key}: measurement and owner rules must reproduce {} -> {}",
                actual["from"], actual["to"]
            );
        }
    }
}

#[test]
fn r4_evidence_explains_removed_pairs() {
    let repo = common::repo_root();
    let doc = read(&repo.join("docs/architecture/a20-evidence.md"), "R4 evidence");
    for (pair, commit) in [
        ("desktop -> routines", "f367e0e5"),
        ("orch -> research_program", "f03cb61d"),
    ] {
        assert!(
            doc.lines().any(|line| line.contains(pair) && line.contains(commit)),
            "R4 evidence must identify removed pair {pair} and commit {commit}"
        );
    }
}

#[test]
fn r4_final_protocol_dependencies_allow_only_base_and_own_protocol() {
    let dir = common::temp();
    let repo = dir.path();
    let src = repo.join("src");
    fs::create_dir_all(src.join("service")).unwrap();
    fs::create_dir_all(src.join("workshop")).unwrap();
    let client = "use crate::base::Id; use super::protocol::Snapshot;";
    let permissions = "use crate::base::Id; use super::manifest::Manifest;";
    for (file, contents) in [
        ("lib.rs", "pub mod base; pub mod seams; pub mod service; pub mod workshop;"),
        ("base.rs", "pub struct Id;"),
        ("seams.rs", "pub struct Port;"),
        ("service/mod.rs", "pub mod client; pub mod protocol;"),
        ("service/client.rs", client),
        ("service/protocol.rs", "pub struct Snapshot;"),
        ("workshop/mod.rs", "pub mod manifest; pub mod permissions;"),
        ("workshop/manifest.rs", "pub struct Manifest;"),
        ("workshop/permissions.rs", permissions),
    ] {
        fs::write(src.join(file), contents).unwrap();
    }
    let baseline = repo.join("baseline.json");
    fs::write(&baseline, json!({
        "version": 1, "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [], "fan_out": {},
        "layers": [
            {"layer": 0, "name": "base", "modules": ["base", "seams"]},
            {"layer": 7, "name": "hosts", "modules": ["service", "workshop"]}
        ],
        "upward": [], "presentation_bypass": [], "research_bypass": [],
        "fan_out_targets": {"base": [], "seams": [], "service": ["base", "seams"], "workshop": ["base", "seams"]}
    }).to_string()).unwrap();
    let env = ratchet::GateEnv {
        baseline_override: Some(baseline.to_string_lossy().into_owned()),
        final_check: true,
        ..Default::default()
    };
    git_init_and_commit(repo, "both protocols depend only on base and their own types");
    let clean = ratchet::check_repo_with_env(repo, &baseline, &env);
    assert_eq!(clean.code, 0, "R4 final: base and intra-protocol imports must pass: {clean:?}");

    for (file, clean_source, target, symbol) in [
        ("service/client.rs", client, "seams", "Port"),
        ("workshop/permissions.rs", permissions, "seams", "Port"),
        ("workshop/permissions.rs", permissions, "service", "protocol::Snapshot"),
    ] {
        let path = src.join(file);
        fs::write(&path, format!("{clean_source}\nuse crate::{target}::{symbol};")).unwrap();
        git_init_and_commit(repo, "add external protocol dependency outside base");
        let bad = ratchet::check_repo_with_env(repo, &baseline, &env);
        assert!(
            bad.code == 1 && bad.stdout.contains("rule: protocol_dependency\n")
                && bad.stdout.contains(&format!("file: src/{file}\n")),
            "R4 final: src/{file} must reject an external dependency on {target}: {bad:?}"
        );
        fs::write(path, clean_source).unwrap();
    }
}

#[test]
fn am169_refresh_rebuilds_from_measured_commit_and_owner_rules() {
    let repo = common::repo_root();
    let recorded: Value = serde_json::from_str(&read(&repo.join("tools/arch/refresh_am169.json"), "AM-169 refresh"))
        .expect("AM-169 refresh JSON");
    let commit = recorded["measured_commit"].as_str().expect("AM-169 refresh names its measured commit");
    let metrics = ratchet::measure_commit(&repo, commit).expect("measure AM-169 commit");
    let measured = bypass::classify_bypasses_with(&repo, &metrics, bypass::Reach::DirectOnly).expect("classify AM-169 measurement");
    for (key, class) in [
        ("presentation_bypass", &measured.presentation),
        ("research_bypass", &measured.research),
    ] {
        let rebuilt = bypass::build_bypass_entries(class, r4_owner).expect("assign R4 owners");
        assert_eq!(
            &rebuilt, &recorded[key],
            "AM-169 {key}: the integrator refresh must equal the measurement of {commit} under the R4 owner rules"
        );
    }
}


fn arch_close_measured_views(repo: &std::path::Path, metrics: &Value) -> Value {
    let rules: Value = serde_json::from_str(&read(&repo.join("tools/arch/ruled_r2.json"), "R2 ruling"))
        .expect("read the ruled layers and upward assignments");
    let ranks = crate::validate::parse_layers(&rules["layers"]).expect("read ruled layers");
    let measured = bypass::classify_bypasses(repo, metrics).expect("classify arch-close bypasses");
    let mut upward = std::collections::BTreeSet::new();
    for usage in metrics["uses"].as_array().expect("measured uses") {
        let from = usage["from"].as_str().expect("use origin");
        let to = usage["to"].as_str().expect("use destination");
        let file = usage["file"].as_str().expect("use file");
        let symbol = usage["symbol"].as_str().expect("use symbol");
        let from_rank = if crate::protocol::protocol_file(file).is_some() { 0 } else { ranks[from] };
        let to_rank = if measured.protocol_targets.get(symbol).is_some_and(Option::is_some) {
            0
        } else {
            ranks[to]
        };
        if from_rank < to_rank {
            upward.insert((from, to));
        }
    }
    let ruled_rows: Vec<_> = rules["upward"].as_array().expect("ruled upward rows").iter()
        .filter(|row| upward.contains(&(
            row["from"].as_str().expect("ruled upward origin"),
            row["to"].as_str().expect("ruled upward destination"),
        )))
        .collect();
    assert_eq!(ruled_rows.len(), upward.len(), "arch-close refresh: all measured upward edges need a ruling: {upward:?}");
    json!({
        "commit": metrics["commit"],
        "upward": ruled_rows,
        "cycles": metrics["cycles"],
        "sccs": metrics["sccs"],
        "big_files": metrics["big_files"],
        "domain_edges": metrics["domain_edges"],
        "fan_out": metrics["fan_out"],
        "presentation_bypass": bypass::build_bypass_entries(&measured.presentation, r4_owner)
            .expect("assign R4 presentation owners"),
        "research_bypass": bypass::build_bypass_entries(&measured.research, r4_owner)
            .expect("assign R4 research owners"),
    })
}

#[test]
fn arch_close_refresh_rebuilds_from_measured_commit_and_owner_rules() {
    let repo = common::repo_root();
    let path = repo.join("tools/arch/refresh_arch_close.json");
    let evidence: Value = serde_json::from_str(&read(&path, "arch-close refresh"))
        .expect("arch-close refresh JSON");
    let commit = evidence["measured_commit"].as_str().expect("arch-close refresh names its measured commit");
    let metrics = ratchet::measure_commit(&repo, commit).expect("measure the recorded arch-close commit");
    assert_eq!(metrics["commit"], commit, "arch-close refresh: measurement must be of the recorded commit");
    let expected = arch_close_measured_views(&repo, &metrics);
    for (key, view) in expected.as_object().expect("measured baseline views") {
        assert_eq!(&evidence[key], view,
            "arch-close refresh {key}: reproduce the measurement of {commit} under the R4 owner rules");
    }
}
