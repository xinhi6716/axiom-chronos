use super::*;
use crate::seams::contracts::RowKind;

#[test]
fn red_failure_must_name_the_full_case() {
    assert!(!failing_case("FAIL: test_value_extended (Probe)","test_value")
        && !failing_case("test a_test_value ... FAILED","test_value"),
        "a partial name from another failing test cannot prove the declared matrix case");
    assert!(failing_case("FAILED tests/probe.py::test_value - AssertionError", "test_value"));
}

struct Fixture {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    store: PathBuf,
    command: String,
}

impl Fixture {
    fn new(mode: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let store = temp.path().join("home/orchestrate/matrix");
        fs::create_dir_all(&store).unwrap();
        fs::create_dir(&repo).unwrap();
        fs::write(repo.join("state"), "base").unwrap();
        fs::write(repo.join("probe.py"), r#"import pathlib, sys, unittest
mode = sys.argv.pop()
value = pathlib.Path("state").read_text()
if mode == "check":
    print("observed=" + value)
    sys.exit(0)
if mode == "command":
    print("FAIL: test_value" if value == "base" else "available")
    sys.exit(int(value == "base"))
class Probe(unittest.TestCase):
    def test_value(self):
        self.assertEqual(value, "base" if mode == "pin" else "fixed")
unittest.main(verbosity=2)
"#).unwrap();
        for args in [
            vec!["init", "-q"], vec!["add", "state", "probe.py"],
            vec!["-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "-qm", "base"],
        ] {
            assert!(crate::base::proc::cmd("git").current_dir(&repo).args(args).status().unwrap().success());
        }
        let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python3".into());
        let command = format!("\"{python}\" probe.py {mode}");
        let brief = store.join("u.brief");
        fs::write(&brief, format!("GOAL probe\nSCOPE probe.py state\nVERIFY echo ok\nCONTRACT check state\nTEST_MATRIX\na | behaviour | probe.py::test_value | observe state | {command}\n")).unwrap();
        fs::write(store.join("units.tsv"), format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
        Self { _temp: temp, repo, store, command }
    }

    fn claim(&self) -> Checkpoint {
        match begin_unit(&self.store, "u", "sol", &self.repo, false).unwrap() {
            Begin::Run { .. } => read_checkpoint(&self.store, "u").unwrap(),
            Begin::Reused => panic!("expected a fresh fixture claim"),
        }
    }

    fn row(&self, kind: RowKind) -> TestRow {
        TestRow { id: "a".into(), kind, class: kind.as_str().into(), file: "probe.py".into(),
            case: "test_value".into(), assertion: "observe state".into(), command: self.command.clone() }
    }
}

#[test]
fn pin_row_passing_on_base_accepted() {
    let f = Fixture::new("pin");
    let cp = f.claim();
    fs::write(f.repo.join("state"), "changed after claim").unwrap();
    let result = baseline(&f.store, &f.repo, &cp, &f.row(RowKind::Pin));
    assert!(result.is_ok_and(|(proof, output)| proof.exit_code == 0 && passing_tests(&output)),
        "a characterization pin must pass on the original tree even if head changed");
}

#[test]
fn check_row_records_base_output() {
    let f = Fixture::new("check");
    let cp = f.claim();
    fs::write(f.repo.join("state"), "changed after claim").unwrap();
    let mut row = f.row(RowKind::Check);
    row.assertion = "observe state; reason: clock-dependent setup requires a process probe".into();
    assert!(baseline(&f.store, &f.repo, &cp, &row).is_ok_and(|(proof, output)|
        output.contains("observed=base") && proof.output_sha256 == sha256_hex(output.as_bytes())),
        "an explained executable check must retain the actual original-base output");
    row.assertion = "observe state".into();
    assert!(baseline(&f.store, &f.repo, &cp, &row).is_err_and(|e| e.kind == "red_invalid"),
        "a check without its reason cannot substitute for a test");
}

#[test]
fn command_row_red_recorded_and_required() {
    let f = Fixture::new("command");
    let cp = f.claim();
    let row = f.row(RowKind::Command);
    assert!(baseline(&f.store, &f.repo, &cp, &row).is_ok_and(|(proof, output)|
        proof.exit_code == 1 && output.contains("FAIL: test_value")),
        "the engine must retain a real failing command on the original base");
    fs::write(f.repo.join("state"), "fixed").unwrap();
    assert!(baseline(&f.store, &f.repo, &cp, &row).is_err_and(|e| e.kind == "red_invalid"),
        "a first command sample taken after the repair cannot claim RED");
}

#[test]
fn existing_row_proven_by_earlier_red_accepted() {
    let f = Fixture::new("new");
    let original = f.claim();
    record_red(&f.store, "u", &original.attempt_id, &f.repo).unwrap();
    release_claim(&f.store, "u", &original.attempt_id).unwrap();
    fs::write(f.repo.join("state"), "fixed").unwrap();
    let cp = f.claim();
    let mut row = f.row(RowKind::Existing);
    let result = baseline(&f.store, &f.repo, &cp, &row);
    assert!(result.is_ok_and(|(proof, output)| proof.exit_code != 0 && failing_case(&output, &row.case)),
        "the same obligation must reuse the earlier original-base RED on a passing head");
    row.assertion.push_str(" different");
    assert!(baseline(&f.store, &f.repo, &cp, &row).is_err_and(|e| e.kind == "red_invalid"),
        "a matching id cannot transfer an earlier RED to a different obligation");
    row.assertion = "observe state".into();
    fs::write(transcript(&f.store, "u", &original.attempt_id, &row, "red"), "FAIL: test_value -- replacement").unwrap();
    assert!(baseline(&f.store, &f.repo, &cp, &row).is_err(), "a continuation must reject a substituted source transcript");
}

#[test]
fn only_existing_rows_freeze_red_without_a_tests_first_worker() {
    let f = Fixture::new("new");
    let original = f.claim();
    record_red(&f.store, "u", &original.attempt_id, &f.repo).unwrap();
    release_claim(&f.store, "u", &original.attempt_id).unwrap();
    fs::write(f.repo.join("state"), "fixed").unwrap();
    let brief = f.store.join("u.brief");
    let text = fs::read_to_string(&brief).unwrap().replace("| behaviour |", "| existing |");
    fs::write(brief, text).unwrap();
    let resumed = f.claim();
    let mut request = crate::codex::RunRequest {
        brief: String::new(), cwd: f.repo.display().to_string(), model: String::new(),
        sandbox: String::new(), effort: None, output_schema: None, developer_instructions: None,
        timeout_s: 1, lean: false, keep_plugins: vec![], web_search: false,
    };
    crate::orch::supervise::cycle::tests_first(&f.store, "u", &resumed.attempt_id,
        &f.repo, &mut request, |_| panic!("unchanged carried tests need no test-writing turn")).unwrap();
    assert!(validate_red(&f.store, "u", &resumed.attempt_id, &f.repo).unwrap(),
        "a cycle of existing rows must freeze the verified original-base RED for its own attempt");
}

#[test]
fn pin_rows_rerun_each_verify() {
    let f = Fixture::new("pin");
    let mut cp = f.claim();
    let row = f.row(RowKind::Pin);
    let (proof, output) = baseline(&f.store, &f.repo, &cp, &row).unwrap();
    save_output(&f.store, "u", &cp.attempt_id, &row, "pin", &output).unwrap();
    crate::orch::evidence::append_evidence(&f.store, "u", &Evidence {
        kind: "pin".into(), command: format!("{}|a|{}", cp.attempt_id, row.command),
        exit_code: proof.exit_code, commit: proof.tree.clone(), ts: base::now_iso()
    }).unwrap();
    cp.red_rows.insert(row.id.clone(), proof);
    cp.red_tree = Some("recorded".into());
    write_checkpoint(&f.store, &cp).unwrap();
    let rows = [row];
    let brief = unit_brief(&f.store,"u").unwrap();
    crate::orch::append_evidence(&f.store, "u", &Evidence { kind: "run".into(), command: "fake".into(),
        exit_code: 0, commit: cp.base_tree.clone(), ts: base::now_iso() }).unwrap();
    assert_eq!(crate::orch::record_verify(&f.store, "u", &f.repo).unwrap().exit_code, 0);
    let first = run_head_rows(&f.store, "u", &f.repo, &cp.attempt_id, &brief, &rows, None);
    assert!(first.is_ok(), "each passing VERIFY must run the characterization pin on its tree: {first:?}");
    fs::write(f.repo.join("state"), "regression").unwrap();
    assert_eq!(crate::orch::record_verify(&f.store, "u", &f.repo).unwrap().exit_code, 0);
    let second = run_head_rows(&f.store, "u", &f.repo, &cp.attempt_id, &brief, &rows, None);
    assert!(second.is_err_and(|e| e.kind == "matrix_failed"), "a prior passing pin must not cover the next VERIFY");
    let evidence = evidence(&f.store, "u").unwrap();
    let checks: Vec<_> = evidence.iter().filter(|r| r.kind == "matrix").map(|r| r.exit_code).collect();
    assert_eq!(checks, [0, 1]);
}
