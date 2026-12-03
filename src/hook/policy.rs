use super::{absolute, comparison_path, normalize, real, resolved_path, same_path};
use crate::{base, goal::Goal};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Goals, units, claims and evidence change only through the engine's own gates, under the
/// path as written or the one a link leads to.
pub(super) fn engine_state(home: &Path, path: &str, cwd: Option<&str>) -> bool {
    absolute(path, cwd).is_some_and(|p| state_file(home, &p))
        || resolved_path(path, cwd).is_some_and(|p| state_file(&real(home), &p))
}
fn state_file(home: &Path, path: &Path) -> bool {
    let path = comparison_path(path);
    let home = comparison_path(home);
    let Ok(rest) = path.strip_prefix(home) else {
        return false;
    };
    let parts: Vec<_> = rest.iter().map(|c| c.to_string_lossy()).collect();
    let parts: Vec<&str> = parts.iter().map(|c| c.as_ref()).collect();
    match parts.as_slice() {
        ["goals", ..] => true,
        ["orchestrate", _, file] => {
            ["units.tsv", "claims.tsv"].contains(file) || file.starts_with(".orch.lock")
        }
        ["orchestrate", _, "reports", file] => file.ends_with(".evidence.tsv"),
        ["orchestrate", _, _, file] => {
            ["units.tsv", "claims.tsv"].contains(file) || file.starts_with(".orch.lock")
        }
        ["orchestrate", _, _, "reports", file] => file.ends_with(".evidence.tsv"),
        _ => false,
    }
}
/// A variable that chooses which program runs makes even `git diff` a write.
fn steers_execution(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name == "PATH"
        || name == "RIPGREP_CONFIG_PATH"
        || ["GIT_", "LD_", "DYLD_"].iter().any(|p| name.starts_with(p))
}

fn shell_separator(escape: char) -> impl FnMut(char) -> bool {
    let mut quote = None;
    let mut escaped = false;
    move |c| {
        if std::mem::take(&mut escaped) {
            return false;
        }
        if c == escape && quote != Some('\'') {
            escaped = true;
            return false;
        }
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            return false;
        }
        if matches!(c, '\'' | '"') {
            quote = Some(c);
            return false;
        }
        matches!(c, '&' | '|' | ';' | '\n' | '\r')
    }
}

fn strip_discard_redirects(command: &str) -> std::borrow::Cow<'_, str> {
    static REDIR: OnceLock<regex::Regex> = OnceLock::new();
    let redir =
        REDIR.get_or_init(|| regex::Regex::new(r"2>&1|[12]?>/dev/null(\s|$|[;&|])").unwrap());
    redir.replace_all(command, "$1")
}

pub fn read_only_bash(command: &str) -> bool {
    if command.contains("$(") || command.contains('`') {
        return false;
    }
    let cleaned = strip_discard_redirects(command);
    if cleaned.contains('>') || cleaned.contains('<') {
        return false;
    }
    for segment in cleaned.split(shell_separator('\\')) {
        let mut words = segment.split_whitespace().peekable();
        while words.peek().is_some_and(|w| {
            w.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty()
                    && !steers_execution(k)
                    && k.chars().enumerate().all(|(i, c)| {
                        c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                    })
            })
        }) {
            words.next();
        }
        let Some(cmd) = words.next() else {
            if !segment.trim().is_empty() {
                return false;
            }
            continue;
        };
        match cmd {
            "ls" | "cat" | "head" | "tail" | "wc" | "pwd" | "echo" | "grep" | "which" | "type" => {
                ()
            }
            "rg" => {
                if words.any(|w| w == "--pre" || w.starts_with("--pre=")) {
                    return false;
                }
            }
            "find" => {
                if words.any(|w| {
                    w == "-delete"
                        || w.starts_with("-exec")
                        || w.starts_with("-fprint")
                        || w == "-ok"
                        || w == "-okdir"
                        || w == "-fls"
                }) {
                    return false;
                }
            }
            "git" => {
                let subcommand = words.next();
                if !subcommand.is_some_and(|w| {
                    [
                        "status",
                        "diff",
                        "log",
                        "show",
                        "rev-parse",
                        "ls-files",
                        "blame",
                    ]
                    .contains(&w)
                }) {
                    return false;
                }
                if matches!(subcommand, Some("diff" | "log" | "show"))
                    && words.any(|w| w == "--output" || w.starts_with("--output="))
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    !command.trim().is_empty()
}

pub(super) fn store_path(home: &Path, path: &str, cwd: Option<&str>) -> bool {
    let root = home.join("orchestrate");
    let under = |path: PathBuf, root: &Path| comparison_path(&path).starts_with(comparison_path(root));
    absolute(path, cwd).is_some_and(|p| under(p, &root))
        || resolved_path(path, cwd).is_some_and(|p| under(p, &real(&root)))
}

pub(super) fn planning_artifact(store: &Path, file: &str, path: &str, cwd: Option<&str>) -> bool {
    let relative = normalize(Path::new(file));
    absolute(path, cwd).is_some_and(|path| same_path(&path, &normalize(store).join(&relative)))
        && resolved_path(path, cwd).is_some_and(|path| same_path(&path, &real(store).join(&relative)))
}

#[cfg(windows)]
fn long_path(path: &Path) -> Option<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
    };
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;

    let mut input: Vec<u16> = normalize(path).as_os_str().encode_wide().collect();
    if input.contains(&0) {
        return None;
    }
    input.push(0);
    let mut output = vec![0; 32768];
    let len = unsafe { GetLongPathNameW(input.as_ptr(), output.as_mut_ptr(), output.len() as u32) };
    let len = len as usize;
    (len > 0 && len < output.len()).then(|| OsString::from_wide(&output[..len]).into())
}

