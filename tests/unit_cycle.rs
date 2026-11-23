mod common;

use axiom::{
    base,
    bridge::{call, Bridge, Config},
    goal, orch,
};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}};

struct Fixture {
    temp: tempfile::TempDir,
    repo: PathBuf,
    store: PathBuf,
    bridge: Bridge,
}

impl Fixture {
    fn new(units: &[(&str, &str)], accept: &str) -> Self {
        axiom::cli::compose::compose();
        let temp = common::temp();
        let repo = temp.path().join("repo");
        let store = orch::store_for(temp.path(), "demo").unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::write(repo.join("src/mod.py"), "fixture").unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["-c", "user.name=Test", "-c", "user.email=test@example.com",
            "commit", "-qm", "fixture"]);
        fs::write(store.join("modules.md"), format!("## m\nPURPOSE x\nPATHS src/mod.py\nDEPENDS none\nCONTRACT x\nACCEPT test `{accept}`\n")).unwrap();
        let mut rows = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
        for (id, verify) in units {
            let brief = store.join(format!("{id}.brief"));
            let verify = verify_with_quality(&store, id, verify);
            fs::write(
                &brief,
                format!("GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY {verify}\n"),
            )
            .unwrap();
            rows.push_str(&format!("{id}\tm\tpending\t\t\t\t{}\n", brief.display()));
        }
        fs::write(store.join("units.tsv"), rows).unwrap();
        let mut config = Config::from_home(Some(temp.path().into()));
        config.codex = Ok(common::fake("fake_codex"));
        config.wsl = None;
        config.on_windows = false;
        let bridge = Bridge::new(config);
        Self {
            temp,
            repo,
            store,
            bridge,
        }
    }
    fn dispatch(&self, args: Value) -> Value {
        call(&self.bridge, "codex_run", &args)
    }

    fn cycle(&self, unit: &str) -> Value {
        self.dispatch(json!({"project":"demo","unit":unit,"role":"terra","cwd":self.repo,"cycle":true}))["structuredContent"].clone()
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = base::proc::cmd("git").args(args).current_dir(repo).output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn verify_with_quality(store: &Path, unit: &str, command: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    let request = store.join(format!("{unit}.quality-fixture"));
    fs::write(&request, unit).unwrap();
    let request = request.to_str().unwrap();
    let exe = exe.to_str().unwrap();
    let (assign, exe, sink) = if cfg!(windows) {
        assert!(!request.contains(['"', '%']) && !exe.contains(['"', '%']));
        (format!("set \"AXIOM_TEST_PROOF_REQUEST={request}\" &&"), format!("\"{exe}\""), "NUL")
    } else {
        let quote = |path: &str| format!("'{}'", path.replace('\'', "'\"'\"'"));
        (format!("AXIOM_TEST_PROOF_REQUEST={}", quote(request)), quote(exe), "/dev/null")
    };
    format!("{command} && {assign} {exe} --exact seed_verify_quality --quiet > {sink}")
}

#[test]
fn seed_verify_quality() {
    let Some(request) = std::env::var_os("AXIOM_TEST_PROOF_REQUEST").map(PathBuf::from) else {
        return;
    };
    let store = request.parent().unwrap();
    let unit = fs::read_to_string(&request).unwrap();
    let repo = std::env::current_dir().unwrap();
    let brief = orch::unit_brief(store, &unit).unwrap();
    let tree = orch::snapshot(&repo, &brief.scope);
    assert!(!tree.is_empty());
    let revision = git(&repo, &["rev-parse", "HEAD"]);
    fixture_receipt(store, &unit, &revision, &tree);
}

fn proof_for_verify(store: &Path, unit: &str, revision: &str) {
    let check = orch::evidence(store, unit).unwrap().into_iter()
        .rfind(|row| row.kind == "verify").unwrap();
    assert_eq!(check.exit_code, 0);
    assert!(!check.commit.is_empty());
    fixture_receipt(store, unit, revision, &check.commit);
    orch::proof::gate(store, unit).unwrap();
}

fn fixture_receipt(store: &Path, unit: &str, revision: &str, tree: &str) {
    let attempt = orch::current_attempt(store, unit).unwrap().unwrap_or_else(|| "1".into());
    orch::proof::record(store, unit, &json!({
        "v":1,"unit":unit,"attempt_id":attempt,"tree":tree,
        "e01_revision":{"status":"PASS","commit":revision},
        "e02_repro":{"status":"NOT_RUN"},
        "e03_run":[{"kind":"types","command":"fixture types","status":"PASS","exit":0},
                   {"kind":"lint","command":"axiom lint --code","status":"PASS","exit":0},
                   {"kind":"matrix","command":"echo ok","status":"PASS","exit":0}],
        "e04_proof":{"status":"PASS","kind":"log","artifact":format!("reports/{unit}.verify.txt")},
        "e05_limits":{"status":"PASS","not_run":[]}
    })).unwrap();
}

#[test]
fn cycle_requires_unit_and_schema() {
    let f = Fixture::new(&[], "echo ok");
    let r = call(
        &f.bridge,
        "codex_run",
        &json!({"role":"astra","cycle":true}),
    );
    assert_eq!(
        r["structuredContent"]["error"]["message"],
        "cycle needs unit mode"
    );
    let tools = axiom::bridge::server::tools();
    let tool = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "codex_run")
        .unwrap();
    assert_eq!(
        tool["inputSchema"]["properties"]["cycle"]["type"],
        "boolean"
    );
}

