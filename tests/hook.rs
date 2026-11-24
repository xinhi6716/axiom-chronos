use axiom::{goal, hook};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const CODEX: &str = "mcp__plugin_chronos_bridge__codex_run";
fn event(kind: &str) -> Value {
    json!({"hook_event_name":kind,"session_id":"s"})
}
fn tool(name: &str, input: Value) -> Value {
    json!({"hook_event_name":"PreToolUse","session_id":"s","tool_name":name,"tool_input":input})
}
fn sub(mut e: Value) -> Value {
    e["agent_id"] = json!("a");
    e
}
fn open(home: &Path) {
    goal::open(home, "s", "wish", None).unwrap();
}
fn call(home: &Path, e: &Value) -> Option<Value> {
    hook::handle(e, Some(home), false)
}
fn denial(v: Option<Value>) -> String {
    let v = v.expect("expected denial");
    let out = &v["hookSpecificOutput"];
    assert_eq!(out["hookEventName"], "PreToolUse");
    assert_eq!(out["permissionDecision"], "deny");
    out["permissionDecisionReason"].as_str().unwrap().to_owned()
}
fn prompt(text: &str) -> Value {
    let mut e = event("UserPromptSubmit");
    e["prompt"] = json!(text);
    e
}
fn question(n: usize) -> Value {
    tool("AskUserQuestion", json!({"class":"preference","questions":vec![json!({}); n]}))
}
fn dispatch(name: &str) -> Value {
    tool(name, json!({"subagent_type":"chronos:dispatcher","prompt":"Decide the next action."}))
}

#[test]
fn wish_context_and_headless() {
    let d = tempfile::tempdir().unwrap();
    let mut e = prompt("/chronos:wish 修理");
    e["cwd"] = json!(d.path().join("my-project").to_string_lossy());
    e["session_id"] = json!("sess-42");
    for headless in [false, true] {
        let v = hook::handle(&e, Some(d.path()), headless).unwrap();
        let s = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        for part in [
            "sess-42",
            "my-project",
            "Reply in the language of the wish.",
        ] {
            assert!(s.contains(part), "{s}");
        }
        assert!(goal::load(d.path(), "sess-42").unwrap().is_some());
        assert_eq!(
            s.contains("This run is headless: ask the user nothing."),
            headless
        );
    }
}
#[test]
fn stop_active_done_blocked_and_reason() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    assert_eq!(call(h, &event("Stop")).unwrap()["decision"], "block");
    assert!(goal::set_status(h, "s", "blocked", None).is_err());
    goal::set_status(h, "s", "blocked", Some("need access")).unwrap();
    assert!(call(h, &event("Stop")).is_none());
    goal::set_status(h, "s", "done", None).unwrap();
    assert!(call(h, &event("Stop")).is_none());
}
#[test]
fn amendments_reopen_and_preserve_text() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    goal::set_status(h, "s", "done", None).unwrap();
    for text in ["不要停", "可以把 X 改成 Y 嗎"] {
        let v = call(h, &prompt(text)).unwrap();
        let context = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        for part in [
            "sent interjection",
            "precedence over the plan",
            "amend, answer, stop, replan, pause_batch or new_task",
        ] {
            assert!(context.contains(part), "missing {part}: {context}");
        }
        let g = goal::load(h, "s").unwrap().unwrap();
        assert_eq!(g.status, "active");
        assert_eq!(g.amendments.last().unwrap(), text);
        assert_eq!(g.interjection.unwrap().prompt, text);
    }
}
#[test]
fn notification_and_no_goal_prompt() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    assert!(call(h, &prompt("hello")).is_none());
    open(h);
    let before = std::fs::read(h.join("goals/s.json")).unwrap();
    assert!(call(h, &prompt("<task-notification>done</task-notification>")).is_none());
    assert_eq!(before, std::fs::read(h.join("goals/s.json")).unwrap());
    assert!(call(h, &prompt("hello")).is_some());
}
#[test]
fn follow_up_blocks_when_its_store_cannot_be_written() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let h = home.path();
    let g = goal::open(h, "s", "wish", repo.path().to_str()).unwrap();
    let store = axiom::orch::store_for_goal(h, &g).unwrap();
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "store path occupied").unwrap();

    let follow_up = prompt("Revise the plan");
    let blocked = call(h, &follow_up).unwrap_or_default();
    assert_eq!(
        blocked["decision"], "block",
        "a follow-up must be blocked if its wish store cannot be written"
    );
    assert!(blocked["reason"]
        .as_str()
        .is_some_and(|reason| reason.contains("could not save the interjection") && reason.contains("io:")));
    assert!(goal::load(h, "s").unwrap().unwrap().amendments.is_empty());

    std::fs::remove_file(store).unwrap();
    let reply = call(h, &follow_up).unwrap();
    assert!(reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .is_some_and(|context| context.contains("ij-1")));
    let g = goal::load(h, "s").unwrap().unwrap();
    assert_eq!(g.amendments, ["Revise the plan"]);
    let receipts = axiom::engine::interjections::receipts(
        &axiom::orch::store_for_goal(h, &g).unwrap(),
    )
    .unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].id, "ij-1");
    assert_eq!(
        receipts[0].states.iter().map(|(state, _)| state.as_str()).collect::<Vec<_>>(),
        ["interjection_sent", "interjection_received"]
    );
}
#[test]
fn stop_reason_pending_only() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    let sentence =
        "Classify the pending interjection with the bridge goal tool as amend, answer or stop.";
    assert!(!hook::stop_reason("s", &goal::load(h, "s").unwrap().unwrap()).contains(sentence));
    call(h, &prompt("hello"));
    assert!(hook::stop_reason("s", &goal::load(h, "s").unwrap().unwrap()).contains(sentence));
}
#[test]
fn stop_reason_does_not_grow_with_the_wish() {
    let mut lengths = Vec::new();
    for len in [1, 121, 3000] {
        let d = tempfile::tempdir().unwrap();
        goal::open(d.path(), "s", &"願".repeat(len), None).unwrap();
        let reason = hook::stop_reason("s", &goal::load(d.path(), "s").unwrap().unwrap());
        assert!(reason.contains("Chronos goal s is still active"));
        assert!(reason.contains("status done"));
        assert!(reason.contains("status blocked"));
        assert!(!reason.contains('願'));
        lengths.push(reason.len());
    }
    assert!(lengths.iter().all(|n| *n == lengths[0] && *n < 300), "{lengths:?}");
}

