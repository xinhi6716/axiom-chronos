mod common;

use axiom::{
    base::{proc, Failure},
    verify_harness::{
        self as harness,
        feature_map::{lint, MapProfile},
    },
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Repo {
    temp: tempfile::TempDir,
    root: PathBuf,
    store: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let temp = common::temp();
        let root = temp.path().join("repo");
        let store = temp.path().join("store");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q"]);
        let repo = Self { temp, root, store };
        repo.write("surface.txt", "broken");
        repo.commit();
        repo
    }

    fn write(&self, name: &str, contents: &str) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn commit(&self) -> String {
        git(&self.root, &["add", "."]);
        git(
            &self.root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-qm",
                "fixture",
            ],
        );
        git(&self.root, &["rev-parse", "HEAD"])
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = proc::cmd("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

fn execution(timeout: Duration) -> harness::Execution<'static, ()> {
    harness::Execution {
        lease: &|path| fs::create_dir_all(path).map_err(|e| Failure::new("io", e.to_string())),
        timeout,
        clock: &Instant::now,
        control: &(),
    }
}

fn copy_map() -> (tempfile::TempDir, PathBuf) {
    let temp = common::temp();
    let source = common::repo_root()
        .join("third_party/pstack/skills/create-verification-skill/references/feature-map-example");
    for entry in fs::read_dir(&source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), temp.path().join(entry.file_name())).unwrap();
    }
    (temp, source)
}

#[test]
fn vendored_feature_map_example_passes_lint() {
    let (temp, source) = copy_map();
    assert!(lint(&source, MapProfile::Verify).is_empty());
    fs::copy(
        temp.path().join("create-note.md"),
        temp.path().join("unlisted.md"),
    )
    .unwrap();
    assert!(
        lint(temp.path(), MapProfile::Verify)
            .iter()
            .any(|issue| issue.file == "unlisted.md"),
        "an unlisted feature must be reported"
    );
}

#[test]
fn feature_file_missing_gotchas_refused() {
    let (temp, _) = copy_map();
    let path = temp.path().join("create-note.md");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.split("## Gotchas").next().unwrap()).unwrap();
    assert!(
        lint(temp.path(), MapProfile::Verify)
            .iter()
            .any(|issue| issue.file == "create-note.md"),
        "a missing Gotchas section must be reported"
    );
}

#[test]
fn feature_index_does_not_count_links_in_fenced_examples() {
    let (temp, _) = copy_map();
    let dir = temp.path();
    let index = dir.join("README.md");
    let text = fs::read_to_string(&index).unwrap();
    let (sections, features) = text.split_once("## Features").unwrap();
    fs::write(
        index,
        format!("{sections}## Features\n\n~~~markdown\n{features}\n~~~\n"),
    )
    .unwrap();
    let problems = lint(dir, MapProfile::Verify);
    assert!(
        problems
            .iter()
            .any(|issue| issue.rule.contains("listed exactly once")),
        "links inside a fenced example must not satisfy the feature index: {problems:?}"
    );
}

#[test]
fn feature_index_does_not_count_links_in_inline_code() {
    let (temp, _) = copy_map();
    let index = temp.path().join("README.md");
    let text = fs::read_to_string(&index).unwrap();
    let (sections, features) = text.split_once("## Features").unwrap();
    let examples = features.lines().filter(|line| !line.trim().is_empty())
        .map(|line| format!("- Example: `` ` {line} ``"))
        .collect::<Vec<_>>().join("\n");
    fs::write(
        &index,
        format!("{sections}## Features\n\n{examples}\n"),
    )
    .unwrap();
    let problems = lint(temp.path(), MapProfile::Verify);
    assert!(
        problems.iter().any(|issue| issue.file == "create-note.md"
            && issue.rule.contains("listed exactly once")),
        "inline code must not satisfy the feature index: {problems:?}"
    );
    fs::write(
        index,
        format!("{sections}## Features\n\n- [Create `[example](./search.md)`](./create-note.md)\n- [Search](./search.md)\n"),
    ).unwrap();
    let problems = lint(temp.path(), MapProfile::Verify);
    assert!(problems.is_empty(), "a label can contain inline code: {problems:?}");
}

#[test]
fn vendored_benny_feature_map_example_passes_lint() {
    let source = common::repo_root().join("third_party/pstack/automations/benny/skills/reproduce-and-fix-issues/references/feature-map.example.md");
    assert!(lint(&source, MapProfile::Repro).is_empty());
    let temp = common::temp();
    let broken = temp.path().join("repro.md");
    fs::write(
        &broken,
        fs::read_to_string(source).unwrap().replacen(
            "#### Stable selectors",
            "#### Unexpected heading",
            1,
        ),
    )
    .unwrap();
    assert!(
        !lint(&broken, MapProfile::Repro).is_empty(),
        "an invalid repro heading must fail"
    );
}

