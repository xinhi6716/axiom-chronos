use super::super::{model::{Run, WishRequest}, palette::fuzzy, superswitch::Activation};
use gpui_kit::SharedString;
use std::{collections::BTreeSet, ops::Range, path::{Path, PathBuf}, process::{Command, Output, Stdio}, sync::{mpsc, Arc}, time::Duration};

const GIT_TIMEOUT: Duration = Duration::from_secs(6);
const RECENT_LIMIT: usize = 5;
/// The most entries the `@` list reads from a git repository, and from a folder walked by hand.
const FILE_CAP: usize = 200_000;
const WALK_CAP: usize = 50_000;
const WALK_DEPTH: usize = 16;
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
/// Folders a hand walk never enters: hidden ones, and these.
const SKIP_DIRS: [&str; 3] = ["node_modules", "__pycache__", "target"];
pub(super) const MENTION_LIMIT: usize = 50;

/// What a git probe found about the chosen folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum FolderCheck {
    Idle,
    Checking,
    Repo { head: Head, changes: usize },
    NotRepo,
    Missing,
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Head {
    Branch(String),
    Detached(String),
    Unborn(String),
}

/// Why Start is disabled. The text is shown beside the button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Blocked {
    NoFolder,
    FolderMissing,
    Checking,
    NoWish,
    BadTurns,
    BadBudgets,
    BadCodexLimit,
}

impl Blocked {
    pub(in crate::desktop) fn reason(self) -> &'static str {
        match self {
            Self::NoFolder => "Choose a project folder to start.",
            Self::FolderMissing => "Pick a folder that exists to start.",
            Self::Checking => "Checking the folder first…",
            Self::NoWish => "Write your wish to start.",
            Self::BadBudgets => "Fix advanced research budgets in Settings.",
            Self::BadCodexLimit => "Fix the Codex parallel limit in Settings.",
            Self::BadTurns => "Maximum turns must be a whole number above 0.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct Ready {
    pub wish: String,
    pub max_turns: Option<u32>,
}

/// Decides whether Start is available. A folder that merely warns does not block.
pub(in crate::desktop) fn validate(has_folder: bool, check: &FolderCheck, wish: &str, turns: &str) -> Result<Ready, Blocked> {
    if !has_folder {
        return Err(Blocked::NoFolder);
    }
    match check {
        FolderCheck::Missing => return Err(Blocked::FolderMissing),
        FolderCheck::Checking => return Err(Blocked::Checking),
        _ => {}
    }
    let wish = wish.trim();
    if wish.is_empty() {
        return Err(Blocked::NoWish);
    }
    let max_turns = parse_turns(turns).ok_or(Blocked::BadTurns)?;
    Ok(Ready { wish: wish.to_owned(), max_turns })
}

/// `Some(None)` is blank (no limit), `Some(Some(n))` a limit, `None` something that is not a turn count.
pub(in crate::desktop) fn parse_turns(text: &str) -> Option<Option<u32>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(None);
    }
    match text.parse::<u32>() {
        Ok(n) if n > 0 => Some(Some(n)),
        _ => None,
    }
}

/// Text in the wish box is the only thing Cancel can lose.
pub(in crate::desktop) fn asks_before_discarding(wish: &str) -> bool {
    !wish.trim().is_empty()
}

/// The request Start sends. The council is on only when the switch was turned on in this dialog.
pub(in crate::desktop) fn request(cwd: PathBuf, ready: Ready, creative: bool, research: &Activation, budgets: crate::council::Budgets) -> WishRequest {
    WishRequest { cwd, wish: ready.wish, creative, max_turns: ready.max_turns, advanced_research: research.is_on(), council_budgets:research.is_on().then_some(budgets), codex_max_parallel:None }
}

/// Reads `git status --porcelain=v2 --branch`.
pub(in crate::desktop) fn parse_status(out: &str) -> FolderCheck {
    let (mut oid, mut branch) = ("", "");
    let mut changes = 0;
    for line in out.lines().filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            oid = rest;
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest;
        } else if !line.starts_with('#') {
            changes += 1;
        }
    }
    let head = if branch == "(detached)" {
        Head::Detached(oid.chars().take(7).collect())
    } else if oid == "(initial)" {
        Head::Unborn(branch.to_owned())
    } else {
        Head::Branch(branch.to_owned())
    };
    FolderCheck::Repo { head, changes }
}

