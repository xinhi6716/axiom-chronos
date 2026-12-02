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
fn advertised_argon_replacement_is_used_and_recorded() {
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
    let out = case.close(synthesis("candidate-1", &["candidate-1"]));
    assert!(
        out.status.success(),
        "the surviving candidate is usable: {}",
        detail(&out)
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
    let plan_text = "# Saved plan for verification\n### fixture-item\nShip the plan item\n";
    let case = Case::new(
        json!({"brief":format!("Plan A\n\n{plan_text}")}),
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
    let plan = case.store().join("astra/plan-final.md");
    fs::create_dir_all(plan.parent().unwrap()).unwrap();
    fs::write(&plan, plan_text).unwrap();
    let out = case.start("map", &[]);
    assert!(
        out.status.success(),
        "map starts with architect runners: {}",
        detail(&out)
    );
    for seat in ["candidate-0", "candidate-1", "judge"] {
        let packet = case.store().join("arena/map").join(seat).join("arena-input.json");
        let packet: Value = serde_json::from_slice(&fs::read(packet).unwrap()).unwrap();
        let prompt = packet["prompt"].as_str().unwrap();
        assert_eq!(prompt.matches("### fixture-item").count(), 1, "{seat} needs the saved plan once");
        assert!(prompt.contains("VERIFY_LIVE"), "{seat} needs the map section rules");
    }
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

include!("design_arms/cases.rs");