#[test]
fn harness_check_with_no_driver_recorded_not_run() {
    let r = Repo::new();
    let binding = || {
        Ok(harness::ProofBinding {
            tree: tree(&r),
            attempt: "attempt-1".into(),
        })
    };
    let unit = harness::UnitProof {
        unit: "unit",
        binding: &binding,
        surface: None,
    };
    let result = harness::run(
        &r.store,
        &r.root,
        Some(unit),
        Some("open"),
        &execution(Duration::from_secs(30)),
    );
    assert!(
        matches!(&result, Ok(v) if v["e04_proof"]["status"] == "NOT_RUN"
        && v["e05_limits"]["not_run"][0]["missing_tool"] == "surface driver"
        && v["e05_limits"]["not_run"][0]["reason"] == "missing check"),
        "a missing driver must record NOT_RUN with a named missing tool: {result:?}"
    );
}

fn tree(r: &Repo) -> String {
    format!("tree:{}", git(&r.root, &["rev-parse", "HEAD^{tree}"]))
}

fn declare_journey(r: &Repo, observation: &Value, doctor: bool) {
    let command = |stage| {
        json!([common::python(), "-c",
            "import os, pathlib, sys\nif sys.argv[1] == 'evidence':\n pathlib.Path(os.environ['AXIOM_VERIFY_OUT'], 'proof').write_text('observed')\n print(sys.argv[2])",
            stage, observation.to_string()
        ])
    };
    let mut commands = json!({
        "launch":command("launch"), "drive":command("drive"),
        "evidence":command("evidence"), "cleanup":command("cleanup")
    });
    if doctor {
        commands["doctor"] = command("doctor");
    }
    r.write(
        ".axiom/verify-project.json",
        &json!({
            "mode":"change","surface":"desktop","artifact":"proof",
            "features":{"open":{"name":"Open","purpose":"Open","entry":"Run open"}},
            "commands":commands
        })
        .to_string(),
    );
}

fn bound_journey_on(r: &Repo, surface: Option<harness::Surface>) -> Value {
    harness::run(
        &r.store,
        &r.root,
        Some(harness::UnitProof {
            unit: "unit",
            surface,
            binding: &|| {
                Ok(harness::ProofBinding {
                    tree: tree(r),
                    attempt: "attempt-1".into(),
                })
            },
        }),
        Some("open"),
        &execution(Duration::from_secs(30)),
    )
    .unwrap()
}

fn bound_journey(r: &Repo) -> Value {
    bound_journey_on(r, Some(harness::Surface::Desktop))
}

