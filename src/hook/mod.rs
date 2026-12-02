use crate::{
    base, engine,
    goal::{self, Goal},
    orch::Handoff,
};
use serde_json::{json, Value};
use std::{
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

pub mod context;
mod contract;
mod events;
mod policy;
mod pre_tool;
pub mod review;

pub use events::{handle, handle_from_plugin};
pub use policy::read_only_bash;

const CODEX: &str = "mcp__plugin_chronos_bridge__codex_run";
const GOAL: &str = "mcp__plugin_chronos_bridge__goal";
const ORCH: &str = "mcp__plugin_chronos_bridge__orch";

fn deny(reason: &str) -> Option<Value> {
    Some(
        json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":reason}}),
    )
}
fn context(text: String) -> Option<Value> {
    Some(
        json!({"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":text}}),
    )
}
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => (),
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            _ => out.push(c.as_os_str()),
        }
    }
    out
}
fn absolute(path: &str, cwd: Option<&str>) -> Option<PathBuf> {
    if path.is_empty() {
        return None;
    }
    let p = Path::new(path);
    if p.is_absolute() {
        Some(normalize(p))
    } else {
        cwd.map(|cwd| normalize(&Path::new(cwd).join(p)))
    }
}
/// Where a write to `path` lands: its longest existing ancestor with symlinks and junctions resolved.
fn real(path: &Path) -> PathBuf {
    let mut base = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(found) = std::fs::canonicalize(base) {
            return rest.iter().rev().fold(found, |p, name| p.join(name));
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                base = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}
fn inside(home: &Path, path: &str, cwd: Option<&str>) -> bool {
    let home = comparison_path(&real(home));
    resolved_path(path, cwd).is_some_and(|p| comparison_path(&p).starts_with(home))
}
pub fn stop_reason(session: &str, goal: &Goal) -> String {
    let mut text = format!("Chronos goal {session} is still active. Take the next step through the chronos agents, or close it with the bridge goal tool: status done once it is verified, status blocked with what only the user can provide.");
    if goal.interjection.is_some() {
        text.push_str(" Classify the pending interjection with the bridge goal tool as amend, answer or stop.");
    }
    if let Some(waited) = &goal.waited {
        text.push(' ');
        text.push_str(&waited.prompt());
    }
    text
}

/// The Stop reason with its advice; the playbook-steps line adds no block condition.
pub fn stop_reason_in(home: &Path, session: &str, goal: &Goal) -> String {
    let mut text = blocker_reason(home, session, goal);
    if let Some(line) = goal::steps::unrecorded_line(home, goal) {
        text.push(' ');
        text.push_str(&line);
    }
    text
}

fn blocker_reason(home: &Path, session: &str, goal: &Goal) -> String {
    let reason = |result: base::Res<()>| match result {
        Ok(()) => stop_reason(session, goal),
        Err(e) => format!("{} Completion blocker: {e}.", stop_reason(session, goal)),
    };
    let Some(store) = store_of_goal(home, goal) else {
        return reason(crate::orch::require_change_project(goal));
    };
    match crate::orch::pending_handoffs(&store) {
        Ok(pending) if !pending.is_empty() => {
            let mut text = format!("Chronos goal {session} is still active.");
            for h in pending {
                text.push(' ');
                text.push_str(&crate::orch::handoff_blocker(&store, &h));
            }
            if goal.interjection.is_some() {
                text.push_str(" Classify the pending interjection with the bridge goal tool as amend, answer or stop.");
            }
            text
        }
        Err(e) => format!("Chronos goal {session} is still active. Cannot read handoffs in {}: {e}. Report this blocker with the bridge goal tool.", store.display()),
        _ => reason(crate::orch::done_gate(&store, goal.mode.as_deref() == Some("change"))),
    }
}

/// True while a Chronos agent runs in the background: the harness calls the session back when it finishes.
fn agent_running(event: &Value) -> bool {
    event
        .get("background_tasks")
        .and_then(Value::as_array)
        .is_some_and(|tasks| {
            tasks.iter().any(|task| {
                matches!(
                    task.get("status").and_then(Value::as_str),
                    Some("running" | "pending")
                ) && task
                    .get("agent_type")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.starts_with("chronos:"))
            })
        })
}