pub(super) fn classify_git(success: bool, stdout: &str, stderr: &str) -> FolderCheck {
    if success {
        return parse_status(stdout);
    }
    if stderr.to_ascii_lowercase().contains("not a git repository") {
        return FolderCheck::NotRepo;
    }
    FolderCheck::Unknown(stderr.lines().next().unwrap_or("git failed").trim().to_owned())
}

/// A git command in `folder` that takes no locks and opens no console window.
pub(super) fn git(folder: &Path, args: &[&str]) -> Command {
    let mut git = crate::base::proc::cmd("git");
    git.args(args).current_dir(folder).env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        git.creation_flags(CREATE_NO_WINDOW);
    }
    git
}

/// Runs a command with a deadline, so a hung drive cannot hold the dialog. `Err` is the deadline.
fn output_within(mut command: Command, deadline: Duration) -> Result<std::io::Result<Output>, ()> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(command.output());
    });
    receive.recv_timeout(deadline).map_err(|_| ())
}

/// Runs on a background thread.
pub(super) fn check_folder(folder: &Path) -> FolderCheck {
    if !folder.is_dir() {
        return FolderCheck::Missing;
    }
    match output_within(git(folder, &["status", "--porcelain=v2", "--branch"]), GIT_TIMEOUT) {
        Ok(Ok(output)) => classify_git(
            output.status.success(),
            &String::from_utf8_lossy(&output.stdout),
            &String::from_utf8_lossy(&output.stderr),
        ),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => FolderCheck::Unknown("git is not installed".to_owned()),
        Ok(Err(error)) => FolderCheck::Unknown(error.to_string()),
        Err(_) => FolderCheck::Unknown("git did not answer in time".to_owned()),
    }
}

/// The `@word` being typed at the cursor: the byte range of the whole word, `@` included, and the
/// part typed so far after the `@`. An `@` right after a letter or digit, as in an email address,
/// does not start one.
pub(in crate::desktop) fn mention_at(text: &str, cursor: usize) -> Option<(Range<usize>, &str)> {
    let before = text.get(..cursor)?;
    let at = before.rfind('@')?;
    let query = &before[at + 1..];
    if query.contains(char::is_whitespace) {
        return None;
    }
    if before[..at].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '@') {
        return None;
    }
    let rest = &text[cursor..];
    let end = cursor + rest.find(char::is_whitespace).unwrap_or(rest.len());
    Some((at..end, query))
}

/// The range an accepted path replaces, but only when the `@word` at the cursor is still the one
/// the list was ranked for. Once the cursor sits in another word, the list is stale.
pub(in crate::desktop) fn mention_span_for(text: &str, cursor: usize, query: &str) -> Option<Range<usize>> {
    mention_at(text, cursor).filter(|(_, typed)| *typed == query).map(|(span, _)| span)
}

/// What replaces the `@word`: the path, quoted when it holds spaces, and a space after it unless
/// one already follows.
pub(in crate::desktop) fn mention_insert(path: &str, space_follows: bool) -> String {
    let path = if path.contains(char::is_whitespace) { format!("\"{path}\"") } else { path.to_owned() };
    if space_follows {
        path
    } else {
        format!("{path} ")
    }
}

/// A project's files and the folders that hold them, as relative paths with `/`. Folders end
/// with `/`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct Listing {
    pub entries: Vec<String>,
    /// More files existed than were read.
    pub truncated: bool,
}

/// The listing for some files: each file, and every folder on the way to one.
pub(in crate::desktop) fn listing_from_files<'a>(files: impl IntoIterator<Item = &'a str>, cap: usize) -> Listing {
    let mut entries = BTreeSet::new();
    let mut truncated = false;
    let mut count = 0;
    for file in files {
        let file = file.trim_start_matches("./");
        if file.is_empty() || file.ends_with('/') {
            continue;
        }
        if count == cap {
            truncated = true;
            break;
        }
        count += 1;
        for (at, _) in file.match_indices('/') {
            entries.insert(file[..=at].to_owned());
        }
        entries.insert(file.to_owned());
    }
    Listing { entries: entries.into_iter().collect(), truncated }
}

