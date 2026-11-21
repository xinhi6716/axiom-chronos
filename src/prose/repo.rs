use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

use super::{text::*, Hit};

static COMMAND: OnceLock<fn(&str) -> Command> = OnceLock::new();

pub(crate) fn install_command_factory(factory: fn(&str) -> Command) {
    let _ = COMMAND.set(factory);
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = COMMAND.get()?("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(super) fn root(project: &Path) -> PathBuf {
    git(project, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .unwrap_or_else(|| project.into())
}

pub(super) fn origin(root: &Path) -> Option<String> {
    let url = git(root, &["remote", "get-url", "origin"])?;
    let found = rx!(r"(?i)^(?:(?:https?://|ssh://(?:git@)?|git://)github\.com(?::22)?/|git@github\.com:)([a-z0-9_.-]+/[a-z0-9_.-]+)/?$").captures(&url)?;
    let repo = found.get(1)?.as_str();
    Some(repo.strip_suffix(".git").unwrap_or(repo).to_owned())
}

fn name_exists(name: &str, root: &Path, source: Option<&Path>) -> Result<bool, String> {
    let candidate = root.join(name);
    if candidate
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .is_some_and(|(path, root)| path.starts_with(root))
    {
        return Ok(true);
    }
    if name.contains(['/', '\\']) {
        return Ok(false);
    }
    let command = COMMAND.get().ok_or("repo commands are not installed")?;
    let mut rg = command("rg");
    rg.args([
        "--no-config",
        "--color",
        "never",
        "--quiet",
        "--fixed-strings",
        "--word-regexp",
        "--hidden",
        "-g",
        "!.git/**",
        "-g",
        "!*.md",
        "-g",
        "!*.tsv",
    ]);
    if let Some(relative) = source.and_then(|path| path.strip_prefix(root).ok()) {
        rg.arg("-g").arg(format!(
            "!/{}",
            relative.to_string_lossy().replace('\\', "/")
        ));
    }
    let output = rg
        .args(["-e", name, "--", "."])
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => {
                "repo symbol checks require ripgrep (rg) on PATH".to_owned()
            }
            _ => format!("cannot run rg: {err}"),
        })?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "rg failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

const KNOWN_TOOLS: &[&str] = &[
    "cargo", "git", "rg", "npm", "npx", "node", "pnpm", "yarn", "python", "pip", "uv", "rustc",
    "rustup", "clippy", "rustfmt", "gh", "curl", "bash", "sh", "make", "docker", "sed", "grep",
];

fn repo_name<'a>(span: &'a str, before: &str) -> Option<&'a str> {
    let name = span.strip_suffix("()").unwrap_or(span);
    if name.starts_with('-') || KNOWN_TOOLS.contains(&name) {
        return None;
    }
    if path_pattern()
        .find(span)
        .is_some_and(|m| m.as_str() == span)
        || rx!(r"^(?:[\w-][\w.-]*)?\.[A-Za-z][\w-]*$").is_match(span)
    {
        return Some(span);
    }
    if !rx!(r"^(?:[A-Za-z_]\w*::)*[A-Za-z_]\w*$").is_match(name) {
        return None;
    }
    if span != name || rx!(r"(?i)\b(?:exports?|defines?|declares?)\s+$").is_match(before) {
        return Some(name);
    }
    if name.starts_with("std::")
        || matches!(
            name,
            "BTreeMap"
                | "BTreeSet"
                | "BinaryHeap"
                | "HashMap"
                | "HashSet"
                | "LinkedList"
                | "VecDeque"
        )
    {
        return None;
    }
    (name.contains('_')
        || name.contains("::")
        || rx!(r"[a-z0-9][A-Z]|[A-Z]{2}[a-z]").is_match(name))
    .then_some(name)
}

pub(super) fn check_code_names(
    doc: &Markdown<'_>,
    root: &Path,
    source: Option<&Path>,
    out: &mut Vec<Hit>,
) {
    let mut seen = BTreeMap::new();
    for &(line, raw) in &doc.prose {
        for (range, span) in inline_code(raw) {
            let Some(code) = repo_name(span, &raw[..range.start]) else {
                continue;
            };
            match seen
                .entry(code)
                .or_insert_with(|| name_exists(code, root, source))
            {
                Ok(true) => {}
                Ok(false) => hit(out, "code-name", line, code),
                Err(e) => hit(out, "code-name-search", line, e),
            }
        }
    }
}