fn same_brief_dir(a: &Path, b: &Path) -> bool {
    if same_path(a, b) {
        return true;
    }
    #[cfg(windows)]
    {
        // Expand 8.3 spellings without resolving directory links.
        long_path(a).zip(long_path(b)).is_some_and(|(a, b)| same_path(&a, &b))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(super) fn dispatcher_brief(store: &Path, path: &str, cwd: Option<&str>) -> bool {
    let briefs = store.join("briefs");
    let resolved_briefs = real(store).join("briefs");
    if !same_path(&real(&briefs), &resolved_briefs) {
        return false;
    }
    absolute(path, cwd).is_some_and(|p| {
        p.parent().is_some_and(|parent| same_brief_dir(parent, &briefs))
            && p.extension().is_some_and(|ext| ext == "md")
    }) && resolved_path(path, cwd).is_some_and(|p| {
        p.parent().is_some_and(|parent| same_path(parent, &resolved_briefs))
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
    let escape = if tool == "Bash" { '\\' } else { '`' };
    let has_command = |pattern: &regex::Regex| {
        command.split(shell_separator(escape)).any(|segment| pattern.is_match(segment.trim_start()))
    };
    static WAIT: OnceLock<regex::Regex> = OnceLock::new();
    if has_command(WAIT.get_or_init(|| regex::Regex::new(
        r"(?i)^(?:(?:do|then|else)\s+)?(?:(?:start-)?sleep|wait-(?:process|job|event)|watch|(?:axiom\s+)?orch\s+(?:--json\s+)?(?:schedule\s+next|status))(?:\s|$)"
    ).unwrap())) {
        return Some("Do not sleep or poll; hand control back to the engine watcher.");
    }
    if input.get("run_in_background").is_some_and(|v| v != &Value::Bool(false))
        || (tool == "Bash" && untracked_background(command))
        || (tool == "PowerShell" && command.contains('&'))
    {
        return Some("Background shell commands require an engine wake-up; use the supervisor.");
    }
    static MUTATION: OnceLock<regex::Regex> = OnceLock::new();
    if has_command(MUTATION.get_or_init(|| regex::Regex::new(
        r"(?i)^(?:(?:do|then|else)\s+)?(?:git\s+(?:push|(?:branch|tag)\s+(?:-d|--delete))|deploy|publish|rm\s+-[rf]*r[rf]*)(?:\s|$)"
    ).unwrap())) {
        return Some("Branch or irreversible changes require engine authorization; use the approval execution path, not a shell replay.");
    }
    if tool == "PowerShell" {
        return Some("PowerShell cannot be checked as read-only; use read-only Bash commands.");
    }
    if !read_only_bash(command) {
        return Some("Only read-only Bash is allowed in a model session; use orch for store changes.");
    }
    None
}

fn untracked_background(command: &str) -> bool {
    let cleaned = strip_discard_redirects(command);
    let mut amps = cleaned.match_indices(shell_separator('\\')).filter(|(_, token)| *token == "&").peekable();
    while let Some((position, _)) = amps.next() {
        if amps.next_if(|(next, _)| *next == position + 1).is_none() {
            return true;
        }
    }
    false
}

pub(super) fn poll_reason(
    home: &Path,
    session: &str,
    g: &Goal,
    event: &Value,
    input: &Value,
) -> Option<String> {
    let args = input.get("args")?.as_array()?;
    let args: Vec<_> = args
        .iter()
        .map(|arg| arg.as_str().unwrap_or(""))
        .filter(|&arg| arg != "--json")
        .collect();
    let (kind, cursor) = match args.as_slice() {
        ["schedule", "next", rest @ ..] => {
            let cursor = match rest.splitn(2, |&arg| arg == "--cursor").nth(1) {
                None => 0,
                Some(value) => match value.first().and_then(|arg| arg.parse::<u64>().ok()) {
                    Some(cursor) => cursor,
                    None => return Some("Schedule next received an invalid cursor.".into()),
                },
            };
            ("schedule next", cursor)
        }
        ["status", ..] => ("status", 0),
        _ => return None,
    };
    let progress = if g.project.is_some() {
        match crate::orch::store_for_goal(home, g).and_then(|store| base::events::last_seq(&store)) {
            Ok(progress) => Some(progress),
            Err(error) => {
                return Some(format!("Could not read engine progress for {kind}: {}", error.message));
            }
        }
    } else {
        None
    };
    let key = serde_json::json!([session, g.wish_id, event.get("agent_id"), kind, cursor, progress]);
    let marker = home.join("goals").join(format!(".poll-{:x}", Sha256::digest(key.to_string())));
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