#[test]
fn desktop_verify_refuses_cli_driver() {
    let r = Repo::new();
    declare_journey(&r, &json!({"end_state":"open","writes":false}), true);
    let spec_path = r.root.join(".axiom/verify-project.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&spec_path).unwrap()).unwrap();
    spec["surface"] = json!("cli");
    fs::write(spec_path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let row = bound_journey_on(&r, Some(harness::Surface::Desktop));
    assert!(
        row["e04_proof"]["status"] == "NOT_RUN"
            && row["e05_limits"]["not_run"][0]["check"] == "journey"
            && row["e05_limits"]["not_run"][0]["missing_tool"] == "desktop surface driver"
            && row["e05_limits"]["not_run"][0]["reason"] == "missing check"
            && !r.store.join("verify/runs").exists(),
        "desktop VERIFY must record a named NOT_RUN without executing the CLI driver: {row:?}"
    );
    assert!(ui_gate(&r, row).is_err());
    let cli = bound_journey_on(&r, Some(harness::Surface::Cli));
    assert_eq!(cli["e04_proof"]["status"], "PASS");
}

fn ui_gate(r: &Repo, mut row: Value) -> axiom::base::Res<()> {
    use axiom::orch::proof;

    let brief = r.store.join("unit.brief");
    fs::write(&brief, "GOAL test\nSCOPE src/desktop/\nVERIFY fixture\n").unwrap();
    fs::write(
        r.store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nunit\tm\tbuilt\t\t\t\t{}\n",
            brief.display()
        ),
    )
    .unwrap();
    row["e01_revision"] = json!({"status":"PASS","commit":git(&r.root, &["rev-parse", "HEAD"])});
    row["e02_repro"] = json!({"status":"NOT_RUN"});
    row["e03_run"] = json!([{"status":"PASS","command":"fixture","exit":0}]);
    proof::record(&r.store, "unit", &row)?;
    proof::gate(&r.store, "unit")
}

#[test]
fn harness_journey_passes_real_ui_receipt_gate() {
    let r = Repo::new();
    declare_journey(
        &r,
        &json!({
            "end_state":"fixture note opened", "writes":true,
            "side_effects":{"checked":true,"file_diff":"one fixture note added"}
        }),
        true,
    );
    let row = bound_journey(&r);
    let result = ui_gate(&r, row.clone());
    assert!(
        result.is_ok(),
        "the UI gate must accept an executed journey with checked writes: {result:?}, {row:?}"
    );
    assert_eq!(row["e04_proof"]["end_state"], "fixture note opened");
    assert_eq!(row["e04_proof"]["writes"], true);
    assert_eq!(
        row["e04_proof"]["side_effects"]["file_diff"],
        "one fixture note added"
    );
    let binding = harness::ProofBinding {
        tree: tree(&r),
        attempt: "attempt-1".into(),
    };
    assert!(harness::smoke_ok_for(&r.store, "unit", &binding.tree, Some(&binding)).is_ok());
    let stdout = row["e04_proof"]["journey_stdout"].as_str().unwrap();
    fs::write(
        r.store.join(stdout),
        r#"{"end_state":"altered","writes":false}"#,
    )
    .unwrap();
    assert!(
        matches!(harness::smoke_ok_for(&r.store, "unit", &binding.tree, Some(&binding)),
            Err(err) if err.kind == "verify_record"),
        "tampering with the retained journey observation must invalidate smoke proof"
    );
}

#[test]
fn harness_journey_missing_stage_emits_tool_gap_at_real_ui_receipt_gate() {
    let r = Repo::new();
    declare_journey(&r, &json!({"end_state":"opened", "writes":false}), false);
    let row = bound_journey(&r);
    let result = ui_gate(&r, row.clone());
    assert!(
        matches!(&result, Err(e) if e.kind == "blocked_missing_check"),
        "{result:?}"
    );
    let events = axiom::base::events::read_events(&r.store, 0).unwrap();
    assert!(
        events.iter().any(|e| e.kind == "tool_gap"
            && e.data["check"] == "journey"
            && e.data["missing_tool"] == "doctor"),
        "the UI gate must name the missing Doctor tool: {events:?}, {row:?}"
    );
    assert_eq!(row["e05_limits"]["not_run"][0]["stage"], "doctor");
}

#[test]
fn harness_journey_rejects_unchecked_writes() {
    let r = Repo::new();
    declare_journey(&r, &json!({"end_state":"opened", "writes":true}), true);
    let row = bound_journey(&r);
    assert!(
        row["e04_proof"]["status"] != "PASS"
            && matches!(ui_gate(&r, row.clone()), Err(e) if e.kind == "blocked_missing_check"),
        "unverified side effects must not qualify a writing journey: {row:?}"
    );
}

#[test]
fn smoke_finding_blocks_done_without_harness_run() {
    let r = Repo::new();
    let unit = "unit";
    let binding = harness::ProofBinding {
        tree: tree(&r),
        attempt: "attempt-1".into(),
    };
    assert!(
        matches!(harness::smoke_ok_for(&r.store, unit, &binding.tree, Some(&binding)), Err(e) if e.kind == "missing_check"),
        "a standing smoke finding must block without tree-bound proof"
    );
    fs::create_dir_all(r.store.join("verify")).unwrap();
    fs::write(r.store.join("verify/unit-unit.json"), "{bad").unwrap();
    assert!(
        harness::smoke_ok_for(&r.store, unit, &binding.tree, Some(&binding)).is_err(),
        "malformed unit proof must fail closed"
    );
}

#[test]
fn smoke_proof_matches_current_tree_and_attempt() {
    let r = Repo::new();
    let unit = "unit";
    declare_journey(&r, &json!({"end_state":"opened", "writes":false}), true);
    let initial = tree(&r);
    let binding = || {
        Ok(harness::ProofBinding {
            tree: tree(&r),
            attempt: "attempt-1".into(),
        })
    };
    let target = harness::UnitProof {
        unit,
        binding: &binding,
        surface: None,
    };
    let proof = harness::run(
        &r.store,
        &r.root,
        Some(target),
        Some("open"),
        &execution(Duration::from_secs(30)),
    )
    .unwrap();
    assert_eq!(
        proof["e04_proof"]["status"], "PASS",
        "unit route must run all five checks"
    );
    assert_eq!(proof["attempt_id"], "attempt-1");
    let mut current = binding().unwrap();
    assert!(
        harness::smoke_ok_for(&r.store, unit, &initial, Some(&current)).is_ok(),
        "current PASS must unblock smoke"
    );
    current.attempt = "attempt-2".into();
    assert!(
        harness::smoke_ok_for(&r.store, unit, &initial, Some(&current)).is_err(),
        "older attempt must not unblock smoke"
    );
    r.write("surface.txt", "next tree");
    r.commit();
    current = binding().unwrap();
    assert!(
        harness::smoke_ok_for(&r.store, unit, &current.tree, Some(&current)).is_err(),
        "older tree must not unblock smoke"
    );
    assert!(
        harness::smoke_ok_for(&r.store, unit, &initial, Some(&current)).is_err(),
        "review tree must agree with the current tree"
    );

    assert!(
        harness::smoke_ok_for(&r.store, unit, &initial, None).is_err(),
        "an earlier attempt's PASS must not unblock smoke with no current attempt"
    );
}

fn repro() -> Value {
    let tree = format!("tree:{}", "a".repeat(40));
    let run = json!({"tree":tree,"argv":["fixture","drive"],"environment":"fixture",
        "exit":1,"output_sha256":"b".repeat(64)});
    json!({"phase":"dispatch","base_tree":tree,"base":[run,run],
        "qualification":{"broken_artifact":"reports/broken.png","claimant":null,
            "root_cause":"old writer dropped the value", "scope":["src/app.rs"]}})
}

#[test]
fn fix_unit_refused_without_two_matching_repros() {
    let r = Repo::new();
    let mut record = retained_repro(&r);
    record["phase"] = json!("dispatch");
    assert!(
        matches!(harness::repro_gate(&r.store, &record), Ok(v) if v["mode"] == "fix"),
        "two matching base failures must qualify the bounded fix"
    );
    record["base"][1]["output_sha256"] = json!("c".repeat(64));
    assert!(matches!(harness::repro_gate(&r.store, &record), Err(e) if e.kind == "missing_repro"));
}

#[test]
fn fix_unit_refused_without_qualification_record() {
    let r = Repo::new();
    let mut record = retained_repro(&r);
    record["phase"] = json!("dispatch");
    record["qualification"]["claimant"] = json!("owner");
    assert!(
        matches!(harness::repro_gate(&r.store, &record), Err(e) if e.kind == "fix_owned"),
        "a claimed issue must refuse dispatch"
    );
    record["qualification"] = Value::Null;
    assert!(
        matches!(harness::repro_gate(&r.store, &record), Err(e) if e.kind == "missing_qualification")
    );
}

#[test]
fn existing_fix_switches_to_verify_mode() {
    let r = Repo::new();
    let result = harness::repro_gate(
        &r.store,
        &json!({"existing_fix":{"base":"base","patched":"patched"}}),
    );
    assert!(
        matches!(result, Ok(v) if v["mode"] == "verify" && v["patched"] == "patched"),
        "an existing fix must select verify mode even without dispatch evidence"
    );
}

#[test]
fn repro_observations_require_retained_artifacts() {
    let r = Repo::new();
    let mut record = repro();
    assert!(
        matches!(harness::repro_gate(&r.store, &record), Err(e) if e.kind == "missing_repro"),
        "digest strings without stored observations must not qualify a fix"
    );
    record["base"][0]["artifact"] = json!("verify/repro/missing.json");
    record["base"][1]["artifact"] = json!("verify/repro/missing.json");
    assert!(
        harness::repro_gate(&r.store, &record).is_err(),
        "missing artifacts must be refused"
    );
}

fn retained_repro(r: &Repo) -> Value {
    let mut record = repro();
    fs::create_dir_all(r.store.join("verify/repro")).unwrap();
    fs::create_dir_all(r.store.join("reports")).unwrap();
    fs::write(r.store.join("reports/broken.png"), "fixture captured state").unwrap();
    let fixed = format!("tree:{}", "b".repeat(40));
    record["fixed_tree"] = json!(fixed);
    record["fixed"] = record["base"].clone();
    for (side, exit) in [("base", 1), ("fixed", 0)] {
        for trial in 0..2 {
            let output =
                serde_json::to_vec(&json!({"stdout":[42],"stderr":[],"exit":exit})).unwrap();
            let path = format!("verify/repro/{side}-{trial}.json");
            fs::write(r.store.join(&path), &output).unwrap();
            let row = &mut record[side][trial];
            row["artifact"] = json!(path);
            row["exit"] = json!(exit);
            row["output_sha256"] = json!(format!("{:x}", Sha256::digest(output)));
            if side == "fixed" {
                row["tree"] = json!(fixed);
            }
        }
    }
    record["phase"] = json!("finish");
    record["changed_paths"] = json!(["src/app.rs"]);
    record
}

#[test]
fn repro_finish_requires_two_matching_successes_and_bounded_patch() {
    let r = Repo::new();
    let record = retained_repro(&r);
    assert!(
        matches!(harness::repro_gate(&r.store, &record), Ok(v) if v["mode"] == "fix"),
        "two retained passing runs using the base recipe must qualify an in-scope fix"
    );
    let mut failing = record.clone();
    failing["fixed"][1]["exit"] = json!(1);
    assert!(
        harness::repro_gate(&r.store, &failing).is_err(),
        "either failing fixed run must block finish"
    );
    let mut different = record.clone();
    for run in different["fixed"].as_array_mut().unwrap() {
        run["environment"] = json!("different");
    }
    assert!(
        harness::repro_gate(&r.store, &different).is_err(),
        "changed recipe must block finish"
    );
    let mut escaped = record.clone();
    escaped["changed_paths"] = json!(["src/app.rs.backup"]);
    assert!(
        matches!(harness::repro_gate(&r.store, &escaped), Err(e) if e.kind == "verify_scope"),
        "a sibling path outside the qualified scope must block finish"
    );
    fs::write(r.store.join("verify/repro/fixed-1.json"), "tampered").unwrap();
    assert!(
        matches!(harness::repro_gate(&r.store, &record), Err(e) if e.kind == "missing_repro"),
        "finish must reject a tampered retained output despite matching record metadata"
    );
}

#[test]
fn repro_dispatch_requires_captured_media_and_independent_outputs() {
    let r = Repo::new();
    let mut record = retained_repro(&r);
    record["phase"] = json!("dispatch");
    let first_artifact = record["base"][0]["artifact"].clone();
    let separate_artifact = record["base"][1]["artifact"].clone();
    record["base"][1]["artifact"] = first_artifact;
    let duplicate = harness::repro_gate(&r.store, &record);
    record["base"][1]["artifact"] = separate_artifact;
    fs::remove_file(r.store.join("reports/broken.png")).unwrap();
    let missing_media = harness::repro_gate(&r.store, &record);
    assert!(
        matches!(duplicate, Err(e) if e.kind == "missing_repro")
            && matches!(missing_media, Err(e) if e.kind == "missing_qualification"),
        "dispatch must reject reused output paths and missing broken-state evidence"
    );
}

#[test]
fn repro_enable_refused_without_all_adapter_capabilities() {
    let r = Repo::new();
    assert!(
        matches!(harness::repro_enabled(&r.store, &r.root), Err(e)
        if e.kind == "missing_check" && e.message.contains("bring_up") && e.message.contains("cleanup")),
        "repro enablement must report missing control adapter capabilities"
    );
}

#[test]
fn verify_mode_outcome_enum_two_runs_per_side() {
    let r = Repo::new();
    let base = git(&r.root, &["rev-parse", "HEAD"]);
    r.write("surface.txt", "fixed");
    let patched = r.commit();
    r.write("surface.txt", "owner's uncommitted value");
    let runner = r.temp.path().join("runner.py");
    fs::write(&runner, "import json, pathlib, sys\ns = pathlib.Path('surface.txt').read_text()\nprint(json.dumps(dict(symptom_present=s != 'fixed', end_state=s)))\nsys.exit(s != 'fixed')\n").unwrap();
    let argv = [common::python(), runner.to_string_lossy().into_owned()];
    let execution = execution(Duration::from_secs(30));
    let result =
        harness::verify_existing_fix(&r.store, &r.root, &base, &patched, &["surface.txt"], &argv, &execution);
    assert!(
        matches!(&result, Ok(v) if v["outcome"] == "confirmed"
        && v["base"].as_array().is_some_and(|a| a.len()==2)
        && v["patched"].as_array().is_some_and(|a| a.len()==2)),
        "verify mode must compare two controlled base and patched runs: {result:?}"
    );
    let v = result.unwrap();
    assert_eq!(v["base"][0]["environment"], v["patched"][1]["environment"]);
    assert_eq!(v["base"][0]["output_sha256"], v["base"][1]["output_sha256"]);
    assert_eq!(git(&r.root, &["rev-parse", "HEAD"]), patched);
    assert_eq!(
        fs::read_to_string(r.root.join("surface.txt")).unwrap(),
        "owner's uncommitted value"
    );
    assert_eq!(
        git(&r.root, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
    assert!(
        matches!(harness::verify_existing_fix(&r.store, &r.root, &base, "missing-ref", &["surface.txt"], &argv, &execution),
        Err(e) if e.kind == "git"),
        "failed git resolution must stop verification"
    );
}

#[test]
fn verify_mode_requires_a_baseline_symptom_after_launch() {
    let r = Repo::new();
    let base = git(&r.root, &["rev-parse", "HEAD"]);
    r.write("surface.txt", "fixed");
    let patched = r.commit();
    let argv = [
        common::python(),
        "-c".into(),
        r#"
import json, pathlib, sys
if pathlib.Path('surface.txt').read_text() != 'fixed':
    sys.exit('could not start application')
print(json.dumps(dict(symptom_present=False, end_state='opened')))
"#.into(),
    ];
    let result = harness::verify_existing_fix(
        &r.store, &r.root, &base, &patched, &["surface.txt"], &argv,
        &execution(Duration::from_secs(30)),
    );
    assert!(
        matches!(&result, Ok(row) if row["outcome"] == "inconclusive"
            && row["base"][0]["exit"] == 1 && row["base"][1]["exit"] == 1
            && row["patched"][0]["exit"] == 0 && row["patched"][1]["exit"] == 0),
        "two matching startup failures must not establish the baseline symptom: {result:?}"
    );
}

#[test]
fn verify_mode_requires_a_patched_symptom_observation() {
    let r = Repo::new();
    let base = git(&r.root, &["rev-parse", "HEAD"]);
    r.write("surface.txt", "fixed");
    let patched = r.commit();
    let argv = [
        common::python(),
        "-c".into(),
        r#"
import json, pathlib, sys
if pathlib.Path('surface.txt').read_text() != 'fixed':
    print(json.dumps(dict(symptom_present=True, end_state='dialog stuck')))
    sys.exit(1)
print('started, but did not observe the reported path')
"#.into(),
    ];
    let result = harness::verify_existing_fix(
        &r.store, &r.root, &base, &patched, &["surface.txt"], &argv,
        &execution(Duration::from_secs(30)),
    );
    assert!(
        matches!(&result, Ok(row) if row["outcome"] == "inconclusive"),
        "successful exits without patched symptom evidence must remain inconclusive: {result:?}"
    );
}

#[test]
fn verify_mode_terminates_hung_driver_and_removes_checkout() {
    let r = Repo::new();
    let base = git(&r.root, &["rev-parse", "HEAD"]);
    r.write("surface.txt", "fixed");
    let patched = r.commit();
    let argv = [
        common::python(),
        "-c".into(),
        "import time; time.sleep(1)".into(),
    ];
    let result = harness::verify_existing_fix(
        &r.store,
        &r.root,
        &base,
        &patched,
        &["surface.txt"],
        &argv,
        &execution(Duration::from_millis(100)),
    );
    assert!(
        matches!(&result, Err(e) if e.kind == "verify_timeout"),
        "verify mode must fail closed when a matched driver exceeds its deadline: {result:?}"
    );
    assert!(!r.store.join("verify/repro-checkout").exists());
    assert!(!r.store.join("verify/repro-active.json").exists());
}

fn verify_mode_rejects_recipe_change(changed: &str, replacement: &str) {
    let r = Repo::new();
    r.write(
        "verification/check.py",
        r#"
import pathlib, sys
expected = pathlib.Path(sys.argv[1]).read_text()
sys.exit(pathlib.Path('surface.txt').read_text() != expected)
"#,
    );
    r.write("verification/expected.txt", "fixed");
    let base = r.commit();
    r.write(changed, replacement);
    let patched = r.commit();
    let argv = [
        common::python(),
        "verification/check.py".into(),
        "verification/expected.txt".into(),
    ];
    let result = harness::verify_existing_fix(
        &r.store,
        &r.root,
        &base,
        &patched,
        &["surface.txt"],
        &argv,
        &execution(Duration::from_secs(30)),
    );
    assert!(
        matches!(&result, Err(err) if err.kind == "verify_driver" && err.message.contains(changed)),
        "a patch to the comparison input {changed} must be rejected: {result:?}"
    );
}

#[test]
fn verify_mode_refuses_driver_only_patch() {
    verify_mode_rejects_recipe_change("verification/check.py", "raise SystemExit(0)");
}

#[test]
fn verify_mode_refuses_fixture_only_patch() {
    verify_mode_rejects_recipe_change("verification/expected.txt", "broken");
}

#[test]
fn verify_mode_refuses_implicit_fixture_change() {
    let r = Repo::new();
    r.write(
        "verification/check.py",
        "import json, pathlib, sys\nexpected = pathlib.Path('data/expected.txt').read_text()\nstate = pathlib.Path('surface.txt').read_text()\nprint(json.dumps(dict(symptom_present=state != expected, end_state=state)))\nsys.exit(state != expected)\n",
    );
    r.write("data/expected.txt", "fixed");
    let base = r.commit();
    r.write("data/expected.txt", "broken");
    let patched = r.commit();
    let argv = [common::python(), "verification/check.py".into()];
    let execution = execution(Duration::from_secs(30));
    let result = harness::verify_existing_fix(
        &r.store, &r.root, &base, &patched, &["surface.txt"], &argv, &execution,
    );
    assert!(
        matches!(&result, Err(err) if err.kind == "verify_driver"
            && err.message.contains("data/expected.txt")),
        "a patch must not change an implicit fixture outside the product scope: {result:?}"
    );
    r.write("data/expected.txt", "fixed");
    r.write("surface.txt", "fixed");
    let patched = r.commit();
    let result = harness::verify_existing_fix(
        &r.store, &r.root, &base, &patched, &["surface.txt"], &argv, &execution,
    ).unwrap();
    assert_eq!(result["outcome"], "confirmed");
}

#[test]
fn verify_mode_reuses_published_result_after_interruption() {
    use std::{
        cell::RefCell,
        process::{Child, Command},
    };

    struct CaptureMarker<'a> {
        path: &'a Path,
        contents: RefCell<Option<Vec<u8>>>,
    }
    impl harness::DriverControl for CaptureMarker<'_> {
        fn spawn(&self, command: &mut Command) -> axiom::base::Res<std::io::Result<Child>> {
            *self.contents.borrow_mut() = Some(fs::read(self.path).unwrap());
            Ok(proc::spawn_group(command))
        }
    }
    let r = Repo::new();
    let marker = r.store.join("verify/repro-active.json");
    let control = CaptureMarker {
        path: &marker,
        contents: RefCell::new(None),
    };
    let base = git(&r.root, &["rev-parse", "HEAD"]);
    r.write("surface.txt", "fixed");
    let patched = r.commit();
    let argv = [
        common::python(),
        "-c".into(),
        "import json, pathlib, sys; s = pathlib.Path('surface.txt').read_text(); print(json.dumps(dict(symptom_present=s != 'fixed', end_state=s))); sys.exit(s != 'fixed')".into(),
    ];
    let run = execution(Duration::from_secs(30));
    let first = harness::verify_existing_fix(
        &r.store,
        &r.root,
        &base,
        &patched,
        &["surface.txt"],
        &argv,
        &harness::Execution {
            control: &control,
            ..run
        },
    )
    .unwrap();
    assert_eq!(first["outcome"], "confirmed");
    fs::write(&marker, control.contents.into_inner().unwrap()).unwrap();
    struct NoReplay;
    impl harness::DriverControl for NoReplay {
        fn spawn(&self, _: &mut Command) -> axiom::base::Res<std::io::Result<Child>> {
            Err(Failure::new(
                "fixture",
                "a published result must not spawn a driver",
            ))
        }
    }
    let recovered = harness::verify_existing_fix(
        &r.store,
        &r.root,
        &base,
        &patched,
        &["surface.txt"],
        &argv,
        &harness::Execution {
            control: &NoReplay,
            ..run
        },
    );
    assert!(
        matches!(&recovered, Ok(result) if *result == first)
            && fs::read_dir(r.store.join("verify/repro")).unwrap().count() == 1
            && !marker.exists(),
        "recovery must reuse the already-published comparison without spawning: {recovered:?}"
    );
}

const SKILL: &str = "# Verify Chronos\n\n## Launch\n\n## Doctor\n\n## Drive\n\n## Evidence\n\n## Cleanup\n\n## Helpers\n";
const CHRONOS: &str = "tests/desktop-smoke/verify-chronos";

fn chronos(r: &Repo) {
    git(
        &r.root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/xinhi6716/axiom-chronos.git",
        ],
    );
    r.write(&format!("{CHRONOS}/SKILL.md"), SKILL);
    let (_, sample) = copy_map();
    for name in ["README.md", "create-note.md", "search.md"] {
        r.write(
            &format!("{CHRONOS}/features/{name}"),
            &fs::read_to_string(sample.join(name)).unwrap(),
        );
    }
}