const MAX_WHOLE_READ: u64 = 256 * 1024;
pub(crate) use crate::base::MAX_READ_LINES;

fn binary_read(path: &Path) -> bool {
    let binary = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|e| {
            ["png", "jpg", "jpeg", "gif", "webp", "pdf", "ipynb"].contains(&e.as_str())
        });
    binary
}
fn oversized_read(input: &Value) -> bool {
    let path = Path::new(input.get("file_path").and_then(Value::as_str).unwrap_or(""));
    !binary_read(path)
        && std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_WHOLE_READ)
        && input
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(true, |limit| limit > MAX_READ_LINES)
}

fn comparison_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let mut parts = path.components();
        let mut ordinary = match parts.next() {
            Some(Component::Prefix(p)) => match p.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:", char::from(drive))),
                Prefix::VerbatimUNC(server, share) => {
                    PathBuf::from(r"\\").join(server).join(share)
                }
                _ => PathBuf::from(p.as_os_str()),
            },
            Some(part) => PathBuf::from(part.as_os_str()),
            None => PathBuf::new(),
        };
        ordinary.extend(parts);
        normalize(&ordinary).to_string_lossy().to_lowercase().into()
    }
    #[cfg(not(windows))]
    {
        normalize(path)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    comparison_path(a) == comparison_path(b)
}

// Resolve links before removing parent components, as the filesystem does.
fn resolved_path(path: &str, cwd: Option<&str>) -> Option<PathBuf> {
    if path.is_empty() {
        return None;
    }
    let p = Path::new(path);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        Path::new(cwd?).join(p)
    };
    if !p.is_absolute() {
        return None;
    }
    Some(normalize(&real(&p)))
}

