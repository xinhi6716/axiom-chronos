use super::*;

fn wish_text(prompt: &str) -> Option<&str> {
    static WISH: OnceLock<regex::Regex> = OnceLock::new();
    let re = WISH.get_or_init(|| regex::Regex::new(r"(?s)^\s*/chronos:wish\b(.*)").unwrap());
    re.captures(prompt)
        .map(|c| c.get(1).map_or("", |m| m.as_str()))
}

fn stop_read_error(event: &Value, reason: String) -> Option<Value> {
    if event.get("stop_hook_active").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    Some(json!({"decision":"block","reason":reason}))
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
                let g = match goal::load(home, session).and_then(|recorded| match recorded {
                    Some(g) if matches!(g.status.as_str(), "active" | "waiting") => Ok(g),
                    _ => goal::open(home, session, wish.trim(), cwd),
                }) {
                    Ok(g) => g,
                    Err(e) => return Some(json!({"decision":"block","reason":
                        format!("Chronos could not open the wish: {e}")})),
                };
                let mut text = format!("Chronos goal {session} is open for this wish. Program slug: {}. Reply in the language of the wish.", g.project.as_deref().unwrap_or("project"));
                if headless {
                    text.push_str(" This run is headless: ask the user nothing.");
                }
                match goal::steps::notice(home, session, &g) {
                    Ok(Some(steps)) => { text.push('\n'); text.push_str(&steps); }
                    Ok(None) => {}
                    Err(e) => return Some(json!({"decision":"block","reason":
                        format!("Chronos could not show the playbook steps: {e}")})),
                }
                match crate::graph::launch::inject_once(home, &g) {
                    Ok(Some(packet)) => { text.push('\n'); text.push_str(&packet.text); }
                    Ok(None) => {}
                    Err(e) => { text.push_str("\nlaunch context unavailable: "); text.push_str(&e.message.replace(['\r', '\n'], " ")); }
                }
                context(text)
            } else {
                if prompt.trim_start().starts_with('<') {
                    return None;
                }
                let receipt = match crate::engine::interjections::submit(home, session, prompt) {
                    // Older goals can lack a project and therefore have no event store.
                    Err(e) => match goal::load(home, session) {
                        Ok(Some(g)) if g.project.is_none() => goal::interject(home, session, prompt)
                            .map(|goal| goal.map(|g| (format!("ij-{}", g.interjection_counter), g))),
                        Ok(None) => return None,
                        Err(load) if load.kind == "invalid_argument" => return None,
                        _ => Err(e),
                    },
                    result => result,
                };
                let id = match receipt {
                    Ok(pending) => pending?.0,
                    Err(e) => return Some(json!({"decision":"block","reason":
                        format!("Chronos could not save the interjection: {e}")})),
                };
                context(format!("The user sent interjection {id} for Chronos goal {session}. Their words take precedence over the plan. Classify it with the bridge goal tool as amend, answer, stop, replan, pause_batch or new_task. Use new_task for an explicitly separate task."))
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
            if let Some(line) = goal::steps::unrecorded_line(home, &g) {
                text.push_str(&line);
                text.push('\n');
            }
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
            let g = match goal::load(home, session) {
                Ok(g) => g?,
                Err(e) if e.kind == "invalid_argument" => return None,
                Err(e) => return stop_read_error(event, format!("Chronos could not read the goal for Stop: {e}")),
            };
            if g.status != "active" || (g.interjection.is_none() && agent_running(event)) {
                return None;
            }
            match goal::progress::block_stop(home, session) {
                Ok(true) => {
                    Some(json!({"decision":"block", "reason":stop_reason_in(home, session, &g)}))
                }
                Ok(false) => None,
                Err(e) => stop_read_error(event, format!("Chronos could not check progress for Stop: {e}")),
            }
        }
        "PreToolUse" => pre_tool::handle(event, home, headless, session),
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