#[test]
fn maintain_verify_template_daily_covers_verify_chronos() {
    let r = Repo::new();
    chronos(&r);
    let result = harness::maintenance_policy(&r.store, &r.root, false);
    assert!(
        matches!(result, Ok(v) if v["cadence"] == "daily" && v["enabled"] == false
        && v["directories"].as_array().is_some_and(|dirs| dirs.iter().any(|p| p.as_str() == Some(CHRONOS)))),
        "verify-chronos must be discoverable by the disabled daily template before proof"
    );
}

#[test]
fn chronos_feature_map_passes_lint() {
    let r = Repo::new();
    chronos(&r);
    let dir = r.root.join(CHRONOS).join("features");
    assert!(
        lint(&dir, MapProfile::Verify).is_empty(),
        "the AM-20 Chronos map must pass lint"
    );
    let readme = dir.join("README.md");
    let original = fs::read_to_string(&readme).unwrap();
    fs::write(
        readme,
        original.replace("## Feature entry contract", "## Wrong section"),
    )
    .unwrap();
    assert!(
        !lint(&dir, MapProfile::Verify).is_empty(),
        "the Chronos map requires the feature entry contract"
    );
}

#[test]
fn maintenance_without_an_edit_blocks_reported_doc_drift() {
    let r = Repo::new();
    chronos(&r);
    let head = r.commit();
    fs::create_dir_all(r.store.join("reports")).unwrap();
    fs::write(r.store.join("reports/observed"), "fixture observation").unwrap();
    let audit = json!({
        "directory":CHRONOS,"base":head,"head":head,
        "features":{
            "create-note":{"source_read":"reports/observed","live_driven":"reports/observed","triage":"doc_drift"},
            "search":{"source_read":"reports/observed","live_driven":"reports/observed"}
        }
    });
    let result = harness::maintenance(&r.store, &r.root, &audit);
    assert!(
        matches!(&result, Ok(v) if v["outcome"] == "blocked"),
        "reported doc drift without an edit must block maintenance: {result:?}"
    );
}

