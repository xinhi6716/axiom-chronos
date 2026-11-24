use axiom::{goal, hook};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const ORCH: &str = "mcp__plugin_chronos_bridge__orch";
const EXISTING_WORDING_TESTS: &[&str] = &[
    "agent_window.rs::wish_skill_has_no_auto_compact_window",
    "cost_controls.rs::a_module_dispatcher_leaves_the_full_test_to_the_last_one",
    "engine/text_cases.rs::council_precedes_astra_in_step_2a",
    "engine/text_cases.rs::required_phrases_are_present",
    "engine/text_cases.rs::wish_forbids_obsolete_dispatch_rules",
    "graph_docs.rs::graph_documents_and_agent_contracts",
    "narrator.rs::wish_hands_the_digest_to_the_narrator",
    "narrator.rs::wish_starts_narrator_and_closes_goal_in_parallel",
    "paper_gates.rs::always_loaded_prompts_do_not_reference_engine_paper",
    "wish_flow.rs::dispatcher_reports_the_digest_and_reviews_through_the_pack",
    "wish_flow.rs::empty_memory_and_module_outcomes_are_forwarded",
    "wish_flow.rs::fix_rounds_are_resolved_by_the_core",
    "wish_flow.rs::the_core_reads_a_digest_not_the_reports_directory",
];

#[test]
fn engine_install_ships_the_prompts_map() {
    let home = tempfile::tempdir().unwrap();
    let installed = axiom::engine::install(home.path(), "prompts-test", axiom::engine::FILES).unwrap();
    let map = installed.join("pstack-map/prompts.toml");
    assert!(map.is_file(), "the engine installer must ship the prompts adoption map");
    assert_eq!(fs::read_to_string(map).unwrap(), include_str!("../engine/pstack-map/prompts.toml"));
}

fn session() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    goal::open(home.path(), "s", "wish", None).unwrap();
    goal::set_mode(home.path(), "s", "change").unwrap();
    home
}

fn call(home: &Path, agent: bool, tool: &str, input: Value) -> Value {
    call_as(home, agent.then_some("chronos:dispatcher"), tool, input)
}

fn call_as(home: &Path, agent: Option<&str>, tool: &str, input: Value) -> Value {
    let mut e = json!({"hook_event_name":"PreToolUse","session_id":"s","cwd":home,
        "tool_name":tool,"tool_input":input});
    if let Some(role) = agent {
        e["agent_id"] = json!("a");
        e["agent_type"] = json!(role);
    }
    hook::handle(&e, Some(home), false).unwrap_or_default()["hookSpecificOutput"].clone()
}

fn denied(out: Value, reason: &str) {
    assert_eq!(out["permissionDecision"], "deny", "expected denial: {reason}");
    assert!(out["permissionDecisionReason"].as_str().unwrap_or_default().contains(reason),
        "expected reason containing {reason:?}: {out}");
}

#[test]
fn status_only_message_to_running_worker_denied() {
    let h = session();
    denied(call(h.path(), false, "SendMessage", json!({"to":"worker","message":"Any updates?"})), "status-only");
    denied(call(h.path(), false, "Task", json!({"resume":"worker","prompt":"Are you done?"})), "status-only");
    assert!(call(h.path(), false, "SendMessage", json!({"to":"worker","message":"Also cover the empty-input case."})).is_null());
}

#[test]
fn dispatcher_sleep_loop_denied() {
    let h = session();
    for (tool, command) in [("Bash", "while true; do sleep 60; done"), ("PowerShell", "Start-Sleep -Seconds 60")] {
        denied(call(h.path(), true, tool, json!({"command":command})), "poll");
    }
}

#[test]
fn shell_reads_can_search_for_poll_and_mutation_words() {
    let h = session();
    for command in [
        "cat src/orch/watch.rs",
        "grep -rn sleep src",
        "rg deploy docs",
        "rg \"orch status\"",
        "rg 'sleep|watch; git push' docs | head -20",
        "rg 'build & publish' docs",
    ] {
        for agent in [false, true] {
            let out = call(h.path(), agent, "Bash", json!({"command":command}));
            assert!(out.is_null(), "read-only search must be allowed: {command}: {out}");
        }
    }
    for command in ["git status && sleep 60", "echo start; axiom orch --json status", "watch git status"] {
        denied(call(h.path(), true, "Bash", json!({"command":command})), "poll");
    }
    denied(call(h.path(), true, "Bash", json!({"command":"echo start && git push origin topic"})), "approval");
    for command in ["cargo fetch --locked", "cargo test --locked --offline"] {
        denied(call(h.path(), true, "Bash", json!({"command":command})), "read-only Bash");
    }
    assert!(call(h.path(), true, ORCH, json!({"args":["verify","unit"]})).is_null(), "dispatcher can use engine VERIFY");
    let out = call(h.path(), true, "PowerShell", json!({"command":"Get-Content src/orch/watch.rs"}));
    denied(out, "cannot be checked as read-only");
}

#[test]
fn wish_core_can_record_only_its_planning_artifacts() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let wish = goal::open(home.path(), "s", "wish", repo.path().to_str()).unwrap();
    let store = axiom::orch::store_for_goal(home.path(), &wish).unwrap();
    let write = |role, path| call_as(home.path(), role, "Write", json!({"file_path":path}));

    for file in ["astra/review.json", "astra/plan-final.md", "astra/ruling.md"] {
        let out = write(None, store.join(file));
        assert!(out.is_null(), "core must be able to record {file}: {out}");
        denied(write(Some("chronos:architect"), store.join(file)), "through orch");
        denied(write(None, home.path().join("orchestrate/other").join(file)), "through orch");
    }
    for file in ["modules.md", "decisions.md", "decisions.tsv", "astra/other.md"] {
        denied(write(None, store.join(file)), "through orch");
    }
}

#[test]
fn architect_can_publish_the_active_change_map_for_dispatch() {
    axiom::cli::compose::compose();
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let wish = goal::open(home.path(), "s", "wish", repo.path().to_str()).unwrap();
    let store = axiom::orch::store_for_goal(home.path(), &wish).unwrap();
    let path = store.join("modules.md");
    let role = Some("chronos:architect");
    let map = "## sample\nPURPOSE sample\nPATHS src/lib.rs\nDEPENDS none\nCONTRACT sample\nACCEPT test, `echo validate`\nFULL TEST echo suite\n";
    let write = || call_as(home.path(), role, "Write", json!({"file_path":path,"content":map}));
    denied(write(), "through orch");
    goal::set_mode(home.path(), "s", "change").unwrap();
    let out = write();
    assert!(out.is_null(), "architect must be able to publish the active change map: {out}");
    let init = axiom::orch::run(&store, &["init".into()], false, false);
    assert_eq!(init.exit_code, 0, "fixture store must initialize: {}", init.stderr);
    fs::write(&path, map).unwrap();
    fs::create_dir(repo.path().join("src")).unwrap();
    fs::write(repo.path().join("src/lib.rs"), "").unwrap();
    let args = vec!["map".into(), "--repo".into(), repo.path().to_str().unwrap().into()];
    assert!(call_as(home.path(), role, ORCH, json!({"args":args})).is_null(), "architect can invoke engine map validation");
    let result = axiom::orch::run(&store, &args, false, false);
    assert_eq!(result.exit_code, 0, "engine must validate the published map: {}", result.stderr);
    let dispatch = call(home.path(), false, "Agent", json!({"subagent_type":"chronos:dispatcher","prompt":"Build the sample module."}));
    assert_eq!(dispatch["permissionDecision"], "allow", "the core can start a foreground dispatcher: {dispatch}");
    denied(call_as(home.path(), role, "Write", json!({"file_path":home.path().join("orchestrate/other/modules.md")})), "through orch");
    denied(call_as(home.path(), Some("chronos:dispatcher"), "Write", json!({"file_path":path})), "briefs");
}

#[test]
fn repeated_schedule_poll_denied() {
    let h = session();
    for args in [json!(["schedule","next","--cursor","2"]), json!(["status"])] {
        assert!(call(h.path(), false, ORCH, json!({"args":args})).is_null(), "first snapshot is allowed");
        denied(call(h.path(), false, ORCH, json!({"args":args})), "poll");
    }
    assert!(call(h.path(), false, ORCH, json!({"args":["schedule","next","--cursor","3"]})).is_null(), "a fresh cursor is allowed");
}

#[test]
fn invalid_poll_cursor_does_not_consume_the_snapshot() {
    let h = session();
    denied(call(h.path(), false, ORCH, json!({"args":["schedule","next","--cursor","18446744073709551616"]})), "invalid cursor");
    denied(call(h.path(), false, ORCH, json!({"args":["schedule","next","--cursor"]})), "invalid cursor");
    assert!(call(h.path(), false, ORCH, json!({"args":["schedule","next","--cursor","0"]})).is_null(), "invalid cursors must not consume the first snapshot");
}

#[test]
fn unreadable_progress_does_not_consume_the_snapshot() {
    let h = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let opened = goal::open(h.path(), "s", "wish", repo.path().to_str()).unwrap();
    let store = axiom::orch::store_for_goal(h.path(), &opened).unwrap();
    let journal = store.join("events.jsonl");
    fs::create_dir_all(&journal).unwrap();
    let status = || call(h.path(), false, ORCH, json!({"args":["status"]}));
    denied(status(), "read engine progress");
    assert!(fs::read_dir(h.path().join("goals")).unwrap().all(|entry| !entry.unwrap().file_name().to_string_lossy().starts_with(".poll-")), "an unreadable journal must not record a snapshot");
    fs::remove_dir(journal).unwrap();
    assert!(status().is_null(), "first snapshot is allowed after the journal is readable");
    denied(status(), "poll");
}

