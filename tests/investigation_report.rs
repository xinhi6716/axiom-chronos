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
                !has_machine_path(&text),
                "machine path in derived evidence"
            );
        }
    }
}

fn has_machine_path(text: &str) -> bool {
    const ROOTS: [&str; 12] = [
        "home", "mnt", "Users", "root", "tmp", "var", "etc", "usr", "opt", "private", "Volumes", "proc",
    ];
    let chars: Vec<char> = text.chars().collect();
    let path_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '/' | '\\');
    for i in 0..chars.len() {
        let boundary = i == 0 || !path_char(chars[i - 1]);
        if !boundary {
            continue;
        }
        if chars[i].is_ascii_alphabetic()
            && matches!(chars.get(i + 1), Some(':'))
            && matches!(chars.get(i + 2), Some('/' | '\\'))
        {
            return true;
        }
        if chars[i] == '/' {
            let rest: String = chars[i + 1..].iter().take_while(|c| c.is_alphanumeric()).collect();
            if ROOTS.contains(&rest.as_str()) && matches!(chars.get(i + 1 + rest.chars().count()), Some('/')) {
                return true;
            }
        }
    }
    false
}

fn data(name: &str) -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/investigation/data")
        .join(name);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn report_section(title: &str) -> String {
    let report = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/investigation/3.0.0.md"),
    )
    .unwrap()
    .replace("\r\n", "\n");
    let marker = format!("\n## {title}");
    let rest = report.split_once(&marker).unwrap().1;
    rest.split("\n## ").next().unwrap().to_string()
}

const RELEASES: [(u64, &str, &str, &str); 32] = [
    (236, "ledger", "ledger", "agree"),
    (353, "red_gate", "red_gate", "agree"),
    (369, "red_gate", "fix_rounds", "disagree"),
    (399, "domain_ruling", "domain_ruling", "agree"),
    (411, "fix_rounds", "fix_rounds", "agree"),
    (429, "red_gate", "red_gate", "ambiguous"),
    (460, "self_check", "self_check", "agree"),
    (475, "red_gate", "red_gate", "agree"),
    (479, "red_gate", "red_gate", "agree"),
    (639, "self_check", "self_check", "agree"),
    (751, "red_gate", "red_gate", "agree"),
    (779, "self_check", "self_check", "agree"),
    (878, "red_gate", "scope_gate", "disagree"),
    (935, "self_check", "self_check", "agree"),
    (941, "red_gate", "fix_rounds", "disagree"),
    (981, "shared_tree", "shared_tree", "agree"),
    (984, "red_gate", "red_gate", "agree"),
    (1021, "self_check", "self_check", "agree"),
    (1036, "self_check", "self_check", "agree"),
    (1367, "self_check", "self_check", "agree"),
    (1375, "shared_tree", "shared_tree", "agree"),
    (1376, "shared_tree", "shared_tree", "agree"),
    (1377, "shared_tree", "red_gate", "disagree"),
    (1401, "shared_tree", "shared_tree", "agree"),
    (1405, "shared_tree", "shared_tree", "agree"),
    (1421, "shared_tree", "shared_tree", "agree"),
    (1422, "red_gate", "shared_tree", "disagree"),
    (1434, "shared_tree", "shared_tree", "agree"),
    (1446, "shared_tree", "shared_tree", "agree"),
    (1529, "red_gate", "red_gate", "ambiguous"),
    (1574, "scope_gate", "scope_gate", "agree"),
    (1579, "input_limit", "input_limit", "agree"),
];

#[test]
fn release_rows_match_by_sequence_with_reader_columns() {
    let releases = data("beta-releases.json");
    let rows = releases["rows"].as_array().unwrap();
    assert_eq!(rows.len(), RELEASES.len(), "every release stays a row");
    for (seq, scripted, reader, disposition) in RELEASES {
        let row = rows
            .iter()
            .find(|r| r["seq"] == seq)
            .unwrap_or_else(|| panic!("release seq {seq} missing"));
        assert_eq!(row["scripted_class"], scripted, "scripted class of seq {seq}");
        assert_eq!(row["historical_class"], scripted, "historical class of seq {seq}");
        assert_eq!(row["reviewer_class"], reader, "reader class of seq {seq}");
        assert_eq!(row["reviewer_disposition"], disposition, "disposition of seq {seq}");
        for column in ["immediate_refusal", "contributing_cause", "reviewer_note"] {
            assert!(
                row[column].as_str().is_some_and(|s| !s.is_empty()),
                "seq {seq} lacks {column}"
            );
        }
    }
    assert_eq!(releases["second_family_review"], "RUN", "second reader must be recorded");
    assert!(
        releases["reader"]["family"].as_str().is_some_and(|f| !f.is_empty())
            && releases["reader"]["name"].as_str().is_some_and(|f| !f.is_empty()),
        "reader and family are named"
    );
    let summary = &releases["review_summary"];
    assert_eq!(summary["scripted_dominant"], 27, "scripted 27/32");
    assert_eq!(summary["reader_dominant"], 24, "reader restates the dominant share");
    assert_eq!(summary["both_agree_dominant"], 22, "rows both dominant and equal");
    assert_eq!(summary["disposition"]["disagree"], 5, "disagreements kept");
    assert_eq!(summary["disposition"]["ambiguous"], 2, "ambiguous rows kept ambiguous");
}

