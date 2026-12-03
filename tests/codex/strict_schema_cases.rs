use super::*;
use crate::{
    base::proc,
    codex::{AppServer, RunRequest},
    engine, modes, review,
};

fn inventory() -> Vec<(&'static str, Value)> {
    use engine::adjudicator::Case;
    let mut schemas: Vec<_> = engine::FILES
        .iter()
        .filter(|(name, _)| name.ends_with(".schema.json"))
        .map(|&(name, source)| (name, serde_json::from_str(source).unwrap()))
        .collect();
    schemas.extend([
        (
            "close_ask and adjudicator",
            engine::adjudicator::ruling_schema(&Case::CloseAsk { question: "q".into() }),
        ),
        (
            "adjudicator needs_check",
            engine::adjudicator::ruling_schema(&Case::NeedsCheck { unit: "u".into(), finding: 0, needs: "n".into() }),
        ),
        (
            "adjudicator fix_rounds",
            engine::adjudicator::ruling_schema(&Case::FixRounds { unit: "u".into() }),
        ),
        (
            "adjudicator self_check_coverage",
            engine::adjudicator::ruling_schema(&Case::SelfCheckCoverage { unit: "u".into(), report_sha256: "s".into() }),
        ),
        (
            "adjudicator council_dispute",
            engine::adjudicator::ruling_schema(&Case::CouncilDispute { claim: "c".into(), positions: Vec::new() }),
        ),
        ("co_core", engine::dual_core::countersign_schema()),
        ("review lane findings", engine::lanes::findings_schema()),
        ("comment lane", engine::lanes::comment_schema()),
        (
            "finding verification",
            engine::finding_verification::finding_schema(),
        ),
        (
            "trail_audit",
            engine::finding_verification::trail_audit_schema(),
        ),
        ("self_check", engine::self_check::result_schema()),
        ("arena runner", engine::arena::schema("runner")),
        ("arena judge", engine::arena::schema("judge")),
        ("modes reply", modes::runners::reply_schema()),
        ("review", review::verdict_schema()),
        ("review roles", review::roles::review_schema()),
        ("candidate review", review::candidate::candidate_schema()),
    ]);
    schemas.extend(crate::paper::review::shipped_review_schemas());
    schemas
}

#[test]
fn every_shipped_output_schema_passes_the_strict_fake_through_the_runner() {
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("fake.jsonl");
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes/fake_codex.py");
    let python = std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    let argv = vec![
        python,
        "-I".into(),
        fixture.display().to_string(),
        format!("--fake-log={}", log.display()),
    ];
    let server = AppServer::in_home(argv, home.path().to_owned());
    let mut export = Vec::new();
    for (name, schema) in inventory() {
        if name == "paper/reviewer.schema.json" {
            let error = strict(&schema).unwrap_err();
            assert!(
                error
                    .message
                    .contains("$/properties/scores/additionalProperties"),
                "{error}"
            );
            continue;
        }
        let req = RunRequest {
            model: "gpt-6.2-sol".into(),
            sandbox: "read-only".into(),
            developer_instructions: None,
            effort: None,
            lean: true,
            web_search: false,
            output_schema: Some(schema),
            brief: "Output schema guard".into(),
            cwd: home.path().display().to_string(),
            timeout_s: 30,
            keep_plugins: Vec::new(),
        };
        let result = server
            .run(&req)
            .unwrap_or_else(|err| panic!("{name}: {}", err.message));
        assert!(
            result["status"] == "completed"
                || result["error"]["kind"] == "invalid_structured_output",
            "{name}: {result}"
        );
        export.push(name);
    }
    let log = std::fs::read_to_string(log).unwrap();
    let wire: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| entry["method"] == "turn/start")
        .map(|mut entry| entry["params"]["outputSchema"].take())
        .collect();
    assert_eq!(wire.len(), export.len());
    assert!(wire.iter().all(|schema| schema["type"] == "object"));
    if let Some(path) = std::env::var_os("AXIOM_STRICT_SCHEMA_EXPORT") {
        let sent: Vec<_> = export.into_iter().zip(wire).collect();
        std::fs::write(path, serde_json::to_vec_pretty(&sent).unwrap()).unwrap();
    }
}

#[test]
fn audit_beta_and_v2_with_null_placeholders_preserve_the_contract() {
    let shape = inventory()
        .into_iter()
        .find(|(name, _)| name.ends_with("/audit.schema.json"))
        .unwrap()
        .1;
    let sent = strict(&shape).unwrap();
    assert!(sent.get("if").is_none());
    let beta =
        json!({"summary":"x","coverage":{"read":[],"not_read":[]},"changes":[],"out_of_scope":[]});
    let mut response = beta.clone();
    response["schema_version"] = Value::Null;
    response["open_choices"] =
        json!([{"question":"who?","settle_by":"owner","prototype":null,"recommendation":null}]);
    decode(&shape, &sent, &mut response).unwrap();
    assert_eq!(
        response["open_choices"],
        json!([{"question":"who?","settle_by":"owner"}])
    );
    assert!(response.get("schema_version").is_none());

    let mut response = beta;
    response["schema_version"] = json!(2);
    response["done_predicate"] = Value::Null;
    assert!(decode(&shape, &sent, &mut response)
        .unwrap_err()
        .contains("restated_goal"));
    response["restated_goal"] = json!("goal");
    response["problem"] = json!("problem");
    response["restated_problem"] = json!("problem");
    response["done_predicate"] = json!("done");
    response["rigor"] = json!({"level":"low","reason":"reason"});
    response["open_choices"] = json!([{"question":"what?","settle_by":"experiment","prototype":null,"recommendation":null}]);
    assert!(decode(&shape, &sent, &mut response)
        .unwrap_err()
        .contains("prototype"));
    response["open_choices"][0]["prototype"] = json!("prototype");
    response["open_choices"][0]["recommendation"] = json!("recommendation");
    decode(&shape, &sent, &mut response).unwrap();
}

