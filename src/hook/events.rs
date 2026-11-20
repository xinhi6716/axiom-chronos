use super::*;

fn wish_text(prompt: &str) -> Option<&str> {
    static WISH: OnceLock<regex::Regex> = OnceLock::new();
    let re = WISH.get_or_init(|| regex::Regex::new(r"(?s)^\s*/chronos:wish\b(.*)").unwrap());
    re.captures(prompt)
        .map(|c| c.get(1).map_or("", |m| m.as_str()))
}

pub fn handle(event: &Value, home: Option<&Path>, headless: bool) -> Option<Value> {
    let kind = event.get("hook_event_name")?.as_str()?;
    let session = event
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    match kind {
        "UserPromptSubmit" => {
            let home = home?;
            let prompt = event.get("prompt").and_then(Value::as_str).unwrap_or("");
            if let Some(wish) = wish_text(prompt) {
                let cwd = event.get("cwd").and_then(Value::as_str);
                let g = match goal::load(home, session).ok()? {
                    Some(g) if matches!(g.status.as_str(), "active" | "waiting") => g,
                    _ => goal::open(home, session, wish.trim(), cwd).ok()?,
                };
                let mut text = format!("Chronos goal {session} is open for this wish. Program slug: {}. Reply in the language of the wish.", g.project.as_deref().unwrap_or("project"));
                if headless {
                    text.push_str(" This run is headless: ask the user nothing.");
                }
                match crate::graph::launch::inject_once(home, &g) {
                    Ok(Some(packet)) => { text.push('\n'); text.push_str(&packet.text); }
                    Ok(None) => {}
                    Err(e) => { text.push_str("\nlaunch context unavailable: "); text.push_str(&e.message.replace(['\r', '\n'], " ")); }
                }
                context(text)
            } else {
                let id = match crate::engine::interjections::submit(home, session, prompt) {
                    Ok(Some((id, _))) => id,
                    // Older goals can lack a project and therefore have no event store.
                    Err(_) if goal::load(home, session).ok().flatten().is_some_and(|g| store_of_goal(home, &g).is_none()) => {
                        let g = goal::interject(home, session, prompt).ok()??;
                        format!("ij-{}", g.interjection_counter)
                    }
                    _ => return None,
                };
                context(format!("This message amends Chronos goal {session}. The user's words take precedence over the plan. Classify interjection {id} with the bridge goal tool as amend, answer or stop; other options are replan and pause_batch."))
            }
        }
        "SessionStart" => {
            if event.get("source").and_then(Value::as_str) != Some("compact") {
                return None;
            }
            let home = home?;
            let g = goal::load(home, session).ok()??;
            if !matches!(g.status.as_str(), "active" | "waiting") {
                return None;
            }
            let module = agent_module(home, &g, &Value::Null, event);
            let text = recall(home, &g, module.as_deref())
                .unwrap_or_else(|| "No work state is recorded yet.\n".into());
            let mut text = format!(
                "Context was compacted. Chronos goal {session} is {}; its work state, from the engine:\n{text}",
                g.status
            );
            if context::in_dispatcher(event) {
                if let Some(anchor) = store_of_goal(home, &g)
                    .filter(|store| store.is_dir())
                    .and_then(|store| {
                        let (boundary, marker) = pending_compaction(&store, event)?;
                        compaction_anchor(&store, &boundary, &marker, module.as_deref())
                    })
                    .flatten()
                {
                    text.push('\n');
                    text.push_str(&anchor);
                }
            }
            Some(
                json!({"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":text}}),
            )
        }
        "Stop" => {
            let home = home?;
            let g = goal::load(home, session).ok()??;
            if g.status != "active" || (g.interjection.is_none() && agent_running(event)) {
                return None;
            }
            match goal::progress::block_stop(home, session) {
                Ok(true) => {
                    Some(json!({"decision":"block", "reason":stop_reason_in(home, session, &g)}))
                }
                Ok(false) => None,
                Err(e) => {
                    eprintln!("Chronos Stop progress guard: {e}");
                    None
                }
            }
        }
        "PreToolUse" => {
            let tool = event.get("tool_name").and_then(Value::as_str).unwrap_or("");
            let previously_routed = matches!(
                tool,
                "Write"
                    | "Edit"
                    | "NotebookEdit"
                    | "Bash"
                    | "PowerShell"
                    | "Read"
                    | "AskUserQuestion"
                    | "Agent"
                    | "Task"
                    | CODEX
                    | GOAL
            );
            let agent = event.get("agent_id").is_some();
            let input = event.get("tool_input").unwrap_or(&Value::Null);
            let subagent = input.get("subagent_type").and_then(Value::as_str);
            // The CLI accepts a string and runs the agent in the foreground, so a batch waits for
            // its slowest dispatcher. Any other non-boolean is refused the same way.
            if matches!(tool, "Agent" | "Task") {
                match input.get("run_in_background") {
                    Some(Value::String(_)) => return deny("run_in_background must be the JSON boolean true (no quotes); the string runs the agent in the foreground. Send the call again with the boolean."),
                    Some(v) if !v.is_boolean() => return deny("run_in_background must be the JSON boolean true or false. Send the call again with the boolean."),
                    _ => {}
                }
            }
            if matches!(tool, "Agent" | "Task") {
                if let Some((name, role, store)) = subagent.and_then(|name| {
                    let role = crate::engine::budgets::role_for_agent(name)?;
                    let home = home?;
                    let goal = goal::load(home, session).ok()??;
                    Some((name, role, store_of_goal(home, &goal)?))
                }) {
                    if let Err(e) =
                        crate::engine::budgets::check(&store, role, &format!("agent:{name}"))
                    {
                        return deny(&e.message);
                    }
                }
            }
            if matches!(tool, "Agent" | "Task")
                && matches!(
                    subagent,
                    Some("chronos:memory-keeper" | "chronos:dispatcher")
                )
                && input.get("run_in_background").and_then(Value::as_bool) == Some(true)
                && home
                    .and_then(|h| goal::load(h, session).ok().flatten())
                    .is_some_and(|g| g.status == "active")
            {
                let allowed = subagent == Some("chronos:dispatcher")
                    && home
                        .and_then(|h| {
                            goal::load(h, session)
                                .ok()
                                .flatten()
                                .and_then(|g| store_of_goal(h, &g))
                        })
                        .is_some_and(|store| {
                            if !store.join("modules.md").is_file() {
                                return false;
                            }
                            let pending = crate::orch::pending_handoffs(&store).unwrap_or_default();
                            match target(&store, input, &pending) {
                                Target::Module(m) => {
                                    crate::orch::lifecycle::scheduler::claimed_modules(&store)
                                        .is_ok_and(|claims| claims.contains(&m))
                                }
                                _ => false,
                            }
                        });
                if !allowed {
                    return deny(&format!(
                        "Run {} in the foreground; waiting needs no polling.",
                        subagent.unwrap_or("this agent")
                    ));
                }
            }
            if agent && matches!(tool, "Agent" | "Task") {
                let pm_qa = home.and_then(|h| goal::load(h, session).ok().flatten().and_then(|g| store_of_goal(h, &g))).and_then(|store| crate::engine::policy::load(&store).ok()).is_some_and(|p| p.pm_qa);
                let subagent = input.get("subagent_type").and_then(Value::as_str);
                if subagent != Some("chronos:reviewer") && !(pm_qa && subagent == Some("chronos:pm-qa")) {
                    return deny(if pm_qa {
                        "Inside an agent only chronos:reviewer or chronos:pm-qa may be started. Call codex_run yourself; never forward work through another agent."
                    } else {
                        "Inside an agent only chronos:reviewer may be started. Call codex_run yourself; never forward work through another agent."
                    });
                }
            }
            if tool == CODEX && !agent {
                return deny("codex_run is for the chronos agents. Hand building to chronos:dispatcher and Astra plans to chronos:astra.");
            }
            if tool == GOAL && agent {
                return deny("Only the core session may change the goal; report back instead.");
            }
            if tool == ORCH && agent {
                let args = input.get("args").and_then(Value::as_array);
                let first = args.and_then(|a| a.first()).and_then(Value::as_str);
                let second = args.and_then(|a| a.get(1)).and_then(Value::as_str);
                let (first_command, subcommand) = if first == Some("--json") {
                    (second, args.and_then(|a| a.get(2)).and_then(Value::as_str))
                } else {
                    (first, second)
                };
                if first_command == Some("policy") && subcommand == Some("set") {
                    return deny("Only the person and core may change policy.");
                }
                if first_command == Some("setup")
                    || (first_command == Some("schedule")
                        && matches!(subcommand, Some("next" | "claim")))
                {
                    return deny("Only the core session schedules modules and runs setup.");
                }
                if first == Some("waive") || (first == Some("--json") && second == Some("waive")) {
                    return deny("Only the core session may waive findings; report back instead.");
                }
            }
            let home = home?;
            let g = match goal::load(home, session) {
                Ok(Some(g)) => g,
                Ok(None) => return None,
                Err(e) if e.kind == "invalid_argument" => return None,
                Err(_) if !previously_routed => return None,
                Err(e) => {
                    return deny(&format!(
                        "The goal could not be read, so this call cannot be checked: {}",
                        e.message
                    ))
                }
            };
            let reviewer = agent
                && matches!(event.get("agent_type").and_then(Value::as_str), Some("chronos:reviewer" | "chronos:pm-qa"));
            let store = reviewer.then(|| store_of_goal(home, &g)).flatten();
            let bound = store
                .as_deref()
                .and_then(|store| reviewer_binding(store, event, input, tool));
            if reviewer && matches!(tool, "Write" | "Edit" | "NotebookEdit") {
                let allowed = store.as_ref().zip(bound.as_ref()).map(|(store, unit)| {
                    crate::orch::review_verdict_path(store, unit, event.get("agent_type").and_then(Value::as_str).unwrap_or("chronos:reviewer"))
                });
                let path = input
                    .get("file_path")
                    .or_else(|| input.get("notebook_path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let actual = resolved_path(path, event.get("cwd").and_then(Value::as_str));
                if !allowed
                    .as_ref()
                    .zip(actual.as_ref())
                    .is_some_and(|(allowed, actual)| same_path(&real(allowed), actual))
                {
                    return deny(&allowed.map_or_else(
                        || "Read your review pack first before writing a verdict.".to_string(),
                        |path| format!("A reviewer may write only its verdict: {}", path.display()),
                    ));
                }
            }
            if reviewer && tool == "Read" && input.get("limit").is_none() {
                let path = input.get("file_path").and_then(Value::as_str).unwrap_or("");
                let path = resolved_path(path, event.get("cwd").and_then(Value::as_str));
                let own_pack = store
                    .as_ref()
                    .zip(bound.as_ref())
                    .zip(path.as_ref())
                    .is_some_and(|((store, unit), path)| {
                        same_path(&real(&crate::orch::pack_path(store, unit)), path)
                    });
                if path.as_ref().is_some_and(|path| {
                    !binary_read(path) && std::fs::metadata(path).is_ok_and(|m| m.len() > 50_000)
                }) && !own_pack
                {
                    return deny("Reviewers may not read files larger than 50,000 bytes whole; use Read with a limit.");
                }
            }
            if agent {
                if let Some(store) = store_of_goal(home, &g) {
                    let reason = if tool == ORCH {
                        foreign_registration(&store, event, input)
                    } else {
                        brief_ownership(&store, event, input, tool)
                    };
                    if let Some(reason) = reason {
                        return deny(&reason);
                    }
                }
            }
            let mut warning = None;
            if g.status == "active" {
                if context::in_dispatcher(event) {
                    confirm_handoffs(home, &g, event);
                }
                if !agent
                    && matches!(tool, "Agent" | "Task")
                    && !subagent.is_some_and(|s| s.starts_with("chronos:"))
                {
                    return deny("While a goal is active only chronos agents may be started.");
                }
                if tool == "Read" && oversized_read(input) {
                    return deny("This file is too large to read whole: use Grep, or Read with offset and a limit of at most 500 lines.");
                }
                if !agent && tool == "PowerShell" && waiting_loop(input) {
                    return deny("Do not sleep or poll while a Chronos agent runs: end your turn. A background agent calls this session back when it finishes.");
                }
                if tool == CODEX {
                    if let Some(reason) = other_module(home, event, input) {
                        return deny(&reason);
                    }
                }
                if agent && !context::lock_allows(tool, input) {
                    if let Some(limit) = context::handoff_limit() {
                        let module = agent_module(home, &g, input, event);
                        if let Some(reason) =
                            context::handoff_refusal(event, limit, module.as_deref())
                        {
                            return deny(&reason);
                        }
                        warning = context::warn_percent()
                            .and_then(|p| context::handoff_warning(event, limit, p));
                    }
                }
                // Calls newly routed by the wildcard have no other hook behavior.
                if !previously_routed {
                    return warning.map(|line| json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":line}}));
                }
            }
            let mode = g.mode.as_deref();
            let dispatcher = (tool == "Agent" || tool == "Task")
                && input.get("subagent_type").and_then(Value::as_str) == Some("chronos:dispatcher");
            if mode != Some("change")
                && (dispatcher
                    || (tool == CODEX
                        && input.get("sandbox").and_then(Value::as_str) != Some("read-only")))
            {
                return deny(if mode.is_none() {
                    "Declare the mode with the goal tool before dispatching or using a writable sandbox."
                } else {
                    "The goal mode is review/answer; dispatch and writable sandboxes require change mode."
                });
            }
            let restricted = !agent || mode != Some("change");
            if ["Write", "Edit", "NotebookEdit"].contains(&tool) {
                let path = input
                    .get("file_path")
                    .or_else(|| input.get("notebook_path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let cwd = event.get("cwd").and_then(Value::as_str);
                if engine_state(home, path, cwd) {
                    return deny(
                        "Goals, units, claims and evidence change only through the engine.",
                    );
                }
                if restricted && !reviewer && !inside(home, path, cwd) {
                    return deny("Writes outside the data home are not allowed for this caller or goal mode.");
                }
            }
            if restricted && tool == "PowerShell" {
                return deny(
                    "PowerShell cannot be checked as read-only; use read-only Bash commands.",
                );
            }
            if restricted
                && tool == "Bash"
                && !read_only_bash(input.get("command").and_then(Value::as_str).unwrap_or(""))
            {
                return deny(
                    "Only read-only Bash commands are allowed for this caller or goal mode.",
                );
            }
            if tool == "AskUserQuestion" {
                let count = input
                    .get("questions")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                if headless || agent || g.asked || g.dispatched || count > 4 {
                    return deny(
                        "Questions are unavailable in this session or exceed the limit of four.",
                    );
                }
                match goal::mark_asked(home, session) {
                    Ok(true) => (),
                    Ok(false) => return deny(
                        "Questions are unavailable in this session or exceed the limit of four.",
                    ),
                    Err(_) => return deny("Could not record the question."),
                }
            }
            if dispatcher
                && !agent
                && mode == Some("change")
                && goal::mark_dispatched(home, session).is_err()
            {
                return deny("Could not record dispatch.");
            }
            if dispatcher && !agent && g.status == "active" {
                match start_dispatcher(home, session, &g, input) {
                    Some(Err(reason)) => return deny(&reason),
                    Some(Ok(updated)) => {
                        return Some(
                            json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","permissionDecisionReason":"Chronos added the pending handoff to the dispatcher's prompt.","updatedInput":updated}}),
                        )
                    }
                    None => (),
                }
            }
            if agent && g.status == "active" && context::in_dispatcher(event) {
                if let Some(mut text) = after_compaction(home, &g, event, input) {
                    if let Some(line) = warning {
                        text.push('\n');
                        text.push_str(&line);
                    }
                    return Some(
                        json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":text}}),
                    );
                }
            }
            warning.map(|line| json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":line}}))
        }
        "PostToolUse" => review::after_agent(event, home),
        _ => None,
    }
}

/// `handle` for a hook fired by a plugin: a wish opens only when that plugin belongs with this binary.
pub fn handle_from_plugin(
    event: &Value,
    home: Option<&Path>,
    headless: bool,
    plugin_root: Option<&Path>,
) -> Option<Value> {
    let starts_wish = event.get("hook_event_name").and_then(Value::as_str)
        == Some("UserPromptSubmit")
        && wish_text(event.get("prompt").and_then(Value::as_str).unwrap_or("")).is_some();
    let Some(root) = plugin_root.filter(|_| starts_wish) else {
        return handle(event, home, headless);
    };
    let plugin = match engine::check_plugin(root) {
        Ok(plugin) => plugin,
        Err(reason) => {
            return Some(
                json!({"decision":"block","reason":format!("Chronos did not start this wish: {reason}")}),
            )
        }
    };
    let mut reply = handle(event, home, headless)?;
    if !plugin.differing.is_empty() {
        if let Some(Value::String(text)) =
            reply.pointer_mut("/hookSpecificOutput/additionalContext")
        {
            text.push_str(&format!(
                " Warning: the plugin and the axiom binary are both version {}, but these plugin files differ from the ones built into the binary: {}. The rules you read may not match the gates that enforce them; say so in your final report.",
                plugin.version,
                plugin.differing.join(", ")
            ));
        }
    }
    Some(reply)
}