#[test]
fn memory_keeper_background_requires_foreground_for_active_goal() {
    for name in ["Agent", "Task"] {
        let d = tempfile::tempdir().unwrap();
        let h = d.path();
        let background = tool(
            name,
            json!({"subagent_type":"chronos:memory-keeper", "run_in_background":true}),
        );
        assert!(call(h, &background).is_none());
        open(h);
        assert!(denial(call(h, &background)).contains("foreground"));
        assert!(denial(call(h, &sub(background.clone()))).contains("foreground"));
        for background in [None, Some(false)] {
            let mut input = json!({"subagent_type":"chronos:memory-keeper", "prompt":"Distill verified units."});
            if let Some(background) = background {
                input["run_in_background"] = json!(background);
            }
            let reply = call(h, &tool(name, input)).unwrap_or_default();
            assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "allow", "a foreground memory keeper with a prompt must receive its contract");
        }
        goal::set_status(h, "s", "done", None).unwrap();
        assert!(call(h, &background).is_none());
    }
}
#[test]
fn question_limit() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    denial(call(h, &question(5)));
    assert!(!goal::load(h, "s").unwrap().unwrap().asked);
    assert!(call(h, &question(4)).is_none());
    assert!(goal::load(h, "s").unwrap().unwrap().asked);
    denial(call(h, &question(1)));
}
#[test]
fn question_headless() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    denial(hook::handle(&question(1), Some(h), true));
    assert!(call(h, &question(1)).is_none());
}
#[test]
fn question_subagent() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    denial(call(h, &sub(question(1))));
    assert!(call(h, &question(1)).is_none());
}
#[test]
fn dispatch_agent_and_task() {
    for name in ["Agent", "Task"] {
        let d = tempfile::tempdir().unwrap();
        let h = d.path();
        open(h);
        goal::set_mode(h, "s", "change").unwrap();
        denial(call(h, &sub(dispatch(name))));
        assert!(!goal::load(h, "s").unwrap().unwrap().dispatched);
        assert_eq!(call(h, &dispatch(name)).unwrap()["hookSpecificOutput"]["permissionDecision"], "allow");
        assert!(goal::load(h, "s").unwrap().unwrap().dispatched);
        denial(call(h, &question(1)));
    }
}
#[test]
fn mode_restrictions() {
    for mode in [None, Some("review"), Some("answer"), Some("change")] {
        let d = tempfile::tempdir().unwrap();
        let h = d.path();
        open(h);
        if let Some(mode) = mode {
            goal::set_mode(h, "s", mode).unwrap();
        }
        for name in ["Agent", "Task"] {
            for agent in [false, true] {
                let e = dispatch(name);
                let e = if agent { sub(e) } else { e };
                if mode == Some("change") && !agent {
                    assert_eq!(call(h, &e).unwrap()["hookSpecificOutput"]["permissionDecision"], "allow");
                } else {
                    denial(call(h, &e));
                }
            }
        }
        let writable = sub(tool(CODEX, json!({"sandbox":"workspace-write"})));
        if mode == Some("change") {
            assert!(call(h, &writable).is_none());
        } else {
            denial(call(h, &writable));
        }
        assert!(call(h, &sub(tool(CODEX, json!({"sandbox":"read-only"})))).is_none());
        if matches!(mode, Some("review" | "answer")) {
            for agent in [false, true] {
                for e in [
                    tool("Write", json!({"file_path":h.join("../project/file")})),
                    tool("Bash", json!({"command":"sed -i s/a/b/ f"})),
                ] {
                    denial(call(h, &if agent { sub(e) } else { e }));
                }
                let e = tool("Write", json!({"file_path":h.join("inside")}));
                assert!(call(h, &if agent { sub(e) } else { e }).is_none());
            }
        }
    }
}
#[test]
fn dispatcher_stays_on_its_module() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    goal::set_mode(h, "s", "change").unwrap();
    let store = axiom::orch::store_for(h, "demo").unwrap();
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("modules.md"), "## a\n## b\n").unwrap();
    let header = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
    std::fs::write(store.join("units.tsv"), header).unwrap();
    let run = |unit: &str, track: Option<&str>| {
        let mut input = json!({"project":"demo","unit":unit,"role":"terra","sandbox":"workspace-write"});
        if let Some(track) = track {
            input["track"] = json!(track);
        }
        sub(tool(CODEX, input))
    };
    assert!(call(h, &run("u1", None)).is_none());
    assert!(!store.join("agents/a").exists());
    assert!(call(h, &run("u1", Some("a"))).is_none());
    assert_eq!(std::fs::read_to_string(store.join("agents/a")).unwrap(), "a");
    assert_eq!(
        denial(call(h, &run("u2", Some("b")))),
        "This dispatcher already works on module a; unit u2 belongs to b. Report back: each module gets a fresh dispatcher."
    );
    assert!(call(h, &run("u3", Some("a"))).is_none());
    std::fs::write(
        store.join("units.tsv"),
        format!("{header}u4\tb\tpending\t\t\t\tx\n"),
    )
    .unwrap();
    denial(call(h, &run("u4", Some("a"))));
    denial(call(h, &run("u4", None)));
}