#[test]
fn open_map_fails_before_the_child_can_start() {
    let home = tempfile::tempdir().unwrap();
    let server = AppServer::in_home(vec!["does-not-exist".into()], home.path().to_owned());
    let error = server
        .run(&RunRequest {
            model: "gpt-6.2-sol".into(),
            sandbox: "read-only".into(),
            developer_instructions: None,
            effort: None,
            lean: true,
            web_search: false,
            output_schema: Some(json!({
                "title":"agent-result","type":"object","properties":{
                    "a/b":{"type":"object","additionalProperties":{"type":"string"}}
                }
            })),
            brief: "test".into(),
            cwd: home.path().display().to_string(),
            timeout_s: 30,
            keep_plugins: Vec::new(),
        })
        .unwrap_err();
    assert_eq!(error.kind, "invalid_output_schema");
    assert!(
        error
            .message
            .contains("agent-result at $/properties/a~1b/additionalProperties"),
        "{}",
        error.message
    );
}

#[test]
fn pattern_constraints_require_a_finite_set_of_wire_keys() {
    let mut shape = json!({
        "type":"object","properties":{"x":{"type":"string"}},
        "additionalProperties":false,"patternProperties":{"^x":{"minLength":2}}
    });
    let result = strict(&shape);
    assert!(
        result.is_err(),
        "pattern-defined maps must fail before sending"
    );
    assert!(result.unwrap_err().message.contains("$/patternProperties"));
    shape["propertyNames"] = json!({"enum":["x"]});
    let sent = strict(&shape).unwrap();
    assert!(sent.get("patternProperties").is_none());
    assert!(decode(&shape, &sent, &mut json!({"x":"a"}))
        .unwrap_err()
        .contains("minLength"));
    decode(&shape, &sent, &mut json!({"x":"ab"})).unwrap();
}

#[test]
fn stripped_constraints_still_validate_the_original() {
    let shape = json!({
        "type":"object","properties":{
            "a":{"type":"array","items":{"type":"integer"},"contains":{"const":2},"default":[2]},
            "b":{"type":["integer","null"]},
            "c":{"type":"string"}
        },
        "required":["b"],"additionalProperties":false,
        "dependentRequired":{"a":["c"]},
        "if":{"required":["c"],"properties":{"c":{"const":"then"}}},
        "then":{"maxProperties":2},
        "else":{"not":{"required":["a"]}},
        "allOf":[{"minProperties":1}],
        "oneOf":[{"properties":{"b":{"type":"null"}}},{"properties":{"b":{"minimum":0,"type":"integer"}}}]
    });
    let sent = strict(&shape).unwrap();
    for (reply, error) in [
        (json!({"a":null,"b":null,"c":null}), None),
        (json!({"a":[2],"b":null,"c":"then"}), Some("maxProperties")),
        (json!({"a":[2],"b":null,"c":"else"}), Some("not")),
        (json!({"a":[1],"b":null,"c":null}), Some("matches not")),
        (json!({"a":null,"b":-1,"c":null}), Some("oneOf")),
    ] {
        let mut reply = reply;
        let result = decode(&shape, &sent, &mut reply);
        if let Some(error) = error {
            assert!(result.unwrap_err().contains(error), "{reply}");
        } else {
            result.unwrap();
            assert_eq!(reply, json!({"b":null}));
        }
    }
    let shape = json!({"type":"object","properties":{
        "a":{"type":"array","items":{"type":"integer"},"contains":{"const":2}}
    }});
    let sent = strict(&shape).unwrap();
    assert!(decode(&shape, &sent, &mut json!({"a":[1]}))
        .unwrap_err()
        .contains("contains"));
}

#[test]
fn strict_fake_rejects_the_original_f0_shapes_with_http_400() {
    let mut fake = proc::cmd(
        std::env::var("AXIOM_TEST_PYTHON")
            .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into()),
    );
    fake.args([
        "-I",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fakes/fake_codex.py"),
    ]);
    let mut child = fake
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    let mut input = child.stdin.take().unwrap();
    for name in ["research/audit.schema.json", "close_ask and adjudicator"] {
        let shape = inventory()
            .into_iter()
            .find(|(schema, _)| *schema == name)
            .unwrap()
            .1;
        writeln!(
            input,
            "{}",
            json!({"id":1,"method":"turn/start","params":{
                "threadId":name,"input":[{"text":"test"}],"outputSchema":shape
            }})
        )
        .unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let messages: Vec<_> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|event| event["method"] == "error")
        .map(|event| {
            serde_json::from_str::<Value>(event["params"]["error"]["message"].as_str().unwrap())
                .unwrap()
        })
        .collect();
    assert_eq!(messages.len(), 2);
    for (error, reason) in messages.iter().zip(["'schema.if'", "Missing 'answer'"]) {
        assert_eq!(error["status"], 400);
        assert_eq!(error["error"]["code"], "invalid_json_schema");
        assert!(
            error["error"]["message"].as_str().unwrap().contains(reason),
            "{error}"
        );
    }
}
