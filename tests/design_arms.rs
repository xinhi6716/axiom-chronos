use axiom::{base::proc, engine::arena};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

mod common;
#[path = "common/arena.rs"]
mod arena_fixture;

const CRITERIA: [&str; 3] = ["correctness", "clarity", "depth"];

struct Case {
    root: tempfile::TempDir,
}

impl Case {
    fn new(task: Value, replies: Value, picker: &str, pool: Value) -> Self {
        let case = Self {
            root: tempfile::tempdir().unwrap(),
        };
        fs::create_dir(case.path().join("store")).unwrap();
        fs::create_dir(case.path().join("settings")).unwrap();
        arena_fixture::write_providers(case.path());
        let reviewer = if axiom::base::family_of(picker) == axiom::base::Family::OpenAi {
            json!({"tier":"astra","effort":"high","model":"opus"})
        } else {
            json!(axiom::engine::policy::Models::default().reviewer)
        };
        case.write(
            "settings/models.json",
            json!({"models": {
            "core": {"planning": picker},
            "arena_runners": ["haiku"],
            "reviewer": reviewer,
            "architect_runners": ["claude-fable-5-2", "inherit-parent"],
            "cross_judge_pool": pool,
        }, "version": 1}),
        );
        case.write("task.json", task);
        case.write("rubric.json", json!(CRITERIA));
        case.write("replies.json", replies);
        case
    }

    fn path(&self) -> &Path {
        self.root.path()
    }
    fn store(&self) -> std::path::PathBuf {
        self.path().join("store")
    }
    fn run_dir(&self) -> std::path::PathBuf {
        self.store().join("arena/case")
    }

    fn write(&self, path: &str, value: Value) {
        fs::write(self.path().join(path), value.to_string()).unwrap();
    }

    fn command(&self) -> Command {
        let missing = json!([self.path().join("absent-binary")]);
        let codex_script = self.path().join("codex.json");
        let codex = if codex_script.is_file() {
            json!(common::fake_codex(&[
                &common::tested_codex_flag(),
                &format!("--fake-script={}", codex_script.display()),
                &format!("--fake-log={}", self.path().join("codex.log").display()),
            ]))
        } else {
            missing.clone()
        };
        arena_fixture::command(self.path(), &self.store(), &codex)
    }

    fn bin(&self, args: &[&str]) -> Command {
        let mut cmd = self.command();
        cmd.arg("arena").args(args);
        cmd
    }

    fn start_args<'a>(kind: &'a str, extras: &[&'a str]) -> Vec<&'a str> {
        let mut args = vec![
            "start",
            "--id",
            "case",
            "--kind",
            kind,
            "--task",
            "task.json",
            "--rubric",
            "rubric.json",
        ];
        args.extend_from_slice(extras);
        args
    }

    fn start(&self, kind: &str, extras: &[&str]) -> Output {
        let mut args = Self::start_args(kind, extras);
        if kind == "map" {
            args[2] = "map";
        }
        self.bin(&args).output().unwrap()
    }

    fn close(&self, synthesis: Value) -> Output {
        self.close_id("case", synthesis)
    }

    fn close_id(&self, id: &str, synthesis: Value) -> Output {
        self.write("synthesis.json", synthesis);
        self.bin(&["close", "--id", id, "--synthesis", "synthesis.json"])
            .output()
            .unwrap()
    }

    fn record(&self) -> Option<Value> {
        arena::record(&self.store(), "case").unwrap()
    }

    fn calls(&self, provider: &str) -> Vec<Value> {
        match fs::read_to_string(self.path().join("provider.log")) {
            Ok(log) => log.lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|line| line["provider"] == provider).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("read fixture transcript: {error}"),
        }
    }
}

fn detail(out: &Output) -> String {
    format!(
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn answer(artifact: &str) -> Value {
    json!({"artifact":artifact,"rationale":"isolated boundary","red_flags":"screened"})
}

fn scores(candidates: &[&str]) -> Vec<Value> {
    candidates.iter().flat_map(|candidate| CRITERIA.map(|criterion| json!({
        "candidate":candidate,"criterion":criterion,"score":2,"reason":"inspected the artifact"
    }))).collect()
}

fn synthesis(base: &str, candidates: &[&str]) -> Value {
    json!({"base":base,"reason":"a smaller interface","scores":scores(candidates),
        "grafts":[],"rejections":[],"convergence":"different compatible designs",
        "verify":{"passed":true,"result":"fixture verifies the design"},
        "arm_verify":candidates.iter()
            .map(|label| (*label, json!({"passed":true,"result":"fixture verifies this arm"})))
            .collect::<std::collections::BTreeMap<_, _>>()})
}

fn two() -> Value {
    json!({"candidate-0":answer("First design"),"candidate-1":answer("Second design")})
}

#[test]
fn rubric_requires_three_to_six_criteria() {
    for criteria in [json!(["one"]), json!(["a","b","c","d","e","f","g"])] {
        let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
        case.write("rubric.json", criteria);
        let out = case.start("design", &["--runners", "opus"]);
        assert!(!out.status.success() && detail(&out).contains("3–6"), "rubric bounds enforced before dispatch: {}", detail(&out));
        assert!(!case.run_dir().exists());
    }
}

#[test]
fn task_rejects_unknown_fields() {
    let case = Case::new(json!({"brief":"Explore","oneWayDoor":true}), two(), "opus", json!([]));
    let out = case.start("design", &["--runners", "opus"]);
    assert!(!out.status.success() && detail(&out).contains("oneWayDoor"), "a misspelled one-way-door flag fails closed: {}", detail(&out));
    assert!(!case.run_dir().exists());
}

#[test]
fn invalid_policy_document_refused_before_dispatch() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
    case.write("store/policy.json", json!("not a policy object"));
    let out = case.start("design", &["--runners", "opus"]);
    assert!(!out.status.success() && detail(&out).contains("policy.json"),
        "a scalar policy document cannot silently select the global roster: {}", detail(&out));
    assert!(!case.run_dir().exists());
}

#[test]
fn novel_and_prototype_require_different_runner_families() {
    for kind in ["design", "prototype"] {
        let case = Case::new(json!({"brief":"Explore","novel":true}), two(), "opus", json!([]));
        let out = case.start(kind, &["--runners", "opus,sonnet"]);
        assert!(out.status.success(), "retain the submitted arms for inspection: {}", detail(&out));
        let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
        assert!(!out.status.success() && detail(&out).contains("different families"), "two different artifacts from Claude alone do not qualify for {kind}: {}", detail(&out));
        assert!(case.record().is_none());
    }
}

#[test]
fn same_vendor_judge_refused() {
    let mut replies = two();
    replies["judge"] = json!({"base":"candidate-0","reason":"prefer first",
        "scores":scores(&["candidate-0","candidate-1"]),"reframe":false});
    let case = Case::new(json!({"brief":"Explore"}), replies, "opus", json!(["claude-fable-5-2"]));
    case.write("settings/models.json", json!({"version":1,"models":{
        "core":{"planning":"opus"},"cross_judge_pool":["claude-fable-5-2"]
    }}));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "arena starts with the planning picker: {}", detail(&out));
    assert!(!case.run_dir().join("judge/attempt-0.json").exists(), "an available Fable judge cannot judge an Opus picker");
}