#[test]
fn background_command_without_wakeup_denied() {
    let h = session();
    for input in [json!({"command":"git status","run_in_background":true}), json!({"command":"git status &"})] {
        denied(call(h.path(), true, "Bash", input), "wake-up");
    }
}

#[test]
fn dispatcher_sed_on_store_brief_denied() {
    let h = session();
    for command in ["sed -i s/old/new/ orchestrate/demo/briefs/a.md", "cat > orchestrate/demo/briefs/a.md <<EOF\nnew\nEOF"] {
        denied(call(h.path(), true, "Bash", json!({"command":command})), "read-only Bash");
    }
    assert!(call(h.path(), true, "Bash", json!({"command":"git status --short"})).is_null());
}

#[test]
fn dispatcher_edit_of_project_file_denied() {
    let h = session();
    for (tool,key) in [("Write","file_path"),("Edit","file_path"),("NotebookEdit","notebook_path")] {
        let mut input = json!({});
        input[key] = json!("../project/file");
        denied(call(h.path(), true, tool, input), "briefs");
    }
}

#[test]
fn dispatcher_can_use_the_own_brief_tool_but_not_another_store() {
    let h = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let opened = goal::open(h.path(), "s", "wish", repo.path().to_str()).unwrap();
    goal::set_mode(h.path(), "s", "change").unwrap();
    let store = axiom::base::wish_store(h.path(), opened.project.as_deref().unwrap(), opened.wish_id.as_deref()).unwrap();
    let call_write = |path| call(h.path(), true, "Write", json!({"file_path":path,"content":"GOAL one observable outcome"}));
    assert!(call_write(store.join("briefs/unit.md")).is_null(), "own brief is writable");
    denied(call_write(h.path().join("orchestrate/unrelated/briefs/unit.md")), "briefs");
}

#[test]
fn direct_write_to_store_and_decision_log_denied() {
    let h = session();
    for path in ["orchestrate/demo/modules.md", "orchestrate/demo/w-123/decisions.tsv"] {
        denied(call(h.path(), false, "Edit", json!({"file_path":path})), "through orch");
    }
}

#[test]
fn dispatcher_force_push_denied_without_approval() {
    let h = session();
    denied(call(h.path(), true, "Bash", json!({"command":"git push --force-with-lease origin topic"})), "approval");
}

#[test]
fn approach_question_refused_with_prototype_route() {
    let h = session();
    denied(call(h.path(), false, "AskUserQuestion", json!({"class":"approach","questions":[{}]})), "prototype");
    assert!(!goal::load(h.path(), "s").unwrap().unwrap().asked);
}

#[test]
fn hook_module_under_800_lines() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hook/mod.rs");
    let lines = fs::read_to_string(path).unwrap().lines().count();
    assert!(lines < 800, "hook/mod.rs must stay under 800 lines: {lines}");
}

fn installed_registry(plugin: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(plugin.join("registry/gates.json")).unwrap()).unwrap()
}

const BATCH_PROMPT: &str = "skills/wish/BATCH.md";

fn shipped_prompt(path: &str) -> bool {
    path == "DISPATCH.md"
        || path == BATCH_PROMPT
        || (path.ends_with(".md") && (path.starts_with("agents/") || path.starts_with("roles/")))
        || (path.starts_with("skills/") && path.ends_with("/SKILL.md"))
}

fn registry_entries(registry: &Value) -> &[Value] {
    assert_eq!(registry["version"], 1, "unsupported gate registry version");
    registry["entries"].as_array().expect("registry entries")
}

fn prompt_cap_rows(registry: &Value) -> impl Iterator<Item = &Value> {
    registry_entries(registry)
        .iter()
        .filter(|row| row["kind"] == "prompt_cap" && row["asserts"]["quantity"] == "prompt_bytes")
}

fn check_prompt_caps(plugin: &Path, registry: &Value) -> Result<(), String> {
    let expected: BTreeSet<_> = axiom::engine::FILES
        .iter()
        .map(|(path, _)| *path)
        .filter(|path| shipped_prompt(path))
        .collect();
    let mut checked = BTreeSet::new();
    for row in prompt_cap_rows(registry) {
        let [scope] = row["scope"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
        else {
            return Err(format!("invalid cap scope: {}", row["id"]));
        };
        let path = scope
            .as_str()
            .and_then(|s| s.strip_prefix("engine/"))
            .filter(|path| expected.contains(path))
            .ok_or_else(|| format!("cap names an uninstalled prompt: {scope}"))?;
        let cap = row["value"]
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|_| row["asserts"]["bound"] == "max")
            .ok_or_else(|| format!("invalid cap: engine/{path}"))?;
        if !checked.insert(path) {
            return Err(format!("duplicate cap: engine/{path}"));
        }
        let bytes = fs::read_to_string(plugin.join(path))
            .map_err(|e| format!("unreadable prompt: engine/{path}: {e}"))?
            .replace("\r\n", "\n")
            .len();
        if bytes > cap {
            return Err(format!(
                "prompt exceeds cap: engine/{path}: {bytes} LF bytes, cap {cap}"
            ));
        }
    }
    if let Some(path) = expected.difference(&checked).next() {
        return Err(format!("missing cap: engine/{path}"));
    }
    Ok(())
}

fn words(text: &str) -> String {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn check_prompt_rules(path: &str, prompt: &str, registry: &Value) -> Result<(), String> {
    let sentences: Vec<_> = prompt
        .split(['.', '!', '?', ';'])
        .map(|sentence| format!(" {} ", words(sentence)))
        .collect();
    for row in registry_entries(registry)
        .iter()
        .filter(|row| row["kind"] == "rule")
    {
        let error = |detail: &str| format!("{path}: {}: {detail}", row["id"]);
        if row["level"] == "prose" {
            if !row["failure_example"]
                .as_str()
                .is_some_and(|example| !example.trim().is_empty())
            {
                return Err(error("missing failure_example"));
            }
            continue;
        }
        let enforcer = &row["enforced_by"];
        if !enforcer["file"]
            .as_str()
            .is_some_and(|file| !file.is_empty() && !file.ends_with(".md"))
            || enforcer["test"]
                .as_str()
                .and_then(|test| test.rsplit_once("::"))
                .is_none_or(|(file, test)| file.is_empty() || test.is_empty())
        {
            return Err(error("missing code enforcer and test"));
        }
        let assertion = &row["asserts"];
        let phrases = if let Some(text) = assertion.as_str() {
            vec![text.to_owned()]
        } else if let (Some(before), Some(after)) =
            (assertion["before"].as_str(), assertion["after"].as_str())
        {
            let mut phrases = vec![
                format!("{before} before {after}"),
                format!("{after} after {before}"),
            ];
            if assertion["workflow"] == "lock_order" {
                for article in ["", "the "] {
                    phrases.extend([
                        format!("{before} lock before {article}{after} lock"),
                        format!("{after} lock after {article}{before} lock"),
                        format!("{after} lock only after {article}{before} lock"),
                    ]);
                }
            }
            phrases
        } else if let (Some(fact), Some(required)) =
            (assertion["fact"].as_str(), assertion["requires"].as_bool())
        {
            if required {
                vec![fact.to_owned()]
            } else {
                vec![
                    format!("no {fact}"),
                    format!("never {fact}"),
                    format!("do not {fact}"),
                ]
            }
        } else if let (Some(quantity), Some(bound), Some(value)) = (
            assertion["quantity"].as_str(),
            assertion["bound"].as_str(),
            row["value"].as_number(),
        ) {
            let term = match bound {
                "min" => "at least",
                "max" => "at most",
                "exact" => "exactly",
                _ => return Err(error("unknown quantity bound")),
            };
            vec![format!("{term} {value} {quantity}")]
        } else {
            return Err(error("unknown rule assertion"));
        };
        for phrase in phrases {
            let phrase = words(&phrase);
            if phrase.is_empty() {
                return Err(error("empty rule assertion"));
            }
            let phrase = format!(" {phrase} ");
            if sentences.iter().any(|sentence| sentence.contains(&phrase)) {
                return Err(error("prompt duplicates a code-enforced rule"));
            }
        }
    }
    Ok(())
}

fn add_batch_cap_fixture(registry: &mut Value, bytes: usize) {
    registry["entries"].as_array_mut().unwrap().push(json!({
        "id": "prompt.wish-batch", "kind": "prompt_cap",
        "asserts": {"quantity": "prompt_bytes", "bound": "max"},
        "scope": [format!("engine/{BATCH_PROMPT}")], "value": bytes
    }));
}

#[test]
fn registered_prompt_caps_fail_closed() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let mut original = installed_registry(&plugin);
    let batch_scope = json!([format!("engine/{BATCH_PROMPT}")]);
    if !prompt_cap_rows(&original).any(|row| row["scope"] == batch_scope) {
        let batch = fs::read_to_string(plugin.join(BATCH_PROMPT)).unwrap();
        add_batch_cap_fixture(&mut original, batch.replace("\r\n", "\n").len());
    }
    assert_eq!(
        check_prompt_caps(&plugin, &original),
        Ok(()),
        "installed prompts must satisfy their registered caps"
    );

    let mut registry = original.clone();
    let rows = registry["entries"].as_array_mut().unwrap();
    let index = rows
        .iter()
        .position(|row| row["id"] == "prompt.dispatch")
        .unwrap();
    let dispatch = rows[index].clone();
    rows[index]["value"] = json!(1);
    assert!(
        check_prompt_caps(&plugin, &registry)
            .is_err_and(|e| e.contains("exceeds cap: engine/DISPATCH.md")),
        "a registered one-byte cap must reject the installed prompt"
    );

    for (replacement, message) in [(None, "missing cap"), (Some(json!(-1)), "invalid cap")] {
        let mut registry = original.clone();
        let rows = registry["entries"].as_array_mut().unwrap();
        if let Some(value) = replacement {
            rows[index]["value"] = value;
        } else {
            rows.remove(index);
        }
        assert!(
            check_prompt_caps(&plugin, &registry)
                .is_err_and(|e| e.contains(message) && e.contains("engine/DISPATCH.md")),
            "registry must reject {message}"
        );
    }
    let mut duplicate = original.clone();
    duplicate["entries"].as_array_mut().unwrap().push(dispatch);
    assert!(
        check_prompt_caps(&plugin, &duplicate)
            .is_err_and(|e| e.contains("duplicate cap") && e.contains("engine/DISPATCH.md")),
        "two rows must not define the same cap"
    );

    fs::remove_file(plugin.join("DISPATCH.md")).unwrap();
    assert!(
        check_prompt_caps(&plugin, &original)
            .is_err_and(|e| e.contains("unreadable prompt: engine/DISPATCH.md")),
        "unreadable installed prompts must fail the gate"
    );
}