fn reviewer_binding(store: &Path, event: &Value, input: &Value, tool: &str) -> Option<String> {
    let key = context::agent_key(event)?;
    let marker = store.join("agents").join(format!("{key}.reviewer"));
    let read_binding = || {
        std::fs::read_to_string(&marker)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    if let Some(bound) = read_binding() {
        return Some(bound);
    }
    if tool != "Read" {
        return None;
    }
    let given = input.get("file_path")?.as_str()?;
    let path = resolved_path(given, event.get("cwd").and_then(Value::as_str))?;
    let unit = [Path::new(given), path.as_path()]
        .into_iter()
        .find_map(|p| {
            let filename = p.file_name()?.to_str()?;
            let filename = if cfg!(windows) {
                filename.to_lowercase()
            } else {
                filename.to_string()
            };
            let unit = filename.strip_suffix(".review.md")?;
            (base::require_slug("unit", unit).is_ok()
                && same_path(&path, &real(&crate::orch::pack_path(store, unit))))
            .then(|| unit.to_string())
        })?;
    crate::orch::with_lock(store, false, || {
        if let Some(bound) = read_binding() {
            return Ok(bound);
        }
        std::fs::create_dir_all(store.join("agents"))
            .map_err(|e| base::Failure::new("io", e.to_string()))?;
        base::atomic_write(&marker, unit.as_bytes())
            .map_err(|e| base::Failure::new("io", e.to_string()))?;
        Ok(unit)
    })
    .ok()
}

/// With a module map, a dispatcher stays on the first module it dispatches, so its context stays small.
fn other_module(home: &Path, event: &Value, input: &Value) -> Option<String> {
    let agent = context::agent_key(event)?;
    if input.get("role").and_then(Value::as_str) == Some("sol") {
        return None;
    }
    let unit = input.get("unit")?.as_str()?;
    let store = match crate::orch::store_for(home, input.get("project")?.as_str()?) {
        Ok(store) => store,
        Err(e) => return Some(format!("Could not locate the dispatcher store: {e}")),
    };
    match std::fs::metadata(store.join("modules.md")) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Some("The dispatcher module map must be a file.".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => return Some(format!("Could not read the dispatcher module map: {e}")),
    }
    let units = match crate::orch::read_units(&store) {
        Ok(units) => units,
        Err(e) => return Some(format!("Could not read units for the dispatcher module binding: {e}")),
    };
    let track = match units.iter().find(|u| u.id == unit) {
        Some(u) => u.track.as_str(),
        None => input.get("track")?.as_str()?,
    };
    let marker = store.join("agents").join(agent);
    let io_error = |e: std::io::Error| base::Failure::new("io", e.to_string());
    let binding = crate::orch::with_lock(&store, false, || {
        match std::fs::read_to_string(&marker) {
            Ok(first) if !first.trim().is_empty() => return Ok(first),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
        std::fs::create_dir_all(store.join("agents")).map_err(io_error)?;
        base::atomic_write(&marker, track.as_bytes()).map_err(io_error)?;
        Ok(track.to_string())
    });
    let first = match binding {
        Ok(module) => module,
        Err(e) => return Some(format!("Could not record the dispatcher module binding: {e}")),
    };
    (first.trim() != track).then(|| format!(
        "This dispatcher already works on module {}; unit {unit} belongs to {track}. Report back: each module gets a fresh dispatcher.",
        first.trim()
    ))
}

fn store_of(home: &Path, project: Option<&str>) -> Option<PathBuf> {
    crate::orch::store_for(home, project?).ok()
}
fn store_of_goal(home: &Path, goal: &Goal) -> Option<PathBuf> {
    crate::orch::store_for_goal(home, goal).ok()
}

/// Bind an unbound dispatcher only when the whole brief belongs to one module.
fn brief_ownership(store: &Path, event: &Value, input: &Value, tool: &str) -> Option<String> {
    let key = context::agent_key(event)?;
    if !matches!(tool, "Write" | "Edit") {
        return None;
    }
    let cwd = event.get("cwd").and_then(Value::as_str);
    let path = resolved_path(input.get("file_path")?.as_str()?, cwd)?;
    if !path
        .parent()
        .is_some_and(|parent| same_path(parent, &real(&store.join("briefs"))))
    {
        return None;
    }
    let map_text = match crate::base::read_view::read_to_string(store.join("modules.md")) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => return Some(format!("Could not read the dispatcher module map: {e}")),
    };
    let map = match crate::orch::parse_map(&map_text) {
        Ok(map) => map,
        Err(e) => return Some(format!("Could not parse the dispatcher module map: {e}")),
    };
    let text = if tool == "Write" {
        input.get("content")?.as_str()?.to_string()
    } else {
        let current = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => return Some(format!("Could not read the current brief: {e}")),
        };
        let old = input.get("old_string")?.as_str()?;
        let new = input.get("new_string")?.as_str()?;
        if old.is_empty() || !current.contains(old) {
            return None;
        }
        if input.get("replace_all").and_then(Value::as_bool) == Some(true) {
            current.replace(old, new)
        } else {
            current.replacen(old, new, 1)
        }
    };
    let brief = crate::orch::parse_brief(&text).ok()?;
    let units = match crate::orch::read_units(store) {
        Ok(units) => units,
        Err(e) => return Some(format!("Could not read units for the dispatcher brief: {e}")),
    };
    let marker = store.join("agents").join(key);
    let mut matches = map
        .modules
        .iter()
        .filter(|m| brief.scope.iter().all(|p| crate::orch::covers(&m.paths, p)));
    let candidate = matches.next().filter(|_| matches.next().is_none());
    let binding = crate::orch::with_lock(store, false, || {
        match std::fs::read_to_string(&marker) {
            Ok(bound) if !bound.trim().is_empty() => return Ok(Some(bound.trim().to_string())),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(base::Failure::new("io", e.to_string())),
        }
        let Some(candidate) = candidate else {
            return Ok(None);
        };
        std::fs::create_dir_all(store.join("agents"))
            .map_err(|e| base::Failure::new("io", e.to_string()))?;
        base::atomic_write(&marker, candidate.id.as_bytes())
            .map_err(|e| base::Failure::new("io", e.to_string()))?;
        Ok(Some(candidate.id.clone()))
    });
    let bound = match binding {
        Ok(bound) => bound?,
        Err(e) => return Some(format!("Could not check the dispatcher module binding: {e}")),
    };
    if let Some(unit) = units.iter().find(|u| {
        u.track != bound
            && (path.file_stem().and_then(|s| s.to_str()) == Some(u.id.as_str())
                || (!u.brief.is_empty()
                    && resolved_path(&u.brief, cwd).is_some_and(|p| same_path(&path, &p))))
    }) {
        return Some(format!(
            "This dispatcher works on module {bound}; brief belongs to module {} (unit {}).",
            unit.track, unit.id
        ));
    }
    let module = map.modules.iter().find(|m| m.id == bound);
    if let Some(path) = brief
        .scope
        .iter()
        .find(|p| !module.is_some_and(|m| crate::orch::covers(&m.paths, p)))
    {
        let owner = map
            .modules
            .iter()
            .find(|m| crate::orch::covers(&m.paths, path))
            .map_or("no module", |m| m.id.as_str());
        return Some(format!(
            "This dispatcher works on module {bound}; scope {path} belongs to {owner}."
        ));
    }
    None
}