#[test]
fn judge_vendor_differs_from_coordinator_vendor() {
    let model = "gemini-4-neon-high";
    let mut replies = two();
    replies[model] = json!({"base":"candidate-0","reason":"prefer first",
        "scores":scores(&["candidate-0","candidate-1"]),"reframe":false});
    let case = Case::new(json!({"brief":"Explore"}), replies, "opus", json!(["claude-fable-5-2", model]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "named cross-vendor judge can run: {}", detail(&out));
    assert_eq!(case.calls("agy").iter().map(|call| call["model"].as_str().unwrap()).collect::<Vec<_>>(), [model], "the named Gemini model is actually passed to agy");
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(out.status.success(), "named judge's assessment is usable: {}", detail(&out));
    assert_eq!(case.record().unwrap()["judge"]["model"], model);
    let attempt: Value = serde_json::from_slice(&fs::read(case.run_dir().join("judge/attempt-1.json")).unwrap()).unwrap();
    assert_eq!(attempt["usage"]["tokens"], 6, "Gemini's reported usage is persisted");
}

#[test]
fn advertised_gemini_replacement_is_used_and_recorded() {
    let refused = "gemini-4-unavailable";
    let replacement = "gemini-4-neon-low";
    let case = Case::new(json!({"brief":"Explore"}), json!({
        refused:{"error":{"code":"model_not_found","message":"unknown model",
            "available_models":["claude-fable-5-2","gemini-4-neon-fast",replacement]}},
        replacement:answer("Gemini candidate"),
        "opus":answer("Claude candidate"),
    }), "opus", json!([]));
    let out = case.start("design", &["--runners", "gemini-4-unavailable,opus"]);
    assert!(out.status.success(), "runner refusal is handled: {}", detail(&out));
    assert_eq!(case.calls("agy").iter().map(|call| call["model"].as_str().unwrap()).collect::<Vec<_>>(), [refused, replacement], "only a valid advertised same-family seat replaces the refusal");
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(out.status.success(), "replacement submitted a usable arm: {}", detail(&out));
    assert_eq!(case.record().unwrap()["candidates"][0]["seat"]["model"], replacement);
}

#[test]
fn base_and_grafts_recorded_before_build() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "candidates available: {}", detail(&out));
    assert!(case.record().is_none(), "ready candidates alone cannot authorize build");
    let mut note = synthesis("candidate-0", &["candidate-0", "candidate-1"]);
    note["grafts"] = json!([{"source":"candidate-1","change":"Use an explicit rollback"}]);
    note["rejections"] = json!(["Reject the implicit fallback because it hides failures"]);
    for (field, replacement, diagnostic) in [
        ("grafts", json!([{"source":" candidate-1 ","change":"use rollback"}]), "non-base source"),
        ("base", json!(" candidate-0 "), "name a submitted candidate"),
        ("grafts", json!([{"source":"candidate-0","change":"use rollback"}]), "non-base source"),
        ("grafts", json!([{"source":"candidate-2","change":"use rollback"}]), "non-base source"),
        ("grafts", json!([{"source":"candidate-1","change":" "}]), "needs a change"),
        ("scores", json!(scores(&["candidate-0"])), "scores must cover"),
        ("rejections", json!([""]), "rejections"),
        ("verify", json!({"passed":false,"result":"rollback failed"}), "passing verify"),
    ] {
        let mut bad = note.clone();
        bad[field] = replacement;
        let out = case.close(bad);
        assert!(!out.status.success() && detail(&out).contains(diagnostic), "invalid synthesis {field} is refused: {}", detail(&out));
        assert!(case.record().is_none(), "invalid {field} cannot publish a record");
    }
    let out = case.close(note.clone());
    assert!(out.status.success(), "valid sourced graft closes: {}", detail(&out));
    assert_eq!(case.record().unwrap()["synthesis"], note, "the closed record carries base, graft and verification");
    let record = arena::read_record(&case.store(), "case").unwrap().unwrap();
    assert_eq!(record.synthesis.base, "candidate-0");
    assert_eq!(record.synthesis.grafts[0].source, "candidate-1");
    assert!(arena::read_record(&case.store(), "other-unit").unwrap().is_none());
}

#[test]
fn divergent_candidates_force_reframe_flag() {
    let mut replies = two();
    let candidate_labels = ["candidate-0", "candidate-1"];
    replies["judge"] = json!({"base":"candidate-0","reason":"requirements conflict","scores":scores(&candidate_labels),"reframe":true});
    let case = Case::new(json!("Explore"), replies, "gpt-6-astra", json!(["opus"]));
    fs::write(case.path().join("task.json"), "Explore").unwrap();
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "judge records divergence: {}", detail(&out));
    let ready: Value = serde_json::from_slice(&fs::read(case.run_dir().join("ready.json")).unwrap()).unwrap();
    assert_eq!(ready["reframe"], true, "judged divergence marks the frame for rework");
    let out = case.close(synthesis("candidate-0", &candidate_labels));
    assert!(!out.status.success() && detail(&out).contains("refram"), "divergence cannot publish synthesis: {}", detail(&out));
    assert!(case.record().is_none());
}

#[test]
fn runner_seats_typed_by_longest_prefix_family() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
    let out = case.start("design", &["--runners", "cursor-claude-fable-5-2,cursor-claude-opus-4-6"]);
    assert!(out.status.success(), "runner prefixes preserve provider launch: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(out.status.success(), "prefixed candidates can close: {}", detail(&out));
    let record = case.record().unwrap();
    assert_eq!(record["candidates"][0]["seat"]["family"], "claude-fable", "Fable's longer prefix wins");
    assert_eq!(record["candidates"][1]["seat"]["family"], "claude", "other Claude slugs retain the Claude family");
}

#[test]
fn skipped_judge_reported() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!(["auto","claude-fable-5-2"]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "no eligible judge leaves candidates available: {}", detail(&out));
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status["judge"], "skipped", "start reports an unavailable cross-vendor judge");
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(out.status.success(), "coordinator can pick alone: {}", detail(&out));
    assert_eq!(case.record().unwrap()["judge"]["status"], "skipped", "closed record retains the skipped decision");
}

