use axiom::{base::proc, engine::arena};
use serde_json::{json, Value};
use std::{fs, path::Path, process::{Command, Output}};

const FAKE: &str = r#"
import json, os, sys, time
from pathlib import Path
root = Path(sys.argv[1])
if '--version' in sys.argv:
    print('2.1.281 (Claude Code)')
    sys.exit()
model = sys.argv[sys.argv.index('--model') + 1]
cwd = Path.cwd()
message = json.loads(sys.stdin.readline())
prompt = message['message']['content']
if not isinstance(prompt, str):
    prompt = ''.join(item.get('text', '') for item in prompt)
with (cwd / 'invocations').open('a') as log:
    log.write(model + '\n')
(cwd / 'prompt.txt').write_text(prompt, encoding='utf-8')
replies = json.loads((root / 'replies.json').read_text())
if replies.get('barrier') and cwd.name.startswith('candidate-'):
    deadline = time.monotonic() + 10
    while len(list(cwd.parent.glob('candidate-*/invocations'))) < 2:
        if time.monotonic() > deadline:
            sys.exit(7)
        time.sleep(0.01)
reply = replies.get(model, replies.get(cwd.name))
if model == 'claude-unavailable':
    print(json.dumps({'type':'result','subtype':'error_during_execution','is_error':True,'result':'model_not_found'}), flush=True)
    sys.exit()
if reply is None:
    sys.exit(6)
print(json.dumps({'type':'system','subtype':'init','session_id':'fake'}), flush=True)
print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':json.dumps(reply),
                  'usage': {'input_tokens': 4, 'output_tokens': 2}}), flush=True)
"#;

struct Case {
    root: tempfile::TempDir,
}

impl Case {
    fn new(task: Value, replies: Value, picker: &str, pool: Value) -> Self {
        let case = Self { root: tempfile::tempdir().unwrap() };
        fs::create_dir(case.path().join("store")).unwrap();
        fs::create_dir(case.path().join("settings")).unwrap();
        fs::write(case.path().join("provider.py"), FAKE).unwrap();
        case.write("settings/models.json", json!({"models": {
            "core": {"planning": picker},
            "arena_runners": ["claude-unavailable"],
            "architect_runners": ["claude-fable-5-2", "inherit-parent"],
            "cross_judge_pool": pool,
        }, "version": 1}));
        case.write("task.json", task);
        case.write("rubric.json", json!(["correctness"]));
        case.write("replies.json", replies);
        case
    }

    fn path(&self) -> &Path { self.root.path() }
    fn store(&self) -> std::path::PathBuf { self.path().join("store") }
    fn run_dir(&self) -> std::path::PathBuf { self.store().join("arena/case") }

    fn write(&self, path: &str, value: Value) {
        fs::write(self.path().join(path), value.to_string()).unwrap();
    }

    fn bin(&self, args: &[&str]) -> Command {
        let python = std::env::var("AXIOM_TEST_PYTHON").expect("set test Python");
        let provider = self.path().join("provider.py").to_str().unwrap().to_owned();
        let invocation = json!([python, "-I", provider, self.path()]);
        let missing = json!([self.path().join("absent-binary")]);
        let mut cmd = proc::cmd(env!("CARGO_BIN_EXE_axiom"));
        cmd.args(["orch", "arena"]).args(args)
            .current_dir(self.path())
            .env("ORCH_STORE", self.store())
            .env("AXIOM_HOME", self.path())
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env_remove("AXIOM_DATA_HOME")
            .env_remove("AXIOM_CONFIG_HOME")
            .env_remove("CLAUDE_PLUGIN_DATA")
            .env("AXIOM_CLAUDE_CMD", invocation.to_string())
            .env("AXIOM_CODEX_CMD", missing.to_string())
            .env("AXIOM_AGY_CMD", missing.to_string());
        cmd
    }