#[test]
fn registered_batch_cap_is_required_and_enforced() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let mut registry = installed_registry(&plugin);
    let rows = registry["entries"].as_array_mut().unwrap();
    rows.retain(|row| row["scope"] != json!(["engine/skills/wish/BATCH.md"]));
    assert_eq!(
        check_prompt_caps(&plugin, &registry),
        Err("missing cap: engine/skills/wish/BATCH.md".into()),
        "the installed batch prompt must require its own registry cap"
    );

    let batch = plugin.join(BATCH_PROMPT);
    let prompt = fs::read_to_string(&batch).unwrap().replace("\r\n", "\n");
    add_batch_cap_fixture(&mut registry, prompt.len());
    assert_eq!(check_prompt_caps(&plugin, &registry), Ok(()));
    fs::write(batch, format!("{prompt}x")).unwrap();
    assert!(
        check_prompt_caps(&plugin, &registry)
            .is_err_and(|e| e.contains("exceeds cap: engine/skills/wish/BATCH.md")),
        "the batch cap must reject one excess LF byte"
    );
}

#[test]
fn prompt_restating_code_enforced_rule_fails() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let registry = installed_registry(&plugin);
    for &(path, _) in axiom::engine::FILES {
        if shipped_prompt(path) {
            let prompt = fs::read_to_string(plugin.join(path)).unwrap();
            assert_eq!(
                check_prompt_rules(&format!("engine/{path}"), &prompt, &registry),
                Ok(())
            );
        }
    }
    let path = "engine/DISPATCH.md";
    assert!(
        check_prompt_rules(path, "Lock the `store`\r\nbefore `claims`.", &registry)
            .is_err_and(|e| e.contains(path) && e.contains("rule.lock-order")),
        "must detect a restatement of the installed lock-order rule"
    );
    for wording in [
        "Acquire the store lock before the claims lock.",
        "Acquire the claims lock only after the store lock.",
    ] {
        assert!(
            check_prompt_rules(path, wording, &registry)
                .is_err_and(|e| e.contains(path) && e.contains("rule.lock-order")),
            "must detect lock-order restatements with lock nouns: {wording}"
        );
    }
    assert_eq!(
        check_prompt_rules(
            path,
            "Summarize store updates. Before continuing, inspect claims. Describe the store lock before describing the claims lock.",
            &registry
        ),
        Ok(()),
        "unrelated instructions must remain allowed"
    );

    let mut registry = registry;
    let row = registry["entries"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == "rule.lock-order")
        .unwrap();
    row["asserts"] = json!("Summarize an ambiguous change");
    row["level"] = json!("prose");
    row["failure_example"] = json!("Naming a conclusion before describing the uncertainty");
    let instruction = "Summarize an ambiguous change.";
    assert_eq!(
        check_prompt_rules(path, instruction, &registry),
        Ok(()),
        "judgment rules with examples may appear in prompts"
    );
    let row = registry["entries"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["id"] == "rule.lock-order")
        .unwrap();
    row.as_object_mut().unwrap().remove("failure_example");
    assert!(
        check_prompt_rules(path, instruction, &registry)
            .is_err_and(|e| e.contains("failure_example")),
        "judgment rules must supply a failure example"
    );
}

#[test]
fn prompt_wording_pins_with_expected_string_bindings_are_refused() {
    let source = r#"
        const PROMPT: &str = include_str!("../engine/DISPATCH.md");
        const EXPECTED: &str = "the expected text";
        #[test]
        fn local_string() {
            let expected: &str = "the expected text";
            let alias = expected;
            assert_eq!(PROMPT, alias);
        }
        #[test]
        fn string_constant() { assert!(EXPECTED != PROMPT); }
        #[test]
        fn shadowed_string() {
            let expected = "the expected text";
            let expected = generate_expected_contract();
            assert_eq!(PROMPT, expected);
        }
        #[test]
        fn ordinary_literal() {
            let expected = "ok";
            assert_eq!(run_workflow(), expected);
        }
    "#;
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    assert_eq!(
        prompt_wording_tests(source, &installed_registry(&plugin)),
        ["local_string", "string_constant"],
        "an expected string stored in a binding must still count as a wording pin"
    );
}

#[test]
fn batch_prompt_wording_pins_are_refused_in_isolation() {
    let source = r#"
        #[test]
        fn batch_only() {
            let batch = fs::read_to_string(root.join("skills/wish/BATCH.md")).unwrap();
            assert!(batch.contains("pinned wording"));
        }
    "#;
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    assert_eq!(
        prompt_wording_tests(source, &installed_registry(&plugin)),
        ["batch_only"],
        "a wording test that only reads the installed batch prompt must be detected"
    );
}

#[test]
fn indirect_prompt_wording_assertions_are_refused() {
    let source = r#"
        use axiom::engine::FILES as ASSETS;
        fn prompt() -> &'static str { ASSETS.iter().find(|row| row.0 == "DISPATCH.md").unwrap().1 }
        const WISH: &str = include_str!("../engine/skills/wish/SKILL.md");
        #[test]
        fn direct_include() { assert!(include_str!("../engine/DISPATCH.md").contains("pinned words")); }
        #[test]
        fn embedded_alias() { let text = prompt(); assert!(text.contains("pinned words")); }
        #[test]
        fn included_const() { let pinned = WISH.starts_with("pinned words"); assert!(pinned); }
        #[test]
        fn equality() { assert_eq!(WISH, "pinned prompt"); }
        #[test]
        fn derived_line() {
            let step = WISH.lines().find(|line| line.starts_with("6. ")).unwrap();
            assert!(step.contains("pinned words"));
        }
        #[test]
        fn match_count() {
            let count = WISH.matches("pinned words").count();
            assert_eq!(count, 1);
        }
        #[test]
        fn direct_match_count() { assert_eq!(WISH.matches("pinned words").count(), 1); }
        #[test]
        fn joined_read() {
            let wish = fs::read_to_string(root.join("skills/wish/SKILL.md")).unwrap();
            assert!(!wish.contains("obsolete words"));
        }
        #[test]
        fn direct_read() {
            let text = std::fs::read_to_string("engine/DISPATCH.md").unwrap();
            assert!(text.contains("pinned words"));
        }
        #[test]
        fn path_alias() {
            let asset = "agents\\dispatcher.md";
            let path = root.join(asset);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains("pinned words"));
        }
        fn missing_phrase<'a>(text: &str, phrase: &'a str) -> Option<&'a str> {
            (!text.contains(phrase)).then_some(phrase)
        }
        #[test]
        fn tuple_table() {
            let cases = [("skills/wish/BATCH.md", "batch words"), ("agents/dispatcher.md", "dispatch words")];
            for (asset, phrase) in cases {
                let text = fs::read_to_string(root.join(asset)).unwrap();
                assert_eq!(missing_phrase(&text, phrase), None);
                assert_eq!(missing_phrase(&text.replace(phrase, ""), phrase), Some(phrase));
            }
        }
        #[test]
        fn typed_path_and_text() {
            let path: &str = "agents/dispatcher.md";
            let text: String = fs::read_to_string(root.join(path)).unwrap();
            assert!(text.contains("pinned words"));
        }
        #[test]
        fn borrowed_tuple_table() {
            let cases: &[(&str, &str)] = &[("agents/dispatcher.md", "dispatch words")];
            for &(asset, phrase) in cases {
                let text = fs::read_to_string(root.join(asset)).unwrap();
                assert!(text.contains(phrase));
            }
        }
        #[test]
        fn shadowed_prompt() {
            let data = WISH;
            for (data, label) in [("artifacts/run.log", "artifacts/")] {
                assert!(data.contains(label));
            }
        }
        #[test]
        fn non_prompt_table_field() {
            for (label, asset) in [("agents/dispatcher.md", "artifacts/run.log")] {
                let text = fs::read_to_string(root.join(asset)).unwrap();
                assert!(text.contains(label));
            }
        }
        #[test]
        fn prompt_path_label() {
            assert!(invoke("agents/dispatcher.md").contains("error reason"));
        }
        #[test]
        fn ordinary_contract() { assert!(invoke().contains("error reason")); }
        #[test]
        fn size_budget() { assert!(WISH.replace("\r\n", "\n").len() < 8072); }
        #[test]
        fn line_count() { assert_eq!(WISH.lines().count(), 50); }
        #[test]
        fn tool_list() {
            let tools = parse_tools(WISH);
            assert!(tools.contains(&"Read"));
        }
        #[test]
        fn non_prompt_asset() { assert!(include_str!("../engine/registry/gates.json").contains("version")); }
    "#;
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let pins = prompt_wording_tests(source, &installed_registry(&plugin));
    assert_eq!(
        pins,
        [
            "direct_include",
            "embedded_alias",
            "included_const",
            "equality",
            "derived_line",
            "match_count",
            "direct_match_count",
            "joined_read",
            "direct_read",
            "path_alias",
            "tuple_table",
            "typed_path_and_text",
            "borrowed_tuple_table",
        ],
        "must detect indirect wording pins without flagging behavior or size checks"
    );
}

