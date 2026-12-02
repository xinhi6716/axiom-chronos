use super::*;

pub(super) fn handle(event: &Value, home: Option<&Path>, headless: bool, session: &str) -> Option<Value> {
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
            | "SendMessage"
            | ORCH
            | CODEX
            | GOAL
    );
    let agent = event.get("agent_id").is_some();
    let input = event.get("tool_input").unwrap_or(&Value::Null);
    let subagent = input.get("subagent_type").and_then(Value::as_str);
    if matches!(tool, "Agent" | "Task") {
        match input.get("run_in_background") {
            Some(Value::String(_)) => return deny("run_in_background must be the JSON boolean true (no quotes); the string runs the agent in the foreground. Send the call again with the boolean."),
            Some(v) if !v.is_boolean() => return deny("run_in_background must be the JSON boolean true or false. Send the call again with the boolean."),
            _ => {}
        }
    }
    let background_goal = if matches!(tool, "Agent" | "Task")
        && matches!(subagent, Some("chronos:memory-keeper" | "chronos:dispatcher"))
        && input.get("run_in_background").and_then(Value::as_bool) == Some(true)
    {
        home.map(|home| goal::load(home, session))
    } else {
        None
    };
    if let (Some(home), Some(name), Some(Ok(Some(g)))) = (home, subagent, &background_goal) {
        if g.status == "active" {
            let store = (name == "chronos:dispatcher")
                .then(|| store_of_goal(home, g))
                .flatten();
            let allowed = match store {
                Some(store) => match background_dispatch_allowed(&store, input) {
                    Ok(allowed) => allowed,
                    Err(reason) => return deny(&reason),
                },
                None => false,
            };
            if !allowed {
                return deny(&format!("Run {name} in the foreground; waiting needs no polling."));
            }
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
    if tool == APPROVAL {
        if let Some(reason) = approval_push_reason(event, input) {
            return deny(&reason);
        }
    }
    let home = home?;
    let g = match background_goal.unwrap_or_else(|| goal::load(home, session)) {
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
    let is_dispatcher = agent && context::in_dispatcher(event);
    let is_architect = agent && event.get("agent_type").and_then(Value::as_str) == Some("chronos:architect");
    let cwd = event.get("cwd").and_then(Value::as_str);
    let mut warning = None;
    if g.status == "active" && is_dispatcher {
        confirm_handoffs(home, &g, event);
        if !context::lock_allows(tool, input) {
            if let Some(limit) = context::handoff_limit() {
                let module = agent_module(home, &g, input, event);
                if let Some(reason) = context::handoff_refusal(event, limit, module.as_deref()) {
                    return deny(&reason);
                }
                warning = context::warn_percent()
                    .and_then(|p| context::handoff_warning(event, limit, p));
            }
        }
    }
    if policy::status_message(tool, input) {
        return deny("A status-only message does not advance work; use the engine's recorded state.");
    }
    if let Some(reason) = policy::shell_reason(tool, input) {
        return deny(reason);
    }
    if tool == ORCH {
        if let Some(reason) = policy::poll_reason(home, session, &g, event, input) {
            return deny(&reason);
        }
    }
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
    if g.status == "active" {
        if !agent
            && matches!(tool, "Agent" | "Task")
            && input.get("resume").and_then(Value::as_str).is_none()
            && !subagent.is_some_and(|s| s.starts_with("chronos:"))
        {
            return deny("While a goal is active only chronos agents may be started.");
        }
        if tool == "Read" && oversized_read(input) {
            return deny("This file is too large to read whole: use Grep, or Read with offset and a limit of at most 500 lines.");
        }
        if tool == CODEX {
            if let Some(reason) = other_module(home, event, input) {
                return deny(&reason);
            }
        }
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
        if policy::engine_state(home, path, cwd) {
            return deny(
                "Goals, units, claims and evidence change only through the engine.",
            );
        }
        if is_dispatcher {
            let own_brief = mode == Some("change") && matches!(tool, "Write" | "Edit")
                && store_of_goal(home, &g).is_some_and(|store| policy::dispatcher_brief(&store, path, cwd));
            if !own_brief {
                return deny("A dispatcher may write only its own store briefs with Write or Edit.");
            }
        } else if !reviewer && (is_architect || policy::store_path(home, path, cwd)) {
            let artifacts: &[&str] = match (agent, is_architect, mode) {
                (false, _, Some("review" | "answer")) => &[
                    "astra/review.json",
                    "astra/plan-final.md",
                    "astra/ruling.md",
                    goal::READ_ONLY_REPORT,
                ],
                (false, _, _) => &["astra/review.json", "astra/plan-final.md", "astra/ruling.md"],
                (true, true, Some("change")) => &["modules.md"],
                _ => &[],
            };
            let planning_write = g.status == "active"
                && tool == "Write"
                && inside(home, path, cwd)
                && store_of_goal(home, &g).is_some_and(|store| {
                    artifacts.iter().any(|file| policy::planning_artifact(&store, file, path, cwd))
                });
            if !planning_write {
                return deny("Store files change only through orch. An architect may only publish the active change map.");
            }
        }
        if restricted && !reviewer && !inside(home, path, cwd) {
            return deny("Writes outside the data home are not allowed for this caller or goal mode.");
        }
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
        if let Some(reason) = policy::question_reason(input) {
            return deny(reason);
        }
        match goal::mark_asked(home, session) {
            Ok(true) => (),
            Ok(false) => return deny(
                "Questions are unavailable in this session or exceed the limit of four.",
            ),
            Err(_) => return deny("Could not record the question."),
        }
    }
    let narrating_close = subagent == Some("chronos:narrator")
        && matches!(g.status.as_str(), "done" | "blocked");
    let contract = if (g.status == "active" || narrating_close) && matches!(tool, "Agent" | "Task") {
        match contract::load(subagent.unwrap_or_default(), mode, headless) {
            Ok(block) => block,
            Err(reason) => return deny(&format!("Cannot load the agent contract: {reason}")),
        }
    } else {
        None
    };
    if contract.is_some() && !input.get("prompt").and_then(Value::as_str).is_some_and(|p| !p.trim().is_empty()) {
        return deny("An agent needs a prompt to receive its contract.");
    }
    let updated = if let Some(block) = contract {
        let updated = if dispatcher && !agent {
            match start_dispatcher(home, session, &g, input) {
                Some(Err(reason)) => return deny(&reason),
                Some(Ok(updated)) => updated,
                None => input.clone(),
            }
        } else {
            input.clone()
        };
        Some(contract::prepend(updated, block)?)
    } else {
        None
    };
    if dispatcher
        && !agent
        && mode == Some("change")
        && goal::mark_dispatched(home, session).is_err()
    {
        return deny("Could not record dispatch.");
    }
    if let Some(updated) = updated {
        return Some(json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","updatedInput":updated}}));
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

const APPROVAL: &str = "mcp__plugin_chronos_bridge__approval";

fn approval_push_reason(event: &Value, input: &Value) -> Option<String> {
    if input.get("op").and_then(Value::as_str) != Some("request") {
        return None;
    }
    let action = input.get("action")?;
    let command = action.get("command")?.as_array()?;
    let command: Vec<String> = command.iter().map(|part| part.as_str().map(str::to_owned)).collect::<Option<_>>()?;
    let (program, args) = command.split_first()?;
    let cwd = Path::new(action.get("cwd").and_then(Value::as_str)?);
    let session = event.get("cwd").and_then(Value::as_str).map(Path::new);
    crate::orch::worktrees::check_session_git_write(session, program, args, cwd)
        .err()
        .map(|e| e.message)
}

fn background_dispatch_allowed(store: &Path, input: &Value) -> Result<bool, String> {
    if !store
        .join("modules.md")
        .try_exists()
        .map_err(|e| format!("Could not read the dispatcher module map: {e}"))?
    {
        return Ok(false);
    }
    let pending = crate::orch::pending_handoffs(store)
        .map_err(|e| format!("Could not read pending handoffs: {e}"))?;
    let Target::Module(module) = target(store, input, &pending)
        .map_err(|e| format!("Could not read the dispatcher module map: {e}"))?
    else {
        return Ok(false);
    };
    let claims = crate::orch::lifecycle::scheduler::claimed_modules(store)
        .map_err(|e| format!("Could not read dispatcher schedule claims: {e}"))?;
    Ok(claims.contains(&module))
}
