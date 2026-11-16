use std::fs;
use std::path::Path;

fn validate(report: &str) -> Result<(), String> {
    let normalized = report.replace("\r\n", "\n");
    let report = normalized.as_str();
    let mut expected = vec!["Baseline".to_string()];
    expected.extend((1..=11).map(|n| format!("P{n} ")));
    expected.extend(
        [
            "P11 audit",
            "P5 classification",
            "Token analysis",
            "Corrections",
            "New causes",
        ]
        .map(str::to_owned),
    );
    let sections: Vec<_> = report.split("\n## ").collect();
    if sections.len() != expected.len() + 1 {
        return Err("section count".into());
    }
    for (section, name) in sections.iter().skip(1).zip(&expected) {
        let heading = section.lines().next().unwrap_or_default();
        if !(heading == name || (name.ends_with(' ') && heading.starts_with(name))) {
            return Err(format!("missing or misordered {name}"));
        }
    }
    let baseline = sections[1];
    let modules: Vec<_> = baseline
        .lines()
        .find_map(|line| line.strip_prefix("Modules: "))
        .ok_or("baseline module ids missing")?
        .split(", ")
        .collect();
    for required in ["shared-types", "arch-layers"] {
        if !modules.contains(&required) {
            return Err(format!("baseline missing {required}"));
        }
    }
    for n in 1..=11 {
        let section = sections[n + 1];
        for subsection in ["Evidence", "Cause", "Pstack", "Fix", "Effect", "Regression"] {
            let marker = format!("\n### {subsection}\n");
            let body = section
                .split_once(&marker)
                .ok_or_else(|| format!("P{n} lacks {subsection}"))?
                .1
                .split("\n### ")
                .next()
                .unwrap_or_default()
                .trim();
            if body.is_empty() {
                return Err(format!("P{n} empty {subsection}"));
            }
            match subsection {
                "Evidence"
                    if !body.contains("Proof:")
                        || !(body.contains("Source:") || body.contains("symbols_absent")) =>
                {
                    return Err(format!("P{n} lacks proof/source"));
                }
                "Cause"
                    if ![
                        "confidence: confirmed",
                        "confidence: likely",
                        "confidence: unknown",
                    ]
                    .iter()
                    .any(|s| body.contains(s)) =>
                {
                    return Err(format!("P{n} lacks confidence"));
                }
                "Pstack"
                    if !["adopt", "adapt", "differ"]
                        .iter()
                        .any(|s| body.contains(s)) =>
                {
                    return Err(format!("P{n} lacks Pstack decision"));
                }
                "Fix" => {
                    let ids = body
                        .lines()
                        .find_map(|line| line.strip_prefix("Modules: "))
                        .ok_or("Fix lacks module ids")?;
                    for id in ids.split(", ") {
                        if !modules.contains(&id) {
                            return Err(format!("P{n} unknown Fix module {id}"));
                        }
                    }
                }
                "Effect" => {
                    for goal in 1..=6 {
                        if !body.contains(&format!("G{goal}:")) {
                            return Err(format!("P{n} lacks effect G{goal}"));
                        }
                    }
                }
                "Regression"
                    if !(body.contains("tests/") || body.contains("tools/investigate/test_"))
                        || !body.contains("::") =>
                {
                    return Err(format!("P{n} lacks named test"));
                }
                _ => {}
            }
        }
    }
    if !sections[4].contains("docs/investigation/data/p3/summary.md") {
        return Err("P3 summary reference missing".into());
    }
    Ok(())
}

#[test]
fn report_obeys_investigation_contract() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/investigation/3.0.0.md");
    let report = fs::read_to_string(path).unwrap_or_default();
    let result = validate(&report);
    assert!(
        result.is_ok(),
        "investigation report must contain Baseline, P1-P11 and evidence contract: {result:?}"
    );
}

#[test]
fn validator_rejects_incomplete_report() {
    assert!(
        validate("## Baseline\n").is_err(),
        "missing P sections must be refused"
    );
}

#[test]
fn validator_refuses_missing_proof_invalid_modules_and_missing_tests() {
    let report = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/investigation/3.0.0.md"),
    )
    .unwrap();
    for marker in [
        "### Evidence",
        "### Cause",
        "### Pstack",
        "### Fix",
        "### Effect",
        "### Regression",
        "Proof:",
    ] {
        assert!(
            validate(&report.replacen(marker, "removed", 1)).is_err(),
            "validator accepted missing {marker}"
        );
    }
    let broken = report.replacen(
        "Modules: supervise, scheduler",
        "Modules: imaginary-module, scheduler",
        1,
    );
    assert!(
        validate(&broken).is_err(),
        "unknown Fix module must be refused"
    );
    let (before, rest) = report.split_once("### Regression").unwrap();
    let (_, after) = rest.split_once("## P2").unwrap();
    let broken = format!("{before}### Regression\nunnamed test\n\n## P2{after}");
    assert!(
        validate(&broken).is_err(),
        "Regression without named test must be refused"
    );
}

#[test]
fn derived_evidence_keeps_every_transition_and_missing_usage() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/investigation/data");
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(directory.join(name)).unwrap()).unwrap()
    };
    let failures = read("p5-failures.json");
    let rows = failures.as_array().unwrap();
    assert_eq!(rows.len(), 94, "all failed transitions must remain visible");
    assert_eq!(
        rows.iter()
            .filter(|r| r["state"] == "review-failed")
            .count(),
        25
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["state"] == "accept-failed")
            .count(),
        69
    );
    let releases = read("beta-releases.json");
    assert_eq!(releases["rows"].as_array().unwrap().len(), 32);
    assert_eq!(releases["counts"]["shared_tree"], 9);
    assert_eq!(releases["counts"]["red_gate"], 11);
    let score = read("fin-score.json");
    assert!(
        score["unknown_usage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["source"] == "receipts/runs.jsonl:139"),
        "missing earlier attempt must never disappear"
    );
    assert!(
        score["idle_tokens"].is_null(),
        "unknown decision metadata cannot become zero idle tokens"
    );
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            assert!(
                path.metadata().unwrap().len() < 1_000_000,
                "table exceeds 1 MB: {}",
                path.display()
            );
            let text = fs::read_to_string(&path).unwrap();
            assert!(
                !text.contains("E:/") && !text.contains("C:/") && !text.contains("E:\\\\"),
                "machine path in derived evidence"
            );
        }
    }
}