#[test]
fn success_and_plain_share_bounded_shape() {
    for cycle in [false, true] {
        let f = Fixture::new(&[("one", "echo ok")], "echo accepted");
        let response = f.dispatch(json!({"project":"demo","unit":"one","role":"terra","cwd":f.repo,"cycle":cycle}));
        assert!(serde_json::to_vec(&response).unwrap().len() <= orch::summary::MAX_REPLY_BYTES);
        let r = &response["structuredContent"];
        assert_eq!(r["state"], "built", "{r}");
        for key in [
            "tests",
            "failing",
            "changed",
            "outside_scope_count",
            "report",
            "report_json",
            "usage",
            "slot_wait",
            "slot_wait_ms",
        ] {
            assert!(r.get(key).is_some(), "{key}: {r}");
        }
        for key in ["verify_tail", "file_changes"] {
            assert!(r.get(key).is_none());
        }
        assert!(r["accept"].get("output").is_none());
        assert!(r["accept"]["output_file"].as_str().is_some());
        assert!(PathBuf::from(r["pack"].as_str().unwrap()).is_file());
        if cycle {
            assert_eq!(r["next"], "review");
            assert_eq!(r["review"][0]["unit"], "one");
            assert!(r["paths"]["report"].is_string());
        } else {
            assert!(r.get("next").is_none());
        }
    }
}

#[test]
fn verify_accept_and_pack_failures() {
    let f = Fixture::new(&[("one", "echo failure marker && exit 1")], "echo ok");
    let r = f.cycle("one");
    assert_eq!(r["next"], "fix", "{r}");
    assert!(r["failing"].to_string().contains("failure marker"));
    let f = Fixture::new(&[("one", "echo ok")], "echo failure accept && exit 1");
    let r = f.cycle("one");
    assert_eq!(r["next"], "fix", "{r}");
    assert!(r["accept"]["failing"]
        .to_string()
        .contains("failure accept"));
    let f = Fixture::new(&[("one", "echo ok")], "echo ok");
    fs::create_dir_all(orch::pack_path(&f.store, "one")).unwrap();
    let r = f.cycle("one");
    assert_eq!(r["next"], "review", "{r}");
    assert!(r["pack"].is_null());
    assert!(r["pack_error"].is_string());
}

#[test]
fn pending_resume_and_module_review() {
    let f = Fixture::new(&[("one", "echo ok"), ("two", "echo ok")], "echo accepted");
    let first = f.cycle("one");
    assert_eq!(first["next"], "wait", "{first}");
    assert!(first["reason"]
        .as_str()
        .unwrap()
        .starts_with("units_pending: "));
    let n = orch::evidence(&f.store, "one")
        .unwrap()
        .iter()
        .filter(|r| r.kind == "run")
        .count();
    let resumed = f.cycle("one");
    assert_eq!(resumed["attempt"], first["attempt"]);
    assert_eq!(
        orch::evidence(&f.store, "one")
            .unwrap()
            .iter()
            .filter(|r| r.kind == "run")
            .count(),
        n
    );
    let second = f.cycle("two");
    assert_eq!(second["next"], "review", "{second}");
    assert_eq!(second["review"].as_array().unwrap().len(), 2, "{second}");
}

