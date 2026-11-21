use crate::base::{self, proc, Failure, Res};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Component, Path},
    process::{Command, Stdio},
    sync::LazyLock,
};

fn unavailable(message: impl ToString) -> Failure {
    Failure::new("history_unavailable", message.to_string())
}

fn output(command: &mut Command) -> Res<String> {
    let result = command.stdin(Stdio::null()).output().map_err(|error| {
        unavailable(format!("{}: {error}", command.get_program().to_string_lossy()))
    })?;
    if !result.status.success() {
        return Err(unavailable(format!("{}: {}", command.get_program().to_string_lossy(),
            String::from_utf8_lossy(&result.stderr).trim())));
    }
    String::from_utf8(result.stdout).map_err(unavailable)
}

fn git(project: &Path) -> Command {
    let mut command = proc::cmd("git");
    command.current_dir(project).args(["--no-pager", "--literal-pathspecs"]);
    command
}

fn location(source: &str) -> Option<(&str, Option<(u32, u32)>)> {
    let (path, range) = if let Some((path, lines)) = source.rsplit_once(':') {
        let (first, last) = lines.split_once('-').unwrap_or((lines, lines));
        let (first, last) = (first.parse::<u32>().ok()?, last.parse::<u32>().ok()?);
        if first == 0 || last < first { return None; }
        (path, Some((first, last)))
    } else {
        (source, None)
    };
    if path.is_empty() || path.contains([':', '\\', '\0'])
        || !Path::new(path).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    Some((path, range))
}

fn history(project: &Path, path: &str, range: Option<(u32, u32)>) -> Res<String> {
    let mut command = git(project);
    command.args(["log", "--no-patch", "--no-ext-diff", "--no-textconv", "--format=%H%n%B"]);
    if let Some((first, last)) = range {
        let tracked = output(git(project).args(["ls-tree", "HEAD", "--", path]))?;
        if tracked.split_whitespace().nth(1) == Some("blob") {
            return output(command.arg(format!("-L{first},{last}:{path}")));
        }
    }
    output(command.args(["--follow", "--", path]))
}

fn discussions(history: &str, mut fetch: impl FnMut(u64) -> Res<Value>) -> Vec<Value> {
    static PR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:\bpull request\s+#|\bPR\s+#|\(#)([1-9][0-9]*)\b").unwrap()
    });
    let mut seen = BTreeSet::new();
    let mut results = Vec::new();
    for hit in PR.captures_iter(history) {
        let raw = hit.get(1).unwrap().as_str();
        if !seen.insert(raw) {
            continue;
        }
        let entry = match raw.parse::<u64>() {
            Ok(number) => fetch(number).unwrap_or_else(|error| {
                json!({"number":number,"status":"unavailable","reason":error.message})
            }),
            Err(error) => json!({"number":raw,"status":"unavailable","reason":error.to_string()}),
        };
        results.push(entry);
    }
    results
}

fn pull_request(project: &Path, number: u64) -> Res<Value> {
    let remote = output(git(project).args(["remote", "get-url", "origin"]))?;
    let remote = remote.trim().trim_end_matches('/');
    let slug = ["https://github.com/", "git@github.com:", "ssh://git@github.com/"]
        .iter().find_map(|prefix| remote.strip_prefix(prefix))
        .ok_or_else(|| unavailable(format!("PR #{number}: no GitHub origin for this project")))?;
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    let (owner, repo) = slug.split_once('/').ok_or_else(|| unavailable("invalid GitHub repository"))?;
    if ![owner, repo].iter().all(|v| !v.is_empty() && *v != "." && *v != ".."
        && v.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))) {
        return Err(unavailable("invalid GitHub repository"));
    }
    let argv = base::resolve_command("AXIOM_GH_CMD", "gh")?;
    let get = |route: String, pages: bool, projection: &str| -> Res<Value> {
        let mut command = proc::command(&argv);
        command.current_dir(project).env("GH_PROMPT_DISABLED", "1")
            .args(["api", "--hostname", "github.com", "--method", "GET"]);
        if pages { command.args(["--paginate", "--slurp"]); }
        let raw = output(command.arg(format!("repos/{slug}/{route}")).args(["--jq", projection]))?;
        serde_json::from_str(&raw).map_err(unavailable)
    };
    let thread = "[.[][] | {author:.user.login, body, url:.html_url}]";
    Ok(json!({
        "pull_request":get(format!("pulls/{number}"), false, "{number,title,author:.user.login,body,url:.html_url}")?,
        "comments":get(format!("issues/{number}/comments"), true, thread)?,
        "reviews":get(format!("pulls/{number}/reviews"), true, "[.[][] | {author:.user.login,state,body,url:.html_url}]")?,
        "review_comments":get(format!("pulls/{number}/comments"), true, thread)?,
    }))
}

pub(super) fn locations<'a>(values: impl Iterator<Item = &'a Value>) -> BTreeSet<String> {
    values.filter_map(Value::as_str)
        .map(|source| source.replace('\\', "/"))
        .filter(|source| location(source).is_some())
        .collect()
}

pub(super) fn for_locations(project: &Path, sources: &BTreeSet<String>) -> Res<Value> {
    if sources.is_empty() {
        return Ok(json!({"locations":[],"pull_requests":[]}));
    }
    let mut checkout = None;
    for ancestor in project.ancestors() {
        match std::fs::symlink_metadata(ancestor.join(".git")) {
            Ok(_) => {
                let info = output(git(project).args(["rev-parse", "--show-toplevel", "--show-prefix"]))?;
                let (root, prefix) = info.split_once('\n')
                    .ok_or_else(|| unavailable("Git did not return a worktree root and prefix"))?;
                let root = Path::new(root.trim_end_matches('\r')).to_path_buf();
                let head = git(&root).args(["rev-parse", "--verify", "--quiet", "HEAD"])
                    .output().map_err(unavailable)?;
                match head.status.code() {
                    Some(0) => checkout = Some((root, prefix.trim_end_matches(['\r', '\n']).to_owned())),
                    Some(1) if head.stderr.is_empty() => {}
                    _ => return Err(unavailable(String::from_utf8_lossy(&head.stderr))),
                }
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(unavailable(error)),
        }
    }
    let mut locations = Vec::new();
    let mut commits = String::new();
    for source in sources {
        let Some((path, range)) = location(source) else { continue; };
        let records = match &checkout {
            Some((root, prefix)) => history(root, &format!("{prefix}{path}"), range)?,
            None => String::new(),
        };
        commits.push_str(&records);
        commits.push('\n');
        locations.push(json!({"source":source, "history":if records.is_empty() { "no record" } else { &records }}));
    }
    Ok(json!({"locations":locations,"pull_requests":discussions(&commits, |id| pull_request(project, id))}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attaches_each_named_pull_request_discussion_once() {
        let mut fetched = Vec::new();
        let result = discussions("Merge pull request #42 from fixture\nFix from PR #17\nBackport (#42)\nIssue #13", |id| {
            fetched.push(id);
            if id == 42 {
                return Err(Failure::new("history_unavailable", "fixture offline"));
            }
            Ok(json!({"number":id,"comments":["author rationale"]}))
        });
        assert_eq!(fetched, vec![42, 17]);
        assert_eq!(result, vec![
            json!({"number":42,"status":"unavailable","reason":"fixture offline"}),
            json!({"number":17,"comments":["author rationale"]}),
        ]);
    }
}
