use axiom::engine::pstack_reframe::{check, Receipt};
use std::path::Path;
use std::process::Command;

fn terms(count: usize) -> String {
    (1..=count)
        .map(|rank| {
            format!(
                "{rank}. term-{rank} | what term {rank} means | the part it names | https://example.org/term-{rank} | ask for term {rank}\n"
            )
        })
        .collect()
}

fn answer(ambiguous: bool, term_count: usize, fields: usize) -> String {
    let mut text = String::from("# Reframe\n\n");
    if ambiguous {
        text.push_str("Ambiguous: yes\n\n## Candidate problems\n\n- scheduling | job shop | deadlines move\n- routing | vehicle routing | places move\n\nPicked: scheduling, because the description names deadlines.\n\n");
    } else {
        text.push_str("Ambiguous: no\n\n");
    }
    text.push_str("## Terms\n\n");
    text.push_str(&terms(term_count));
    text.push_str("\n## Neighboring fields\n\n");
    for index in 0..fields {
        text.push_str(&format!(
            "- field-{index} | what carries over | where it breaks | term-1, term-2\n"
        ));
    }
    text.push_str("\n## Not mentioned\n\n- failure recovery\n\n## Rewritten description\n\nA job shop scheduler with term-1 and term-2.\n");
    text
}

fn receipts(count: usize) -> Vec<Receipt> {
    (1..=count)
        .map(|rank| Receipt {
            url: format!("https://example.org/term-{rank}"),
            term: format!("term-{rank}"),
            found: true,
        })
        .collect()
}

fn refused(findings: &[String], needle: &str) {
    assert!(
        findings.iter().any(|finding| finding.contains(needle)),
        "expected a finding naming {needle:?}; got {findings:?}"
    );
}

#[test]
fn reframe_checker_accepts_a_complete_answer() {
    for ambiguous in [false, true] {
        let findings = check(&answer(ambiguous, 8, 2), &receipts(8));
        assert!(findings.is_empty(), "a complete answer passes: {findings:?}");
    }
    let findings = check(&answer(false, 12, 3), &receipts(12));
    assert!(findings.is_empty(), "12 terms and 3 fields pass: {findings:?}");
}

#[test]
fn reframe_checker_refuses_the_wrong_number_of_terms_or_fields() {
    refused(&check(&answer(false, 7, 2), &receipts(7)), "8 to 12 terms");
    refused(&check(&answer(false, 13, 2), &receipts(13)), "8 to 12 terms");
    refused(&check(&answer(false, 8, 1), &receipts(8)), "2 or 3 neighboring fields");
}

#[test]
fn reframe_checker_refuses_a_term_without_anchor_link_or_ask() {
    let text = answer(false, 8, 2).replace(
        "3. term-3 | what term 3 means | the part it names | https://example.org/term-3 | ask for term 3",
        "3. term-3 | what term 3 means |  | not-a-link | ",
    );
    let findings = check(&text, &receipts(8));
    refused(&findings, "term-3");
    refused(&findings, "link");
}

#[test]
fn reframe_checker_refuses_a_field_without_its_break_point() {
    let text = answer(false, 8, 2).replace("- field-1 | what carries over | where it breaks |", "- field-1 | what carries over |  |");
    refused(&check(&text, &receipts(8)), "field-1");
}

#[test]
fn reframe_checker_refuses_an_ambiguous_answer_without_candidates() {
    let text = answer(false, 8, 2).replace("Ambiguous: no", "Ambiguous: yes");
    refused(&check(&text, &receipts(8)), "candidate problems");
}

#[test]
fn reframe_checker_cuts_a_citation_without_a_link_receipt() {
    let mut proofs = receipts(8);
    proofs.retain(|receipt| receipt.term != "term-4");
    proofs.push(Receipt {
        url: "https://example.org/term-5".into(),
        term: "term-5".into(),
        found: false,
    });
    proofs.retain(|receipt| !(receipt.term == "term-5" && receipt.found));
    let findings = check(&answer(false, 8, 2), &proofs);
    refused(&findings, "cut the citation for term-4");
    refused(&findings, "cut the citation for term-5");
}

fn reframe(args: &[&str], dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_axiom"))
        .arg("reframe")
        .args(args)
        .current_dir(dir)
        .env("AXIOM_HOME", dir.join("home"))
        .env("CLAUDE_PLUGIN_DATA", dir.join("data"))
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("ORCH_STORE")
        .env("AXIOM_CLAUDE_CMD", "[\"must-not-launch\"]")
        .env("AXIOM_CODEX_CMD", "[\"must-not-launch\"]")
        .env("AXIOM_AGY_CMD", "[\"must-not-launch\"]")
        .output()
        .unwrap()
}

#[test]
fn axiom_reframe_answers_with_the_template_and_starts_no_work() {
    let temp = tempfile::tempdir().unwrap();
    let out = reframe(&["a tool that books meeting rooms"], temp.path());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "axiom reframe is a user command: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for needle in [
        "a tool that books meeting rooms",
        "## Terms",
        "## Neighboring fields",
        "## Rewritten description",
        "axiom reframe --check",
    ] {
        assert!(stdout.contains(needle), "the answer template names {needle}: {stdout}");
    }
    let written: Vec<_> = std::fs::read_dir(temp.path()).unwrap().collect();
    assert!(written.is_empty(), "reframe is help-only and writes nothing: {written:?}");
}

#[test]
fn axiom_reframe_check_runs_the_checker_on_files() {
    let temp = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let answer_path = work.path().join("answer.md");
    let receipts_path = work.path().join("receipts.jsonl");
    std::fs::write(&answer_path, answer(false, 8, 2)).unwrap();
    let lines: String = receipts(8)
        .iter()
        .map(|r| format!("{}\n", serde_json::json!({"url": r.url, "term": r.term, "found": r.found})))
        .collect();
    std::fs::write(&receipts_path, &lines).unwrap();
    let args = ["--check", answer_path.to_str().unwrap(), "--receipts", receipts_path.to_str().unwrap()];
    let out = reframe(&args, temp.path());
    assert!(out.status.success(), "a complete answer checks clean: {}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(&answer_path, answer(false, 7, 2)).unwrap();
    let out = reframe(&args, temp.path());
    assert_eq!(out.status.code(), Some(1), "a refused answer exits 1");
    assert!(String::from_utf8_lossy(&out.stdout).contains("8 to 12 terms"));
}
