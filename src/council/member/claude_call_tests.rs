use crate::council::FABLE_MODEL;
use super::*;

pub(super) fn fake(extra: &[String]) -> Res<Vec<String>> {
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| {
        let names = if cfg!(windows) {
            ["python", "python3"]
        } else {
            ["python3", "python"]
        };
        names
            .into_iter()
            .find(|name| {
                crate::base::proc::cmd(name)
                    .arg("--version")
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
            .expect("Python not found")
            .to_owned()
    });
    let mut argv = vec![
        python,
        "-I".into(),
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fakes/fake_member.py")
            .to_string_lossy()
            .into_owned(),
    ];
    argv.extend_from_slice(extra);
    Ok(argv)
}

#[test]
fn single_call_returns_scripted_answer_and_usage() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::single_call_returns_scripted_answer_and_usage")) { return; }
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("script.json");
    let log = dir.path().join("log.jsonl");
    std::fs::write(
        &script,
        json!([{"match":"hello", "reply":{"answer":"world"}}]).to_string(),
    )
    .unwrap();
    let command = fake(&[
        format!("--fake-script={}", script.display()),
        format!("--fake-log={}", log.display()),
    ]);
    let shape = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let (answer, usage) = claude_call(
        &command,
        FABLE_MODEL,
        "hello".into(),
        dir.path(),
        &shape,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(answer, json!({"answer":"world"}));
    assert_eq!(usage.model, FABLE_MODEL);
    assert_eq!((usage.input_tokens, usage.output_tokens), (7000, 500));
    assert!((usage.usd.unwrap() - 0.0684).abs() < 1e-10);
    let logged: Value =
        serde_json::from_str(std::fs::read_to_string(log).unwrap().trim()).unwrap();
    assert!(logged["argv"]
        .as_array()
        .unwrap()
        .windows(2)
        .any(|v| v[0] == "--model" && v[1] == FABLE_MODEL));
    assert_eq!(logged["prompt"], "hello");
}

#[test]
fn missing_command_and_timeout_are_errors() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::missing_command_and_timeout_are_errors")) { return; }
    let dir = tempfile::tempdir().unwrap();
    let shape = json!({"type":"object"});
    let missing = Err(Failure::new("not_installed", "missing"));
    assert!(claude_call(
        &missing,
        FABLE_MODEL,
        String::new(),
        dir.path(),
        &shape,
        Duration::from_secs(5)
    )
    .is_err());
    let absent = Ok(vec![dir
        .path()
        .join("no-such-command")
        .to_string_lossy()
        .into_owned()]);
    assert!(claude_call(
        &absent,
        FABLE_MODEL,
        String::new(),
        dir.path(),
        &shape,
        Duration::from_secs(5)
    )
    .is_err());
    let hanging = fake(&["--fake-scenario=hang".into()]);
    assert!(claude_call(
        &hanging,
        FABLE_MODEL,
        String::new(),
        dir.path(),
        &shape,
        Duration::from_millis(250)
    )
    .is_err());
}

#[test]
fn unpriced_usage_has_no_usd() {
    if crate::council::commands::isolated_home(concat!(module_path!(), "::unpriced_usage_has_no_usd")) { return; }
    let dir = tempfile::tempdir().unwrap();
    let shape = json!({"type":"object"});
    let command = fake(&["--fake-scenario=unpriced".into()]);
    let (_, usage) = claude_call(
        &command,
        "claude-experimental-x",
        String::new(),
        dir.path(),
        &shape,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(usage.usd, None);
    assert_eq!((usage.input_tokens, usage.output_tokens), (7000, 500));
    let ledger = dir.path().join("unknown-zero.json");
    let mut meter = Meter::open(&ledger, "zero", 0.0).unwrap();
    meter.runs = 1;
    meter.observe(Some("1:zero"), "no-such-model", price::CallUsage::default());
    assert!(meter.run_receipt()["usd"].is_null());
    let saved: Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    assert!(saved["usd"].is_null());
    assert_eq!(saved["unpriced_calls"], 1);
    assert_eq!(Meter::open(&ledger, "zero", 0.0).unwrap().unpriced_calls, 1);
}
