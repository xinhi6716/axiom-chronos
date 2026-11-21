use axiom::{goal, hook};
use serde_json::{json, Value};
use std::{path::Path, fs};

const ORCH: &str = "mcp__plugin_chronos_bridge__orch";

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
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let wish = goal::open(home.path(), "s", "wish", repo.path().to_str()).unwrap();
    let store = axiom::orch::store_for_goal(home.path(), &wish).unwrap();
    let path = store.join("modules.md");
    let role = Some("chronos:architect");
    let map = "## sample\nPURPOSE sample\nPATHS src/\nDEPENDS none\nCONTRACT sample\nACCEPT test, `echo validate`\nFULL TEST echo suite\n";
    let write = || call_as(home.path(), role, "Write", json!({"file_path":path,"content":map}));
    denied(write(), "through orch");
    goal::set_mode(home.path(), "s", "change").unwrap();
    let out = write();
    assert!(out.is_null(), "architect must be able to publish the active change map: {out}");
    let init = axiom::orch::run(&store, &["init".into()], false, false);
    assert_eq!(init.exit_code, 0, "fixture store must initialize: {}", init.stderr);
    fs::write(&path, map).unwrap();
    fs::create_dir(repo.path().join("src")).unwrap();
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

fn check_prompt_caps(_plugin: &Path, _registry: &Value) -> Result<(), String> {
    Err("not_implemented: registered caps".into())
}

fn check_prompt_rules(_path: &str, _prompt: &str, _registry: &Value) -> Result<(), String> {
    Err("not_implemented: registered rules".into())
}

#[test]
fn registered_prompt_caps_fail_closed() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let original = installed_registry(&plugin);
    assert_eq!(check_prompt_caps(&plugin, &original), Ok(()), "installed prompts must satisfy their registered caps");

    let mut registry = original.clone();
    let rows = registry["entries"].as_array_mut().unwrap();
    let index = rows.iter().position(|row| row["id"] == "prompt.dispatch").unwrap();
    let dispatch = rows[index].clone();
    rows[index]["value"] = json!(1);
    assert!(check_prompt_caps(&plugin, &registry).is_err_and(|e| e.contains("exceeds cap: engine/DISPATCH.md")), "a registered one-byte cap must reject the installed prompt");

    for (replacement, message) in [(None, "missing cap"), (Some(json!(-1)), "invalid cap")] {
        let mut registry = original.clone();
        let rows = registry["entries"].as_array_mut().unwrap();
        if let Some(value) = replacement {
            rows[index]["value"] = value;
        } else {
            rows.remove(index);
        }
        assert!(check_prompt_caps(&plugin, &registry).is_err_and(|e| e.contains(message) && e.contains("engine/DISPATCH.md")), "registry must reject {message}");
    }
    let mut duplicate = original.clone();
    duplicate["entries"].as_array_mut().unwrap().push(dispatch);
    assert!(check_prompt_caps(&plugin, &duplicate).is_err_and(|e| e.contains("duplicate cap") && e.contains("engine/DISPATCH.md")), "two rows must not define the same cap");

    fs::remove_file(plugin.join("DISPATCH.md")).unwrap();
    assert!(check_prompt_caps(&plugin, &original).is_err_and(|e| e.contains("unreadable prompt: engine/DISPATCH.md")), "unreadable installed prompts must fail the gate");
}

#[test]
fn prompt_restating_code_enforced_rule_fails() {
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let registry = installed_registry(&plugin);
    let path = "engine/DISPATCH.md";
    assert!(check_prompt_rules(path, "Lock the `store`\r\nbefore `claims`.", &registry)
        .is_err_and(|e| e.contains(path) && e.contains("rule.lock-order")), "must detect a restatement of the installed lock-order rule");
    assert_eq!(check_prompt_rules(path, "Summarize store updates. Before continuing, inspect claims.", &registry), Ok(()), "unrelated instructions must remain allowed");

    let mut registry = registry;
    let row = registry["entries"].as_array_mut().unwrap().iter_mut().find(|r| r["id"] == "rule.lock-order").unwrap();
    row["asserts"] = json!("Summarize an ambiguous change");
    row["level"] = json!("prose");
    row["failure_example"] = json!("Naming a conclusion before describing the uncertainty");
    let instruction = "Summarize an ambiguous change.";
    assert_eq!(check_prompt_rules(path, instruction, &registry), Ok(()), "judgment rules with examples may appear in prompts");
    let row = registry["entries"].as_array_mut().unwrap().iter_mut().find(|r| r["id"] == "rule.lock-order").unwrap();
    row.as_object_mut().unwrap().remove("failure_example");
    assert!(check_prompt_rules(path, instruction, &registry).is_err_and(|e| e.contains("failure_example")), "judgment rules must supply a failure example");
}