#[test]
fn dispatcher_requires_durable_module_binding() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    open(h);
    goal::set_mode(h, "s", "change").unwrap();
    let store = axiom::orch::store_for(h, "demo").unwrap();
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("modules.md"), "## a\n## b\n").unwrap();
    std::fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n",
    ).unwrap();
    let agents = store.join("agents");
    std::fs::write(&agents, "file blocks binding directory").unwrap();
    let run = sub(tool(CODEX, json!({
        "project":"demo","unit":"u1","track":"a","role":"terra","sandbox":"workspace-write"
    })));
    let result = call(h, &run).unwrap_or_default();
    assert_eq!(
        result["hookSpecificOutput"]["permissionDecision"], "deny",
        "dispatch must fail when its module binding cannot be saved"
    );
    std::fs::remove_file(agents).unwrap();
    assert!(call(h, &run).is_none(), "a retry can bind after I/O recovery");
    assert_eq!(std::fs::read_to_string(store.join("agents/a")).unwrap(), "a");
}

#[test]
fn unreadable_handoff_refuses_dispatch_before_recording_it() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let h = home.path();
    let g = goal::open(h, "s", "wish", repo.path().to_str()).unwrap();
    goal::set_mode(h, "s", "change").unwrap();
    let store = axiom::orch::store_for_goal(h, &g).unwrap();
    let note = axiom::orch::handoff_path(&store, None);
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    std::fs::write(&note, "{broken").unwrap();

    let call_dispatch = || call(h, &dispatch("Agent")).unwrap_or_default();
    let out = call_dispatch();
    assert_eq!(
        out["hookSpecificOutput"]["permissionDecision"], "deny",
        "an unreadable handoff must prevent dispatch"
    );
    assert!(!goal::load(h, "s").unwrap().unwrap().dispatched,
        "a denied dispatch must not consume the dispatch state");
    std::fs::write(store.join("modules.md"), "## a\n").unwrap();
    let mut background = dispatch("Agent");
    background["tool_input"]["run_in_background"] = json!(true);
    let reason = denial(call(h, &background));
    assert_eq!(
        reason,
        format!("Could not read pending handoffs: {}", axiom::orch::pending_handoffs(&store).unwrap_err()),
        "background dispatch must report the handoff read error"
    );
    std::fs::remove_file(note).unwrap();
    let map = store.join("modules.md");
    let malformed = "OUT OF SCOPE invalid";
    std::fs::write(&map, malformed).unwrap();
    let error = axiom::orch::parse_map(malformed).err().unwrap();
    let malformed_reason = denial(call(h, &background));
    std::fs::remove_file(&map).unwrap();
    std::fs::create_dir(&map).unwrap();
    let io = std::fs::read_to_string(&map).unwrap_err();
    assert_eq!(
        [malformed_reason, denial(call(h, &background))],
        [
            format!("Could not read the dispatcher module map: invalid_argument: {error}"),
            format!("Could not read the dispatcher module map: io: {io}"),
        ],
        "background dispatch must report malformed and unreadable module maps"
    );
    assert!(!goal::load(h, "s").unwrap().unwrap().dispatched);
    std::fs::remove_dir(map).unwrap();
    assert_eq!(call_dispatch()["hookSpecificOutput"]["permissionDecision"], "allow");
    assert!(goal::load(h, "s").unwrap().unwrap().dispatched);
}