/// One line of a `.gitignore`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    pattern: String,
    dir_only: bool,
    anchored: bool,
    negate: bool,
}

/// The rules of a top-level `.gitignore`, for folders that are not git repositories. Inside a
/// repository git itself answers, with every `.gitignore` and exclude file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct IgnoreRules(Vec<Rule>);

impl IgnoreRules {
    pub(in crate::desktop) fn parse(text: &str) -> Self {
        let rules = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (negate, line) = line.strip_prefix('!').map_or((false, line), |rest| (true, rest));
                let (dir_only, line) = line.strip_suffix('/').map_or((false, line), |rest| (true, rest));
                let line = line.strip_prefix("**/").unwrap_or(line);
                let anchored = line.contains('/');
                Rule { pattern: line.trim_start_matches('/').to_owned(), dir_only, anchored, negate }
            })
            .collect();
        Self(rules)
    }

    /// Whether `rel`, a path relative to the folder, is ignored. The last rule that matches wins.
    pub(in crate::desktop) fn ignored(&self, rel: &str, is_dir: bool) -> bool {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let mut ignored = false;
        for rule in &self.0 {
            if rule.dir_only && !is_dir {
                continue;
            }
            if glob(&rule.pattern, if rule.anchored { rel } else { name }) {
                ignored = !rule.negate;
            }
        }
        ignored
    }
}

/// Shell-style matching: `*` within one path segment, `**` across segments, `?` one character.
pub(in crate::desktop) fn glob(pattern: &str, text: &str) -> bool {
    fn matches(p: &[char], t: &[char]) -> bool {
        match p {
            [] => t.is_empty(),
            ['*', '*', rest @ ..] => {
                let rest = rest.strip_prefix(&['/']).unwrap_or(rest);
                (0..=t.len()).any(|i| matches(rest, &t[i..]))
            }
            ['*', rest @ ..] => (0..=t.len()).take_while(|&i| i == 0 || t[i - 1] != '/').any(|i| matches(rest, &t[i..])),
            ['?', rest @ ..] => t.first().is_some_and(|&c| c != '/') && matches(rest, &t[1..]),
            [c, rest @ ..] => t.first() == Some(c) && matches(rest, &t[1..]),
        }
    }
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    matches(&p, &t)
}

/// Lists a folder that git does not track by walking it, skipping hidden folders, the usual
/// build and dependency folders and what its top-level `.gitignore` names.
pub(in crate::desktop) fn walk(root: &Path, cap: usize) -> Listing {
    let rules = IgnoreRules::parse(&std::fs::read_to_string(root.join(".gitignore")).unwrap_or_default());
    let mut entries = vec![];
    let mut truncated = false;
    let mut stack = vec![(root.to_path_buf(), String::new(), 0usize)];
    'walk: while let Some((dir, prefix, depth)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        let mut children: Vec<(String, bool)> = read
            .filter_map(|entry| {
                let entry = entry.ok()?;
                // Symbolic links are listed but never followed, so a loop cannot trap the walk.
                let is_dir = entry.file_type().ok()?.is_dir();
                Some((entry.file_name().into_string().ok()?, is_dir))
            })
            .collect();
        children.sort();
        for (name, is_dir) in children {
            if name.starts_with('.') || (is_dir && SKIP_DIRS.contains(&name.as_str())) {
                continue;
            }
            let rel = format!("{prefix}{name}");
            if rules.ignored(&rel, is_dir) {
                continue;
            }
            if entries.len() == cap {
                truncated = true;
                break 'walk;
            }
            if is_dir {
                entries.push(format!("{rel}/"));
                if depth + 1 < WALK_DEPTH {
                    stack.push((dir.join(&name), format!("{rel}/"), depth + 1));
                }
            } else {
                entries.push(rel);
            }
        }
    }
    entries.sort();
    Listing { entries, truncated }
}

