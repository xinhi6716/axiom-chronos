use super::agy::{agy_answer, stream_result};
use crate::council::{ARGON_MODEL, FABLE_MODEL};
use super::claude_call_tests::fake;
use super::*;

const EVIDENCE: &str = "P1 is confirmed by units.tsv line 12";

#[test]
fn overflowing_provider_counts_are_unknown_in_the_turn_receipt() {
    let result = std::panic::catch_unwind(|| {
        let mut meter = Meter::single_call();
        meter.runs = 1;
        meter.observe(Some("1:message"), FABLE_MODEL, price::CallUsage {
            input: u64::MAX, output: 1, ..Default::default()
        });
        meter.run_receipt()
    });
    assert!(result.is_ok(), "overflowing provider counts must leave a readable receipt");
    let receipt = result.unwrap();
    assert_eq!(receipt["usage_unknown"], true);
    assert!(receipt["usd"].is_null() && receipt["input_tokens"].is_null());
}

struct Dirs {
    _root: tempfile::TempDir,
    scope: crate::base::proc::ReadScope,
    cwd: PathBuf,
    file: PathBuf,
    outside: PathBuf,
    log: PathBuf,
    schema_path: PathBuf,
    shape: Value,
}
fn dirs() -> Dirs {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    std::fs::create_dir(&cwd).unwrap();
    let file = cwd.join("brief.md");
    std::fs::write(&file, EVIDENCE).unwrap();
    let outside = root.path().join("outside.md");
    std::fs::write(&outside, EVIDENCE).unwrap();
    let shape = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let schema_path = root.path().join("schema.json");
    std::fs::write(&schema_path, shape.to_string()).unwrap();
    Dirs {
        log: root.path().join("log.jsonl"),
        scope: crate::base::proc::ReadScope::new(root.path(), &cwd),
        _root: root,
        cwd,
        file,
        outside,
        schema_path,
        shape,
    }
}
impl Dirs {
    fn command(&self, scenario: &str) -> Res<Vec<String>> {
        fake(&[
            format!("--fake-log={}", self.log.display()),
            format!("--fake-scenario={scenario}"),
        ])
    }
    fn ask<'a>(&'a self, readable: &'a [PathBuf], stop: &'a AtomicBool) -> Ask<'a> {
        let path = if readable.contains(&self.file) { Path::new("brief.md") } else { &self.outside };
        Ask {
            prompt: format!(
                "Confirm P1 from the brief.\nREAD-EVIDENCE {}\n",
                path.display()
            ),
            cwd: &self.cwd,
            readable,
            schema: &self.shape,
            timeout: Duration::from_secs(30),
            stop,
            raw_path: None,
            scope: &self.scope,
            data_home: self._root.path(),
        }
    }
    fn argv(&self) -> Vec<String> {
        let text = std::fs::read_to_string(&self.log).unwrap();
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        serde_json::from_value(last["argv"].clone()).unwrap()
    }
}
fn added(argv: &[String]) -> Vec<PathBuf> {
    argv.windows(2)
        .filter(|w| w[0] == "--add-dir")
        .map(|w| PathBuf::from(&w[1]))
        .collect()
}
fn value_of<'a>(argv: &'a [String], flag: &str) -> &'a str {
    let at = argv
        .iter()
        .position(|a| a == flag)
        .unwrap_or_else(|| panic!("{flag} in {argv:?}"));
    &argv[at + 1]
}

#[test]
fn agy_reads_the_declared_file_in_plan_mode() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::agy_reads_the_declared_file_in_plan_mode")) { return; }
    let d = dirs();
    let stop = AtomicBool::new(false);
    let readable = [d.file.clone()];
    let answer = ask_agy(
        &d.command(""),
        d.ask(&readable, &stop),
        &d.schema_path,
        ARGON_MODEL,
    );
    assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
    assert_eq!(answer.output, Some(json!({"answer": EVIDENCE})));
    assert_eq!(answer.detail, None);
    let argv = d.argv();
    assert!(added(&argv).is_empty());
    assert!(argv.iter().any(|a| a == "--sandbox"));
    assert_eq!(value_of(&argv, "--mode"), "plan");
    assert_eq!(argv[argv.len() - 2], "--print");
    assert!(argv[argv.len() - 1].contains("READ-EVIDENCE"));
}