#[test]
fn lifecycle_resume_claim_and_changed_tree() {
    let f = Fixture::new(&[("one", "echo ok")], "echo ok");
    let map = f.store.join("modules.md");
    fs::write(&map, fs::read_to_string(&map).unwrap().replace("PATHS src/mod.py", "PATHS src/")).unwrap();
    fs::write(
        f.store.join("one.brief"),
        "GOAL build\nRISK trivial\nSCOPE src/\nVERIFY echo ok\n",
    )
    .unwrap();
    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&f.store, "one", "terra", &f.repo, false).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        orch::resume_built(&f.store, "one", &f.repo)
            .unwrap_err()
            .kind,
        "busy"
    );
    fs::write(f.repo.join("src/extra.py"), "new").unwrap();
    let result = orch::finish_unit(
        &f.store,
        "one",
        &attempt_id,
        &f.repo,
        "terra",
        "model",
        &json!({"status":"completed","file_changes":[{"path":"src/mod.py"}]}),
    )
    .unwrap();
    assert_eq!(result.changed, vec!["src/extra.py", "src/mod.py"]);
    assert!(orch::resume_built(&f.store, "one", &f.repo).unwrap());
    let resumed = f.cycle("one");
    assert_eq!(
        resumed["changed"]["sample"],
        json!(["src/extra.py", "src/mod.py"])
    );
    fs::write(f.repo.join("src/mod.py"), "changed").unwrap();
    assert!(!orch::resume_built(&f.store, "one", &f.repo).unwrap());
    let r = f.cycle("one");
    assert_eq!(r["attempt"], 2, "{r}");
}

#[test]
fn verify_file_contains_whole_capture() {
    let f = Fixture::new(
        &[(
            "one",
            &format!("echo FIRST_MARKER && echo \"test result: ok. 7 passed; 0 failed; 0 ignored;\" && {} -c \"print('x'*30000)\" && echo LAST_MARKER", common::python()),
        )],
        "echo ok",
    );
    let response = call(
        &f.bridge,
        "codex_run",
        &json!({"project":"demo","unit":"one","role":"terra","cwd":f.repo,"cycle":true}),
    );
    assert!(serde_json::to_vec(&response).unwrap().len() <= orch::summary::MAX_REPLY_BYTES);
    let r = &response["structuredContent"];
    assert_eq!(r["tests"]["passed"], 7);
    let output = fs::read_to_string(r["verify_output"].as_str().unwrap()).unwrap();
    assert!(output.contains("FIRST_MARKER"));
    assert!(output.contains("LAST_MARKER"));
}

#[test]
fn reused_and_carry_forward_stay_verified() {
    let f = Fixture::new(&[("one", "echo ok")], "echo accepted");
    let first = f.cycle("one");
    orch::record_review(&f.store, &["one".into()], "claude-review", true, &f.repo).unwrap();
    let rows = orch::evidence(&f.store, "one").unwrap();
    let evidence_file = fs::read(f.store.join("reports/one.evidence.tsv")).unwrap();
    let changed_file = fs::read(f.store.join("reports/one.changed.json")).unwrap();
    let reused = f.cycle("one");
    assert_eq!(reused["status"], "refused");
    assert_eq!(reused["error"]["kind"], "already_verified");
    assert_eq!(reused["state"], "verified", "{reused}");
    assert_eq!(reused["next"], "done");
    assert_eq!(reused["owner"]["attempt"], first["attempt"].to_string());
    assert_eq!(orch::evidence(&f.store, "one").unwrap().len(), rows.len());
    assert_eq!(fs::read(f.store.join("reports/one.evidence.tsv")).unwrap(), evidence_file);
    assert_eq!(fs::read(f.store.join("reports/one.changed.json")).unwrap(), changed_file);
    orch::record_accept(&f.store, "m", &f.repo).unwrap();
    let carried = f.cycle("one");
    assert_eq!(carried["next"], "done", "{carried}");
}