/// The files `@` can offer. In a git repository git lists them, tracked and untracked but not
/// ignored, which stays fast on big repositories; any other folder is walked.
pub(super) fn list_files(folder: &Path) -> Result<Listing, String> {
    if !folder.is_dir() {
        return Err("the folder does not exist".to_owned());
    }
    let command = git(folder, &["-c", "core.quotepath=off", "ls-files", "-z", "--cached", "--others", "--exclude-standard"]);
    match output_within(command, LIST_TIMEOUT) {
        Ok(Ok(output)) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            Ok(listing_from_files(stdout.split('\0'), FILE_CAP))
        }
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.to_ascii_lowercase().contains("not a git repository") {
                Ok(walk(folder, WALK_CAP))
            } else {
                Err(stderr.lines().next().unwrap_or("git failed").trim().to_owned())
            }
        }
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(walk(folder, WALK_CAP)),
        Ok(Err(error)) => Err(error.to_string()),
        Err(()) => Err("git did not answer in time".to_owned()),
    }
}

/// One path offered for an `@word`, with the byte offsets of its matched characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct PathHit {
    pub entry: usize,
    pub marks: Vec<usize>,
}

fn path_depth(path: &str) -> usize {
    path.trim_end_matches('/').matches('/').count()
}

/// The entries that best match `query`, best first. A match in the file or folder name counts
/// double; a query with `/` in it is matched against the whole path. Ties go to the shorter path.
/// An empty query lists the top of the project, folders first.
pub(in crate::desktop) fn rank_paths(entries: &[String], query: &str, limit: usize) -> Vec<PathHit> {
    let query = query.replace('\\', "/");
    if query.is_empty() {
        let mut top: Vec<usize> = (0..entries.len()).filter(|&i| path_depth(&entries[i]) == 0).collect();
        top.sort_by_key(|&i| (!entries[i].ends_with('/'), entries[i].to_lowercase()));
        return top.into_iter().take(limit).map(|entry| PathHit { entry, marks: vec![] }).collect();
    }
    let by_path_only = query.contains('/');
    let mut scored: Vec<(i32, usize, Vec<usize>)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, path)| {
            let trimmed = path.trim_end_matches('/');
            let name_at = trimmed.rfind('/').map_or(0, |slash| slash + 1);
            let by_name = (!by_path_only)
                .then(|| fuzzy(&query, &trimmed[name_at..]))
                .flatten()
                .map(|m| (m.score * 2, m.positions.into_iter().map(|p| p + name_at).collect::<Vec<_>>()));
            let by_path = fuzzy(&query, trimmed).map(|m| (m.score, m.positions));
            let (score, marks) = match (by_name, by_path) {
                (Some(name), Some(path)) => if name.0 >= path.0 { name } else { path },
                (name, path) => name.or(path)?,
            };
            Some((score, i, marks))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0).then(entries[a.1].len().cmp(&entries[b.1].len())).then(entries[a.1].cmp(&entries[b.1]))
    });
    scored.into_iter().take(limit).map(|(_, entry, marks)| PathHit { entry, marks }).collect()
}

/// What the `@` list knows about the chosen folder's files.
#[derive(Clone, Debug)]
pub(super) enum Files {
    None,
    Loading(PathBuf),
    Ready(PathBuf, Arc<Listing>),
    Failed(PathBuf, String),
}

/// The `@word` being completed and the paths offered for it.
pub(super) struct Mention {
    pub(super) query: String,
    pub(super) hits: Vec<PathHit>,
    /// The listing `hits` index into; `None` until the first ranking arrives.
    pub(super) listing: Option<Arc<Listing>>,
    pub(super) selected: usize,
}

/// The folders of past runs, one entry each, in the order the runs are listed.
pub(in crate::desktop) fn recent_projects(runs: &[Run]) -> Vec<(SharedString, PathBuf)> {
    let mut seen: Vec<(SharedString, PathBuf)> = Vec::new();
    for run in runs {
        if let Some(cwd) = &run.cwd {
            if !seen.iter().any(|(_, known)| known == cwd) {
                seen.push((run.project.clone(), cwd.clone()));
            }
        }
    }
    seen.truncate(RECENT_LIMIT);
    seen
}
