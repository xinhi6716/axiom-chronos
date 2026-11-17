use axiom::base::Res;
use axiom::playbook::{self, Playbook};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn put(store: &Path, file: &str, data: Value) {
    let path = store.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data.to_string()).unwrap();
}

fn store(p: &str) -> tempfile::TempDir {
    let s = tempfile::tempdir().unwrap();
    put(
        s.path(),
        "goal.json",
        json!({"playbook":p,"wish":p,"status":"active"}),
    );
    s
}

fn denies(result: Res<()>, kind: &str, assertion: &str) {
    assert_eq!(
        result.as_ref().err().map(|e| e.kind.as_str()),
        Some(kind),
        "{assertion}: {result:?}"
    );
}

#[test]
fn playbooks_toml_equals_vendored_dir() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("third_party/pstack/skills/poteto-mode/playbooks");
    let mut expected: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(expected.len(), 23);
    expected.push("figure-it-out".into());
    expected.sort();
    let result = playbook::catalog();
    assert!(result.is_ok(), "24 real-source catalog entries: {result:?}");
    let entries = result.unwrap();
    let mut actual: Vec<_> = entries.iter().map(|e| playbook::id(e.playbook)).collect();
    actual.sort();
    assert_eq!(actual, expected, "catalog IDs diverged from vendor");
    for entry in entries {
        let id = playbook::id(entry.playbook);
        let source = if id == "figure-it-out" {
            "third_party/pstack/skills/figure-it-out/SKILL.md".to_owned()
        } else {
            format!("third_party/pstack/skills/poteto-mode/playbooks/{id}.md")
        };
        assert_eq!(entry.source, source);
        let text = fs::read_to_string(root.join(source)).unwrap();
        let mut lines = text.lines();
        assert!(!entry.steps.is_empty(), "{id} has no todos");
        for step in &entry.steps {
            assert!(
                lines.any(|line| line == step.text),
                "{id}: non-verbatim or out-of-order todo {}",
                step.id
            );
            assert!(!step.gate.is_empty(), "{id}: no gate for {}", step.id);
        }
    }
}

#[test]
fn investigation_playbook_forces_answer_mode() {
    assert_eq!(
        playbook::classify("How does the counter work?", "change"),
        Some(Playbook::Investigation),
        "route a how question to investigation"
    );
    assert_eq!(
        playbook::effective_mode(Playbook::Investigation, "change", ""),
        "answer"
    );
    assert_eq!(
        playbook::classify("Reorganize the workspace over several weeks", "change"),
        Some(Playbook::FigureItOut)
    );
}

#[test]
fn answer_playbooks_never_enter_tdd_pipeline() {
    for p in ["investigation", "runtime-forensics", "trace-forensics"] {
        let s = store(p);
        for step in [
            "RED",
            "GREEN",
            "VERIFY",
            "SELF-CHECK",
            "REVIEW",
            "dispatch",
            "write",
        ] {
            denies(
                playbook::check_step(s.path(), step),
                "answer_read_only",
                "answer route cannot enter TDD or dispatch",
            );
        }
        assert!(playbook::check_step(s.path(), "ground").is_ok());
    }
}

#[test]
fn bug_fix_unit_without_red_refused_in_unrouted_store() {
    let s = store("bug-fix");
    fs::write(s.path().join("evidence.jsonl"), json!({"kind":"red","command":"test fixture","exit_code":1,"commit":"old","ts":"1","unit":"other","surface":"fixture"}).to_string()).unwrap();
    put(
        s.path(),
        "unit.json",
        json!({"id":"counter","surface":"fixture","base":"old"}),
    );
    denies(
        playbook::check_step(s.path(), "GREEN"),
        "red_required",
        "another unit's RED cannot authorize a fix",
    );
    denies(
        playbook::done_gate(s.path()),
        "red_required",
        "bug fix refuses done without RED repro",
    );
    fs::write(s.path().join("evidence.jsonl"), json!({"kind":"red","command":"test fixture","exit_code":1,"commit":"old","ts":"1","unit":"counter","surface":"fixture"}).to_string()).unwrap();
    denies(
        playbook::check_step(s.path(), "GREEN"),
        "grounding_required",
        "bug fix needs how and why after repro",
    );
    fs::create_dir(s.path().join("grounding")).unwrap();
    fs::write(
        s.path().join("grounding/how.md"),
        "How the counter advances",
    )
    .unwrap();
    denies(
        playbook::check_step(s.path(), "GREEN"),
        "why_required",
        "how alone does not establish why",
    );
    fs::write(
        s.path().join("grounding/why.md"),
        "Counter regression history",
    )
    .unwrap();
    assert!(playbook::check_step(s.path(), "GREEN").is_ok());
}

