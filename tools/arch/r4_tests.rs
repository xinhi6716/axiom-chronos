use crate::{bypass, common, ratchet, read};
use serde_json::Value;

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
    let measured = bypass::classify_bypasses(&repo, &metrics).expect("classify R4 measurement");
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
