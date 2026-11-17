use axiom::playbook;
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn reply_table_matches_vendored_reply_lines() {
    let result = playbook::catalog();
    assert!(result.is_ok(), "reply catalog is present: {result:?}");
    let mut with_reply = 0;
    for entry in result.unwrap() {
        let source =
            fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(entry.source)).unwrap();
        let reply = source
            .lines()
            .find_map(|line| line.strip_prefix("**Reply:** "));
        assert_eq!(entry.reply, reply, "{} Reply line", entry.source);
        assert_eq!(
            !playbook::reply_fields(entry.playbook).is_empty(),
            reply.is_some(),
            "{} Reply fields",
            entry.source
        );
        with_reply += usize::from(reply.is_some());
    }
    assert_eq!(
        with_reply, 22,
        "21 playbook replies and one skill fallback reply"
    );
}

#[test]
fn each_reply_contract_refuses_a_missing_field() {
    let s = tempfile::tempdir().unwrap();
    let path = s.path();
    fs::write(
        path.join("goal.json"),
        r#"{"playbook":"authoring-a-skill","status":"active","wish":"Author a skill"}"#,
    )
    .unwrap();
    let result = playbook::check_reply(path);
    assert_eq!(
        result.err().map(|e| e.kind).as_deref(),
        Some("missing_reply_field"),
        "missing reply is inconclusive"
    );
    for entry in playbook::catalog().unwrap() {
        fs::write(
            path.join("goal.json"),
            json!({"playbook":playbook::id(entry.playbook),"status":"active","wish":"Fixture"})
                .to_string(),
        )
        .unwrap();
        let fields = playbook::reply_fields(entry.playbook);
        for missing in &fields {
            let records: serde_json::Map<_, _> = fields
                .iter()
                .filter(|field| *field != missing)
                .map(|field| (field.to_string(), json!("recorded evidence")))
                .collect();
            fs::write(path.join("reply-evidence.json"), json!(records).to_string()).unwrap();
            let err = playbook::check_reply(path).unwrap_err();
            assert_eq!(err.kind, "missing_reply_field");
            assert!(
                err.message.contains(*missing),
                "{} missing {missing}: {err}",
                entry.source
            );
        }
    }
}

#[test]
fn bug_fix_reply_pastes_red_then_green_output_verbatim() {
    let s = tempfile::tempdir().unwrap();
    let p = s.path();
    fs::write(
        p.join("goal.json"),
        r#"{"playbook":"bug-fix","status":"active","wish":"Fix counter"}"#,
    )
    .unwrap();
    fs::write(
        p.join("unit.json"),
        r#"{"id":"counter","surface":"cli","base":"old"}"#,
    )
    .unwrap();
    fs::write(p.join("reply-evidence.json"), r#"{"symptom":"Counter is off by one","root_cause":"Initial value was 1","fix":"Start at zero","verification":"CLI fixture"}"#).unwrap();
    let red = "  counter: expected 12\n  got 13\n";
    let green = "counter: OK\n";
    let rows = [
        json!({"kind":"red","command":"counter fixture","commit":"old","ts":"1","exit_code":1,"unit":"counter","surface":"cli","output":red}),
        json!({"kind":"verify","command":"counter fixture","commit":"new","ts":"2","exit_code":0,"unit":"counter","surface":"cli","output":green}),
    ];
    fs::write(
        p.join("evidence.jsonl"),
        format!("{}\n{}\n", rows[0], rows[1]),
    )
    .unwrap();
    let reply = playbook::resolved_reply(p);
    assert!(
        reply.is_ok(),
        "reply resolves verbatim RED and VERIFY: {reply:?}"
    );
    let reply = reply.unwrap();
    assert_eq!(
        reply
            .iter()
            .find(|(key, _)| *key == "red_output")
            .unwrap()
            .1,
        red
    );
    assert_eq!(
        reply
            .iter()
            .find(|(key, _)| *key == "green_output")
            .unwrap()
            .1,
        green
    );
}