macro_rules! requires {
    ($name:ident, $book:literal, $step:literal, $kind:literal) => {
        #[test]
        fn $name() {
            let s = store($book);
            denies(
                playbook::check_step(s.path(), $step),
                $kind,
                stringify!($name),
            );
        }
    };
}

requires!(
    perf_goal_requires_baseline,
    "perf-issue",
    "dispatch",
    "baseline_required"
);
requires!(
    refactoring_goal_requires_baseline_capture,
    "refactoring",
    "GREEN",
    "baseline_required"
);
requires!(
    visual_parity_requires_baseline_capture,
    "visual-parity",
    "GREEN",
    "capture_required"
);
requires!(
    prototype_only_in_scratch,
    "prototype",
    "GREEN",
    "scratch_required"
);

#[test]
fn feature_goal_requires_grounding_before_map() {
    let s = store("feature");
    denies(
        playbook::check_step(s.path(), "map"),
        "grounding_required",
        "feature_goal_requires_grounding_before_map",
    );
    put(
        s.path(),
        "plan.json",
        json!({"modules":["a","b"],"locations":["src/a.rs"],"contested":true}),
    );
    fs::create_dir(s.path().join("grounding")).unwrap();
    fs::write(
        s.path().join("grounding/how.md"),
        "The counter lives in src/a.rs",
    )
    .unwrap();
    assert!(playbook::check_step(s.path(), "architect").is_ok());
    denies(
        playbook::check_step(s.path(), "map"),
        "arms_required",
        "accepting a multi-module map requires an arena",
    );
    for path in ["a.md", "b.md", "synthesis.md"] {
        fs::write(s.path().join(path), path).unwrap();
    }
    let mut arms = json!({"candidates":[{"model":"claude-a","artifact":"a.md"},{"model":"claude-b","artifact":"b.md"}],"synthesis":"synthesis.md"});
    put(s.path(), "arms.json", arms.clone());
    denies(
        playbook::check_step(s.path(), "map"),
        "arms_required",
        "candidate families must differ",
    );
    arms["candidates"][1]["model"] = json!("gpt-b");
    put(s.path(), "arms.json", arms);
    assert!(playbook::check_step(s.path(), "map").is_ok());
    denies(
        playbook::check_step(s.path(), "ship"),
        "adversary_required",
        "contested feature needs adjudicated adversary evidence",
    );
    put(
        s.path(),
        "adversary.json",
        json!({"commit":"built-head","artifact":"synthesis.md","findings":["fixed"]}),
    );
    assert!(playbook::check_step(s.path(), "ship").is_ok());
}

#[test]
fn novel_unit_without_arms_record_not_dispatched() {
    let s = store("figure-it-out");
    put(
        s.path(),
        "unit.json",
        json!({"id":"counter","risk":["novel"]}),
    );
    denies(
        playbook::check_step(s.path(), "dispatch"),
        "arms_required",
        "novel work needs an arms record",
    );
}