fn assert_maintenance_outcome(edited: bool, expected: &str) {
    let r = Repo::new();
    chronos(&r);
    let base = r.commit();
    let head = if edited {
        r.write(
            &format!("{CHRONOS}/SKILL.md"),
            &format!("{SKILL}\nKeep fixture data isolated.\n"),
        );
        r.commit()
    } else {
        base.clone()
    };
    fs::create_dir_all(r.store.join("reports")).unwrap();
    fs::write(r.store.join("reports/source"), "source observation").unwrap();
    fs::write(r.store.join("reports/live"), "live observation").unwrap();
    let mut audit = json!({
        "directory":CHRONOS, "base":base, "head":head,
        "features":{
            "create-note":{"source_read":"reports/source","live_driven":"reports/live"},
            "search":{"source_read":"reports/source","live_driven":"reports/live"}
        }
    });
    if edited {
        audit["features"]["create-note"]["triage"] = json!("doc_drift");
    }
    let outcome = harness::maintenance(&r.store, &r.root, &audit).unwrap();
    let reports = fs::read_dir(r.store.join("verify/maintenance"))
        .unwrap()
        .map(|entry| {
            serde_json::from_slice::<Value>(&fs::read(entry.unwrap().path()).unwrap()).unwrap()
        })
        .collect::<Vec<_>>();
    assert!(
        outcome["outcome"] == expected && reports == [outcome.clone()],
        "maintenance must persist exactly one {expected} outcome: {outcome:?}, {reports:?}"
    );
}