#[test]
fn a_prompt_too_long_for_a_command_line_goes_to_agy_on_stdin() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::a_prompt_too_long_for_a_command_line_goes_to_agy_on_stdin")) { return; }
    let d = dirs();
    let stop = AtomicBool::new(false);
    let readable = [d.file.clone()];
    let mut ask = d.ask(&readable, &stop);
    ask.prompt = format!(
        "{}\n{}",
        ask.prompt,
        "dossier 漢 ".repeat(ARGV_LIMIT_UTF16 / 5)
    );
    assert!(ask.prompt.encode_utf16().count() > ARGV_LIMIT_UTF16);
    let long = ask.prompt.clone();
    let answer = ask_agy(&d.command(""), ask, &d.schema_path, ARGON_MODEL);
    assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
    assert_eq!(answer.output, Some(json!({"answer": EVIDENCE})));
    let argv = d.argv();
    assert_eq!(value_of(&argv, "--input-format"), "stream-json");
    assert_eq!(value_of(&argv, "--output-format"), "stream-json");
    assert!(!argv.iter().any(|a| a == "--print"));
    assert!(added(&argv).is_empty());
    assert_eq!(value_of(&argv, "--mode"), "plan");
    let text = std::fs::read_to_string(&d.log).unwrap();
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last["prompt"].as_str(), Some(long.as_str()));
}

/// Recorded agy stream-json frames from 2026-11-15, trimmed for the fixture.
#[test]
fn stream_result_reads_the_real_agy_stream() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::stream_result_reads_the_real_agy_stream")) { return; }
    let stdout = concat!(
        "{\"event\":\"init\",\"conversation_id\":\"73fe\",\"init\":{\"model\":\"gemini-4-argon-high\"}}\n",
        "{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"state\":\"DONE\",\"text_delta\":\"\"}}\n",
        "{\"event\":\"result\",\"result\":{\"conversation_id\":\"73fe\",\"status\":\"SUCCESS\",\"response\":\"{\\\"ok\\\":true}\",\"num_turns\":1,",
        "\"usage\":{\"input_tokens\":15181,\"output_tokens\":1485,\"total_tokens\":16666}}}\n",
    );
    let envelope = stream_result(stdout).unwrap();
    assert_eq!(envelope["status"], "SUCCESS");
    let shape =
        json!({"type":"object","required":["ok"],"properties":{"ok":{"type":"boolean"}}});
    let answer = agy_answer(&envelope, &shape);
    assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
    assert_eq!(answer.output, Some(json!({"ok": true})));
    assert_eq!(answer.tokens, 16666);
    let rejected = "{\"event\":\"result\",\"result\":{\"status\":\"ERROR\",\"response\":\"\",\"error\":\"stream input message is missing the \\\"event\\\" field\"}}\n";
    assert_eq!(stream_result(rejected).unwrap()["status"], "ERROR");
    assert!(stream_result("not json\n").is_none());
}

#[test]
fn agy_empty_response_reports_why() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::agy_empty_response_reports_why")) { return; }
    let d = dirs();
    let stop = AtomicBool::new(false);
    let cwd_only = vec![d.cwd.clone()];
    let refused = ask_agy(
        &d.command(""),
        d.ask(&cwd_only, &stop),
        &d.schema_path,
        ARGON_MODEL,
    );
    assert_eq!(refused.status, Status::Malformed);
    assert_eq!(
        refused.detail.as_deref(),
        Some("argon: empty response; agy refused read_file (ReadFile)")
    );
    assert_eq!(refused.tokens, 17360);
    assert!(refused.raw.unwrap().contains("denied_actions"));
    let mut ask = d.ask(&cwd_only, &stop);
    ask.prompt = "Say something.".into();
    let empty = ask_agy(
        &d.command("empty-response"),
        ask,
        &d.schema_path,
        ARGON_MODEL,
    );
    assert_eq!(empty.status, Status::Malformed);
    assert_eq!(empty.detail.as_deref(), Some("argon: empty response"));
}