#[test]
fn unresolved_playbook_step_blocks_done() {
    let s = store("opening-a-pr");
    denies(
        playbook::done_gate(s.path()),
        "unresolved_step",
        "mandatory todo absent at close",
    );
    let entry = playbook::catalog()
        .unwrap()
        .iter()
        .find(|e| e.playbook == Playbook::OpeningAPr)
        .unwrap();
    let mut rows: Vec<_> = entry
        .steps
        .iter()
        .map(|step| json!({"step":step.id,"state":"skip: not a real PR"}))
        .collect();
    rows[0]["state"] = json!("skip:  ");
    put(s.path(), "step-journal.json", json!(rows));
    denies(
        playbook::done_gate(s.path()),
        "unresolved_step",
        "blank skip reason does not resolve a todo",
    );
    rows[0]["state"] = json!("done");
    put(s.path(), "step-journal.json", json!(rows));
    assert!(playbook::done_gate(s.path()).is_ok());
}

#[test]
fn forensics_answer_without_artifact_refused() {
    let s = store("trace-forensics");
    denies(
        playbook::done_gate(s.path()),
        "artifact_required",
        "forensics cannot close without a capture artifact",
    );
    fs::write(s.path().join("trace.json"), "{}").unwrap();
    put(
        s.path(),
        "answer.json",
        json!({"artifact":"trace.json","format":"trace JSON","finding":"Counter hot path","follow_up":"perf-issue","entries":[{"location":"src/main.rs:42","status":"hypothesis","proof":"trace sample 1"}]}),
    );
    assert_eq!(
        playbook::forensics_follow_up(s.path()).unwrap(),
        Some(Playbook::PerfIssue)
    );
    assert!(
        !s.path().join("follow-up.json").exists(),
        "offer does not start a new wish"
    );
    let mut answer: Value =
        serde_json::from_str(&fs::read_to_string(s.path().join("answer.json")).unwrap()).unwrap();
    answer["entries"][0]["proof"] = json!("");
    put(s.path(), "answer.json", answer.clone());
    denies(
        playbook::done_gate(s.path()),
        "proof_required",
        "diagnosis entry needs proof",
    );
    answer["entries"][0]["proof"] = json!("trace sample 1");
    answer["entries"][0]["location"] = json!("unknown");
    put(s.path(), "answer.json", answer.clone());
    denies(
        playbook::done_gate(s.path()),
        "source_location_required",
        "source line or absent symbols are required",
    );
    answer["entries"][0]["symbols_absent"] = json!(true);
    answer["entries"][0]["status"] = json!("confirmed");
    put(s.path(), "answer.json", answer);
    denies(
        playbook::done_gate(s.path()),
        "confirmation_required",
        "without confirmation it is a hypothesis",
    );
}

#[test]
fn authored_structural_skill_is_validated_before_verify() {
    let s = store("authoring-a-skill");
    put(
        s.path(),
        "unit.json",
        json!({"authored_skills":[{"path":"demo/SKILL.md","structural":true}]}),
    );
    let path = s.path().join("demo/SKILL.md");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, "# no frontmatter").unwrap();
    denies(
        playbook::check_step(s.path(), "VERIFY"),
        "invalid_skill",
        "VERIFY refuses malformed SKILL.md",
    );
    fs::write(
        &path,
        "---\nname: demo\ndescription: Demo validator\n---\n[Example](example.md)\n",
    )
    .unwrap();
    denies(
        playbook::check_step(s.path(), "VERIFY"),
        "invalid_skill",
        "VERIFY refuses dangling skill references",
    );
    fs::write(path.with_file_name("example.md"), "Example").unwrap();
    denies(
        playbook::check_step(s.path(), "VERIFY"),
        "skill_test_required",
        "structural skill requires a test row",
    );
    put(
        s.path(),
        "unit.json",
        json!({"authored_skills":[{"path":"demo/SKILL.md","structural":true,"test_row":"skill-demo"}]}),
    );
    put(
        s.path(),
        "plan.json",
        json!({"verifies":[{"id":"skill-demo","command":"cargo test --test skill_demo"}]}),
    );
    assert!(playbook::check_step(s.path(), "VERIFY").is_ok());
}