#[test]
fn foreground_dispatch_validates_module_map_without_pending_handoffs() {
    let valid = "## alpha\nPURPOSE test\nPATHS .\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n";
    axiom::orch::parse_map(valid).expect("valid repair fixture");
    for repair in [Some(valid), None] {
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let h = home.path();
        let g = goal::open(h, "s", "wish", repo.path().to_str()).unwrap();
        goal::set_mode(h, "s", "change").unwrap();
        let store = axiom::orch::store_for_goal(h, &g).unwrap();
        let map = store.join("modules.md");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(&map, "OUT OF SCOPE invalid").unwrap();
        assert!(axiom::orch::pending_handoffs(&store).unwrap().is_empty());

        let dispatch = dispatch("Agent");
        let reply = call(h, &dispatch).unwrap_or_default();
        assert_eq!(
            reply["hookSpecificOutput"]["permissionDecision"], "deny",
            "foreground dispatch must validate the map even with no handoff"
        );
        assert!(denial(Some(reply)).contains("Could not read the dispatcher module map"));
        assert!(!goal::load(h, "s").unwrap().unwrap().dispatched);

        match repair {
            Some(valid) => std::fs::write(&map, valid).unwrap(),
            None => std::fs::remove_file(&map).unwrap(),
        }
        let reply = call(h, &dispatch).unwrap();
        assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "allow", "{reply}");
        assert!(goal::load(h, "s").unwrap().unwrap().dispatched);
    }
}

#[test]
fn dispatcher_briefs_require_a_readable_valid_module_map_when_present() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let h = home.path();
    let goal = goal::open(h, "s", "wish", repo.path().to_str()).unwrap();
    goal::set_mode(h, "s", "change").unwrap();
    let store = axiom::orch::store_for_goal(h, &goal).unwrap();
    let map = store.join("modules.md");
    let brief = store.join("briefs/unit.md");
    std::fs::create_dir_all(brief.parent().unwrap()).unwrap();
    let alpha = "GOAL Edit alpha\nSCOPE src/alpha/file.rs\nVERIFY echo ok\n";
    let beta = alpha.replace("src/alpha/", "src/beta/");
    let write = |content: &str| tool("Write", json!({"file_path":brief,"content":content}));
    let edit = tool("Edit", json!({"file_path":brief,"old_string":"src/alpha/","new_string":"src/beta/"}));
    let dispatch_write = |mut event: Value| {
        event["agent_type"] = json!("chronos:dispatcher");
        call(h, &sub(event))
    };
    let valid = "## alpha\nPURPOSE test\nPATHS src/alpha/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n\n## beta\nPURPOSE test\nPATHS src/beta/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n";
    axiom::orch::parse_map(valid).expect("valid repair fixture");
    axiom::orch::parse_brief(alpha).expect("valid brief fixture");
    std::fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    assert!(dispatch_write(write(alpha)).is_none(), "an unbuilt map preserves the compatibility path");
    std::fs::write(&map, valid).unwrap();
    assert_eq!(call(h, &dispatch("Agent")).unwrap()["hookSpecificOutput"]["permissionDecision"], "allow");
    assert!(dispatch_write(write(alpha)).is_none());
    let marker = store.join("agents/a");
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "alpha");
    std::fs::write(&brief, alpha).unwrap();

    let parse_error = axiom::orch::parse_map("OUT OF SCOPE invalid").err().unwrap();
    std::fs::remove_file(&map).unwrap();
    std::fs::create_dir(&map).unwrap();
    let unreadable = dispatch_write(write(&beta));
    std::fs::remove_dir(&map).unwrap();
    std::fs::write(&map, "OUT OF SCOPE invalid").unwrap();
    let malformed = dispatch_write(edit.clone());
    assert_eq!(
        [&unreadable, &malformed].map(|reply| reply.as_ref().and_then(|out| out["hookSpecificOutput"]["permissionDecision"].as_str())),
        [Some("deny"), Some("deny")],
        "dispatcher Write and Edit must fail closed on unreadable and malformed maps"
    );
    assert!(denial(unreadable).contains("Could not read the dispatcher module map"));
    assert!(denial(malformed).contains(&parse_error));
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "alpha");

    std::fs::write(&map, valid).unwrap();
    assert!(denial(dispatch_write(write(&beta))).contains("belongs to beta"));
    assert!(denial(dispatch_write(edit)).contains("belongs to beta"));
    assert!(dispatch_write(write(alpha)).is_none(), "repair must restore same-module writes");
}