fn foreign_registration(store: &Path, event: &Value, input: &Value) -> Option<String> {
    let key = context::agent_key(event)?;
    if !store.join("modules.md").is_file() {
        return None;
    }
    let marker = std::fs::read_to_string(store.join("agents").join(key)).ok()?;
    let bound = marker.trim();
    if bound.is_empty() {
        return None;
    }
    let args = input.get("args")?.as_array()?;
    let args = if args.first().and_then(Value::as_str) == Some("--json") {
        &args[1..]
    } else {
        &args[..]
    };
    if args.first().and_then(Value::as_str) != Some("unit")
        || args.get(1).and_then(Value::as_str) != Some("add")
    {
        return None;
    }
    let track = args.windows(2).find_map(|w| {
        (w[0].as_str() == Some("--track"))
            .then(|| w[1].as_str())
            .flatten()
    })?;
    (track != bound).then(|| {
        format!(
            "This dispatcher works on module {bound}; cannot register a unit on module {track}."
        )
    })
}
/// The module this agent was bound to by its first `codex_run`, if any.
fn agent_module(home: &Path, g: &Goal, input: &Value, event: &Value) -> Option<String> {
    let key = context::agent_key(event)?;
    [
        store_of(home, input.get("project").and_then(Value::as_str)),
        store_of_goal(home, g),
    ]
    .into_iter()
    .flatten()
    .find_map(|store| {
        let module = std::fs::read_to_string(store.join("agents").join(&key)).ok()?;
        let module = module.trim();
        (!module.is_empty()).then(|| module.to_string())
    })
}
/// The engine's record of the work: the module's latest handoff and digest, or the whole wish's.
fn recall(home: &Path, g: &Goal, module: Option<&str>) -> Option<String> {
    let store = store_of_goal(home, g)?;
    crate::orch::resume_text(&store, g.cwd.as_deref().map(Path::new), module).ok()
}
fn names_module(prompt: &str, module: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    prompt.match_indices(module).any(|(i, _)| {
        !prompt[..i].chars().next_back().is_some_and(word)
            && !prompt[i + module.len()..].chars().next().is_some_and(word)
    })
}
/// The work a fresh dispatcher carries out, judged by module names in its prompt.
enum Target {
    /// No module is named: the whole wish.
    Wish,
    Module(String),
    /// Several are named and the description does not single one out.
    Unclear(Vec<String>),
}
/// The only module the prompt names; among several, the only one the description names too.
/// Other names are background or exclusions, never assignments.
fn target(store: &Path, input: &Value, pending: &[Handoff]) -> base::Res<Target> {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let mut modules = crate::orch::map_modules(store)?.unwrap_or_default();
    modules.extend(pending.iter().filter_map(|h| h.module.clone()));
    modules.sort();
    modules.dedup();
    let named: Vec<String> = modules
        .into_iter()
        .filter(|m| names_module(text("prompt"), m))
        .collect();
    let described: Vec<String> = named
        .iter()
        .filter(|m| names_module(text("description"), m))
        .cloned()
        .collect();
    Ok(match (named.len(), described.len()) {
        (0, _) => Target::Wish,
        (1, _) => Target::Module(named[0].clone()),
        (_, 1) => Target::Module(described[0].clone()),
        _ => Target::Unclear(named),
    })
}
const HANDED_OFF: &str = "\n\nA previous dispatcher handed this work off when its context grew too large. Continue from its handoff and the store; do not redo verified units.\n";
/// A fresh dispatcher's input with the pending handoff of the work it carries out appended, or
/// why it may not start. The note stays pending until the dispatcher is seen running with it.
fn start_dispatcher(
    home: &Path,
    session: &str,
    g: &Goal,
    input: &Value,
) -> Option<Result<Value, String>> {
    let store = store_of_goal(home, g)?;
    let prompt = input.get("prompt")?.as_str()?;
    let pending = match crate::orch::pending_handoffs(&store) {
        Ok(pending) => pending,
        Err(e) => return Some(Err(format!("Could not read pending handoffs: {e}"))),
    };
    let target = match target(&store, input, &pending) {
        Ok(target) => target,
        Err(e) => return Some(Err(format!("Could not read the dispatcher module map: {e}"))),
    };
    if pending.is_empty() {
        return None;
    }
    let module = match &target {
        Target::Module(m) => Some(m.as_str()),
        _ => None,
    };
    let chosen: Vec<&Handoff> = match &target {
        Target::Wish => pending.iter().filter(|h| h.module.is_none()).collect(),
        Target::Module(m) => pending
            .iter()
            .filter(|h| h.module.is_none() || h.module.as_deref() == Some(m.as_str()))
            .collect(),
        Target::Unclear(named) => {
            if pending
                .iter()
                .any(|h| h.module.as_ref().is_some_and(|m| named.contains(m)))
            {
                return Some(Err(format!(
                    "This dispatcher's prompt names modules {}; name the one it carries out in its description, so it gets that module's handoff.",
                    named.join(", ")
                )));
            }
            pending.iter().filter(|h| h.module.is_none()).collect()
        }
    };
    if let Some(reason) = chosen
        .iter()
        .find_map(|h| crate::orch::stalled_out(&store, h))
    {
        return Some(Err(reason));
    }
    if chosen.is_empty() {
        return None;
    }
    let mut text = prompt.to_string();
    // Module digests must not pull in another module's pending notes through a wish resume.
    // Append each chosen note explicitly, then one digest for the dispatcher's target.
    for h in &chosen {
        text.push_str(HANDED_OFF);
        text.push_str(&crate::orch::handoff_text(h));
    }
    if let Some(h) = chosen.first() {
        let repo = h.repo.as_deref().or(g.cwd.as_deref()).map(Path::new);
        let digest = repo
            .and_then(|repo| crate::orch::digest(&store, repo, module).ok())
            .unwrap_or_else(|| "unavailable: pass --repo <project directory>\n".into());
        text.push_str("DIGEST\n");
        text.extend(
            digest
                .chars()
                .take(crate::orch::MAX_RESUME.saturating_sub(text[prompt.len()..].chars().count())),
        );
    }
    let wish_file = home.join("goals").join(format!("{session}.json"));
    text.push('\n');
    text.push_str(&crate::orch::anchor_text(
        &store,
        &crate::orch::Anchor {
            rules: false,
            wish: Some(&g.wish),
            wish_file: Some(&wish_file),
            module,
        },
    ));
    let mut updated = input.clone();
    updated["prompt"] = json!(text);
    for h in chosen {
        if let Err(e) = crate::orch::offer_handoff(&store, h) {
            return Some(Err(format!("Could not record the handoff offer: {e}")));
        }
    }
    Some(Ok(updated))
}
/// Marks taken each pending handoff this dispatcher was started with: its transcript opens with
/// the prompt that carried it, so a launch that failed or was cancelled consumes nothing.
fn confirm_handoffs(home: &Path, g: &Goal, event: &Value) {
    let Some(store) = store_of_goal(home, g) else {
        return;
    };
    let pending = crate::orch::pending_handoffs(&store).unwrap_or_default();
    if pending.is_empty() {
        return;
    }
    let Some(opening) = context::agent_transcript(event).and_then(|t| context::opening_text(&t))
    else {
        return;
    };
    for h in pending {
        let delivered = format!("{HANDED_OFF}{}", crate::orch::handoff_header(&h));
        if opening.contains(&delivered) {
            let _ = crate::orch::take_delivered(&store, &h);
        }
    }
}
/// Find a compaction boundary that has not yet been marked.
fn pending_compaction(store: &Path, event: &Value) -> Option<(String, PathBuf)> {
    let key = context::agent_key(event)?;
    let boundary = context::last_compaction(&context::agent_transcript(event)?)?;
    let marker = store.join("agents").join(format!("{key}.compact"));
    if std::fs::read_to_string(&marker).is_ok_and(|seen| seen.trim() == boundary) {
        return None;
    }
    Some((boundary, marker))
}

