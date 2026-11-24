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
        with_reply, 21,
        "20 playbook replies (Orchestrate left upstream in 0.15.43) and one skill fallback reply"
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
        let id = playbook::id(entry.playbook);
        if id == "perf-issue" {
            continue;
        }
        fs::write(
            path.join("goal.json"),
            json!({"playbook": id, "status": "active", "wish": "Fixture"}).to_string(),
        )
        .unwrap();
        let fields = playbook::try_reply_fields(entry.playbook).unwrap();
        if matches!(
            id,
            "authoring-a-skill"
                | "autonomous-run"
                | "bug-fix"
                | "hillclimb"
                | "investigation"
                | "prototype"
                | "refactoring"
                | "runtime-forensics"
                | "trace-forensics"
                | "visual-parity"
        ) {
            fs::write(path.join("reply-evidence.json"), "{}").unwrap();
            let err = playbook::check_reply(path).unwrap_err();
            assert_eq!(err.kind, "missing_reply_field");
            assert_eq!(err.message, format!("{id}: missing {}", fields[0]));
            continue;
        }
        for missing in &fields {
            let records: serde_json::Map<_, _> = fields
                .iter()
                .filter(|field| *field != missing)
                .map(|field| (field.to_string(), json!("recorded evidence")))
                .collect();
            fs::write(path.join("reply-evidence.json"), json!(records).to_string()).unwrap();
            let err = playbook::check_reply(path).unwrap_err();
            assert_eq!(err.kind, "missing_reply_field");
            assert_eq!(err.message, format!("{id}: missing {missing}"));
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
    fs::write(p.join("reply-evidence.json"), r#"{"symptom":"Counter is off by one","root_cause":"unverified claim","fix":"Start at zero","verification":"CLI fixture","red_output":"prefilled RED","green_output":"prefilled GREEN"}"#).unwrap();
    fs::create_dir(p.join("grounding")).unwrap();
    fs::write(p.join("grounding/root-cause.md"), "Initial value was 1").unwrap();
    let red = "  counter: expected 12\n  got 13\n";
    let green = "counter: OK\n";
    let red_row = json!({"kind":"red","command":"counter fixture","commit":"old","ts":"1","exit_code":1,"unit":"counter","surface":"cli","output":red});
    let green_row = json!({"kind":"verify","command":"counter fixture","commit":"new","ts":"2","exit_code":0,"unit":"counter","surface":"cli","output":green});
    let journal = p.join("evidence.jsonl");
    fs::write(&journal, format!("{red_row}\n{green_row}\n")).unwrap();
    let reply = playbook::resolved_reply(p);
    assert!(
        reply.is_ok(),
        "reply resolves verbatim RED and VERIFY: {reply:?}"
    );
    let reply = reply.unwrap();
    assert_eq!(field(&reply, "root_cause"), "Initial value was 1");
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
    fs::write(journal, format!("{red_row}\n")).unwrap();
    let failure = playbook::check_reply(p).unwrap_err();
    assert_eq!(failure.kind, "missing_reply_field");
    assert_eq!(failure.message, "bug-fix: missing green_output");
}

fn reply_store(playbook_id: &str, wish: &str) -> tempfile::TempDir {
    let s = tempfile::tempdir().unwrap();
    fs::write(
        s.path().join("goal.json"),
        json!({"playbook":playbook_id,"status":"active","wish":wish}).to_string(),
    )
    .unwrap();
    s
}

fn refuses_prefilled_engine_fields(playbook_id: &str, wish: &str, missing: &str) {
    let s = reply_store(playbook_id, wish);
    let p = s.path();
    let fields: serde_json::Map<_, _> =
        playbook::try_reply_fields(playbook::parse(playbook_id).unwrap())
            .unwrap()
            .into_iter()
            .map(|key| (key.to_string(), json!("prefilled without a source record")))
            .collect();
    for file in ["reply-evidence.json", "reply-narrator.json"] {
        fs::write(p.join(file), json!(fields).to_string()).unwrap();
    }
    if playbook_id == "bug-fix" {
        fs::create_dir(p.join("grounding")).unwrap();
        fs::write(p.join("grounding/root-cause.md"), "Initial value was 1").unwrap();
    }
    fs::write(p.join("reply-digest.md"), "Recorded results").unwrap();
    let result = playbook::check_reply(p);
    assert_eq!(
        result.as_ref().err().map(|e| e.kind.as_str()),
        Some("missing_reply_field"),
        "{playbook_id}: prefilled fields cannot replace the source for {missing}: {result:?}"
    );
    assert_eq!(
        result.unwrap_err().message,
        format!("{playbook_id}: missing {missing}"),
        "identify the first missing engine field"
    );
}

#[test]
fn skill_reply_requires_validation() {
    refuses_prefilled_engine_fields("authoring-a-skill", "Author a skill", "validation_notes");
}

#[test]
fn autonomous_reply_requires_iteration_record() {
    refuses_prefilled_engine_fields(
        "autonomous-run",
        "Keep working\nDONE: tests pass",
        "iterations",
    );
}

#[test]
fn bug_fix_reply_requires_repro_record() {
    refuses_prefilled_engine_fields("bug-fix", "Fix counter", "red_output");
}

#[test]
fn hillclimb_reply_requires_measurement() {
    refuses_prefilled_engine_fields("hillclimb", "Reduce latency", "metric");
}

#[test]
fn investigation_reply_requires_answer() {
    refuses_prefilled_engine_fields("investigation", "Explain storage", "answer");
}

#[test]
fn runtime_forensics_reply_requires_answer() {
    refuses_prefilled_engine_fields("runtime-forensics", "Diagnose a hang", "signal");
}

#[test]
fn trace_forensics_reply_requires_answer() {
    refuses_prefilled_engine_fields(
        "trace-forensics",
        "Explain hot frames",
        "artifact_and_format",
    );
}

#[test]
fn refactoring_reply_requires_pin() {
    refuses_prefilled_engine_fields("refactoring", "Simplify the counter", "pin");
}

#[test]
fn visual_parity_reply_requires_captures() {
    refuses_prefilled_engine_fields("visual-parity", "Migrate a component", "components");
}

#[test]
fn prototype_reply_requires_scratch_record() {
    refuses_prefilled_engine_fields("prototype", "Compare two options", "scratch_path");
}

fn field<'a>(reply: &'a [(&'static str, String)], key: &str) -> &'a str {
    &reply.iter().find(|(k, _)| *k == key).unwrap().1
}

#[test]
fn autonomous_reply_uses_the_recorded_outcome_and_wish_predicate() {
    let s = reply_store("autonomous-run", "Continue\nDONE: tests pass");
    let p = s.path();
    fs::write(
        p.join("autonomous-run.json"),
        json!({"iterations":2,"landed":["counter fix"],"discarded":[],"predicate_state":"met"})
            .to_string(),
    )
    .unwrap();
    let reply = playbook::resolved_reply(p).unwrap();
    assert_eq!(field(&reply, "exit_condition"), "tests pass");
    assert_eq!(field(&reply, "iterations"), "2");
    assert_eq!(field(&reply, "landed"), "counter fix");
    assert_eq!(field(&reply, "discarded"), "None");
    assert_eq!(field(&reply, "predicate_state"), "met");
}

#[test]
fn narrator_text_fills_only_non_engine_fields_with_a_digest() {
    playbook::install_narrator_prose_check(axiom::cli::compose::narrator_prose_passes);
    let s = reply_store("feature", "Add a counter");
    let p = s.path();
    fs::write(
        p.join("reply-evidence.json"),
        json!({"build":"counter built","decision":"Nothing waits on you. Keep it small."})
            .to_string(),
    )
    .unwrap();
    let narrator = json!({"throughput_checkpoint":"1 unit per hour","open_decisions":"none","design_alternatives":"two arms compared","build":"narrator build"});
    fs::write(p.join("reply-narrator.json"), narrator.to_string()).unwrap();
    let err = playbook::resolved_reply(p).unwrap_err();
    assert_eq!(
        err.kind, "missing_reply_field",
        "narrator text without a digest is not evidence"
    );
    fs::write(p.join("reply-digest.md"), "Digest of the run").unwrap();
    assert_eq!(
        playbook::resolved_reply(p).unwrap_err().kind,
        "reply_prose_refused",
        "a digest without the recorded throughput cannot ground the narrator field"
    );
    fs::write(
        p.join("reply-digest.md"),
        r#"{"waiting_on_owner":[],"throughput":"1 unit per hour","design_alternatives":"two arms compared"}"#,
    )
    .unwrap();
    let reply = playbook::resolved_reply(p).unwrap();
    assert_eq!(
        field(&reply, "build"),
        "counter built",
        "engine evidence wins"
    );
    assert_eq!(field(&reply, "throughput_checkpoint"), "1 unit per hour");
    let mut blank = narrator.clone();
    blank["open_decisions"] = json!("  ");
    fs::write(p.join("reply-narrator.json"), blank.to_string()).unwrap();
    assert_eq!(
        playbook::resolved_reply(p).unwrap_err().kind,
        "missing_reply_field",
        "blank narrator text does not fill a field"
    );
}

#[test]
fn narrator_cannot_supply_engine_owned_fields() {
    let s = reply_store("bug-fix", "Fix counter");
    let p = s.path();
    fs::write(p.join("reply-digest.md"), "Digest of the run").unwrap();
    fs::write(
        p.join("reply-evidence.json"),
        json!({"symptom":"off by one","fix":"start at zero","verification":"cli"}).to_string(),
    )
    .unwrap();
    fs::write(
        p.join("reply-narrator.json"),
        json!({"root_cause":"narrated cause"}).to_string(),
    )
    .unwrap();
    let err = playbook::resolved_reply(p).unwrap_err();
    assert_eq!(
        err.kind, "missing_reply_field",
        "an engine-owned field cannot come from narrator text"
    );
    assert!(err.message.contains("root_cause"), "{err}");
}

#[test]
fn investigation_reply_renders_only_a_validated_answer_shape() {
    let s = reply_store("investigation", "Compare the storage options");
    let p = s.path();
    fs::create_dir(p.join("grounding")).unwrap();
    fs::write(
        p.join("grounding/how.md"),
        "Storage formats in src/store.rs",
    )
    .unwrap();
    let mut answer = json!({
        "recommendation":"Use records",
        "tradeoffs":[{"alternative":"records","benefit":"compact","cost":"migration"}],
        "verdict":"supported","reasons":"sample records","premise_check":"formats differ",
        "entries":[{"location":"src/store.rs:1","proof":"test log"}],
        "hypotheses":[{"claim":"compact storage","confidence":"moderate"}]
    });
    fs::write(p.join("answer.json"), answer.to_string()).unwrap();
    let reply = playbook::resolved_reply(p);
    assert_eq!(
        reply.as_ref().err().map(|e| e.kind.as_str()),
        Some("answer_shape"),
        "a single alternative is an incomplete tradeoff table: {reply:?}"
    );
    answer["sections"] = json!([
        "Overview",
        "Key Concepts",
        "How It Works",
        "Where Things Live",
        "Gotchas"
    ]
    .map(|heading| json!({"heading":heading,"text":"Observed on the fixture."})));
    fs::write(p.join("answer.json"), answer.to_string()).unwrap();
    let reply = playbook::resolved_reply(p).unwrap();
    assert!(
        field(&reply, "answer").starts_with("## Overview\n"),
        "the reply must render the five sections that passed validation"
    );
    answer["sections"] = json!([]);
    answer["tradeoffs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"alternative":"files","benefit":"simple","cost":"more reads"}));
    fs::write(p.join("answer.json"), answer.to_string()).unwrap();
    let reply = playbook::resolved_reply(p).unwrap();
    let text = field(&reply, "answer");
    assert!(
        text.contains("| records | compact | migration |")
            && text.contains("| files | simple | more reads |"),
        "the validated comparison renders each alternative, benefit and cost"
    );
}

#[test]
fn perf_reply_requires_the_paired_benchmark_even_with_prefilled_fields() {
    let s = reply_store("perf-issue", "Reduce latency");
    let p = s.path();
    let fields = json!({"baseline":"12 ms","post_fix":"9 ms","delta":"-3 ms","artifact_path":"bench/results.json"});
    for file in ["reply-evidence.json", "reply-narrator.json"] {
        fs::write(p.join(file), fields.to_string()).unwrap();
    }
    fs::write(p.join("reply-digest.md"), "Recorded results").unwrap();
    let missing = playbook::check_reply(p);
    assert_eq!(
        missing.as_ref().err().map(|e| e.kind.as_str()),
        Some("missing_reply_field"),
        "prefilled reply fields cannot supply an absent benchmark: {missing:?}"
    );
    fs::create_dir(p.join("bench")).unwrap();
    let mut bench = json!({"version":1,"method":{"limiter":"cpu","tuning":"warm","repeats":5,"end_to_end":"cli","work_done":10},"errors":[],"metrics":{"baseline":{"samples":[10,11,12,13,14],"p50":12,"unit":"ms"}}});
    for post in [
        None,
        Some(json!({"samples":[7,8,9,10,11],"p50":9,"unit":"s"})),
    ] {
        if let Some(metric) = post {
            bench["metrics"]["post_fix"] = metric;
        }
        fs::write(p.join("bench/results.json"), bench.to_string()).unwrap();
        let result = playbook::check_reply(p);
        assert_eq!(
            result.as_ref().err().map(|e| e.kind.as_str()),
            Some("missing_reply_field"),
            "prefilled fields cannot complete a missing or incomparable measurement: {result:?}"
        );
    }
}

#[test]
fn perf_reply_fields_come_from_the_paired_measurement() {
    let s = reply_store("perf-issue", "Speed up startup");
    let p = s.path();
    fs::create_dir(p.join("bench")).unwrap();
    let mut bench = json!({"version":1,"method":{"limiter":"cpu","tuning":"warm","repeats":5,"end_to_end":"cli","work_done":10},"errors":[],"metrics":{"baseline":{"samples":[10,11,12,13,14],"p50":12,"unit":"ms"},"post_fix":{"samples":[8,9,9,10,10],"p50":9,"unit":"ms"}}});
    fs::write(p.join("bench/results.json"), bench.to_string()).unwrap();
    let reply = playbook::resolved_reply(p);
    assert!(
        reply.is_ok(),
        "perf reply resolves from the paired measurement: {reply:?}"
    );
    let reply = reply.unwrap();
    assert_eq!(field(&reply, "baseline"), "12 ms");
    assert_eq!(field(&reply, "post_fix"), "9 ms");
    assert_eq!(field(&reply, "delta"), "-3 ms");
    assert_eq!(field(&reply, "artifact_path"), "bench/results.json");
    bench["metrics"]["post_fix"]["unit"] = json!("s");
    fs::write(p.join("bench/results.json"), bench.to_string()).unwrap();
    let err = playbook::resolved_reply(p).unwrap_err();
    assert_eq!(
        err.kind, "missing_reply_field",
        "an incomparable post-fix leaves the perf fields unresolved"
    );
    fs::remove_file(p.join("bench/results.json")).unwrap();
    assert_eq!(
        playbook::resolved_reply(p).unwrap_err().kind,
        "missing_reply_field",
        "perf narrator text cannot replace the measurement"
    );
}