#[test]
fn maintenance_persists_clean_without_changes_or_gaps() {
    assert_maintenance_outcome(false, "clean");
}

#[test]
fn maintenance_refuses_dirty_product_checkout() {
    let r = Repo::new();
    chronos(&r);
    let head = r.commit();
    r.write("surface.txt", "uncommitted product update");
    fs::create_dir_all(r.store.join("reports")).unwrap();
    fs::write(r.store.join("reports/observed"), "fixture observation").unwrap();
    let audit = json!({
        "directory":CHRONOS,"base":head,"head":head,
        "features":{
            "create-note":{"source_read":"reports/observed","live_driven":"reports/observed"},
            "search":{"source_read":"reports/observed","live_driven":"reports/observed"}
        }
    });
    let result = harness::maintenance(&r.store, &r.root, &audit);
    assert!(
        matches!(&result, Err(err) if err.kind == "verify_stale")
            && !r.store.join("verify/maintenance").exists(),
        "maintenance must not publish a clean result for a dirty product checkout: {result:?}"
    );
}

#[test]
fn maintenance_persists_changed_for_in_scope_doc_drift_fix() {
    assert_maintenance_outcome(true, "changed");
}

#[test]
fn maintain_verify_branch_touching_product_code_refused() {
    let r = Repo::new();
    let base = git(&r.root, &["rev-parse", "HEAD"]);
    chronos(&r);
    r.write("surface.txt", "changed");
    let head = r.commit();
    let result = harness::maintenance(
        &r.store,
        &r.root,
        &json!({
            "directory":CHRONOS,"base":base,"head":head,"features":{}
        }),
    );
    assert!(
        matches!(result, Err(e) if e.kind == "verify_scope" && e.message.contains("surface.txt")),
        "maintenance must refuse product changes in the branch"
    );
}