#[test]
fn dispatcher_briefs_refuse_unreadable_ownership_inputs() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let h = home.path();
    let goal = goal::open(h, "s", "wish", repo.path().to_str()).unwrap();
    goal::set_mode(h, "s", "change").unwrap();
    let store = axiom::orch::store_for_goal(h, &goal).unwrap();
    let brief = store.join("briefs/unit.md");
    let marker = store.join("agents/a");
    let units = store.join("units.tsv");
    let body = "GOAL test\nSCOPE src/alpha/file.rs\nVERIFY echo ok\n";
    std::fs::create_dir_all(brief.parent().unwrap()).unwrap();
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(store.join("modules.md"), "## alpha\nPURPOSE test\nPATHS src/alpha/\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
    let header = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
    let write = tool("Write", json!({"file_path":brief,"content":body}));
    let edit = tool("Edit", json!({"file_path":brief,"old_string":"GOAL test","new_string":"GOAL revised"}));
    let dispatch_write = |mut event: Value| {
        event["agent_type"] = json!("chronos:dispatcher");
        call(h, &sub(event))
    };

    std::fs::write(&units, "broken header").unwrap();
    let bad_units = dispatch_write(write.clone());
    let bound_during_error = marker.exists();
    if bound_during_error {
        std::fs::remove_file(&marker).unwrap();
    }
    std::fs::write(&units, header).unwrap();
    std::fs::create_dir(&marker).unwrap();
    let bad_binding = dispatch_write(write.clone());
    std::fs::remove_dir(&marker).unwrap();
    std::fs::create_dir(&brief).unwrap();
    let bad_brief = dispatch_write(edit.clone());
    std::fs::remove_dir(&brief).unwrap();
    std::fs::write(&brief, body).unwrap();

    let cases = [(bad_units, "invalid header"), (bad_binding, "module binding"), (bad_brief, "current brief")];
    assert_eq!(
        cases.each_ref().map(|(reply, _)| reply.as_ref().and_then(|out| out["hookSpecificOutput"]["permissionDecision"].as_str())),
        [Some("deny"); 3],
        "dispatcher brief ownership must fail closed on units, binding and current-brief errors"
    );
    for (reply, reason) in cases {
        assert!(denial(reply).contains(reason));
    }
    assert!(!bound_during_error, "a unit-read failure must precede the module binding write");
    assert!(!marker.exists(), "failed checks must not bind the dispatcher");
    assert!(dispatch_write(edit).is_none(), "repair must restore edits");
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "alpha");
}

#[test]
fn background_dispatch_reports_unreadable_schedule_claims() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let h = home.path();
    let g = goal::open(h, "s", "wish", repo.path().to_str()).unwrap();
    goal::set_mode(h, "s", "change").unwrap();
    let store = axiom::orch::store_for_goal(h, &g).unwrap();
    let journal = store.join("events.jsonl");
    std::fs::create_dir_all(&journal).unwrap();
    std::fs::write(
        store.join("modules.md"),
        "## alpha\nPURPOSE test\nPATHS .\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n",
    ).unwrap();
    std::fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();
    let error = axiom::orch::lifecycle::scheduler::claimed_modules(&store).unwrap_err();
    assert_eq!(error.kind, "io", "fixture must fail on the claim journal read");
    let input = tool("Agent", json!({
        "subagent_type":"chronos:dispatcher",
        "prompt":"Run module alpha.",
        "run_in_background":true
    }));
    assert_eq!(
        denial(call(h, &input)),
        format!("Could not read dispatcher schedule claims: {error}"),
        "background dispatch must report the schedule claim read error"
    );
    assert!(!goal::load(h, "s").unwrap().unwrap().dispatched);
    std::fs::remove_dir(journal).unwrap();
    use axiom::base::events;
    events::append_event(&store, events::MODULE_CLAIMED, Some("alpha"), None, json!({})).unwrap();
    let out = call(h, &input).unwrap_or_default();
    assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "allow");
    assert!(goal::load(h, "s").unwrap().unwrap().dispatched);
}

#[test]
fn unreadable_goal_blocks_wish_and_stop() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    open(h);
    std::fs::write(h.join("goals/s.json"), "{broken").unwrap();
    let decision = |e| call(h, &e).unwrap_or_default()["decision"].clone();
    assert_eq!(
        [decision(prompt("/chronos:wish repair")), decision(event("Stop"))],
        [json!("block"), json!("block")],
        "wish startup and Stop must refuse an unreadable goal"
    );
    let mut retry = event("Stop");
    retry["stop_hook_active"] = json!(true);
    assert!(call(h, &retry).is_none(), "a retry must end after reporting an unreadable goal");
}

#[test]
fn unreadable_progress_blocks_stop_until_recovery() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    open(h);
    let progress = h.join("goals/s.progress");
    std::fs::write(&progress, "{broken").unwrap();
    let stop = event("Stop");
    let reply = call(h, &stop).unwrap_or_default();
    assert_eq!(reply["decision"], "block", "a progress read error must block Stop");
    assert!(reply["reason"].as_str().unwrap().contains("progress"));
    let mut retry = stop.clone();
    retry["stop_hook_active"] = json!(true);
    assert!(call(h, &retry).is_none(), "a retry must end after reporting unreadable progress");
    std::fs::remove_file(progress).unwrap();
    assert_eq!(call(h, &retry).unwrap()["decision"], "block", "an active Stop still blocks when progress is readable");
    assert!(call(h, &stop).is_none(), "unchanged progress follows the existing Stop rule");
}