#[test]
fn one_way_door_requires_three_submitted_arms() {
    let case = Case::new(json!({"brief":"Explore","one_way_door":true}), two(), "opus", json!([]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2,gemini-4-neon-high"]);
    assert!(out.status.success(), "dropout remains inspectable: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1"]));
    assert!(!out.status.success() && detail(&out).contains("three submitted arms"), "expensive reversal cannot use two candidates: {}", detail(&out));
    assert!(case.record().is_none());

    let mut replies = two();
    replies["gemini-4-neon-high"] = answer("Third design");
    replies["agy_usage"] = json!({"promptTokenCount":4});
    let case = Case::new(json!({"brief":"Explore","one_way_door":true}), replies, "opus", json!([]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2,gemini-4-neon-high"]);
    assert!(out.status.success(), "three independent seats start: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0","candidate-1","candidate-2"]));
    assert!(out.status.success(), "three submitted designs qualify: {}", detail(&out));
    let attempt: Value = serde_json::from_slice(&fs::read(case.run_dir().join("candidate-2/attempt-0.json")).unwrap()).unwrap();
    assert!(attempt["usage"]["tokens"].is_null(), "partial Gemini usage leaves the total unknown");
}

fn prototype_fixture() -> (Case, Value) {
    let case = Case::new(json!({"brief":"Choose interaction","variants":["a","b"]}), two(), "opus", json!([]));
    let out = case.start("prototype", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "prototype candidates started: {}", detail(&out));
    let frame: Value = serde_json::from_slice(&fs::read(case.run_dir().join("frame.json")).unwrap()).unwrap();
    let scratch = Path::new(frame["scratch"].as_str().unwrap());
    for (path, text) in [("switcher.html","shared switcher"), ("a.png","capture A"), ("b.png","capture B")] {
        fs::write(scratch.join(path), text).unwrap();
    }
    let mut note = synthesis("candidate-0", &["candidate-0","candidate-1"]);
    note["prototype"] = json!({"switcher":"switcher.html","variants":[
        {"label":"a","artifact":"a.png","kind":"screenshot"},
        {"label":"b","artifact":"b.png","kind":"screenshot"}],
        "decision":{"text":"Use A","artifact":"a.png"}});
    (case, note)
}

#[test]
fn prototype_variants_share_one_switcher_and_each_has_labelled_capture() {
    let (case, note) = prototype_fixture();
    let mut incomplete = note.clone();
    incomplete["prototype"]["variants"].as_array_mut().unwrap().pop();
    let out = case.close(incomplete);
    assert!(!out.status.success() && detail(&out).contains("all declared prototype variants"), "every variant must have its own labelled capture: {}", detail(&out));
    let mut repeated = note.clone();
    repeated["prototype"]["variants"][1]["artifact"] = json!("a.png");
    let out = case.close(repeated);
    assert!(!out.status.success() && detail(&out).contains("own observation artifact"), "variants cannot reuse a capture: {}", detail(&out));
    let mut no_switcher = note.clone();
    no_switcher["prototype"]["switcher"] = Value::Null;
    let out = case.close(no_switcher);
    assert!(!out.status.success() && detail(&out).contains("shared switcher"), "variant evidence requires a shared switcher: {}", detail(&out));
    assert!(case.close(note).status.success());
}

#[test]
fn prototype_result_recorded_as_ruling_input() {
    let (case, note) = prototype_fixture();
    let out = case.close(note.clone());
    assert!(out.status.success(), "observation-backed ruling input is recorded: {}", detail(&out));
    let record = case.record().unwrap();
    assert_eq!(record["merge_eligible"], false);
    assert_eq!(record["synthesis"]["prototype"]["decision"], note["prototype"]["decision"]);
    assert_eq!(record["synthesis"]["prototype"]["artifact_hashes"]["a.png"],
        axiom::seams::sha256_hex(b"capture A"), "ruling input binds decision to observed bytes");
}