#[test]
fn maintain_verify_records_source_and_live_per_feature() {
    let r = Repo::new();
    chronos(&r);
    let head = r.commit();
    fs::create_dir_all(r.store.join("reports")).unwrap();
    fs::write(r.store.join("reports/source.txt"), "source read").unwrap();
    fs::write(r.store.join("reports/live.txt"), "live observation").unwrap();
    let mut args = json!({
        "directory":CHRONOS,"base":head,"head":head,
        "features":{
            "create-note":{"source_read":"reports/source.txt","live_driven":"reports/live.txt","triage":"product_gap"},
            "search":{"source_read":"reports/source.txt","live_driven":"reports/live.txt"}
        }
    });
    let result = harness::maintenance(&r.store, &r.root, &args);
    assert!(
        matches!(result, Ok(v) if v["outcome"] == "blocked"
        && v["features"]["create-note"]["source_read"] == "reports/source.txt"
        && v["features"]["search"]["live_driven"] == "reports/live.txt"),
        "maintenance must retain per-feature evidence and block on a product gap"
    );
    harness::maintenance(&r.store, &r.root, &args).unwrap();
    let events = axiom::base::events::read_events(&r.store, 0).unwrap();
    assert_eq!(
        events.iter().filter(|e| e.kind == "person_request").count(),
        1,
        "a product gap must create exactly one person request after a retry"
    );
    args["features"].as_object_mut().unwrap().remove("search");
    assert!(harness::maintenance(&r.store, &r.root, &args).is_err());
}

#[test]
fn maintenance_branch_cannot_create_its_own_edit_scope() {
    let r = Repo::new();
    r.write("src/product.rs", "original product");
    let base = r.commit();
    r.write("src/SKILL.md", SKILL);
    let (_, sample) = copy_map();
    for name in ["README.md", "create-note.md", "search.md"] {
        r.write(
            &format!("src/features/{name}"),
            &fs::read_to_string(sample.join(name)).unwrap(),
        );
    }
    r.write("src/product.rs", "modified product");
    let head = r.commit();
    fs::create_dir_all(r.store.join("reports")).unwrap();
    fs::write(r.store.join("reports/observed"), "fixture observation").unwrap();
    let record = json!({
        "directory":"src","base":base,"head":head,
        "features":{
            "create-note":{"source_read":"reports/observed","live_driven":"reports/observed"},
            "search":{"source_read":"reports/observed","live_driven":"reports/observed"}
        }
    });
    let result = harness::maintenance(&r.store, &r.root, &record);
    assert!(
        matches!(&result, Err(e) if e.kind == "verify_scope" && e.message.contains("base")),
        "maintenance must freeze the skill scope at the base revision: {result:?}"
    );
}