fn prompt_wording_tests(source: &str, registry: &Value) -> Vec<String> {
    let registered: Vec<_> = prompt_cap_rows(registry)
        .flat_map(|row| row["scope"].as_array().expect("prompt_cap scope"))
        .map(|entry| entry.as_str().expect("prompt_cap path"))
        .chain([BATCH_PROMPT])
        .collect();
    let source = syn::parse_file(source).expect("Rust test source");
    wording_tests_in(&source.items, &registered, PromptBindings::default())
}

fn wording_tests_in(
    items: &[syn::Item],
    paths: &[&str],
    mut bindings: PromptBindings,
) -> Vec<String> {
    use syn::{visit::Visit, Item};

    for item in items {
        if let Item::Use(item) = item {
            collect_assets_imports(&item.tree, false, &mut bindings.text);
        }
    }
    loop {
        let before = (bindings.text.len(), bindings.paths.len(), bindings.strings.len());
        for item in items {
            let mut refs = PromptRefs::new(paths, &bindings);
            let (name, expr) = match item {
                Item::Const(item) => (&item.ident, &item.expr),
                Item::Static(item) => (&item.ident, &item.expr),
                Item::Fn(item)
                    if !item.attrs.iter().any(|attr| attr.path().is_ident("test"))
                        && returns_text(&item.sig.output) =>
                {
                    refs.visit_block(&item.block);
                    if refs.found {
                        bindings.text.insert(item.sig.ident.to_string());
                    }
                    continue;
                }
                _ => continue,
            };
            refs.visit_expr(expr);
            let fields = refs.path_fields(expr);
            if refs.found {
                bindings.text.insert(name.to_string());
            }
            if !fields.is_empty() {
                bindings.paths.insert(name.to_string(), fields);
            }
            if bindings.string_literal(expr) {
                bindings.strings.insert(name.to_string());
            }
        }
        if (bindings.text.len(), bindings.paths.len(), bindings.strings.len()) == before {
            break;
        }
    }
    let helpers = wording_helpers(items, paths);

    let mut pins = Vec::new();
    for item in items {
        match item {
            Item::Fn(test) if test.attrs.iter().any(|attr| attr.path().is_ident("test")) => {
                let mut assertions = PromptAssertions {
                    paths,
                    bindings: bindings.clone(),
                    helpers: &helpers,
                    prose: false,
                    other: false,
                };
                assertions.visit_block(&test.block);
                if assertions.prose && !assertions.other {
                    pins.push(test.sig.ident.to_string());
                }
            }
            Item::Mod(module) => {
                if let Some((_, items)) = &module.content {
                    pins.extend(
                        wording_tests_in(items, paths, bindings.clone())
                            .into_iter()
                            .map(|test| format!("{}::{test}", module.ident)),
                    );
                }
            }
            _ => {}
        }
    }
    pins
}

fn wording_helpers(items: &[syn::Item], paths: &[&str]) -> BTreeMap<String, Vec<usize>> {
    let mut helpers = BTreeMap::new();
    let no_helpers = BTreeMap::new();
    for item in items {
        let syn::Item::Fn(function) = item else { continue };
        let [syn::Stmt::Expr(body, None)] = function.block.stmts.as_slice() else { continue };
        let returns_bool = matches!(&function.sig.output, syn::ReturnType::Type(_, ty)
            if matches!(ty.as_ref(), syn::Type::Path(path) if path.path.is_ident("bool")));
        let returns_match = matches!(body, syn::Expr::MethodCall(call)
            if call.method == "then_some" || call.method == "then");
        if !returns_bool && !returns_match {
            continue;
        }
        for (index, arg) in function.sig.inputs.iter().enumerate() {
            let syn::FnArg::Typed(arg) = arg else { continue };
            let syn::Pat::Ident(name) = arg.pat.as_ref() else { continue };
            let mut bindings = PromptBindings::default();
            bindings.text.insert(name.ident.to_string());
            let probe = PromptAssertions {
                paths,
                bindings,
                helpers: &no_helpers,
                prose: false,
                other: false,
            };
            if probe.wording(body) {
                helpers.entry(function.sig.ident.to_string()).or_insert_with(Vec::new).push(index);
            }
        }
    }
    helpers
}

fn returns_text(output: &syn::ReturnType) -> bool {
    let syn::ReturnType::Type(_, ty) = output else {
        return false;
    };
    let ty = match ty.as_ref() {
        syn::Type::Reference(reference) => reference.elem.as_ref(),
        ty => ty,
    };
    matches!(ty, syn::Type::Path(path) if path.path.segments.last()
        .is_some_and(|part| part.ident == "str" || part.ident == "String"))
}

fn collect_assets_imports(tree: &syn::UseTree, in_engine: bool, names: &mut BTreeSet<String>) {
    use syn::UseTree::*;
    match tree {
        Path(path) => collect_assets_imports(&path.tree, path.ident == "engine", names),
        Group(group) => {
            for item in &group.items {
                collect_assets_imports(item, in_engine, names);
            }
        }
        Name(name) if in_engine && name.ident == "FILES" => {
            names.insert(name.ident.to_string());
        }
        Rename(name) if in_engine && name.ident == "FILES" => {
            names.insert(name.rename.to_string());
        }
        _ => {}
    }
}

type PathFields = BTreeSet<Vec<usize>>;

fn path_field(fields: &PathFields, index: usize) -> PathFields {
    fields.iter().filter_map(|field| {
        let (&first, rest) = field.split_first()?;
        (first == index).then(|| rest.to_vec())
    }).collect()
}

#[derive(Clone, Default)]
struct PromptBindings {
    text: BTreeSet<String>,
    predicates: BTreeSet<String>,
    strings: BTreeSet<String>,
    paths: BTreeMap<String, PathFields>,
}

impl PromptBindings {
    fn string_literal(&self, expr: &syn::Expr) -> bool {
        use syn::{Expr, Lit};
        match expr {
            Expr::Lit(expr) => matches!(expr.lit, Lit::Str(_)),
            Expr::Path(expr) => expr.path.get_ident().is_some_and(|id| self.strings.contains(&id.to_string())),
            Expr::Paren(expr) => self.string_literal(&expr.expr),
            Expr::Group(expr) => self.string_literal(&expr.expr),
            Expr::Reference(expr) => self.string_literal(&expr.expr),
            _ => false,
        }
    }

    fn bind_pattern(&mut self, pat: &syn::Pat, fields: PathFields) {
        match pat {
            syn::Pat::Ident(binding) => {
                let name = binding.ident.to_string();
                self.text.remove(&name);
                self.predicates.remove(&name);
                self.strings.remove(&name);
                if fields.is_empty() {
                    self.paths.remove(&name);
                } else {
                    self.paths.insert(name, fields);
                }
            }
            syn::Pat::Tuple(tuple) => {
                for (index, item) in tuple.elems.iter().enumerate() {
                    self.bind_pattern(item, path_field(&fields, index));
                }
            }
            syn::Pat::Reference(reference) => self.bind_pattern(&reference.pat, fields),
            syn::Pat::Type(typed) => self.bind_pattern(&typed.pat, fields),
            _ => {}
        }
    }
}

struct PromptRefs<'a> {
    paths: &'a [&'a str],
    bindings: &'a PromptBindings,
    found: bool,
}