#[test]
fn indirect_prompt_wording_assertions_are_refused() {
    let source = r#"
        use axiom::engine::FILES;
        fn prompt() -> &'static str { FILES.iter().find(|row| row.0 == "DISPATCH.md").unwrap().1 }
        const WISH: &str = include_str!("../engine/skills/wish/SKILL.md");
        #[test]
        fn embedded_alias() { let text = prompt(); assert!(text.contains("pinned words")); }
        #[test]
        fn included_const() { let pinned = WISH.starts_with("pinned words"); assert!(pinned); }
        #[test]
        fn ordinary_contract() { assert!(invoke().contains("error reason")); }
        #[test]
        fn size_budget() { assert!(WISH.replace("\r\n", "\n").len() < 8072); }
    "#;
    let home = tempfile::tempdir().unwrap();
    let plugin = axiom::engine::plugin_dir(home.path()).unwrap();
    let pins = prompt_wording_tests(source, &installed_registry(&plugin));
    assert_eq!(pins, ["embedded_alias", "included_const"], "must detect indirect wording pins without flagging behavior or size checks");
}

fn prompt_wording_tests(_source: &str, _registry: &Value) -> Vec<String> {
    Vec::new()
}

#[test]
fn every_prompt_under_cap() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = fs::read_to_string(root.join("tests/fixtures/pstack_prompt_caps.json"));
    assert!(data.is_ok(), "per-prompt cap fixture missing");
    let mut caps: std::collections::BTreeMap<String, usize> = serde_json::from_str(&data.unwrap()).unwrap();
    for &(path, text) in axiom::engine::FILES {
        if path == "DISPATCH.md" || (path.ends_with(".md") && (path.starts_with("agents/") || path.starts_with("roles/")))
            || (path.starts_with("skills/") && path.ends_with("/SKILL.md")) {
            let cap = caps.remove(path).unwrap_or_else(|| panic!("missing cap for {path}"));
            assert!(text.replace("\r\n", "\n").len() <= cap, "prompt exceeds cap: {path}");
        }
    }
    assert!(caps.is_empty(), "caps name uninstalled prompts: {caps:?}");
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

const PROMPT_SUITES: &[&str] = &[
    include_str!("engine_text.rs"),
    include_str!("phase11_prompts.rs"),
    include_str!("phase7_prompts.rs"),
    include_str!("prompt_size.rs"),
];

fn literal_prompt_pins(source: &str) -> usize {
    use syn::visit::Visit;

    #[derive(Default)]
    struct Pins(usize);
    impl<'ast> Visit<'ast> for Pins {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            if !item.attrs.iter().any(|attr| attr.path().is_ident("test")) {
                return;
            }
            let mut includes = PromptIncludes(false);
            includes.visit_block(&item.block);
            self.0 += usize::from(includes.0);
        }
    }
    struct PromptIncludes(bool);
    impl<'ast> Visit<'ast> for PromptIncludes {
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            if mac.path.is_ident("include_str") {
                if let Ok(path) = mac.parse_body::<syn::LitStr>() {
                    let path = path.value();
                    self.0 |= path.contains("/engine/") && path.ends_with(".md");
                }
            }
        }
    }
    let mut pins = Pins::default();
    pins.visit_file(&syn::parse_file(source).unwrap());
    pins.0
}

#[test]
fn no_new_prompt_text_only_assertions() {
    let pinned = r#"
        #[test]
        fn wording() { let prompt = include_str!("../engine/DISPATCH.md"); assert!(prompt.contains("wording")); }
    "#;
    assert_eq!(literal_prompt_pins(pinned), 1, "negative control must catch an inline prompt include");
    for suite in PROMPT_SUITES {
        assert_eq!(literal_prompt_pins(suite), 0, "prompt suites must not test literal included prompts");
    }
}