#[test]
fn failure_rows_carry_matched_gate_and_independent_count() {
    let rows = data("p5-failures.json");
    let rows = rows.as_array().unwrap();
    assert!(
        rows.iter().all(|r| r.get("matched_gate").is_some()),
        "every failure row carries the matched_gate column"
    );
    let candidates: Vec<_> = rows
        .iter()
        .filter(|r| r["pre_review_lint_candidate"] == true)
        .collect();
    assert_eq!(candidates.len(), 28, "28 lint transitions");
    assert!(
        candidates
            .iter()
            .all(|r| r["matched_gate"].as_str().is_some_and(|g| g.contains("::"))),
        "a lint candidate names its gate"
    );
    assert!(
        rows.iter()
            .filter(|r| r["pre_review_lint_candidate"] != true)
            .all(|r| r["matched_gate"].is_null()),
        "non-lint rows keep an explicit null"
    );
    let summary = data("p5-summary.json");
    assert_eq!(summary["lint_distinct_diagnostics"], 6, "6 independent failures");
    assert!(
        summary["lint_distinct_matched_gates"]
            .as_u64()
            .is_some_and(|n| n >= 1),
        "distinct matched gates are counted"
    );
}

#[test]
fn p3_status_is_checked_per_scenario() {
    let results = data("p3/results.json");
    let results = results.as_array().unwrap();
    assert_eq!(results.len(), 6, "three scenarios on two platforms");
    for platform in ["windows", "linux"] {
        for injection in ["none", "slow_git", "events"] {
            let run = results
                .iter()
                .find(|r| r["platform"] == platform && r["injection"] == injection)
                .unwrap_or_else(|| panic!("{platform}/{injection} missing"));
            assert_eq!(run["status"], "captured", "{platform}/{injection} status");
            assert_eq!(run["fin_trigger"], "unknown", "{platform}/{injection} trigger");
            assert_eq!(run["completed_calls"], 16, "{platform}/{injection} calls");
            assert_eq!(run["source_unchanged"], true, "{platform}/{injection} source");
            let mechanism = match (platform, injection) {
                ("linux", "slow_git") => "confirmed injected git wait",
                ("linux", "events") => "confirmed injected events wait",
                _ => "unknown",
            };
            assert_eq!(run["mechanism"], mechanism, "{platform}/{injection} mechanism");
            let threads = run["threads"].as_array().unwrap();
            assert_eq!(threads.len(), 16, "{platform}/{injection} thread rows");
            for thread in threads {
                assert!(thread.get("call").is_some(), "{platform}/{injection} call key");
                assert!(
                    thread["symbols_absent"].is_boolean(),
                    "{platform}/{injection} symbols_absent type"
                );
            }
            if platform == "windows" {
                assert!(
                    threads
                        .iter()
                        .all(|t| t["wait"] == "unknown" && t["source"].is_null()),
                    "windows waits are never inferred"
                );
                assert_eq!(run["windows_dump"], "NOT_RUN");
            }
            if platform == "linux" && injection != "none" {
                assert!(
                    threads
                        .iter()
                        .all(|t| t["source"].as_str().is_some_and(|s| s.contains("src/"))),
                    "every wsl injection thread maps to source"
                );
            }
        }
    }
}

#[test]
fn machine_path_guard_rejects_any_absolute_path() {
    for sample in [
        "/home/user/x",
        "/mnt/e/codex",
        "/Users/someone/x",
        "D:\\work\\x",
        "D:/work/x",
        "E:\\\\codex",
        "C:/x",
    ] {
        assert!(has_machine_path(sample), "guard missed {sample}");
    }
    for sample in ["src/orch/lifecycle.rs:471", "events.jsonl#seq=3", "a/b: c"] {
        assert!(!has_machine_path(sample), "guard rejected {sample}");
    }
}