#[test]
fn runners_get_separate_outputs() {
    let mut replies = two();
    replies["hold"] = json!(true);
    let case = Case::new(json!({"brief":"Same task"}), replies, "opus", json!([]));
    let args = Case::start_args("design", &["--runners", "opus,claude-fable-5-2"]);
    let mut explicit = case.command();
    explicit
        .arg("--store")
        .arg(case.store())
        .arg("arena")
        .args(&args)
        .env("ORCH_STORE", case.path().join("wrong-store"));
    let mut concurrent = explicit
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut ordinary = case.bin(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn().unwrap();
    let observed_parallel_attempts = loop {
        let pending = ["candidate-0", "candidate-1"].iter().all(|seat| {
            let path = case.run_dir().join(seat).join("attempt-0.json");
            fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|attempt| attempt["status"] == "running")
        });
        if pending || concurrent.try_wait().unwrap().is_some() || ordinary.try_wait().unwrap().is_some() {
            break pending;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let out = ordinary.wait_with_output().unwrap();
    let second = concurrent.wait_with_output().unwrap();
    assert!(
        out.status.success() && second.status.success(),
        "concurrent CLI starts reuse one parallel run: {} / {}",
        detail(&out),
        detail(&second)
    );
    let calls = case.calls("claude");
    let starts: Vec<_> = calls.iter().filter(|call| call["event"] == "start").collect();
    let finishes: Vec<_> = calls.iter().filter(|call| call["event"] == "finish").collect();
    assert_eq!(starts.len(), 2, "concurrent start does not duplicate runner calls");
    assert_eq!(finishes.len(), 2, "both runners returned");
    assert!(observed_parallel_attempts, "both runner attempts are in flight concurrently");
    assert_ne!(starts[0]["cwd"], starts[1]["cwd"], "each runner has its own working directory");
    for (seat, artifact) in [
        ("candidate-0", "First design"),
        ("candidate-1", "Second design"),
    ] {
        let work = case.run_dir().join(seat);
        assert!(
            work.join("artifact.md").is_file(),
            "materialized candidate {seat}: {:?}",
            fs::read_to_string(work.join("attempt-0.json"))
        );
        assert_eq!(
            fs::read_to_string(work.join("artifact.md")).unwrap(),
            artifact
        );
        let call = starts.iter().find(|call| call["seat"] == seat).unwrap();
        assert!(call["prompt"].as_str().unwrap().contains("Same task"));
    }
    assert!(
        case.record().is_none(),
        "an open arena does not count as verified"
    );

    fs::remove_file(case.run_dir().join("ready.json")).unwrap();
    let work = case.run_dir().join("candidate-1");
    fs::remove_file(work.join("artifact.md")).unwrap();
    fs::create_dir(work.join("artifact.md")).unwrap();
    let failed = case.bin(&args).output().unwrap();
    assert!(
        !failed.status.success(),
        "a failed publication must surface an error"
    );
    fs::remove_dir(work.join("artifact.md")).unwrap();
    let retry = case.bin(&args).output().unwrap();
    assert!(
        retry.status.success(),
        "restart republishes cached attempts: {}",
        detail(&retry)
    );
    assert_eq!(
        case.calls("claude").len(),
        calls.len(),
        "restart does not invoke a completed paid seat again"
    );
    fs::remove_file(case.run_dir().join("ready.json")).unwrap();
    fs::remove_file(work.join("artifact.md")).unwrap();
    case.write("store/arena/case/candidate-1/attempt-0.json", json!({
        "status":"running","model":"claude-fable-5-2","usage":null
    }));
    let out = case.bin(&args).output().unwrap();
    assert!(out.status.success(), "incomplete call produces an inspectable dropout: {}", detail(&out));
    let attempt: Value = serde_json::from_slice(&fs::read(work.join("attempt-0.json")).unwrap()).unwrap();
    assert_eq!(attempt["error"]["kind"], "interrupted", "restart records the interrupted attempt");
    assert!(attempt["usage"].is_null(), "interrupted usage remains unknown");
    assert_eq!(case.calls("claude").len(), calls.len(), "restart cannot repeat an interrupted paid call");
}

#[test]
fn dropout_recorded_and_n_minus_1_proceeds() {
    let case = Case::new(
        json!({"brief":"Explore"}),
        two(),
        "opus",
        json!(["auto", "claude-fable-5-2"]),
    );
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2,sonnet"]);
    assert!(
        out.status.success(),
        "one runner failure preserves two submissions: {}",
        detail(&out)
    );
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(
        out.status.success(),
        "close accepts two remaining candidates: {}",
        detail(&out)
    );
    let record = case.record().unwrap();
    assert_eq!(record["candidates"][2]["status"], "dropout", "failed seats are explicitly recorded");
    assert!(record["candidates"][2]["error"].is_object());
    assert_eq!(record["judge"]["status"], "skipped");
    assert!(case.calls("claude").iter().all(|call| call["seat"] != "judge"));
}

#[test]
fn refused_seat_is_recorded_as_refused_not_rerun_on_a_family_default() {
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
    let out = case.start(
        "design",
        &["--runners", "claude-unavailable,claude-fable-5-2"],
    );
    assert!(
        out.status.success(),
        "a refused seat without an advertised replacement leaves the other runner working: {}",
        detail(&out)
    );
    let seat_models: Vec<_> = case
        .calls("claude")
        .iter()
        .filter(|call| call["seat"] == "candidate-0" && call["event"] == "start")
        .map(|call| call["model"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        seat_models,
        ["claude-unavailable"],
        "a refused seat is never silently rerun on its family default (0.15.48 arena)"
    );
    let record = case.record().unwrap();
    let refused = &record["candidates"][0];
    assert_eq!(refused["status"], "dropout", "the refused seat is recorded as a dropout");
    assert_eq!(refused["seat"]["requested"], "claude-unavailable");
    assert_eq!(refused["seat"]["model"], "claude-unavailable", "the record keeps the refused model");
    assert!(
        refused["error"].to_string().contains("model_not_found"),
        "the refusal is recorded: {}",
        refused["error"]
    );
    let out = case.close(synthesis("candidate-1", &["candidate-1"]));
    assert!(
        out.status.success(),
        "the surviving candidate is usable: {}",
        detail(&out)
    );
}

#[test]
fn alias_seat_never_judges() {
    let mut replies = two();
    replies["judge"] = json!({"base":"candidate-1","scores":scores(&["candidate-0","candidate-1"]),
        "reason":"fewer steps","reframe":false});
    let case = Case::new(
        json!({"brief":"Explore"}),
        replies,
        "gpt-6-astra",
        json!(["auto", "inherit-parent", "gpt-6.2-sol", "claude-fable-5-2"]),
    );
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(
        out.status.success(),
        "cross-vendor judge runs after submissions: {}",
        detail(&out)
    );
    for index in 0..3 {
        assert!(!case.run_dir().join(format!("judge/attempt-{index}.json")).exists(),
            "aliases and the picker vendor never consume a judge attempt");
    }
    let calls = case.calls("claude");
    let prompt = calls.iter().find(|call| call["seat"] == "judge").unwrap()["prompt"].as_str().unwrap();
    assert!(prompt.contains("Second design") && prompt.contains("correctness"));
    assert!(
        !prompt.contains("claude-fable") && !prompt.contains("opus"),
        "judge sees blind labels"
    );
    let mut note = synthesis("candidate-0", &["candidate-0", "candidate-1"]);
    let out = case.close(note.clone());
    assert!(
        detail(&out).contains("disagreement"),
        "base disagreement requires its own explanation"
    );
    note["disagreement"] =
        json!("The picker needs an extension point. The judge prioritized the initial path.");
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
    let case = Case::new(
        json!({"brief":"Plan A"}),
        json!({
            "candidate-0":answer(&map(false)), "candidate-1":answer(&map(true))
        }),
        "opus",
        json!(["claude-fable-5-2", "gpt-6-astra"]),
    );
    case.write(
        "codex.json",
        json!([{"match":"Return base, reason", "reply":{
            "base":"candidate-0","reason":"smaller graph", "reframe":false,
            "scores":scores(&["candidate-0","candidate-1"])
        }}]),
    );
    let out = case.start("map", &[]);
    assert!(
        out.status.success(),
        "map starts with architect runners: {}",
        detail(&out)
    );
    let out = case.close_id("map", synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(
        out.status.success(),
        "structurally distinct maps qualify: {}",
        detail(&out)
    );
    let record = arena::record(&case.store(), "map").unwrap().unwrap();
    assert_eq!(record["candidates"][0]["seat"]["family"], "claude-fable");
    assert_eq!(record["candidates"][1]["seat"]["model"], "opus");
    assert_eq!(record["candidates"][1]["seat"]["alias"], true);
    assert_eq!(record["judge"]["model"], "gpt-6-astra");
    let log = fs::read_to_string(case.path().join("codex.log")).unwrap();
    let calls: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        calls.iter().any(|call| call["method"] == "turn/start"
            && call["params"]["permissions"] == "axiom-evidence"),
        "judge uses scoped reading"
    );
    assert!(case
        .store()
        .join("map-candidates/map/1/modules.md")
        .is_file());
}

#[test]
fn identical_candidates_do_not_count_as_two() {
    let same = map(false);
    let case = Case::new(
        json!({"brief":"Plan"}),
        json!({
            "candidate-0":answer(&same),"candidate-1":answer(&same.replace("PURPOSE A","PURPOSE Another wording"))
        }),
        "opus",
        json!([]),
    );
    let out = case.start("map", &[]);
    assert!(
        out.status.success(),
        "identical maps remain available for diagnosis: {}",
        detail(&out)
    );
    let out = case.close_id("map", synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(
        detail(&out).contains("structurally distinct"),
        "duplicate graphs cannot qualify: {}",
        detail(&out)
    );
    assert!(arena::record(&case.store(), "map").unwrap().is_none());
}

#[test]
fn novel_module_needs_two_arm_records_before_verified() {
    let case = Case::new(
        json!({"brief":"Novel approach","novel":true}),
        json!({"candidate-0":answer("only survivor")}),
        "opus",
        json!([]),
    );
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(
        out.status.success(),
        "runner dropout is available for diagnosis: {}",
        detail(&out)
    );
    let out = case.close(synthesis("candidate-0", &["candidate-0"]));
    assert!(
        detail(&out).contains("at least two"),
        "one surviving arm cannot qualify: {}",
        detail(&out)
    );
    assert!(case.record().is_none());
}

#[test]
fn prototype_question_decision_must_cite_artifact() {
    let case = Case::new(
        json!({"brief":"Choose interaction","variants":["a","b"]}),
        two(),
        "opus",
        json!([]),
    );
    let out = case.start("prototype", &["--runners", "opus,claude-fable-5-2"]);
    assert!(
        out.status.success(),
        "prototype starts in scratch: {}",
        detail(&out)
    );
    let frame: Value =
        serde_json::from_slice(&fs::read(case.run_dir().join("frame.json")).unwrap()).unwrap();
    let scratch = std::path::PathBuf::from(frame["scratch"].as_str().unwrap());
    assert!(scratch.starts_with(fs::canonicalize(case.path().join("scratch")).unwrap()));
    let other = case.path().join("other-store");
    fs::create_dir(&other).unwrap();
    let out = case
        .bin(&Case::start_args(
            "prototype",
            &["--runners", "opus,claude-fable-5-2"],
        ))
        .env("ORCH_STORE", &other)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "parallel stores accept the same scope name: {}",
        detail(&out)
    );
    let other_frame: Value =
        serde_json::from_slice(&fs::read(other.join("arena/case/frame.json")).unwrap()).unwrap();
    assert_ne!(
        frame["scratch"], other_frame["scratch"],
        "scratch is isolated between wish stores"
    );
    for (file, text) in [
        ("app.html", "one switcher"),
        ("a.txt", "sample a"),
        ("b.txt", "sample b"),
    ] {
        fs::write(scratch.join(file), text).unwrap();
    }
    let mut note = synthesis("candidate-0", &["candidate-0", "candidate-1"]);
    note["prototype"] = json!({"switcher":"app.html","variants":[
        {"label":"a","artifact":"a.txt","kind":"timing"},
        {"label":"b","artifact":"b.txt","kind":"timing"}],
        "decision":{"text":"Use A","artifact":"missing.txt"}});
    let mut missing_switcher = note.clone();
    missing_switcher["prototype"]["switcher"] = Value::Null;
    assert!(
        detail(&case.close(missing_switcher)).contains("switcher"),
        "variants require one shared switcher"
    );
    assert!(
        detail(&case.close(note.clone())).contains("cite"),
        "requires a recorded artifact citation"
    );
    note["prototype"]["decision"]["artifact"] = json!(" a.txt ");
    let out = case.close(note.clone());
    assert!(!out.status.success() && detail(&out).contains("cite"),
        "decision citation must match an exact persisted artifact key: {}", detail(&out));
    note["prototype"]["decision"]["artifact"] = json!("a.txt");
    note["prototype"]["variants"][1]["artifact"] = json!("../outside.txt");
    fs::write(scratch.parent().unwrap().join("outside.txt"), "outside").unwrap();
    assert!(
        detail(&case.close(note.clone())).contains("scratch"),
        "observations stay in scratch"
    );
    note["prototype"]["variants"][1]["artifact"] = json!("b.txt");
    assert!(case.close(note).status.success());
    let record = case.record().unwrap();
    assert_eq!(
        record["synthesis"]["prototype"]["decision"]["artifact"],
        "a.txt"
    );
    assert_eq!(record["merge_eligible"], false);
}

#[test]
fn incumbent_design_enters_as_candidate_and_synthesis_says_kept_or_replaced() {
    let case = Case::new(json!({"brief":"Second opinion"}), two(), "opus", json!([]));
    fs::write(case.path().join("incumbent.md"), "Current design").unwrap();
    let out = case.start(
        "design",
        &["--runners", "opus", "--incumbent", "incumbent.md"],
    );
    assert!(
        out.status.success(),
        "incumbent is admitted: {}",
        detail(&out)
    );
    let mut note = synthesis("candidate-0", &["candidate-0", "candidate-1"]);
    assert!(
        detail(&case.close(note.clone())).contains("kept"),
        "requires incumbent disposition"
    );
    note["incumbent"] = json!("kept");
    assert!(case.close(note.clone()).status.success());
    assert!(
        case.close(note.clone()).status.success(),
        "same close is idempotent"
    );
    note["reason"] = json!("different result");
    assert!(
        !case.close(note).status.success(),
        "already published decision is immutable"
    );
    assert_eq!(
        case.record().unwrap()["candidates"][0]["artifact"],
        "Current design"
    );
}

#[test]
fn invalid_reference_entry_refused_before_any_runner_launch() {
    let case = Case::new(
        json!({"brief":"Open design","open_space":true}),
        two(),
        "opus",
        json!([]),
    );
    let args = [
        "--runners",
        "opus,claude-fable-5-2",
        "--references",
        "references.txt",
    ];
    fs::write(case.path().join("references.txt"), "No source or theme").unwrap();
    let out = case.start("prototype", &args);
    assert!(
        detail(&out).contains("references entries require"),
        "requires source and theme before spawn: {}",
        detail(&out)
    );
    assert!(
        !case.run_dir().exists(),
        "no run is opened with malformed references"
    );
    fs::write(
        case.path().join("references.txt"),
        "https://example.test/pattern\tLabel placement",
    )
    .unwrap();
    let out = case.start("prototype", &args);
    assert!(
        out.status.success(),
        "a source and theme allow launch: {}",
        detail(&out)
    );
    let frame = fs::read_to_string(case.run_dir().join("frame.json")).unwrap();
    assert!(
        frame.contains("Label placement"),
        "reference snapshot is persisted"
    );
}

#[test]
fn security_denial_stops_cross_judge_pool() {
    let mut replies = two();
    replies["judge"] = json!("forbidden");
    let case = Case::new(
        json!({"brief":"Explore"}),
        replies,
        "gpt-6-astra",
        json!(["claude-fable-5-2", "gemini-4-argon-high"]),
    );
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(
        !out.status.success() && detail(&out).contains("403"),
        "security denial stops the arena: {}",
        detail(&out)
    );
    assert!(
        !case.run_dir().join("judge/attempt-1.json").exists(),
        "security denial cannot fall through to another vendor"
    );

    let mut replies = two();
    replies["gemini-4-neon-high"] = json!({"error":{"code":403,"message":"access denied"}});
    let case = Case::new(json!({"brief":"Explore"}), replies, "opus", json!(["gemini-4-neon-high", "gpt-6-astra"]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(!out.status.success() && detail(&out).contains("security_denied"), "structured Gemini denial stops the arena: {}", detail(&out));
    assert!(!case.run_dir().join("judge/attempt-1.json").exists(), "structured denial cannot fall through");
}

#[test]
fn race_brief_rejects_rubric_graft_close() {
    let case = Case::new(json!({ "brief":"Explore" }), two(), "opus", json!([]));
    fs::write(
        case.path().join("task.json"),
        "KIND: RACE\nExplore two race arms.",
    )
    .unwrap();
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(
        out.status.success(),
        "race frame can be inspected: {}",
        detail(&out)
    );
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(
        detail(&out).contains("RACE brief"),
        "RACE brief cannot publish an arena graft: {}",
        detail(&out)
    );
    assert!(case.record().is_none());
}

#[test]
fn identical_novel_arms_do_not_qualify() {
    let case = Case::new(
        json!({"brief":"New design","novel":true}),
        json!({"candidate-0":answer("Same design"), "candidate-1":answer("Same design")}),
        "opus",
        json!([]),
    );
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(
        out.status.success(),
        "duplicate candidates stay available: {}",
        detail(&out)
    );
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(
        detail(&out).contains("distinct"),
        "identical output cannot satisfy novel exploration: {}",
        detail(&out)
    );
    assert!(case.record().is_none());
}


fn with_unit(case: &Case, unit: &str) {
    let brief = case.path().join("brief.md");
    fs::write(&brief, "GOAL\nChoose a boundary.\n").unwrap();
    fs::write(case.store().join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n{unit}\tmod\tnew\t\t\t\t{}\n", brief.display(),
    )).unwrap();
}

fn start_scoped(case: &Case, id: &str, kind: &str, subject: Option<&str>) -> Output {
    let mut args = Case::start_args(kind, &["--runners", "opus,claude-fable-5-2"]);
    args[2] = id;
    if let Some(subject) = subject {
        args.extend(["--scope", subject]);
    }
    case.bin(&args).output().unwrap()
}

fn snapshot(case: &Case, subject: &str) -> axiom::base::arena::ArenaSummary {
    let result = arena::active(&case.store(), subject);
    assert!(matches!(result, Ok(Some(_))), "expected the active summary for {subject}: {result:?}");
    result.unwrap().unwrap()
}

#[test]
fn active_arena_is_bound_to_subject_and_input_revision() {
    let case = Case::new(json!({"brief":"Choose a boundary"}), two(), "opus", json!([]));
    with_unit(&case, "case");
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "start fixture: {}", detail(&out));
    let before = snapshot(&case, "case");
    assert_eq!(before.subject, "case");
    assert!(before.input_revision.is_some() && before.input_revision == before.current_revision,
        "start pins the current brief bytes");
    assert!(arena::active(&case.store(), "other").unwrap().is_none(), "another subject has no active record");
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(out.status.success(), "close fixture: {}", detail(&out));
    let closed = snapshot(&case, "case");
    assert!(closed.packet().is_some_and(|packet| packet.contains("First design")),
        "current closed summary sends the selected artifact in the build packet");
    fs::write(case.path().join("brief.md"), "Changed brief\n").unwrap();
    let after = snapshot(&case, "case");
    assert_ne!(after.input_revision, after.current_revision, "an edited brief invalidates the closed arena");
    fs::remove_file(case.path().join("brief.md")).unwrap();
    assert_eq!(snapshot(&case, "case").current_revision, None, "a missing brief leaves its revision unknown");
    fs::create_dir(case.path().join("brief.md")).unwrap();
    assert_eq!(arena::active(&case.store(), "case").unwrap_err().kind, "io", "brief read errors propagate");
}

#[test]
fn reframe_moves_active_pointer_without_fallback() {
    let case = Case::new(json!({"brief":"Choose a boundary"}), two(), "opus", json!([]));
    with_unit(&case, "case");
    let out = start_scoped(&case, "case", "design", None);
    assert!(out.status.success(), "start initial fixture: {}", detail(&out));
    let note = synthesis("candidate-0", &["candidate-0", "candidate-1"]);
    let out = case.close(note.clone());
    assert!(out.status.success(), "close initial fixture: {}", detail(&out));
    let out = start_scoped(&case, "case-reframe", "design", Some("case"));
    assert!(out.status.success(), "start a scoped reframe: {}", detail(&out));
    let out = case.close(note);
    assert!(out.status.success(), "repeat older close: {}", detail(&out));
    let summary = snapshot(&case, "case");
    assert_eq!(summary.id, "case-reframe", "older close never moves the pointer");
    assert!(!summary.closed, "the open reframe shadows the old closed arena");
    let pointer = case.store().join("arena/.active/case.json");
    fs::remove_file(&pointer).unwrap();
    assert!(arena::active(&case.store(), "case").unwrap().is_none(), "missing active pointer never scans for a fallback");
    fs::create_dir(&pointer).unwrap();
    let calls = case.calls("claude").len();
    let out = start_scoped(&case, "case-reframe", "design", Some("case"));
    assert!(!out.status.success() && detail(&out).contains("io:"), "pointer publication errors fail closed");
    fs::remove_dir(&pointer).unwrap();
    let out = start_scoped(&case, "case-reframe", "design", Some("case"));
    assert!(out.status.success() && pointer.is_file(), "restart repairs the pointer before returning ready");
    assert_eq!(case.calls("claude").len(), calls, "recovering a pointer never repeats persisted calls");
    for (id, kind, subject) in [("other", "design", "case"), ("map", "design", "map"), ("case", "map", "case")] {
        let out = start_scoped(&case, id, kind, Some(subject));
        assert!(!out.status.success(), "scope/id/kind mismatch is refused: {}", detail(&out));
    }
}

#[test]
fn forged_closed_record_refused_by_active() {
    let case = Case::new(json!({"brief":"Choose a boundary"}), two(), "opus", json!([]));
    with_unit(&case, "case");
    let out = start_scoped(&case, "case", "design", None);
    assert!(out.status.success(), "start fixture: {}", detail(&out));
    let out = case.close(synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    assert!(out.status.success(), "close fixture: {}", detail(&out));
    let ready = case.run_dir().join("ready.json");
    let saved = fs::read(&ready).unwrap();
    fs::remove_file(&ready).unwrap();
    assert_eq!(arena::active(&case.store(), "case").err().as_ref().map(|error| error.kind.as_str()), Some("arena_inconsistent"),
        "a closed record cannot stand without its ready run");
    fs::write(ready, saved).unwrap();
    let path = case.run_dir().join("closed.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["candidates"][0]["artifact"] = json!("forged");
    fs::write(&path, record.to_string()).unwrap();
    assert_eq!(arena::active(&case.store(), "case").err().as_ref().map(|error| error.kind.as_str()), Some("arena_inconsistent"),
        "closed run must match the published ready run");
}

#[test]
fn fable_is_its_own_runner_family_but_shares_the_anthropic_vendor() {
    use axiom::base::arena::require_map;
    let case = Case::new(json!({"brief":"Compare whole maps"}),
        json!({"candidate-0":answer(&map(false)),"candidate-1":answer(&map(true))}),
        "opus", json!(["claude-fable-5-2"]));
    fs::create_dir(case.store().join("astra")).unwrap();
    fs::write(case.store().join("astra/plan-final.md"), "Map inputs").unwrap();
    let out = arena_fixture::closed_arena(&case.store(), "map", "map", "map",
        &[("claude-fable-5-2", &map(false)), ("opus", &map(true))], &["claude-fable-5-2"]);
    assert!(out.status.success(), "close map fixture: {}", detail(&out));
    let active = snapshot(&case, "map");
    assert!(require_map(Some(&active)).is_ok(), "Fable and Opus qualify as distinct map runner families");
    assert!(active.arms.iter().any(|arm| arm.family.as_deref() == Some("claude-fable")),
        "Fable retains its own runner family in the persisted summary");
    assert!(matches!(active.judge, axiom::base::arena::JudgeOutcome::Skipped { ref failures } if failures.is_empty()),
        "Fable cannot judge an Opus picker");
    fs::write(case.store().join("astra/plan-final.md"), "Revised map inputs").unwrap();
    let stale = snapshot(&case, "map");
    assert_eq!(require_map(Some(&stale)).unwrap_err().kind, "arena_stale",
        "an edited plan invalidates the selected map");
    assert!(stale.packet().is_none(), "stale map bases never reach a worker packet");
}

#[test]
fn summary_reports_skipped_judge_reasons() {
    use axiom::base::arena::JudgeOutcome;
    let case = Case::new(json!({"brief":"Choose"}), two(), "opus", json!(["gemini-4-neon-high"]));
    let out = start_scoped(&case, "case", "design", None);
    assert!(out.status.success(), "judge failure permits an arena result: {}", detail(&out));
    let active = snapshot(&case, "case");
    let JudgeOutcome::Skipped { failures } = active.judge else { panic!("expected skipped judge"); };
    assert_eq!(failures.len(), 1, "reports the rejected cross-vendor judge");
    assert_eq!(failures[0].model, "gemini-4-neon-high");
    assert!(!failures[0].reason.trim().is_empty(), "retains the judge failure reason");
}

#[test]
fn novel_close_requires_passing_verify_for_each_arm() {
    let case = Case::new(json!({"brief":"Choose","novel":true}), two(), "opus", json!([]));
    with_unit(&case, "case");
    let out = start_scoped(&case, "case", "design", None);
    assert!(out.status.success(), "start novel fixture: {}", detail(&out));
    let passing = synthesis("candidate-0", &["candidate-0", "candidate-1"]);
    for verification in [Value::Null, json!({"passed":false,"result":"failed"}), json!({"passed":true,"result":" "})] {
        let mut invalid = passing.clone();
        invalid["arm_verify"]["candidate-1"] = verification;
        let out = case.close(invalid);
        assert!(!out.status.success() && detail(&out).contains("arm_unverified"),
            "one missing or invalid arm VERIFY must fail close: {}", detail(&out));
    }
    let out = case.close(passing);
    assert!(out.status.success(), "passing per-arm VERIFY closes: {}", detail(&out));
    let summary = snapshot(&case, "case");
    assert!(summary.arms.iter().all(|arm| arm.verify.as_ref().is_some_and(|verify| verify.passed)),
        "summary projects passing VERIFY for each arm");
    use axiom::base::arena::{gate_unit, require_unit, ArenaStage};
    assert!(gate_unit(Some(&summary), "case", false, ArenaStage::Done).is_ok(),
        "a current novel arena with passing per-arm evidence can complete");
    let mut no_verify = summary.clone();
    no_verify.arms[1].verify = None;
    assert_eq!(require_unit(Some(&no_verify), "case", false).err().as_ref().map(|error| error.kind.as_str()), Some("arm_unverified"),
        "a closed summary with missing arm evidence fails the shared gate");
    no_verify.arms[1].family = Some("claude".into());
    assert_eq!(require_unit(Some(&no_verify), "case", false).unwrap_err().kind, "arena_inconsistent",
        "a claimed runner family is checked before per-arm evidence");
    no_verify.current_revision = None;
    assert_eq!(require_unit(Some(&no_verify), "case", false).unwrap_err().kind, "arena_stale",
        "unknown input is checked before candidate claims");
    assert!(gate_unit(None, "case", true, ArenaStage::Build).is_ok(), "prototype starts before observations exist");
    assert_eq!(gate_unit(None, "case", true, ArenaStage::Done).unwrap_err().kind, "arena_required",
        "prototype cannot complete without its decision arena");
}

#[test]
fn prototype_scratch_matches_base_scratch_root() {
    const STORE: &str = "AXIOM_FIXTURE_ARENA_SCRATCH_STORE";
    const SCRATCH: &str = "AXIOM_FIXTURE_ARENA_SCRATCH_PATH";
    if let (Some(store), Some(scratch)) = (std::env::var_os(STORE), std::env::var_os(SCRATCH)) {
        let expected = axiom::base::arena::scratch_root(Path::new(&store)).unwrap().join("case");
        assert_eq!(Path::new(&scratch), expected, "CLI scratch uses the shared canonical store root");
        return;
    }

    let case = Case::new(json!({"brief":"Choose"}), two(), "opus", json!([]));
    let out = start_scoped(&case, "case", "prototype", None);
    assert!(out.status.success(), "start prototype fixture: {}", detail(&out));
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(reply["scratch"].is_string(), "prototype start reports its scratch directory");
    let scratch = Path::new(reply["scratch"].as_str().unwrap());
    assert!(scratch.is_dir(), "reported scratch is the real workspace");
    assert_eq!(scratch, snapshot(&case, "case").scratch.unwrap(), "start and active summary agree on scratch");

    let mut cmd = proc::cmd(std::env::current_exe().unwrap());
    let child = common::set_home(&mut cmd, case.path())
        .env_remove("AXIOM_CONFIG_HOME")
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env(STORE, case.store())
        .env(SCRATCH, scratch)
        .args(["--exact", "prototype_scratch_matches_base_scratch_root"])
        .output().unwrap();
    assert!(child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "shared scratch check: {}", detail(&child));
}

#[test]
fn policy_conflict_refused_and_defaults_match_shared_policy() {
    let case = Case::new(json!({"brief":"Choose"}), two(), "opus", json!([]));
    case.write("store/policy.json", json!({"models":{"core":{"planning":"opus","model":"gpt-6-astra"}}}));
    let out = case.start("design", &["--runners", "opus"]);
    assert!(!out.status.success() && detail(&out).contains("unknown field"),
        "policy refuses the removed core.model key before dispatch: {}", detail(&out));
    assert!(case.calls("claude").is_empty(), "invalid policy never dispatches");
    fs::remove_file(case.store().join("policy.json")).unwrap();
    fs::remove_file(case.path().join("settings/models.json")).unwrap();
    let out = case.start("design", &[]);
    assert!(out.status.success(), "default panel starts: {}", detail(&out));
    let frame: Value = serde_json::from_slice(&fs::read(case.run_dir().join("frame.json")).unwrap()).unwrap();
    let policy = axiom::engine::policy::Models::default();
    assert_eq!(frame["picker"], policy.core.planning);
    let policy_rosters = ["opus", "gpt-6.2-astra"];
    assert_eq!(axiom::base::arena::DEFAULT_PANEL, policy_rosters, "shared defaults match the pstack-gates policy panel");
    assert_eq!(frame["runners"], json!(policy_rosters), "arena uses the shared policy panel");
    assert_eq!(frame["pool"], frame["runners"], "default judge and runner panels match policy");
}

#[test]
fn named_gemini_call_does_not_set_a_finite_timeout() {
    let case = Case::new(json!({"brief":"Choose"}), two(), "opus", json!(["gemini-4-neon-high"]));
    let out = start_scoped(&case, "case", "design", None);
    assert!(out.status.success(), "start named Gemini fixture: {}", detail(&out));
    let calls = case.calls("agy");
    assert_eq!(calls.len(), 1, "the real named-model path starts the fake Gemini judge");
    let args = calls[0]["argv"].as_array().unwrap();
    assert!(args.iter().all(|arg| arg != "--print-timeout"),
        "the named Gemini provider must not receive a print timeout: {args:?}");
}


#[test]
fn uninstalled_arena_record_seam_refuses_active_read() {
    let store = tempfile::tempdir().unwrap();
    assert_eq!(axiom::seams::arena_record::active(store.path(), "case").err().as_ref().map(|error| error.kind.as_str()),
        Some("seam_not_installed"), "arena record seam fails closed before joint installation");
}

#[test]
fn typed_start_refuses_unresolved_rosters() {
    let case = Case::new(json!("Choose"), two(), "opus", json!([]));
    let spec = arena::ArenaSpec {
        id:"case".into(), kind:"design".into(), task:case.path().join("task.json"),
        rubric:case.path().join("rubric.json"), runners:vec!["opus".into()],
        incumbent:None, references:None,
    };
    let models = arena::ArenaModels { picker:"opus".into(), ..Default::default() };
    let result = arena::start_with_models(&case.store(), &spec, models);
    assert!(result.as_ref().is_err_and(|error| error.message.contains("resolved arena_runners")),
        "typed calls require explicit resolved rosters: {result:?}");
    assert!(!case.run_dir().exists(), "unresolved policy is refused before the frame or any seat exists");
}


#[test]
fn fixture_prototypes_share_the_store_scratch_root() {
    const STORE: &str = "AXIOM_FIXTURE_PROTOTYPE_STORE";
    let Some(store) = std::env::var_os(STORE) else {
        let case = Case::new(json!({"brief":"Choose"}), two(), "opus", json!([]));
        with_unit(&case, "case");
        let home = tempfile::tempdir().unwrap();
        let mut cmd = proc::cmd(std::env::current_exe().unwrap());
        let child = common::set_home(&mut cmd, home.path())
            .env_remove("AXIOM_CONFIG_HOME")
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env(STORE, case.store())
            .args(["--exact", "fixture_prototypes_share_the_store_scratch_root"])
            .output()
            .unwrap();
        assert!(child.status.success(), "fixture scratch check: {}", detail(&child));
        return;
    };

    let store = Path::new(&store);
    let root = axiom::base::arena::scratch_root(store).unwrap();
    let seats = [("opus", "First interaction"), ("claude-fable-5-2", "Second interaction")];
    let out = arena_fixture::open_arena(store, "case", "case", "prototype", &seats, &[]);
    assert!(out.status.success(), "open prototype fixture: {}", detail(&out));
    let opened = arena::active(store, "case").unwrap().unwrap();
    let out = arena_fixture::closed_arena(store, "case", "case-reframe", "prototype", &seats, &[]);
    assert!(out.status.success(), "close prototype reframe: {}", detail(&out));
    let closed = arena::active(store, "case").unwrap().unwrap();
    assert!(closed.closed && closed.id == "case-reframe", "the active pointer selects the closed reframe");
    assert_eq!(opened.scratch, Some(root.join("case")), "open fixture shares the caller's prototype scratch root");
    assert_eq!(closed.scratch, Some(root.join("case-reframe")), "closed fixture shares the caller's prototype scratch root");
    assert!(root.join("case").is_dir() && root.join("case-reframe/observation.txt").is_file(),
        "both frames retain their scratch and the closed observation");
    assert!(fs::read_dir(store).unwrap().all(|entry| {
        !entry.unwrap().file_name().to_string_lossy().starts_with(".arena-fixture-")
    }), "the store retains no per-call fixture homes");
}

#[test]
fn prototype_gate_keeps_incomplete_decisions_parked() {
    use axiom::base::arena::{gate_unit, ArenaStage};

    let case = Case::new(json!({"brief":"Choose"}), two(), "opus", json!([]));
    with_unit(&case, "case");
    let out = arena_fixture::closed_arena(&case.store(), "case", "case", "prototype",
        &[("opus", "First interaction"), ("claude-fable-5-2", "Second interaction")], &[]);
    assert!(out.status.success(), "prototype closes with labelled evidence: {}", detail(&out));
    let complete = snapshot(&case, "case");
    assert!(gate_unit(Some(&complete), "case", true, ArenaStage::Done).is_ok(),
        "closed scratch-only decision passes the Done gate");
    let path = case.run_dir().join("closed.json");
    let closed: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (merge_eligible, keep_decision) in [(false, false), (true, true)] {
        let mut incomplete = closed.clone();
        incomplete["merge_eligible"] = json!(merge_eligible);
        if !keep_decision {
            incomplete["synthesis"].as_object_mut().unwrap().remove("prototype");
        }
        fs::write(&path, incomplete.to_string()).unwrap();
        let error = arena::active(&case.store(), "case")
            .and_then(|active| gate_unit(active.as_ref(), "case", true, ArenaStage::Done))
            .err();
        assert_eq!(error.as_ref().map(|failure| failure.kind.as_str()), Some("prototype_decision_required"),
            "incomplete prototype evidence stays parked by the shared rule: {error:?}");
    }
}

#[test]
fn library_arena_command_uses_explicit_store() {
    const CHILD: &str = "AXIOM_TEST_ARENA_LIBRARY_STORE";
    if std::env::var_os(CHILD).is_none() {
        let unrelated = tempfile::tempdir().unwrap();
        let child = proc::cmd(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("ORCH_STORE", unrelated.path())
            .args(["--exact", "library_arena_command_uses_explicit_store"])
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "arena library dispatch in a composed process: {}", detail(&child),
        );
        return;
    }
    axiom::cli::compose::compose();
    let case = Case::new(json!({"brief":"Explore"}), two(), "opus", json!([]));
    let out = case.start("design", &["--runners", "opus,claude-fable-5-2"]);
    assert!(out.status.success(), "candidates available: {}", detail(&out));
    case.write("synthesis.json", synthesis("candidate-0", &["candidate-0", "candidate-1"]));
    let note = case.path().join("synthesis.json");
    let args = ["arena", "close", "--id", "case", "--synthesis", note.to_str().unwrap()]
        .map(str::to_owned);
    let out = axiom::orch::commands::run_extra(&case.store(), &args, false).unwrap();
    assert_eq!(out.exit_code, 0, "library dispatch must use its store argument: {out:?}");
    assert!(case.record().is_some(), "explicit store receives the closed arena");
}
