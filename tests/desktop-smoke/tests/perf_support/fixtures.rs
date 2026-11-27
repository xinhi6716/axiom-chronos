use super::write;
use axiom::{
    memory::{Memory, Record},
    modes::{chat::Chat, plaza, store::Transcript},
};
use serde_json::json;
use std::{collections::BTreeSet, path::Path};

pub(super) const CHAT_THREAD: &str = "f3-chat";
const PASS_PATH: &str = "research/paper/passes/1-astra/pass-record.json";

pub(super) fn memory(home: &Path, store: &Path) {
    let project = home.join("project");
    write(&project.join("fixture.rs"), "fn main() {}\n");
    let brief = store.join("fixture.md");
    write(
        &brief,
        "GOAL performance fixture\nSCOPE fixture.rs\nVERIFY fixture\n",
    );
    write(
        &store.join("units.tsv"),
        &format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nmemory\tcore\tverified\t\t\t\t{}\n",
            brief.display()
        ),
    );
    axiom::compose_graph();
    let memory = Memory::open(home).expect("open fixture memory");
    for n in 0..40 {
        memory
            .record(&Record {
                project: "proj".into(),
                project_dir: project.to_string_lossy().into_owned(),
                unit: "memory".into(),
                title: format!("Memory fixture {n}"),
                summary: format!("Summary {n}"),
                body: "Recorded result".into(),
                symbols: Vec::new(),
                files: vec!["fixture.rs".into()],
                wish: "Performance run".into(),
            })
            .expect("seed verified memory entry");
    }
}

pub(super) fn paper(store: &Path) {
    let pass = json!({"pass":"astra_draft","member":"astra","model":null,"provider":"fixture",
        "status":"ok","evidence_hash":"fixture","input_hash":"fixture","output_hash":"fixture",
        "usd":0.0,"tokens":0,"raw_path":"draft.md","change_log":[
            {"location":"abstract","kind":"edited","reason":"fixture revision"}],
        "validation":[],"at":"2026-01-01T00:00:00.000Z"});
    serde_json::from_value::<axiom::paper::PassRecord>(pass.clone())
        .expect("valid paper pass fixture");
    write(
        &store.join(PASS_PATH),
        &pass.to_string(),
    );
}

pub(super) fn paper_transition(store: &Path, seq: u64) {
    let path = store.join(PASS_PATH);
    let mut pass: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    pass["status"] = json!(if seq % 2 == 1 { "missing" } else { "ok" });
    axiom::base::atomic_write(&path, &serde_json::to_vec(&pass).unwrap()).unwrap();
}

pub(super) fn chat(home: &Path) {
    let chat = Chat::open(home, None, &[], Default::default()).expect("seed Chat thread");
    let transcript = Transcript::open(home, &chat.session.id).expect("open Chat transcript");
    for n in 0..80 {
        transcript
            .append("person", "message", &format!("Chat line {n}"), None, json!({}))
            .expect("seed Chat transcript");
    }
    write(
        &home.join("desktop/modes/aliases.json"),
        &json!({(format!("chat:{CHAT_THREAD}")):chat.session.id}).to_string(),
    );
}

pub(super) fn plaza(home: &Path) {
    let room = plaza::open(home, None, &[], Default::default()).expect("seed Plaza room");
    let transcript = Transcript::open(home, &room.session.id).expect("open Plaza transcript");
    for n in 0..80 {
        transcript
            .append(
                "person",
                "text",
                &format!("Discussion item {n}"),
                Some("main"),
                json!({}),
            )
            .expect("seed Plaza transcript");
    }
    write(
        &home.join("desktop/modes/aliases.json"),
        &json!({"plaza:plaza":room.session.id}).to_string(),
    );
}

pub(super) fn append_transcript(home: &Path, target: &str, count: usize) -> BTreeSet<u64> {
    let (key, kind) = if target == "chat" {
        (format!("chat:{CHAT_THREAD}"), "message")
    } else {
        assert_eq!(target, "plaza");
        ("plaza:plaza".into(), "text")
    };
    let aliases: serde_json::Value = serde_json::from_slice(
        &std::fs::read(home.join("desktop/modes/aliases.json")).unwrap(),
    ).unwrap();
    let transcript = Transcript::open(home, aliases[key].as_str().unwrap()).unwrap();
    (0..count).map(|n| {
        transcript.append("person", kind, &format!("{target} update {n}"), None, json!({}))
            .expect("append fixture transcript").seq
    }).collect()
}