    fn start_args<'a>(kind: &'a str, extras: &[&'a str]) -> Vec<&'a str> {
        let mut args = vec!["start", "--id", "case", "--kind", kind,
            "--task", "task.json", "--rubric", "rubric.json"];
        args.extend_from_slice(extras);
        args
    }

    fn start(&self, kind: &str, extras: &[&str]) -> Output {
        self.bin(&Self::start_args(kind, extras)).output().unwrap()
    }

    fn close(&self, synthesis: Value) -> Output {
        self.write("synthesis.json", synthesis);
        self.bin(&["close", "--id", "case", "--synthesis", "synthesis.json"]).output().unwrap()
    }

    fn record(&self) -> Option<Value> {
        arena::record(&self.store(), "case").unwrap()
    }
}

fn detail(out: &Output) -> String {
    format!("stdout={} stderr={}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn answer(artifact: &str) -> Value {
    json!({"artifact":artifact,"rationale":"isolated boundary","red_flags":"screened"})
}

fn scores(candidates: &[&str]) -> Vec<Value> {
    candidates.iter().map(|candidate| json!({
        "candidate":candidate,"criterion":"correctness","score":2,"reason":"inspected the artifact"
    })).collect()
}

fn synthesis(base: &str, candidates: &[&str]) -> Value {
    json!({"base":base,"reason":"a smaller interface","scores":scores(candidates),
        "grafts":[],"rejections":[],"convergence":"different compatible designs",
        "verify":{"passed":true,"result":"fixture verifies the design"}})
}

fn two() -> Value {
    json!({"candidate-0":answer("First design"),"candidate-1":answer("Second design")})
}

#[test]
fn runners_get_separate_outputs() {
    let mut replies = two();
    replies["barrier"] = json!(true);
    let case = Case::new(json!({"brief":"Same task"}), replies, "opus", json!([]));
    let args = Case::start_args("design", &["--runners", "opus,claude-fable-5-2"]);
    let mut concurrent = case.bin(&args).spawn().unwrap();
    let out = case.bin(&args).output().unwrap();
    let second = concurrent.wait().unwrap();
    assert!(out.status.success() && second.success(), "concurrent CLI starts reuse one parallel run: {}", detail(&out));
    for (seat, artifact) in [("candidate-0", "First design"), ("candidate-1", "Second design")] {
        let work = case.run_dir().join(seat);
        assert_eq!(fs::read_to_string(work.join("artifact.md")).unwrap(), artifact);
        assert_eq!(fs::read_to_string(work.join("invocations")).unwrap().lines().count(), 1);
        assert!(fs::read_to_string(work.join("prompt.txt")).unwrap().contains("Same task"));
    }
    assert!(case.record().is_none(), "an open arena does not count as verified");
}

#[test]
fn dropout_recorded_and_n_minus_1_proceeds() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!(["auto","claude-fable-5-2"]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2,sonnet"]);
    assert!(out.status.success(), "one runner failure preserves two submissions: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(out.status.success(), "close accepts two remaining candidates: {}", detail(&out));
    let record = case.record().unwrap();
    assert_eq!(record["candidates"][2]["status"], "dropout");
    assert!(record["candidates"][2]["error"].is_object());
    assert_eq!(record["judge"]["status"], "skipped");
    assert!(!case.run_dir().join("judge/invocations").exists());
}

#[test]
fn refused_seat_runs_on_family_default_and_is_recorded() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
    let out = case.start("design", &["--runners", "claude-unavailable,claude-fable-5-2"]);
    assert!(out.status.success(), "rejected model retries on same-family default: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(out.status.success(), "substituted candidate is usable: {}", detail(&out));
    let record = case.record().unwrap();
    assert_eq!(record["candidates"][0]["seat"]["requested"], "claude-unavailable");
    assert_eq!(record["candidates"][0]["seat"]["model"], "opus");
    assert_eq!(record["candidates"][0]["seat"]["family"], "claude");
}

#[test]
fn alias_seat_never_judges() {
    let mut replies = two();
    replies["judge"] = json!({"base":"candidate-1","scores":scores(&["candidate-0","candidate-1"]),
        "reason":"fewer steps"});
    let case = Case::new(json!({"brief":"Explore"}), replies, "gpt-6-astra",
        json!(["auto","inherit-parent","gpt-6.2-sol","claude-fable-5-2"]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "cross-vendor judge runs after submissions: {}", detail(&out));
    let prompt = fs::read_to_string(case.run_dir().join("judge/prompt.txt")).unwrap();
    assert!(prompt.contains("Second design") && prompt.contains("correctness"));
    assert!(!prompt.contains("claude-fable") && !prompt.contains("opus"), "judge sees blind labels");
    let mut note = synthesis("candidate-0", &["candidate-0","candidate-1"]);
    let out = case.close(note.clone());
    assert!(detail(&out).contains("disagreement"), "base disagreement requires its own explanation");
    note["disagreement"] = json!("The picker needs an extension point. The judge prioritized the initial path.");
    assert!(case.close(note).status.success());
    let record = case.record().unwrap();
    assert_eq!(record["judge"]["model"], "claude-fable-5-2");
    assert_eq!(record["judge"]["assessment"]["base"], "candidate-1");
}

fn map(second: bool) -> String {
    let mut text = "## a\nPURPOSE A\nPATHS src/a.rs\nDEPENDS none\nCONTRACT A\nACCEPT tests/a.rs `cargo test --test a`\n".to_owned();
    if second {
        text.push_str("## b\nPURPOSE B\nPATHS src/b.rs\nDEPENDS a\nCONTRACT B\nACCEPT tests/b.rs `cargo test --test b`\n");
    }
    text.push_str("FULL TEST `cargo test`\n");
    text
}

#[test]
fn architect_arena_takes_architect_runners_not_arena_runners() {
    let case = Case::new(json!({"brief":"Plan A"}), json!({
        "candidate-0":answer(&map(false)), "candidate-1":answer(&map(true))
    }), "opus", json!([]));
    let out = case.start("map", &[]);
    assert!(out.status.success(), "map starts with architect runners: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(out.status.success(), "structurally distinct maps qualify: {}", detail(&out));
    let record = case.record().unwrap();
    assert_eq!(record["candidates"][0]["seat"]["family"],"claude-fable");
    assert_eq!(record["candidates"][1]["seat"]["model"],"opus");
    assert_eq!(record["candidates"][1]["seat"]["alias"],true);
    assert!(case.store().join("map-candidates/case/1/modules.md").is_file());
}

#[test]
fn identical_candidates_do_not_count_as_two() {
    let same = map(false);
    let case = Case::new(json!({"brief":"Plan"}), json!({
        "candidate-0":answer(&same),"candidate-1":answer(&same.replace("PURPOSE A","PURPOSE Another wording"))
    }), "opus", json!([]));
    let out = case.start("map", &[]);
    assert!(out.status.success(), "identical maps remain available for diagnosis: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(detail(&out).contains("structurally distinct"), "duplicate graphs cannot qualify: {}", detail(&out));
    assert!(case.record().is_none());
}

#[test]
fn novel_module_needs_two_arm_records_before_verified() {
    let case = Case::new(json!({"brief":"Novel approach","novel":true}),
        json!({"candidate-0":answer("only survivor")}), "opus", json!([]));
    let out = case.start("design", &["--runners","opus,claude-fable-5-2"]);
    assert!(out.status.success(), "runner dropout is available for diagnosis: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0"]));
    assert!(detail(&out).contains("at least two"), "one surviving arm cannot qualify: {}", detail(&out));
    assert!(case.record().is_none());
}

#[test]
fn prototype_question_decision_must_cite_artifact() {
    let case = Case::new(json!({"brief":"Choose interaction","variants":["a","b"]}),
        two(), "opus", json!([]));
    let out = case.start("prototype", &["--runners","opus,claude-fable-5-2"]);
    assert!(out.status.success(), "prototype starts in scratch: {}", detail(&out));
    let scratch = case.path().join("scratch/arena/case");
    for (file, text) in [("app.html","one switcher"), ("a.txt","sample a"), ("b.txt","sample b")] {
        fs::write(scratch.join(file), text).unwrap();
    }
    let mut note = synthesis("candidate-0", &["candidate-0","candidate-1"]);
    note["prototype"] = json!({"switcher":"app.html","variants":[
        {"label":"a","artifact":"a.txt","kind":"timing"},
        {"label":"b","artifact":"b.txt","kind":"timing"}],
        "decision":{"text":"Use A","artifact":"missing.txt"}});
    assert!(detail(&case.close(note.clone())).contains("cite"), "requires a recorded artifact citation");
    note["prototype"]["decision"]["artifact"] = json!("a.txt");
    note["prototype"]["variants"][1]["artifact"] = json!("../outside.txt");
    fs::write(scratch.parent().unwrap().join("outside.txt"), "outside").unwrap();
    assert!(detail(&case.close(note.clone())).contains("scratch"), "observations stay in scratch");
    note["prototype"]["variants"][1]["artifact"] = json!("b.txt");
    assert!(case.close(note).status.success());
    let record = case.record().unwrap();
    assert_eq!(record["synthesis"]["prototype"]["decision"]["artifact"],"a.txt");
    assert_eq!(record["merge_eligible"],false);
}

#[test]
fn incumbent_design_enters_as_candidate_and_synthesis_says_kept_or_replaced() {
    let case = Case::new(json!({"brief":"Second opinion"}), two(), "opus", json!([]));
    fs::write(case.path().join("incumbent.md"), "Current design").unwrap();
    let out = case.start("design", &["--runners","opus","--incumbent","incumbent.md"]);
    assert!(out.status.success(), "incumbent is admitted: {}", detail(&out));
    let mut note = synthesis("candidate-0", &["candidate-0","candidate-1"]);
    assert!(detail(&case.close(note.clone())).contains("kept"), "requires incumbent disposition");
    note["incumbent"] = json!("kept");
    assert!(case.close(note.clone()).status.success());
    assert!(case.close(note.clone()).status.success(), "same close is idempotent");
    note["reason"] = json!("different result");
    assert!(!case.close(note).status.success(), "already published decision is immutable");
    assert_eq!(case.record().unwrap()["candidates"][0]["artifact"], "Current design");
}