#[test]
fn p3_section_takes_in_the_capture_and_keeps_the_trigger_unknown() {
    let p3 = report_section("P3 ");
    for needle in [
        "8a5337a1",
        "p3_manual",
        "p3_events_holder",
        "seven claims",
        "five of which span",
        "NOT_RUN",
        "confirmed",
        "lifecycle.rs:235",
        "events.rs:46",
        "evidence.rs:430",
        "evidence.rs:451",
        "receipts.rs:54",
        "receipts.rs:242",
        "PATIENT",
        "accept-serial",
        "evidence.rs:512",
        "T1",
        "T11",
        "race_store.rs::p3_slow_git_under_begin_does_not_block_peers",
    ] {
        assert!(p3.contains(needle), "P3 section lacks {needle}");
    }
    for stale in ["pending integration", "tests/p3_repro.rs::P3", "five claims-mutex"] {
        assert!(!p3.contains(stale), "P3 section keeps stale text: {stale}");
    }
    assert!(
        p3.contains("confidence: unknown for the fin trigger"),
        "fin trigger stays unknown"
    );
    let corrections = report_section("Corrections");
    assert!(corrections.contains("Seven claims sites"), "corrections cite seven sites");
    assert!(
        !corrections.contains("Five claims sites, not four"),
        "stale site count removed"
    );
    let outstanding = report_section("New causes");
    assert!(
        !outstanding.contains("P3 capture integration"),
        "P3 capture is no longer outstanding"
    );
}

#[test]
fn p5_section_separates_transitions_from_independent_failures() {
    let p5 = report_section("P5 ");
    for needle in ["matched_gate", "28 counts transitions", "6 counts independent"] {
        assert!(p5.contains(needle), "P5 section lacks {needle}");
    }
}

#[test]
fn p6_labels_population_and_attributes_sessions() {
    let p6 = report_section("P6 ");
    for needle in [
        "fin store plus all supplied logs",
        "multi-wish",
        "fin-attributable",
        "attributed",
        "floor",
        "75.7%",
        "unidentifiable",
        "per-turn decision records",
    ] {
        assert!(p6.contains(needle), "P6 section lacks {needle}");
    }
    assert!(
        !p6.contains("at least $236.83, not a complete total"),
        "unlabelled lower bound removed"
    );
    let claude = data("p6-claude.json");
    let attribution = &claude["summary"]["attribution"];
    let sessions = attribution["sessions"].as_array();
    assert!(sessions.is_some_and(|s| s.len() == 9), "nine attributed sessions");
    assert!(
        sessions.unwrap().iter().all(|s| ["attributed", "mention_only", "unrelated"]
            .contains(&s["attribution"].as_str().unwrap())),
        "every session has an explicit class"
    );
    let known = attribution["cost_usd"]["attributed_usd"].as_f64();
    let total = attribution["cost_usd"]["total_usd"].as_f64();
    assert!(
        known.zip(total).is_some_and(|(k, t)| k > 0.0 && k < t),
        "fin-attributable spend is a strict subset"
    );
}

#[test]
fn p7_states_attempt_weighting_and_closes_unknowns() {
    let p7 = report_section("P7 ");
    for needle in [
        "167 briefs",
        "166 distinct units",
        "attempt-weighted",
        "unidentifiable",
        "resumed fix samples",
    ] {
        assert!(p7.contains(needle), "P7 section lacks {needle}");
    }
}

#[test]
fn p9_keeps_replay_and_controlled_profile_separate() {
    let p9 = report_section("P9 ");
    for needle in [
        "replay obligation",
        "controlled-profile obligation",
        "ab-run",
        "30 samples",
        "p50/p95/p99",
        "error rows",
        "investigation.md:192",
    ] {
        assert!(p9.contains(needle), "P9 section lacks {needle}");
    }
    assert!(
        !p9.contains("investigation.md:193"),
        "warm-range citation corrected"
    );
}

#[test]
fn second_family_review_is_recorded_in_the_report() {
    let report = report_section("P5 classification");
    assert!(report.contains("Second reader"), "reader recorded");
    assert!(
        !report.contains("Second reader from another model family: NOT_RUN"),
        "NOT_RUN removed"
    );
    for needle in ["Anthropic", "24/32", "22/32", "5 disagree", "2 ambiguous"] {
        assert!(report.contains(needle), "release review lacks {needle}");
    }
    assert!(
        !report_section("Corrections").contains("still NOT_RUN"),
        "corrections no longer say NOT_RUN"
    );
}