#[test]
fn nested_agents_only_reviewer() {
    let d = tempfile::tempdir().unwrap();
    let reason = "Inside an agent only chronos:reviewer may be started. Call codex_run yourself; never forward work through another agent.";
    for name in ["Agent", "Task"] {
        for input in [
            json!({}),
            json!({"subagent_type":null}),
            json!({"subagent_type":"chronos:dispatcher"}),
            json!({"subagent_type":"chronos:reviewer "}),
        ] {
            let e = sub(tool(name, input));
            assert_eq!(denial(hook::handle(&e, None, false)), reason);
            assert_eq!(denial(call(d.path(), &e)), reason);
        }
        let reviewer = sub(tool(name, json!({"subagent_type":"chronos:reviewer"})));
        assert!(hook::handle(&reviewer, None, false).is_none());
        assert!(call(d.path(), &reviewer).is_none());
        assert!(call(d.path(), &dispatch(name)).is_none());
    }
}
#[test]
fn hook_never_creates_memory() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    for e in [
        prompt("/chronos:wish test"),
        prompt("more"),
        event("Stop"),
        tool("Write", json!({"file_path":"outside"})),
        tool("Bash", json!({"command":"ls"})),
        dispatch("Agent"),
    ] {
        call(h, &e);
        assert!(!h.join("memory").exists());
    }
}
#[test]
fn core_codex_always_denied() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    denial(call(h, &tool(CODEX, json!({"sandbox":"read-only"}))));
    open(h);
    denial(call(h, &tool(CODEX, json!({"sandbox":"read-only"}))));
    assert!(call(h, &sub(tool(CODEX, json!({"sandbox":"read-only"})))).is_none());
}
#[test]
fn ordinary_sessions_untouched() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    for e in [
        tool("Write", json!({"file_path":"outside"})),
        tool("Bash", json!({"command":"rm x"})),
    ] {
        assert!(call(h, &e).is_none());
        assert!(hook::handle(&e, None, false).is_none());
        open(h);
        denial(call(h, &e));
        std::fs::remove_file(h.join("goals/s.json")).unwrap();
    }
}
#[test]
fn core_write_paths() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    for name in ["Write", "Edit", "NotebookEdit"] {
        let mut e = tool(name, json!({"file_path":"sub/../ok"}));
        e["cwd"] = json!(h.to_string_lossy());
        assert!(call(h, &e).is_none());
        e["tool_input"]["file_path"] = json!("../outside");
        denial(call(h, &e));
    }
}
#[test]
fn bash_contract() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    open(h);
    let bad = [
        "ls >/dev/null; rm x",
        "ls 2>/dev/null | tee f",
        "cat a >/dev/null && rm x",
        "echo `rm x`",
        "echo $(rm x)",
        "find . -exec rm {} +",
        "find . -fprint f",
        "find . -delete",
        "ls && touch x",
        "ls || touch x",
        "ls\ntouch x",
        "FOO=1 rm x",
        "echo x > f",
        "git commit -am x",
        "rm -rf src",
        "cat a; touch b",
        "echo x > f.txt",
        "git diff --output=f",
        "git log --output f",
        "git show --output=f",
        "find . -ok echo {} ;",
        "find . -okdir echo {} ;",
        "find . -fls f",
        "rg --pre cat pattern",
        "rg --pre=cat pattern",
    ];
    let good = [
        "ls 2>/dev/null",
        "FOO=1 ls",
        "echo x 2>&1",
        "cat a >/dev/null",
        "git diff -- src | head -50",
        "find . -print",
        "git status",
        "ls -la",
        "git diff",
        "git log",
        "git show",
        "git rev-parse HEAD",
        "git ls-files",
        "git blame f",
        "ls",
        "cat f",
        "head f",
        "tail f",
        "wc f",
        "pwd",
        "echo x",
        "grep x f",
        "rg x",
        "which git",
        "type git",
    ];
    for (commands, expected) in [(&bad[..], false), (&good[..], true)] {
        for c in commands {
            assert_eq!(hook::read_only_bash(c), expected, "{c}");
            let e = tool("Bash", json!({"command":c}));
            if expected {
                assert!(call(h, &e).is_none(), "{c}");
            } else {
                denial(call(h, &e));
            }
            assert!(hook::handle(&e, None, false).is_none(), "{c}");
            let empty = tempfile::tempdir().unwrap();
            assert!(call(empty.path(), &e).is_none(), "{c}");
        }
    }
}
#[test]
fn stdin_invalid_and_unknown_exit_zero() {
    if std::env::var_os("HOOK_STDIN_CHILD").is_some() {
        std::process::exit(hook::main_stdin());
    }
    let d = tempfile::tempdir().unwrap();
    for input in ["{invalid", "{\"hook_event_name\":\"unknown\"}",
        "{\"hook_event_name\":\"UserPromptSubmit\",\"session_id\":\"sess-42\",\"prompt\":\"/chronos:wish test\"}"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "stdin_invalid_and_unknown_exit_zero",
                "--nocapture",
            ])
            .env("HOOK_STDIN_CHILD", "1")
            .env("AXIOM_HEADLESS", "1")
            .env("AXIOM_HOME", d.path())
            .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = output.stdout.strip_prefix(b"\nrunning 1 test\n").unwrap();
        if input.contains("UserPromptSubmit") {
            assert!(output.stderr.is_empty());
            let reply: Value = serde_json::from_slice(stdout).unwrap();
            assert!(reply["hookSpecificOutput"]["additionalContext"].as_str().unwrap()
                .contains("This run is headless: ask the user nothing."));
        } else {
            assert_eq!(String::from_utf8_lossy(&output.stderr).lines().count(), 1);
            assert!(stdout.is_empty());
        }
    }
}

