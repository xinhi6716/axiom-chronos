use super::{absolute, real, same_path};
use crate::{base, goal::Goal};
use serde_json::Value;
use std::{fs, io, path::Path, sync::OnceLock};

pub(super) fn store_path(home: &Path, path: &str, cwd: Option<&str>) -> bool {
    let root = home.join("orchestrate");
    absolute(path, cwd).is_some_and(|path| {
        path.ancestors().any(|part| same_path(part, &root))
            || real(&path).ancestors().any(|part| same_path(part, &real(&root)))
    })
}

pub(super) fn dispatcher_brief(store: &Path, path: &str, cwd: Option<&str>) -> bool {
    let briefs = store.join("briefs");
    let resolved_briefs = real(&briefs);
    if !resolved_briefs.parent().is_some_and(|parent| same_path(parent, &real(store))) {
        return false;
    }
    absolute(path, cwd).is_some_and(|path| {
        path.parent().is_some_and(|p| same_path(p, &briefs))
            && real(&path).parent().is_some_and(|p| same_path(p, &resolved_briefs))
            && path.extension().is_some_and(|ext| ext == "md")
    })
}

pub(super) fn status_message(tool: &str, input: &Value) -> bool {
    let body = match tool {
        "SendMessage" if input.get("type").and_then(Value::as_str).is_none_or(|kind| matches!(kind, "message" | "broadcast")) => input.get("message").or_else(|| input.get("content")),
        "Agent" | "Task" if input.get("resume").and_then(Value::as_str).is_some() => input.get("prompt"),
        _ => return false,
    };
    static STATUS: OnceLock<regex::Regex> = OnceLock::new();
    STATUS.get_or_init(|| regex::Regex::new(
        r"(?i)^\s*(?:(?:hi|hey|please)[,! ]+)*(?:(?:just )?checking in|(?:any|what(?:'s| is) (?:the|your)|quick|current|progress)\s+(?:status|updates?|progress|eta)|(?:are you|is it) (?:done|finished|still (?:running|working))|(?:report |send (?:me )?(?:your |a )?|share (?:your |a )?)?(?:status|progress|eta|update|status update))(?:\s+please)?[?.!\s]*$"
    ).unwrap()).is_match(body.and_then(Value::as_str).unwrap_or(""))
}

pub(super) fn shell_reason(tool: &str, input: &Value) -> Option<&'static str> {
    if !matches!(tool, "Bash" | "PowerShell") {
        return None;
    }
    let command = input.get("command").and_then(Value::as_str).unwrap_or("");
    static WAIT: OnceLock<regex::Regex> = OnceLock::new();
    if WAIT.get_or_init(|| regex::Regex::new(r"(?i)\b(?:sleep|wait-(?:process|job|event)|watch)\b|\borch\s+(?:--json\s+)?(?:schedule\s+next|status)\b").unwrap()).is_match(command) {
        return Some("Do not sleep or poll; hand control back to the engine watcher.");
    }
    if input.get("run_in_background").is_some_and(|v| v != &Value::Bool(false))
        || (tool == "Bash" && untracked_background(command))
        || (tool == "PowerShell" && command.contains('&'))
    {
        return Some("Background shell commands require an engine wake-up; use the supervisor.");
    }
    static MUTATION: OnceLock<regex::Regex> = OnceLock::new();
    if MUTATION.get_or_init(|| regex::Regex::new(r"(?i)\bgit\s+(?:push|branch\s+(?:-d|--delete)|tag\s+(?:-d|--delete))\b|\b(?:deploy|publish)\b|\brm\s+-[rf]*r[rf]*\b").unwrap()).is_match(command) {
        return Some("Branch or irreversible changes require engine authorization; use the approval execution path, not a shell replay.");
    }
    if tool == "PowerShell" {
        return Some("PowerShell cannot be checked as read-only; use read-only Bash commands.");
    }
    if !super::read_only_bash(command) {
        return Some("Only read-only Bash is allowed in a model session; use orch for store changes.");
    }
    None
}

fn untracked_background(command: &str) -> bool {
    static AMP: OnceLock<regex::Regex> = OnceLock::new();
    let stripped = AMP.get_or_init(|| regex::Regex::new(r"&&|2>&1").unwrap()).replace_all(command, "");
    stripped.contains('&')
}

pub(super) fn poll_reason(home: &Path, session: &str, g: &Goal, event: &Value, input: &Value) -> Option<String> {
    let args = input.get("args")?.as_array()?;
    let args: Vec<_> = args.iter().map(|arg| arg.as_str().unwrap_or("")).filter(|&arg| arg != "--json").collect();
    let (kind, cursor) = match args.as_slice() {
        ["schedule", "next", rest @ ..] => ("schedule next", rest.windows(2).find(|pair| pair[0] == "--cursor").map_or("0", |pair| pair[1])),
        ["status", ..] => ("status", "0"),
        _ => return None,
    };
    let cursor = cursor.parse::<u64>().unwrap_or(0);
    let progress = super::store_of_goal(home, g).and_then(|store| base::events::last_seq(&store).ok());
    let key = serde_json::json!([session, g.wish_id, event.get("agent_id"), kind, cursor, progress]);
    let marker = home.join("goals").join(format!(".poll-{}", crate::seams::sha256_hex(key.to_string().as_bytes())));
    match fs::OpenOptions::new().write(true).create_new(true).open(marker) {
        Ok(_) => None,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Some(format!("Repeated {kind} polling is not allowed; wait for an engine event.")),
        Err(e) => Some(format!("Could not record the {kind} snapshot: {e}")),
    }
}

pub(super) fn question_reason(input: &Value) -> Option<&'static str> {
    match input.get("class").and_then(Value::as_str) {
        Some("preference" | "product") => None,
        Some("credential" | "payment" | "irreversible") => Some("Park this operator decision through orch gate park with an explicit default."),
        _ => Some("Classify the question as preference or product; settle facts and approaches with a prototype."),
    }
}