/// Replays the 3.0.0 wish investigation envelope from argon/raw.txt.
#[test]
fn the_observed_argon_envelope_is_an_empty_response_not_a_schema_error() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::the_observed_argon_envelope_is_an_empty_response_not_a_schema_error")) { return; }
    let envelope = json!({"conversation_id":"cc32a6cd","status":"SUCCESS","response":"","duration_seconds":18.97,"num_turns":1,
        "usage":{"input_tokens":16250,"output_tokens":1110,"thinking_tokens":1003,"cache_read_tokens":0,"total_tokens":17360},
        "denied_actions":[{"action":"read_file","display_name":"ReadFile"}]});
    let shape =
        json!({"type":"object","required":["items"],"properties":{"items":{"type":"array"}}});
    let answer = agy_answer(&envelope, &shape);
    assert_eq!(answer.status, Status::Malformed);
    assert_eq!(
        answer.detail.as_deref(),
        Some("argon: empty response; agy refused read_file (ReadFile)")
    );
    assert_eq!(answer.tokens, 17360);
    let mut usable = envelope.clone();
    usable["response"] = json!("{\"items\":[]}");
    let answer = agy_answer(&usable, &shape);
    assert_eq!(answer.status, Status::Failed);
    assert_eq!(
        answer.detail.as_deref(),
        Some("agy refused read_file (ReadFile)")
    );
    let answer = agy_answer(&json!({"wrong": true}), &shape);
    assert_eq!(answer.status, Status::Malformed);
    assert_eq!(answer.detail.as_deref(), Some("argon: $.items: required"));
    let mut prose = envelope.clone();
    prose["response"] = json!("I could not open the brief, so I have no findings.");
    let answer = agy_answer(&prose, &shape);
    assert_eq!(answer.status, Status::Malformed);
    assert_eq!(
        answer.detail.as_deref(),
        Some("argon: no JSON object; agy refused read_file (ReadFile); it replied: I could not open the brief, so I have no findings.")
    );
}

#[test]
fn fable_reads_the_declared_file_with_read_only_tools() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::fable_reads_the_declared_file_with_read_only_tools")) { return; }
    let d = dirs();
    let stop = AtomicBool::new(false);
    let readable = [d.file.clone()];
    let mut meter = Meter::single_call();
    let answer = ask_fable(
        &d.command(""),
        d.ask(&readable, &stop),
        Tools::ReadOnly,
        &mut meter,
    );
    assert_eq!(answer.status, Status::Ok, "{:?}", answer.detail);
    assert_eq!(answer.output, Some(json!({"answer": EVIDENCE})));
    let argv = d.argv();
    assert_eq!(value_of(&argv, "--tools"), READ_ONLY_TOOLS);
    assert_eq!(value_of(&argv, "--allowedTools"), READ_ONLY_TOOLS);
    assert!(argv.iter().any(|a| a == "--restricted"));
    assert!(added(&argv).is_empty());
    for tool in ["Write", "Edit", "Bash", "PowerShell", "WebFetch"] {
        assert!(!argv.iter().any(|a| a.contains(tool)), "{tool} in {argv:?}");
    }
    assert_eq!(value_of(&argv, "--model"), FABLE_MODEL);
    assert_eq!(value_of(&argv, "--setting-sources"), "local");
    assert!(argv.iter().any(|a| a == "--strict-mcp-config"));
}

#[test]
fn fable_refused_read_and_tools_off_are_reported_with_the_reason() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::fable_refused_read_and_tools_off_are_reported_with_the_reason")) { return; }
    let d = dirs();
    let stop = AtomicBool::new(false);
    let cwd_only = vec![d.cwd.clone()];
    let mut meter = Meter::single_call();
    let refused = ask_fable(
        &d.command(""),
        d.ask(&cwd_only, &stop),
        Tools::ReadOnly,
        &mut meter,
    );
    assert_eq!(refused.status, Status::Malformed);
    let detail = refused.detail.unwrap();
    assert!(
        detail.starts_with("fable: no JSON object; refused: Read "),
        "{detail}"
    );
    assert!(detail.contains(&d.outside.display().to_string()), "{detail}");
    assert!(detail.contains("it replied: I could not read"), "{detail}");
    let off = ask_fable(
        &d.command(""),
        d.ask(&cwd_only, &stop),
        Tools::None,
        &mut meter,
    );
    assert_eq!(off.status, Status::Malformed);
    let argv = d.argv();
    assert_eq!(value_of(&argv, "--tools"), "");
    assert!(added(&argv).is_empty() && !argv.iter().any(|a| a == "--restricted"));
    assert!(off.detail.unwrap().contains("it replied: I could not read"));
}

#[test]
fn fable_that_cannot_comply_says_what_it_answered() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::fable_that_cannot_comply_says_what_it_answered")) { return; }
    let d = dirs();
    let stop = AtomicBool::new(false);
    let mut ask = d.ask(&[], &stop);
    ask.prompt = "Return the failures.".into();
    let answer = ask_fable(
        &d.command("prose"),
        ask,
        Tools::ReadOnly,
        &mut Meter::single_call(),
    );
    assert_eq!(answer.status, Status::Malformed);
    assert_eq!(
        answer.detail.as_deref(),
        Some("fable: no JSON object; it replied: I cannot produce that JSON: I have no findings to report.")
    );
}