fn plugin_at(dir: &Path, version: Option<&str>) -> std::path::PathBuf {
    let root = axiom::engine::plugin_dir(dir).unwrap();
    if let Some(version) = version {
        let file = root.join(".claude-plugin/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        manifest["version"] = json!(version);
        std::fs::write(file, manifest.to_string()).unwrap();
    }
    root
}
fn hook_process(home: &Path, plugin: Option<&Path>, event: &Value) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_axiom"));
    command
        .arg("hook")
        .env("AXIOM_HOME", home)
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .env_remove("AXIOM_HEADLESS")
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(plugin) = plugin {
        command.env("CLAUDE_PLUGIN_ROOT", plugin);
    }
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    if output.stdout.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

#[test]
fn dispatcher_agent_prompt_gets_selected_skill_text() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let plugin = plugin_at(dir.path(), None);
    let startup = hook_process(&home, Some(&plugin), &prompt("/chronos:wish verify the contract"));
    assert!(startup["hookSpecificOutput"]["additionalContext"].is_string(), "installed wish did not open: {startup}");
    goal::set_mode(&home, "s", "change").unwrap();

    let text = |path: &str| std::fs::read_to_string(plugin.join(path)).unwrap();
    let dispatch = text("DISPATCH.md");
    let mode = text("pstack/skills/poteto-mode/SKILL.md");
    let how = text("pstack/skills/how/SKILL.md");
    let no_comments = text("pstack/skills/no-comments/SKILL.md");
    let show_work = text("pstack/skills/show-me-your-work/SKILL.md");
    for (agent, role, selected, excluded) in [
        ("chronos:dispatcher", "coordinator", &how, &no_comments),
        ("chronos:reviewer", "verifier", &no_comments, &how),
        ("chronos:astra", "coordinator", &show_work, &how),
    ] {
        let original = "Decide the next action.";
        let input = json!({"subagent_type":agent,"description":"Inspect the evidence","prompt":original});
        let output = hook_process(&home, Some(&plugin), &tool("Agent", input.clone()));
        let hook_output = &output["hookSpecificOutput"];
        assert_eq!(hook_output["permissionDecision"], "allow", "missing contract delivery for {agent}: {output}");
        let updated = &hook_output["updatedInput"];
        let prompt = updated["prompt"].as_str().unwrap();
        let role_text = text(&format!("pstack/roles/{role}.md"));
        assert!(prompt.starts_with("<chronos-contract>\n"), "missing contract prefix for {agent}");
        assert!(prompt.contains(&dispatch), "missing installed dispatch contract for {agent}");
        assert_eq!(prompt.matches(&mode).count(), 1, "missing or repeated poteto-mode skill for {agent}");
        assert!(prompt.contains(&role_text), "missing installed {role} role for {agent}");
        let worker = text("pstack/skills/poteto-mode/worker.md").replace("\r\n", "\n");
        assert!(
            prompt.replace("\r\n", "\n").contains(worker.trim_end()),
            "every chronos agent brief carries the worker.md rules (AM-2026-11-25-193 j) for {agent}"
        );
        assert!(prompt.contains(selected), "missing trigger-selected skill for {agent}");
        assert!(!prompt.contains(excluded), "unselected skill leaked to {agent}");
        assert!(prompt.ends_with(&format!("</chronos-contract>\n\n{original}")), "original prompt was changed for {agent}");
        assert_eq!(updated["description"], input["description"]);
        assert_eq!(updated["subagent_type"], input["subagent_type"]);
    }
}

#[test]
fn wish_agents_receive_their_contract_even_when_close_precedes_the_narrator() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let plugin = plugin_at(dir.path(), None);
    let startup = hook_process(&home, Some(&plugin), &prompt("/chronos:wish verify the contract"));
    assert!(startup["hookSpecificOutput"]["additionalContext"].is_string(), "installed wish did not open: {startup}");
    let installed = |path: &str| std::fs::read_to_string(plugin.join(path)).unwrap();
    let dispatch = installed("DISPATCH.md");
    let mode = installed("pstack/skills/poteto-mode/SKILL.md");
    let verifier = installed("pstack/roles/verifier.md");
    let gardener = installed("pstack/roles/gardener.md");
    let unslop = installed("pstack/skills/unslop/SKILL.md");
    let launch = |name, agent| {
        hook_process(&home, Some(&plugin), &tool(name, json!({
            "subagent_type":agent,"prompt":"Use the evidence.","description":"Read the evidence"
        })))["hookSpecificOutput"].clone()
    };
    let critic = launch("Agent", "chronos:critic");
    let memory = launch("Task", "chronos:memory-keeper");
    let narrator = launch("Agent", "chronos:narrator");
    goal::set_status(&home, "s", "done", None).unwrap();
    let after_close = launch("Agent", "chronos:narrator");
    let cases = [(critic, &verifier), (memory, &gardener), (narrator, &gardener), (after_close, &gardener)];
    assert_eq!(
        cases.each_ref().map(|(reply, _)| reply["permissionDecision"].as_str()),
        [Some("allow"); 4],
        "critic, memory keeper and narrator must receive the wish contract"
    );
    for (index, (reply, role)) in cases.iter().enumerate() {
        let input = &reply["updatedInput"];
        let text = input["prompt"].as_str().unwrap();
        assert!(text.starts_with("<chronos-contract>\n"));
        assert!(text.contains(&dispatch));
        assert_eq!(text.matches(&mode).count(), 1);
        assert!(text.contains(role.as_str()));
        assert_eq!(text.contains(&unslop), index >= 2);
        assert!(text.ends_with("</chronos-contract>\n\nUse the evidence."));
        assert_eq!(input["description"], "Read the evidence");
    }
}