#[test]
fn accept_lists_other_review_units_when_trigger_review_is_carried() {
    let f = Fixture::new(&[("one", "echo ok")], "echo accepted");
    assert_eq!(f.cycle("one")["next"], "review");
    orch::record_review(&f.store, &["one".into()], "claude-review", true, &f.repo).unwrap();
    let brief = f.store.join("two.brief");
    fs::write(&brief, "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n").unwrap();
    let mut units = fs::read_to_string(f.store.join("units.tsv")).unwrap();
    units.push_str(&format!("two\tm\tpending\t\t\t\t{}\n", brief.display()));
    fs::write(f.store.join("units.tsv"), units).unwrap();
    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&f.store, "two", "terra", &f.repo, false).unwrap()
    else {
        panic!()
    };
    fs::write(f.repo.join("src/mod.py"), "peer edit\n").unwrap();
    orch::finish_unit(
        &f.store,
        "two",
        &attempt_id,
        &f.repo,
        "terra",
        "gpt-6-terra",
        &json!({"status":"completed"}),
    )
    .unwrap();
    let revision = git(&f.repo, &["rev-parse", "HEAD"]);
    proof_for_verify(&f.store, "two", &revision);
    assert_eq!(orch::record_verify(&f.store, "one", &f.repo).unwrap().exit_code, 0);
    proof_for_verify(&f.store, "one", &revision);
    let evidence = orch::evidence(&f.store, "one").unwrap();
    assert_eq!(evidence.last().and_then(orch::evidence::carried_by), Some(vec!["two".into()]));
    let r = f.cycle("one");
    assert_eq!(r["accept"]["ran"], true, "{r}");
    assert_eq!(r["next"], "done", "{r}");
    assert_eq!(r["review"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["review"][0]["unit"], "two");
}

#[test]
fn resume_rebuilds_missing_pack_and_preserves_changes() {
    let f = Fixture::new(&[("one", "echo ok"), ("two", "echo ok")], "echo accepted");
    let first = f.cycle("one");
    fs::remove_file(first["pack"].as_str().unwrap()).unwrap();
    fs::remove_file(f.store.join("reports/one.changed.json")).unwrap();
    let r = f.cycle("one");
    assert!(PathBuf::from(r["pack"].as_str().unwrap()).is_file());
    assert_eq!(r["changed"], first["changed"]);
    assert_eq!(r["attempt"], first["attempt"]);
}

#[test]
fn resume_rebuilds_pack_older_than_verify() {
    let f = Fixture::new(&[("one", "echo ok"), ("two", "echo ok")], "echo accepted");
    let first = f.cycle("one");
    let pack = PathBuf::from(first["pack"].as_str().unwrap());
    fs::write(&pack, "obsolete pack").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(first["verify_output"].as_str().unwrap(), "ok\n").unwrap();
    let resumed = f.cycle("one");
    assert_eq!(resumed["attempt"], first["attempt"]);
    assert!(fs::read_to_string(pack)
        .unwrap()
        .contains("# Review pack for unit one"));
}

#[test]
fn accept_error_keeps_next_from_recorded_evidence() {
    let f = Fixture::new(&[("one", "echo ok"), ("two", "echo ok")], "echo ok");
    let revision = git(&f.repo, &["rev-parse", "HEAD"]);
    for unit in ["one", "two"] {
        fs::write(f.store.join(format!("{unit}.brief")),
            "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\n").unwrap();
        let orch::Begin::Run { attempt_id, .. } =
            orch::begin_unit(&f.store, unit, "terra", &f.repo, false).unwrap()
        else {
            panic!()
        };
        orch::finish_unit(
            &f.store,
            unit,
            &attempt_id,
            &f.repo,
            "terra",
            "model",
            &json!({"status":"completed"}),
        )
        .unwrap();
        proof_for_verify(&f.store, unit, &revision);
    }
    let script = f.temp.path().join("accept.py");
    let second = f.store.join("reports/two.evidence.tsv");
    fs::write(
        &script,
        format!(
            r#"import pathlib
second = pathlib.Path({:?})
first = second.with_name('one.evidence.tsv')
verified = next(line for line in reversed(first.read_text(encoding='utf-8').splitlines())
                if line.startswith('verify\t'))
_, _, _, tree, at = verified.split('\t')
with first.open('a', encoding='utf-8', newline='\n') as evidence:
    evidence.write('accept\tprevious failed ACCEPT\t1\t' + tree + '\t' + at + '\n')
second.unlink()
second.mkdir()
raise SystemExit(1)
"#,
            second.to_string_lossy()
        ),
    )
    .unwrap();
    fs::write(f.store.join("modules.md"), format!(
        "## m\nPURPOSE x\nPATHS src/mod.py\nDEPENDS none\nCONTRACT x\nACCEPT test `\"{}\" \"{}\"`\n",
        common::python().replace('\\', "/"),
        script.to_string_lossy().replace('\\', "/")
    )).unwrap();
    let result = f.cycle("one");
    assert_eq!(result["accept"]["reason"], "error", "{result}");
    let accepts = orch::evidence(&f.store, "one").unwrap().into_iter()
        .filter(|row| row.kind == "accept").map(|row| row.command).collect::<Vec<_>>();
    assert_eq!(accepts, ["previous failed ACCEPT"], "no partial ACCEPT batch may be published");
    assert_eq!(
        orch::summary::next_for(&f.store, "one").unwrap(),
        orch::summary::Next::Fix
    );
    assert_eq!(result["next"], "fix", "{result}");
}