impl<'a> PromptRefs<'a> {
    fn new(paths: &'a [&'a str], bindings: &'a PromptBindings) -> Self {
        Self {
            paths,
            bindings,
            found: false,
        }
    }

    fn registered(&self, path: &str) -> bool {
        let path = path.replace('\\', "/");
        self.paths.iter().any(|registered| {
            [*registered, registered.trim_start_matches("engine/")]
                .into_iter()
                .any(|suffix| {
                    path == suffix || path.strip_suffix(suffix).is_some_and(|prefix| prefix.ends_with('/'))
                })
        })
    }

    fn path_fields(&self, expr: &syn::Expr) -> PathFields {
        use syn::{Expr, Lit, Member};
        match expr {
            Expr::Lit(expr) if matches!(&expr.lit, Lit::Str(path) if self.registered(&path.value())) => {
                BTreeSet::from([Vec::new()])
            }
            Expr::Path(expr) => expr.path.segments.last()
                .and_then(|name| self.bindings.paths.get(&name.ident.to_string()))
                .cloned().unwrap_or_default(),
            Expr::Array(array) => array.elems.iter().flat_map(|value| self.path_fields(value)).collect(),
            Expr::Tuple(tuple) => tuple.elems.iter().enumerate().flat_map(|(index, value)| {
                self.path_fields(value).into_iter().map(move |field| {
                    std::iter::once(index).chain(field).collect()
                })
            }).collect(),
            Expr::Field(expr) => match &expr.member {
                Member::Unnamed(index) => path_field(&self.path_fields(&expr.base), index.index as usize),
                Member::Named(_) => PathFields::new(),
            },
            Expr::MethodCall(call) if call.method == "join" => {
                call.args.first().map(|arg| self.path_fields(arg)).unwrap_or_default()
            }
            Expr::MethodCall(call) if matches!(
                call.method.to_string().as_str(), "iter" | "into_iter" | "copied" | "as_path" | "to_path_buf"
            ) => self.path_fields(&call.receiver),
            Expr::Call(call) if matches!(call.func.as_ref(), Expr::Path(function)
                if function.path.segments.iter().rev().nth(1).is_some_and(|s| s.ident == "Path" || s.ident == "PathBuf")
                    && function.path.segments.last().is_some_and(|s| s.ident == "new" || s.ident == "from")) =>
            {
                call.args.first().map(|arg| self.path_fields(arg)).unwrap_or_default()
            }
            Expr::Reference(expr) => self.path_fields(&expr.expr),
            Expr::Paren(expr) => self.path_fields(&expr.expr),
            Expr::Group(expr) => self.path_fields(&expr.expr),
            _ => PathFields::new(),
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for PromptRefs<'_> {
    fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
        if let Some(last) = expr.path.segments.last() {
            self.found |= self.bindings.text.contains(&last.ident.to_string())
                || (last.ident == "FILES"
                    && expr
                        .path
                        .segments
                        .iter()
                        .rev()
                        .nth(1)
                        .is_some_and(|part| part.ident == "engine"));
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if matches!(call.func.as_ref(), syn::Expr::Path(path)
            if path.path.segments.last().is_some_and(|part| part.ident == "read_to_string" || part.ident == "read"))
        {
            self.found |= call.args.first().is_some_and(|arg| self.path_fields(arg).contains(&[][..]));
        }
        self.visit_expr(&call.func);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method != "len" {
            self.visit_expr(&call.receiver);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if mac.path.is_ident("include_str") {
            self.found |= mac
                .parse_body::<syn::LitStr>()
                .is_ok_and(|path| self.registered(&path.value()));
        } else if mac.path.is_ident("format") {
            use syn::parse::Parser;
            let Ok(args) = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
                .parse2(mac.tokens.clone()) else { return };
            if let Some(syn::Expr::Lit(lit)) = args.first() {
                if let syn::Lit::Str(format) = &lit.lit {
                    let template = format.value().replace("{{", "").replace("}}", "");
                    self.found |= self.bindings.text.iter().any(|name| {
                        template.contains(&format!("{{{name}}}"))
                            || template.contains(&format!("{{{name}:"))
                    });
                }
            }
            for arg in args.iter().skip(1) {
                self.visit_expr(arg);
            }
        }
    }
}

struct PromptAssertions<'a> {
    paths: &'a [&'a str],
    bindings: PromptBindings,
    helpers: &'a BTreeMap<String, Vec<usize>>,
    prose: bool,
    other: bool,
}

impl PromptAssertions<'_> {
    fn prompt_ref(&self, expr: &syn::Expr) -> bool {
        use syn::visit::Visit;
        let mut refs = PromptRefs::new(self.paths, &self.bindings);
        refs.visit_expr(expr);
        refs.found
    }

    fn wording(&self, expr: &syn::Expr) -> bool {
        use syn::{BinOp, Expr, UnOp};
        match expr {
            Expr::Path(path) => path
                .path
                .get_ident()
                .is_some_and(|id| self.bindings.predicates.contains(&id.to_string())),
            Expr::Paren(expr) => self.wording(&expr.expr),
            Expr::Group(expr) => self.wording(&expr.expr),
            Expr::Closure(expr) => self.wording(&expr.body),
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Path(function) => function.path.segments.last()
                    .and_then(|name| self.helpers.get(&name.ident.to_string()))
                    .is_some_and(|indices| indices.iter().any(|&index| {
                        call.args.iter().nth(index).is_some_and(|arg| self.prompt_ref(arg))
                    })),
                _ => false,
            },
            Expr::Unary(expr) if matches!(expr.op, UnOp::Not(_)) => self.wording(&expr.expr),
            Expr::Binary(expr)
                if matches!(expr.op, BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_)) =>
            {
                self.wording_comparison(&expr.left, &expr.right)
            }
            Expr::Binary(expr) if matches!(expr.op, BinOp::And(_) | BinOp::Or(_)) => {
                self.wording(&expr.left) && self.wording(&expr.right)
            }
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "contains"
                        | "starts_with"
                        | "ends_with"
                        | "find"
                        | "rfind"
                        | "matches"
                        | "eq"
                        | "eq_ignore_ascii_case"
                ) =>
            {
                self.prompt_ref(&call.receiver)
            }
            Expr::MethodCall(call) if call.method == "any" || call.method == "all" => {
                call.args.iter().any(|arg| self.wording(arg))
            }
            Expr::MethodCall(call) => self.wording(&call.receiver),
            _ => false,
        }
    }

    fn wording_comparison(&self, left: &syn::Expr, right: &syn::Expr) -> bool {
        self.wording(left)
            || self.wording(right)
            || (self.prompt_ref(left) && self.bindings.string_literal(right))
            || (self.prompt_ref(right) && self.bindings.string_literal(left))
    }
}

impl<'ast> syn::visit::Visit<'ast> for PromptAssertions<'_> {
    fn visit_block(&mut self, block: &'ast syn::Block) {
        let outside = self.bindings.clone();
        syn::visit::visit_block(self, block);
        self.bindings = outside;
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast syn::ExprForLoop) {
        self.visit_expr(&expr.expr);
        let outside = self.bindings.clone();
        let fields = PromptRefs::new(self.paths, &self.bindings).path_fields(&expr.expr);
        self.bindings.bind_pattern(&expr.pat, fields);
        self.visit_block(&expr.body);
        self.bindings = outside;
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        syn::visit::visit_local(self, local);
        let (fields, wording, text, string) = local
            .init
            .as_ref()
            .map(|init| {
                (
                    PromptRefs::new(self.paths, &self.bindings).path_fields(&init.expr),
                    self.wording(&init.expr),
                    self.prompt_ref(&init.expr),
                    self.bindings.string_literal(&init.expr),
                )
            })
            .unwrap_or_default();
        self.bindings.bind_pattern(&local.pat, fields);
        let pattern = match &local.pat {
            syn::Pat::Type(typed) => typed.pat.as_ref(),
            pattern => pattern,
        };
        if let syn::Pat::Ident(binding) = pattern {
            let name = binding.ident.to_string();
            if string && binding.mutability.is_none() {
                self.bindings.strings.insert(name.clone());
            }
            if wording {
                self.bindings.predicates.insert(name.clone());
            }
            if text {
                self.bindings.text.insert(name);
            }
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        use syn::parse::Parser;
        let Some(name) = mac.path.segments.last().map(|part| part.ident.to_string()) else {
            return;
        };
        if !matches!(name.as_str(), "assert" | "assert_eq" | "assert_ne") {
            return;
        }
        let arguments = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
            .parse2(mac.tokens.clone())
            .expect("Rust assertion arguments");
        let mut arguments = arguments.iter();
        let first = arguments.next().expect("assertion predicate");
        let prose = if name == "assert" {
            self.wording(first)
        } else {
            self.wording_comparison(first, arguments.next().expect("assertion comparison"))
        };
        self.prose |= prose;
        self.other |= !prose;
    }
}

#[test]
fn every_prompt_under_cap() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    assert_eq!(
        check_prompt_caps(&plugin, &installed_registry(&plugin)),
        Ok(())
    );
}

#[test]
fn dispatcher_prompt_carries_contract_block() {
    let h = session();
    let out = call(h.path(), false, "Agent", json!({"subagent_type":"chronos:dispatcher","prompt":"Decide next action."}));
    assert_eq!(out["permissionDecision"], "allow");
    let prompt = out["updatedInput"]["prompt"].as_str().unwrap();
    assert!(prompt.starts_with("<chronos-contract>\n"));
    assert!(prompt.ends_with("</chronos-contract>\n\nDecide next action."));
}

#[test]
fn agent_without_contract_denied() {
    let h = session();
    denied(call(h.path(), false, "Agent", json!({"subagent_type":"chronos:architect","prompt":" "})), "contract");
}

#[test]
fn no_new_prompt_text_only_assertions() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let registry = installed_registry(&plugin);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let pins = new_prompt_wording_pins(&root, &registry);
    assert!(pins.is_empty(), "test tree pins prompt wording in {pins:?}");
}

fn new_prompt_wording_pins(root: &Path, registry: &Value) -> BTreeSet<String> {
    let mut pins = BTreeSet::new();
    let mut directories = vec![root.to_path_buf()];
    while let Some(dir) = directories.pop() {
        for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|suffix| suffix == "rs") {
                let source = fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
                let suite = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                pins.extend(
                    prompt_wording_tests(&source, registry)
                        .into_iter()
                        .map(|test| format!("{suite}::{test}")),
                );
            }
        }
    }
    for existing in EXISTING_WORDING_TESTS {
        pins.remove(*existing);
    }
    pins
}