#[test]
fn wish_agents_are_denied_when_the_prompt_cannot_receive_the_contract() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data");
    let plugin = plugin_at(dir.path(), None);
    let startup = hook_process(&home, Some(&plugin), &prompt("/chronos:wish verify the contract"));
    assert!(startup["hookSpecificOutput"]["additionalContext"].is_string(), "installed wish did not open: {startup}");
    for (name, agent, invalid) in [
        ("Agent", "chronos:critic", json!({})),
        ("Task", "chronos:memory-keeper", json!({"prompt":"  "})),
        ("Agent", "chronos:narrator", json!({"prompt":17})),
    ] {
        let mut input = invalid;
        input["subagent_type"] = json!(agent);
        let reply = hook_process(&home, Some(&plugin), &tool(name, input));
        assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny", "{agent} must be denied when its prompt cannot receive the contract");
        assert!(denial(Some(reply)).contains("needs a prompt"));
    }
}

#[test]
fn plugin_of_another_version_stops_the_wish_before_a_goal_opens() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("home");
    let root = plugin_at(d.path(), Some("0.3.0-codex"));
    let reply = hook::handle_from_plugin(
        &prompt("/chronos:wish fix it"),
        Some(&home),
        false,
        Some(&root),
    )
    .unwrap();
    assert_eq!(reply["decision"], "block");
    let reason = reply["reason"].as_str().unwrap();
    for part in [
        "Chronos did not start this wish",
        "0.3.0-codex",
        env!("CARGO_PKG_VERSION"),
        "claude plugin update",
        "AXIOM_BIN",
    ] {
        assert!(reason.contains(part), "{reason}");
    }
    assert!(goal::load(&home, "s").unwrap().is_none());
    assert!(reply.get("hookSpecificOutput").is_none());
}
#[test]
fn matching_plugin_opens_the_wish_exactly_as_before() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("home");
    let root = plugin_at(d.path(), None);
    let e = prompt("/chronos:wish fix it");
    let gated = hook::handle_from_plugin(&e, Some(&home), true, Some(&root)).unwrap();
    assert!(gated.get("decision").is_none());
    assert_eq!(goal::load(&home, "s").unwrap().unwrap().wish, "fix it");
    let plain = tempfile::tempdir().unwrap();
    assert_eq!(gated, hook::handle(&e, Some(plain.path()), true).unwrap());
}
#[test]
fn same_version_with_other_rules_opens_and_tells_the_core() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("home");
    let root = plugin_at(d.path(), None);
    std::fs::write(root.join("skills/wish/SKILL.md"), "older rules").unwrap();
    let reply =
        hook::handle_from_plugin(&prompt("/chronos:wish x"), Some(&home), false, Some(&root))
            .unwrap();
    assert!(reply.get("decision").is_none());
    let context = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    for part in ["Warning", "skills/wish/SKILL.md", env!("CARGO_PKG_VERSION")] {
        assert!(context.contains(part), "{context}");
    }
    assert!(goal::load(&home, "s").unwrap().is_some());
}
#[test]
fn only_a_wish_start_is_gated_by_the_plugin() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path().join("home");
    let root = plugin_at(d.path(), Some("0.3.0-codex"));
    goal::open(&h, "s", "wish", None).unwrap();
    for e in [
        prompt("add this too"),
        event("Stop"),
        tool("Bash", json!({"command":"rm x"})),
    ] {
        let reply = hook::handle_from_plugin(&e, Some(&h), false, Some(&root));
        assert_ne!(
            reply.unwrap()["reason"]
                .as_str()
                .map(|r| r.contains("0.3.0-codex")),
            Some(true)
        );
    }
    assert!(
        hook::handle_from_plugin(&prompt("hello"), Some(d.path()), false, Some(&root)).is_none()
    );
}
#[test]
fn hook_process_reads_the_plugin_root_claude_code_exports() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("home");
    let e = prompt("/chronos:wish x");
    let mismatched = plugin_at(&d.path().join("a"), Some("0.3.0-codex"));
    assert_eq!(
        hook_process(&home, Some(&mismatched), &e)["decision"],
        "block"
    );
    assert!(goal::load(&home, "s").unwrap().is_none());
    let matching = plugin_at(&d.path().join("b"), None);
    let reply = hook_process(&home, Some(&matching), &e);
    assert!(reply["hookSpecificOutput"]["additionalContext"].is_string());
    assert!(goal::load(&home, "s").unwrap().is_some());
    std::fs::remove_file(home.join("goals/s.json")).unwrap();
    let reply = hook_process(&home, None, &e);
    assert!(reply["hookSpecificOutput"]["additionalContext"].is_string());
}