#[test]
fn cycle_claim_conflicts_match_plain_errors() {
    let f = Fixture::new(&[("one", "echo ok"), ("two", "echo ok")], "echo ok");
    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&f.store, "one", "terra", &f.repo, false).unwrap()
    else {
        panic!()
    };
    let r = f.cycle("two");
    assert_eq!(r["error"]["kind"], "busy", "{r}");
    orch::release_claim(&f.store, "one", &attempt_id).unwrap();
    fs::write(
        f.store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\none\tunknown\tsrc/mod.py\ttime\n",
    )
    .unwrap();
    assert_eq!(f.cycle("two")["error"]["kind"], "busy");
    assert_eq!(f.cycle("one")["error"]["kind"], "outcome_unknown");
}

#[test]
fn cycle_preserves_pre_turn_gates() {
    let f = Fixture::new(&[("one", "echo ok")], "echo ok");
    let sol = call(
        &f.bridge,
        "codex_run",
        &json!({"project":"demo","unit":"one","role":"sol","cwd":f.repo,"cycle":true}),
    );
    assert_eq!(sol["structuredContent"]["state"], "built", "{sol}");
    let f = Fixture::new(&[("one", "echo ok")], "echo ok");
    let rows = fs::read_to_string(f.store.join("units.tsv")).unwrap();
    fs::write(
        f.store.join("units.tsv"),
        rows.replace("one\tm\tpending", "one\tunknown\tpending"),
    )
    .unwrap();
    assert_eq!(f.cycle("one")["error"]["kind"], "unknown_track");
    fs::write(
        f.store.join("units.tsv"),
        rows.replace("one\tm\tpending", "one\tm\tsuperseded:other"),
    )
    .unwrap();
    assert_eq!(f.cycle("one")["error"]["kind"], "superseded");
    fs::write(f.store.join("units.tsv"), &rows).unwrap();
    fs::write(f.store.join("modules.md"), "## dep\nPURPOSE x\nPATHS other/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n## m\nPURPOSE x\nPATHS src/mod.py\nDEPENDS dep\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
    assert_eq!(f.cycle("one")["error"]["kind"], "not_ready");
    fs::write(
        f.store.join("modules.md"),
        "## m\nPURPOSE x\nPATHS src/mod.py\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    let mut g = goal::open(
        f.temp.path(),
        "session",
        "[astra] build",
        Some(f.repo.to_str().unwrap()),
    )
    .unwrap();
    g.project = Some("demo".into());
    g.wish_id = None;
    fs::write(
        f.temp.path().join("goals/session.json"),
        serde_json::to_vec(&g).unwrap(),
    )
    .unwrap();
    assert_eq!(f.cycle("one")["error"]["kind"], "astra_gate");
}

#[test]
fn cycle_fix_limit_and_goal_hold() {
    let f = Fixture::new(&[("one", "exit 1")], "echo ok");
    let path = f.store.join("one.brief");
    let brief = fs::read_to_string(&path).unwrap();
    for _ in 0..2 {
        let result = f.cycle("one");
        assert_eq!(result["next"], "fix", "{result}");
        fs::write(&path, common::brief_with_current_receipts(&f.store, brief.clone())).unwrap();
    }
    assert_eq!(f.cycle("one")["error"]["kind"], "fix_limit");
    let f = Fixture::new(&[("one", "echo ok")], "echo ok");
    orch::record_stage(&f.store, "astra", "gpt-6-astra", true).unwrap();
    fs::create_dir_all(f.store.join("astra")).unwrap();
    fs::write(f.store.join("astra/plan.json"), r#"{"changes":[]}"#).unwrap();
    for name in ["review.json", "ruling.md", "plan-final.md"] {
        fs::write(f.store.join("astra").join(name), "ok").unwrap();
    }
    let mut g = goal::open(
        f.temp.path(),
        "session",
        "build",
        Some(f.repo.to_str().unwrap()),
    )
    .unwrap();
    g.project = Some("demo".into());
    g.wish_id = None;
    fs::write(
        f.temp.path().join("goals/session.json"),
        serde_json::to_vec(&g).unwrap(),
    )
    .unwrap();
    goal::interject(f.temp.path(), "session", "stop").unwrap();
    let r = f.cycle("one");
    assert_eq!(r["next"], "wait", "{r}");
    assert_eq!(r["reason"], "amend_pending:");
}

#[test]
fn cycle_reports_outside_scope() {
    let f = Fixture::new(&[("one", "echo ok")], "echo ok");
    fs::write(
        f.store.join("one.brief"),
        "GOAL build\nRISK trivial\nSCOPE src/mod.py\nVERIFY echo ok\nCONTEXT\nFAKE_WRITE outside.txt\n",
    )
    .unwrap();
    let r = f.cycle("one");
    assert_eq!(r["error"]["kind"], "outside_scope", "{r}");
    assert_eq!(r["status"], "failed");
    assert_eq!(r["state"], "failed");
    assert_eq!(r["next"], "fix");
    assert_eq!(r["outside_scope_count"], 1);
    assert_eq!(r["outside_scope"], json!(["outside.txt"]));
    assert!(f.repo.join("outside.txt").is_file());
    assert!(r["verify_exit"].is_null());
    assert_eq!(r["accept"]["ran"], false);
}

#[test]
fn slop_violations_return_to_same_session() {
    let mut f = Fixture::new(&[("one", "echo ok")], "echo ok");
    let file = f.repo.join("src/lib.rs");
    fs::write(&file, "pub fn answer() -> u8 { 1 }\n").unwrap();
    git(&f.repo, &["add", "src/lib.rs"]);
    git(&f.repo, &["-c", "user.name=Test", "-c", "user.email=test@example.com",
        "commit", "-qm", "Rust fixture"]);
    for name in ["one.brief", "modules.md"] {
        let path = f.store.join(name);
        let text = fs::read_to_string(&path).unwrap().replace("src/mod.py", "src/");
        fs::write(path, text).unwrap();
    }
    let wrapper = f.temp.path().join("slop-worker.py");
    let log = f.temp.path().join("slop-turns.jsonl");
    fs::write(&wrapper, r#"
import json, pathlib, runpy, sys
fake, target, *args = sys.argv[1:]
sys.argv = [fake, *args]
original = sys.stdin
class WorkerInput:
    def __getattr__(self, name):
        return getattr(original, name)
    def __iter__(self):
        return self
    def __next__(self):
        line = next(original)
        request = json.loads(line)
        if request.get('method') == 'turn/start':
            text = request['params']['input'][0]['text']
            comment = '' if '[RULE S01] at src/lib.rs:1' in text else ' // added narrative'
            pathlib.Path(target).write_text('pub fn answer() -> u8 { 2 }' + comment + '\n')
        return line
sys.stdin = WorkerInput()
runpy.run_path(fake, run_name='__main__')
"#).unwrap();
    let mut config = Config::from_home(Some(f.temp.path().into()));
    config.codex = Ok(vec![
        common::python(),
        "-I".into(),
        wrapper.to_string_lossy().into_owned(),
        common::fake("fake_codex")[2].clone(),
        file.to_string_lossy().into_owned(),
        format!("--fake-log={}", log.display()),
    ]);
    config.wsl = None;
    config.on_windows = false;
    f.bridge = Bridge::new(config);
    let result = f.cycle("one");
    let turns: Vec<Value> = fs::read_to_string(&log).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row["method"] == "turn/start")
        .collect();
    assert_eq!(turns.len(), 2, "the cycle must send a correction before VERIFY: {result}");
    let worker = turns[0]["params"]["threadId"].as_str().expect("first worker thread");
    assert_eq!(turns[1]["params"]["threadId"].as_str(), Some(worker));
    let correction = turns[1]["params"]["input"][0]["text"].as_str().unwrap();
    assert!(correction.contains("[RULE S01] at src/lib.rs:1"), "{correction}");
    assert_eq!(result["verify_exit"], 0, "the corrected tree must reach VERIFY: {result}");
}