#[test]
fn whole_test_tree_is_checked_for_prompt_wording() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let root = home.path().join("tests");
    fs::create_dir_all(root.join("support")).unwrap();
    let source = r#"
        #[test]
        fn pin() { assert!(include_str!("../../engine/DISPATCH.md").contains("pinned words")); }
    "#;
    fs::write(root.join("outside_accept.rs"), source).unwrap();
    fs::write(root.join("support/nested.rs"), format!("mod checks {{ {source} }}")).unwrap();
    fs::write(root.join("support/fixture.txt"), source).unwrap();
    let existing = source.replace("fn pin()", "fn empty_memory_and_module_outcomes_are_forwarded()");
    fs::write(root.join("wish_flow.rs"), format!("{existing}\n{source}")).unwrap();
    assert_eq!(
        new_prompt_wording_pins(&root, &installed_registry(&plugin)),
        BTreeSet::from([
            "outside_accept.rs::pin".into(),
            "support/nested.rs::checks::pin".into(),
            "wish_flow.rs::pin".into(),
        ]),
        "must discover Rust wording pins outside the ACCEPT binaries, including nested paths"
    );
}

#[test]
fn agent_push_to_integration_ref_denied() {
    use axiom::engine::approvals::{self, Action, Origin};
    const WISH: &str = "w-1234567890123-abcdef";
    let git = |dir: &Path, args: &[&str]| {
        let out = axiom::base::proc::cmd("git").current_dir(dir)
            .args(["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false"])
            .args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let store = home.join("orchestrate/project").join(WISH);
    let repo = tmp.path().join("repo");
    let remote = tmp.path().join("remote.git");
    fs::create_dir_all(&store).unwrap();
    fs::create_dir_all(&repo).unwrap();
    git(tmp.path(), &["init", "--bare", "-b", "main", &remote.to_string_lossy()]);
    git(&repo, &["init", "-b", "main"]);
    fs::write(repo.join("base"), "initial").unwrap();
    git(&repo, &["add", "base"]);
    git(&repo, &["commit", "-m", "initial"]);
    git(&repo, &["remote", "add", "origin", &remote.to_string_lossy()]);
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t\nb\tm\tpending\t\t\t\t\n").unwrap();
    fs::write(store.join("modules.md"), "## m\nPURPOSE input\nPATHS new\nDEPENDS none\nCONTRACT fixture\nACCEPT new `true`\n").unwrap();
    let writer = axiom::orch::worktrees::writer_for_with(&store, &repo, "a", &|_, _| Ok(())).unwrap();
    let cwd = writer.path.to_string_lossy().into_owned();
    let push = |refspec: &str| Action { command: "git".into(), args: vec!["push".into(), "origin".into(), refspec.into()], cwd: cwd.clone() };
    let approved = |action: Action| {
        let req = approvals::request(&store, action, "push", Origin::Person)?;
        approvals::reply(&home, &store, &req.id, true, &req.digest, WISH, None, Origin::Person)?;
        approvals::execute(&store, &req.id)
    };
    let remote_has = |reference: &str| {
        axiom::base::proc::cmd("git").current_dir(&remote).args(["rev-parse", "--verify", "--quiet", reference])
            .output().unwrap().status.success()
    };
    let own = format!("refs/heads/w/{WISH}/a");
    let unapproved = approvals::request(&store, push(&format!("HEAD:{own}")), "push", Origin::Model).unwrap();
    assert!(
        matches!(approvals::execute(&store, &unapproved.id), Err(e) if e.kind == "not_approved"),
        "a push still needs a person's approval"
    );
    let landed = approved(push(&format!("HEAD:{own}")));
    assert!(
        matches!(&landed, Ok(done) if done.exit_code == 0) && remote_has(&own),
        "a managed writer may push its assigned branch: {landed:?}"
    );
    for target in [format!("HEAD:refs/heads/integration/{WISH}"), format!("HEAD:integration/{WISH}"), format!("HEAD:refs/heads/w/{WISH}/b")] {
        let outcome = approved(push(&target));
        assert!(
            matches!(&outcome, Err(e) if e.kind == "push_target"),
            "a managed writer must not push {target}: {outcome:?}"
        );
    }
    assert!(!remote_has(&format!("refs/heads/integration/{WISH}")), "integration only advances through the merge queue");
    assert!(!remote_has(&format!("refs/heads/w/{WISH}/b")), "a writer must not move another writer's branch");
    axiom::orch::worktrees::release_writer(&store, &repo, "a").unwrap();
}

const PUSH_WISH: &str = "w-1234567890123-abcdef";

struct PushFixture {
    _tmp: tempfile::TempDir,
    home: std::path::PathBuf,
    store: std::path::PathBuf,
    repo: std::path::PathBuf,
    remote: std::path::PathBuf,
    writer: std::path::PathBuf,
}

fn push_git(dir: &Path, args: &[&str]) -> String {
    let out = axiom::base::proc::cmd("git").current_dir(dir)
        .args(["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn push_fixture() -> PushFixture {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let store = home.join("orchestrate/project").join(PUSH_WISH);
    let repo = tmp.path().join("repo");
    let remote = tmp.path().join("remote.git");
    fs::create_dir_all(&store).unwrap();
    fs::create_dir_all(&repo).unwrap();
    push_git(tmp.path(), &["init", "--bare", "-b", "main", &remote.to_string_lossy()]);
    push_git(&repo, &["init", "-b", "main"]);
    fs::write(repo.join("base"), "initial").unwrap();
    push_git(&repo, &["add", "base"]);
    push_git(&repo, &["commit", "-m", "initial"]);
    push_git(&repo, &["remote", "add", "origin", &remote.to_string_lossy()]);
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t\nb\tm\tpending\t\t\t\t\n").unwrap();
    fs::write(store.join("modules.md"), "## m\nPURPOSE input\nPATHS new\nDEPENDS none\nCONTRACT fixture\nACCEPT new `true`\n").unwrap();
    let writer = axiom::orch::worktrees::writer_for_with(&store, &repo, "a", &|_, _| Ok(())).unwrap().path;
    PushFixture { _tmp: tmp, home, store, repo, remote, writer }
}

impl PushFixture {
    fn action(&self, cwd: &Path, args: &[&str]) -> axiom::engine::approvals::Action {
        axiom::engine::approvals::Action {
            command: "git".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: cwd.to_string_lossy().into_owned(),
        }
    }

    fn request(&self, cwd: &Path, args: &[&str]) -> axiom::base::Res<axiom::engine::approvals::Requested> {
        axiom::engine::approvals::request(&self.store, self.action(cwd, args), "push", axiom::engine::approvals::Origin::Person)
    }

    fn approve(&self, req: &axiom::engine::approvals::Requested) {
        use axiom::engine::approvals::{reply, Origin};
        reply(&self.home, &self.store, &req.id, true, &req.digest, PUSH_WISH, None, Origin::Person).unwrap();
    }

    fn approved(&self, cwd: &Path, args: &[&str]) -> axiom::base::Res<axiom::engine::approvals::Executed> {
        let req = self.request(cwd, args)?;
        self.approve(&req);
        axiom::engine::approvals::execute(&self.store, &req.id)
    }

    fn remote_refs(&self, prefix: &str) -> String {
        push_git(&self.remote, &["for-each-ref", "--format=%(refname) %(objectname)", prefix])
    }
}

#[test]
fn push_target_checks_the_ref_git_will_update() {
    let f = push_fixture();
    let integration = format!("integration/{PUSH_WISH}");
    let refused = |outcome: &axiom::base::Res<axiom::engine::approvals::Executed>| matches!(outcome, Err(e) if e.kind == "push_target");
    assert!(
        f.request(&f.repo, &["push", "origin", "HEAD:refs/heads/feature"]).is_ok(),
        "an outside checkout may still push a named non-integration branch"
    );
    push_git(&f.repo, &["rev-parse", "--verify", &format!("refs/heads/{integration}")]);
    for args in [["push", "--branches", "origin"], ["push", "--al", "origin"]] {
        let outcome = f.approved(&f.repo, &args);
        assert!(refused(&outcome), "git {args:?} pushes every branch, including {integration}: {outcome:?}");
    }
    for args in [
        &["-c", "remote.origin.push=refs/heads/*:refs/heads/integration/*", "push", "origin", "main"][..],
        &["push", "--receive-pack=git-receive-pack", "origin", "HEAD:refs/heads/feature"][..],
        &["push", "--recurse-submodules=on-demand", "origin", "HEAD:refs/heads/feature"][..],
        &["push", "--mir", "origin"][..],
    ] {
        let outcome = f.approved(&f.repo, args);
        assert!(refused(&outcome), "the check cannot name what git {args:?} updates: {outcome:?}");
    }
    assert_eq!(f.remote_refs("refs/heads/integration"), "", "an all-branch push moved an integration ref");

    push_git(&f.repo, &["config", "push.default", "upstream"]);
    push_git(&f.repo, &["config", "branch.main.remote", "origin"]);
    push_git(&f.repo, &["config", "branch.main.merge", &format!("refs/heads/{integration}")]);
    for args in [&["push", "origin"][..], &["push", "origin", "main"][..]] {
        let outcome = f.approved(&f.repo, args);
        assert!(refused(&outcome), "with push.default=upstream git {args:?} updates the upstream {integration}: {outcome:?}");
    }
    assert_eq!(f.remote_refs("refs/heads/integration"), "", "an upstream-mapped push moved an integration ref");
    push_git(&f.repo, &["config", "--unset", "push.default"]);
    push_git(&f.repo, &["config", "--remove-section", "branch.main"]);

    let pending = f.request(&f.repo, &["push", "origin", "main"]).expect("an unmapped source-only push names its own ref");
    f.approve(&pending);
    push_git(&f.repo, &["config", "remote.origin.push", "refs/heads/*:refs/heads/integration/*"]);
    let outcome = axiom::engine::approvals::execute(&f.store, &pending.id);
    assert!(
        matches!(&outcome, Err(e) if e.kind == "push_target"),
        "remote.origin.push added after the request rewrites main to refs/heads/integration/main; execute must check again: {outcome:?}"
    );
    for (cwd, source) in [(&f.repo, "main".to_owned()), (&f.writer, format!("w/{PUSH_WISH}/a"))] {
        let outcome = f.request(cwd, &["push", "origin", &source]);
        assert!(
            matches!(&outcome, Err(e) if e.kind == "push_target"),
            "remote.origin.push rewrites the destination of {source}: {outcome:?}"
        );
    }
    assert_eq!(f.remote_refs("refs/heads/integration"), "", "a remote.*.push mapping moved an integration ref");
    push_git(&f.repo, &["config", "--unset", "remote.origin.push"]);

    let base = push_git(&f.repo, &["rev-parse", "HEAD"]);
    push_git(&f.repo, &["push", "origin", "HEAD:refs/heads/main"]);
    push_git(&f.remote, &["update-ref", &format!("refs/heads/{integration}"), &base]);
    fs::write(f.repo.join("base"), "moved").unwrap();
    push_git(&f.repo, &["commit", "-am", "moved"]);
    let outcome = f.approved(&f.repo, &["push", "origin", &format!("HEAD:heads/{integration}")]);
    assert!(refused(&outcome), "git resolves heads/{integration} to the existing remote refs/heads/{integration}: {outcome:?}");
    assert_eq!(
        f.remote_refs("refs/heads/integration"),
        format!("refs/heads/{integration} {base}"),
        "a short destination moved the integration ref"
    );
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn managed_writer_session_identity_gates_approval_requests() {
    let f = push_fixture();
    let request = |session: &Path, cwd: &Path, refspec: &str| {
        let event = json!({"hook_event_name":"PreToolUse","session_id":"s","cwd":session,
            "tool_name":"mcp__plugin_chronos_bridge__approval",
            "tool_input":{"project":"project","op":"request","reason":"push",
                "action":{"command":["git","push","origin",refspec],"cwd":cwd}}});
        hook::handle(&event, Some(&f.home), false).unwrap_or_default()["hookSpecificOutput"].clone()
    };
    let own = format!("HEAD:refs/heads/w/{PUSH_WISH}/a");
    let allowed = request(&f.writer, &f.writer, &own);
    assert_ne!(allowed["permissionDecision"], "deny", "a managed writer may request a push of its assigned branch: {allowed}");
    fs::create_dir_all(f.writer.join("sub")).unwrap();
    let cases = [
        (f.writer.clone(), f.repo.clone(), format!("HEAD:refs/heads/w/{PUSH_WISH}/b")),
        (f.writer.clone(), f.repo.clone(), "HEAD:refs/heads/feature".to_owned()),
        (f.writer.join("sub"), f.repo.clone(), "HEAD:refs/heads/feature".to_owned()),
        (f.writer.clone(), f.writer.clone(), format!("HEAD:refs/heads/integration/{PUSH_WISH}")),
    ];
    for (session, cwd, refspec) in cases {
        let out = request(&session, &cwd, &refspec);
        assert_eq!(
            out["permissionDecision"], "deny",
            "a managed writer session in {} must not request {refspec} from {}: {out}", session.display(), cwd.display()
        );
    }
    let outside = request(&f.repo, &f.repo, "HEAD:refs/heads/feature");
    assert_ne!(outside["permissionDecision"], "deny", "an outside session keeps the general approval path: {outside}");
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn push_check_pins_the_settings_that_widen_a_push() {
    let f = push_fixture();
    let integration = format!("refs/heads/integration/{PUSH_WISH}");
    let base = push_git(&f.repo, &["rev-parse", "HEAD"]);
    push_git(&f.repo, &["push", "origin", "HEAD:refs/heads/main"]);
    push_git(&f.remote, &["update-ref", &integration, &base]);
    push_git(&f.repo, &["tag", "-a", "-m", "release", "v1"]);

    push_git(&f.repo, &["config", "remote.origin.mirror", "true"]);
    let mirrored = f.approved(&f.repo, &["push", "origin", "--tags"]);
    assert_eq!(
        f.remote_refs(&integration), format!("{integration} {base}"),
        "remote.origin.mirror=true turns git push --tags into a mirror push that deletes {integration}: {mirrored:?}"
    );
    push_git(&f.repo, &["config", "--unset", "remote.origin.mirror"]);
    push_git(&f.remote, &["update-ref", "-d", "refs/tags/v1"]);
    let pending = f.request(&f.repo, &["push", "origin", "--tags"]).expect("an outside --tags push names only tags");
    f.approve(&pending);
    push_git(&f.repo, &["config", "remote.origin.mirror", "true"]);
    let late = axiom::engine::approvals::execute(&f.store, &pending.id);
    assert_eq!(
        f.remote_refs(&integration), format!("{integration} {base}"),
        "remote.origin.mirror=true set after the request must not reach the executed push: {late:?}"
    );
    push_git(&f.repo, &["config", "--unset", "remote.origin.mirror"]);
    push_git(&f.remote, &["update-ref", "-d", "refs/tags/v1"]);
    let inline = f.approved(&f.repo, &["-c", "remote.origin.mirror=true", "push", "origin", "--tags"]);
    assert_eq!(
        f.remote_refs(&integration), format!("{integration} {base}"),
        "a -c remote.origin.mirror=true before push must not outrank the pinned setting: {inline:?}"
    );
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn push_check_pins_follow_tags_for_a_writer() {
    let f = push_fixture();
    push_git(&f.repo, &["tag", "-a", "-m", "release", "v1"]);
    push_git(&f.repo, &["config", "push.followTags", "true"]);
    let own = format!("refs/heads/w/{PUSH_WISH}/a");
    let pushed = f.approved(&f.writer, &["push", "origin", &format!("HEAD:{own}")]);
    assert_eq!(
        f.remote_refs("refs/tags"), "",
        "push.followTags=true adds v1 to a writer push that may update only {own}: {pushed:?}"
    );
    assert!(
        matches!(&pushed, Ok(done) if done.exit_code == 0) && !f.remote_refs(&own).is_empty(),
        "the writer's own branch still lands under the pinned settings: {pushed:?}"
    );
    push_git(&f.repo, &["config", "--unset", "push.followTags"]);
    let inline = f.approved(&f.writer, &["-c", "push.followTags=true", "push", "origin", &format!("+HEAD:{own}")]);
    assert_eq!(f.remote_refs("refs/tags"), "", "a -c push.followTags=true before push must not outrank the pinned setting: {inline:?}");
    fs::write(f.writer.join("base"), "writer").unwrap();
    push_git(&f.writer, &["commit", "-am", "writer"]);
    let head = push_git(&f.writer, &["rev-parse", "HEAD"]);
    let source_only = f.approved(&f.writer, &["push", "origin", &format!("+w/{PUSH_WISH}/a")]);
    assert_eq!(
        f.remote_refs(&own), format!("{own} {head}"),
        "a source-only writer refspec runs pinned to {own}:{own}: {source_only:?}"
    );
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn push_check_refuses_any_unexpected_ref_in_the_dry_run() {
    let f = push_fixture();
    let fake = f._tmp.path().join("fake-git");
    fs::create_dir_all(&fake).unwrap();
    let git = fake.join("git.cmd");
    fs::write(&git, "@echo off\r\necho %* | findstr /C:\"--dry-run\" >nul\r\nif errorlevel 1 (\r\n  echo ran> \"%~dp0executed\"\r\n  exit /b 0\r\n)\r\ntype \"%~dp0porcelain.txt\"\r\nset /p code=<\"%~dp0code.txt\"\r\nexit /b %code%\r\n").unwrap();
    let dry_run = |lines: &[&str], code: i32| {
        let mut text = String::from("To fake\r\n");
        for line in lines {
            text.push_str(line);
            text.push_str("\r\n");
        }
        text.push_str("Done\r\n");
        fs::write(fake.join("porcelain.txt"), text).unwrap();
        fs::write(fake.join("code.txt"), code.to_string()).unwrap();
    };
    let executed = fake.join("executed");
    let action = |cwd: &Path, refspec: &str| axiom::engine::approvals::Action {
        command: git.to_string_lossy().into_owned(),
        args: vec!["push".into(), "origin".into(), refspec.into()],
        cwd: cwd.to_string_lossy().into_owned(),
    };
    let request = |cwd: &Path, refspec: &str| {
        axiom::engine::approvals::request(&f.store, action(cwd, refspec), "push", axiom::engine::approvals::Origin::Person)
    };
    let own = format!("refs/heads/w/{PUSH_WISH}/a");
    let own_line = format!("*\trefs/heads/w/{PUSH_WISH}/a:{own}\t[new branch]");
    let integration_line = format!("*\trefs/heads/main:refs/heads/integration/{PUSH_WISH}\t[new branch]");

    dry_run(&[&own_line], 0);
    let control = request(&f.writer, &format!("HEAD:{own}")).expect("a dry run that updates only the writer's branch is allowed");
    f.approve(&control);
    let ran = axiom::engine::approvals::execute(&f.store, &control.id);
    assert!(matches!(&ran, Ok(done) if done.exit_code == 0) && executed.is_file(), "the approved push runs the action's git: {ran:?}");
    fs::remove_file(&executed).unwrap();

    let refusals: [(&Path, String, Vec<String>, i32, &str); 5] = [
        (&f.repo, "HEAD:refs/heads/feature".into(), vec!["*\tHEAD:refs/heads/feature\t[new branch]".into(), integration_line.clone()], 0, "an integration ref"),
        (&f.writer, format!("HEAD:{own}"), vec![own_line.clone(), "*\trefs/tags/v9:refs/tags/v9\t[new tag]".into()], 0, "a tag next to the writer's branch"),
        (&f.writer, format!("HEAD:{own}"), vec![format!("-\t:{own}\t[deleted]")], 0, "a delete of the writer's branch"),
        (&f.writer, format!("HEAD:{own}"), vec![], 0, "no ref at all for the writer"),
        (&f.repo, "HEAD:refs/heads/feature".into(), vec!["*\tHEAD:refs/heads/feature\t[new branch]".into()], 128, "a failed dry run"),
    ];
    for (cwd, refspec, lines, code, what) in refusals {
        dry_run(&lines.iter().map(String::as_str).collect::<Vec<_>>(), code);
        let outcome = request(cwd, &refspec);
        assert!(
            matches!(&outcome, Err(e) if e.kind == "push_target"),
            "the push check must refuse {what} in the dry-run update set of git push origin {refspec}: {outcome:?}"
        );
    }

    dry_run(&["*\tHEAD:refs/heads/feature\t[new branch]"], 0);
    let pending = request(&f.repo, "HEAD:refs/heads/feature").expect("a dry run that updates feature is allowed");
    f.approve(&pending);
    dry_run(&["*\tHEAD:refs/heads/feature\t[new branch]", &integration_line], 0);
    let late = axiom::engine::approvals::execute(&f.store, &pending.id);
    assert!(
        matches!(&late, Err(e) if e.kind == "push_target") && !executed.exists(),
        "execute must dry-run again and refuse an update set that gained an integration ref: {late:?}"
    );

    dry_run(&[&own_line, "*\trefs/tags/v9:refs/tags/v9\t[new tag]"], 0);
    let event = json!({"hook_event_name":"PreToolUse","session_id":"s","cwd":&f.writer,
        "tool_name":"mcp__plugin_chronos_bridge__approval",
        "tool_input":{"project":"project","op":"request","reason":"push",
            "action":{"command":[git.to_string_lossy(),"push","origin",format!("HEAD:{own}")],"cwd":&f.writer}}});
    let out = hook::handle(&event, Some(&f.home), false).unwrap_or_default()["hookSpecificOutput"].clone();
    assert_eq!(out["permissionDecision"], "deny", "the hook runs the same dry-run check as the approval entry: {out}");
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn push_check_dry_run_skips_the_pre_push_hook_until_the_approved_push() {
    let f = push_fixture();
    let log = f._tmp.path().join("pre-push.log");
    let hooks = std::path::PathBuf::from(push_git(&f.repo, &["rev-parse", "--path-format=absolute", "--git-common-dir"])).join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    let log_path = log.to_string_lossy().replace('\\', "/");
    fs::write(hooks.join("pre-push"), format!("#!/bin/sh\ncat >/dev/null\necho \"$1\" >> '{log_path}'\n")).unwrap();
    let runs = || fs::read_to_string(&log).map(|text| text.lines().count()).unwrap_or(0);
    let own = format!("refs/heads/w/{PUSH_WISH}/a");

    for (cwd, refspec) in [(&f.repo, "HEAD:refs/heads/feature".to_owned()), (&f.writer, format!("HEAD:{own}"))] {
        let before = runs();
        let event = json!({"hook_event_name":"PreToolUse","session_id":"s","cwd":cwd,
            "tool_name":"mcp__plugin_chronos_bridge__approval",
            "tool_input":{"project":"project","op":"request","reason":"push",
                "action":{"command":["git","push","origin",&refspec],"cwd":cwd}}});
        let checked = hook::handle(&event, Some(&f.home), false).unwrap_or_default()["hookSpecificOutput"].clone();
        assert_ne!(checked["permissionDecision"], "deny", "the hook allows git push origin {refspec}: {checked}");
        let pending = f.request(cwd, &["push", "origin", &refspec]).expect("the push is requested");
        assert_eq!(runs(), before, "the dry-run check before approval must not run the pre-push hook for git push origin {refspec}");
        f.approve(&pending);
        let done = axiom::engine::approvals::execute(&f.store, &pending.id);
        assert!(matches!(&done, Ok(done) if done.exit_code == 0), "the approved push runs: {done:?}");
        assert_eq!(runs(), before + 1, "the approved push runs the pre-push hook exactly once for git push origin {refspec}: {done:?}");
    }
    let before = runs();
    let pending = f.request(&f.repo, &["push", "--verify", "origin", "HEAD:refs/heads/verified"]).expect("the push is requested");
    assert_eq!(runs(), before, "a --verify in the request must not turn the hook back on for the dry-run check");
    f.approve(&pending);
    let done = axiom::engine::approvals::execute(&f.store, &pending.id);
    assert_eq!(runs(), before + 1, "the approved --verify push runs the pre-push hook exactly once: {done:?}");
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}

#[test]
fn push_check_uses_the_only_remote_before_origin() {
    let f = push_fixture();
    push_git(&f.repo, &["remote", "rename", "origin", "up"]);
    push_git(&f.repo, &["tag", "-a", "-m", "release", "v1"]);
    assert_eq!(push_git(&f.repo, &["remote"]), "up");
    let dry_run = push_git(&f.repo, &["push", "--dry-run", "--porcelain", "--tags"]);
    assert!(dry_run.contains("refs/tags/v1:refs/tags/v1"), "{dry_run}");

    let pushed = f.approved(&f.repo, &["push", "--tags"]);
    assert!(
        matches!(&pushed, Ok(done) if done.exit_code == 0)
            && f.remote_refs("refs/tags").starts_with("refs/tags/v1 "),
        "approved git push --tags must update the only remote, up: {pushed:?}"
    );
}

#[test]
fn push_check_resolves_the_remote_git_would_choose() {
    let f = push_fixture();
    let integration = format!("refs/heads/integration/{PUSH_WISH}");
    let base = push_git(&f.repo, &["rev-parse", "HEAD"]);
    push_git(&f.repo, &["tag", "-a", "-m", "release", "v1"]);
    let up = f._tmp.path().join("up.git");
    push_git(f._tmp.path(), &["init", "--bare", "-b", "main", &up.to_string_lossy()]);
    push_git(&f.repo, &["remote", "add", "up", &up.to_string_lossy()]);
    push_git(&f.repo, &["push", "up", "HEAD:refs/heads/main"]);
    push_git(&up, &["update-ref", &integration, &base]);
    let tags = |dir: &Path| push_git(dir, &["for-each-ref", "--format=%(refname)", "refs/tags"]);

    for args in [&["push", "--tags"][..], &["push", "--repo=origin", "--tags"], &["push", "--repo", "origin", "--tags"]] {
        let pushed = f.approved(&f.repo, args);
        assert!(
            matches!(&pushed, Ok(done) if done.exit_code == 0) && tags(&f.remote) == "refs/tags/v1",
            "git {args:?} pushes v1 to origin, the remote git chooses: {pushed:?}"
        );
        push_git(&f.remote, &["update-ref", "-d", "refs/tags/v1"]);
    }

    push_git(&f.repo, &["config", "remote.up.mirror", "true"]);
    let layers: [&[(&str, &str)]; 3] = [
        &[("branch.main.remote", "up")],
        &[("branch.main.remote", "origin"), ("remote.pushDefault", "up")],
        &[("branch.main.remote", "origin"), ("remote.pushDefault", "origin"), ("branch.main.pushRemote", "up")],
    ];
    for layer in layers {
        for (key, value) in layer {
            push_git(&f.repo, &["config", key, value]);
        }
        let pushed = f.approved(&f.repo, &["push", "--tags"]);
        assert!(
            matches!(&pushed, Ok(done) if done.exit_code == 0) && tags(&up) == "refs/tags/v1" && tags(&f.remote).is_empty(),
            "with {layer:?} git push --tags goes to up: {pushed:?}"
        );
        assert_eq!(
            push_git(&up, &["for-each-ref", "--format=%(refname) %(objectname)", &integration]), format!("{integration} {base}"),
            "the mirror pin applies to up, the resolved remote, so {integration} survives with {layer:?}"
        );
        push_git(&up, &["update-ref", "-d", "refs/tags/v1"]);
        for (key, _) in layer {
            let _ = axiom::base::proc::cmd("git").current_dir(&f.repo).args(["config", "--unset", key]).output();
        }
    }

    push_git(&f.repo, &["checkout", "--detach"]);
    push_git(&f.repo, &["config", "branch.main.pushRemote", "up"]);
    let detached = f.approved(&f.repo, &["push", "--tags"]);
    assert!(
        matches!(&detached, Ok(done) if done.exit_code == 0) && tags(&f.remote) == "refs/tags/v1" && tags(&up).is_empty(),
        "a detached HEAD has no branch settings, so git push --tags goes to origin: {detached:?}"
    );
    push_git(&f.repo, &["checkout", "main"]);
    push_git(&f.repo, &["config", "--unset", "branch.main.pushRemote"]);
    push_git(&f.repo, &["config", "remote.pushDefault", "a=b"]);
    let unresolved = f.request(&f.repo, &["push", "--tags"]);
    assert!(
        matches!(&unresolved, Err(e) if e.kind == "push_target"),
        "a remote that cannot be pinned is refused: {unresolved:?}"
    );
    axiom::orch::worktrees::release_writer(&f.store, &f.repo, "a").unwrap();
}