/// Mark a compaction boundary and return its anchor when the project store exists.
fn compaction_anchor(
    store: &Path,
    boundary: &str,
    marker: &Path,
    module: Option<&str>,
) -> Option<Option<String>> {
    let has_store = store.is_dir();
    std::fs::create_dir_all(store.join("agents")).ok()?;
    base::atomic_write(marker, boundary.as_bytes()).ok()?;
    Some(has_store.then(|| {
        crate::orch::anchor_text(
            store,
            &crate::orch::Anchor {
                rules: true,
                wish: None,
                wish_file: None,
                module,
            },
        )
    }))
}

/// After Claude Code compacts a dispatcher, its next gated call brings back the work state once.
fn after_compaction(home: &Path, g: &Goal, event: &Value, input: &Value) -> Option<String> {
    let store = store_of_goal(home, g)?;
    let (boundary, marker) = pending_compaction(&store, event)?;
    let module = agent_module(home, g, input, event);
    let text = match recall(home, g, module.as_deref()) {
        Some(text) => text,
        None if store.is_dir() => "No work state is recorded yet.\n".into(),
        None => return None,
    };
    let Some(anchor) = compaction_anchor(&store, &boundary, &marker, module.as_deref())? else {
        return Some(format!(
            "Your context was compacted. Your work state, from the engine:\n{text}"
        ));
    };
    Some(format!("Your context was compacted. Your binding rules and your module's contract follow verbatim; they bind you as before.\n{anchor}Your work state, from the engine:\n{text}"))
}

pub fn main_stdin() -> i32 {
    let mut bytes = Vec::new();
    if std::io::stdin().read_to_end(&mut bytes).is_err() {
        eprintln!("Could not read hook input");
        return 0;
    }
    let event: Value = match serde_json::from_str(&String::from_utf8_lossy(&bytes)) {
        Ok(v) => v,
        Err(_) => {
            eprintln!("Invalid hook input");
            return 0;
        }
    };
    if !matches!(
        event.get("hook_event_name").and_then(Value::as_str),
        Some("UserPromptSubmit" | "Stop" | "PreToolUse" | "PostToolUse" | "SessionStart")
    ) {
        eprintln!("Unknown hook event");
        return 0;
    }
    let home = match base::data_home() {
        Ok(home) => home,
        Err(error) => {
            eprintln!("axiom: {error}");
            return 2;
        }
    };
    let headless = std::env::var_os("AXIOM_HEADLESS").is_some_and(|v| !v.is_empty());
    let plugin_root = std::env::var_os("CLAUDE_PLUGIN_ROOT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let Some(reply) =
        handle_from_plugin(&event, Some(&home), headless, plugin_root.as_deref())
    {
        let _ = write!(std::io::stdout(), "{reply}");
    }
    0
}
