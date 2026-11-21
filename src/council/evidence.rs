use super::member::Ask;
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

const NAMED_DIRS_MAX: usize = 16;

/// CLI paths use ordinary Windows spelling even when obtained from canonicalize().
pub(crate) fn plain_path(path: &Path) -> PathBuf {
    if cfg!(windows) {
        let text = path.to_string_lossy();
        PathBuf::from(if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else { text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned() })
    } else { path.to_path_buf() }
}

/// Directory spelling for comparison: one separator, no trailing one, and on Windows one case.
pub(super) fn dir_key(path: &Path) -> String {
    let text = plain_path(path).to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.to_owned()
    }
}

/// Directories under `home` that `question` names by absolute path; a named file gives its
/// directory. Only plain components are followed, so nothing outside `home` comes in.
pub(super) fn named_dirs(home: &Path, question: &str) -> Vec<PathBuf> {
    let needle = dir_key(home);
    if needle.is_empty() {
        return vec![];
    }
    let text = question.replace('\\', "/");
    let hay = if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.clone()
    };
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = hay[from..].find(&needle) {
        from += at + needle.len();
        let tail = &text[from..];
        let end = tail
            .find(|c: char| c.is_whitespace() || "\"'`<>|*?,;()[]{}".contains(c))
            .unwrap_or(tail.len());
        let rest = tail[..end].trim_end_matches(['.', ':']);
        if !rest.starts_with('/') {
            continue;
        }
        let parts: Vec<&str> = rest
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        if parts.is_empty()
            || parts.iter().any(|p| {
                !matches!(Path::new(p).components().next(), Some(Component::Normal(_)))
                    || p.contains(':')
            })
        {
            continue;
        }
        let path = parts
            .iter()
            .fold(home.to_path_buf(), |path, part| path.join(part));
        let dir = if path.is_dir() {
            path
        } else if path.is_file() {
            match path.parent() {
                Some(parent) => parent.to_path_buf(),
                None => continue,
            }
        } else {
            continue;
        };
        if !found.contains(&dir) {
            found.push(dir);
        }
        if found.len() >= NAMED_DIRS_MAX {
            break;
        }
    }
    found
}

/// What a member may read for a council or research turn: the project (its cwd), the data
/// home, the wish's store, and any directory under the data home that the question names.
/// Members read the evidence where it lies, read-only, instead of receiving it in the prompt.
/// Directories that do not exist are left out, and each appears once.
pub fn evidence_dirs(
    cwd: &Path,
    home: &Path,
    store: Option<&Path>,
    question: &str,
) -> Vec<PathBuf> {
    let mut dirs = vec![cwd.to_path_buf(), home.to_path_buf()];
    dirs.extend(store.map(Path::to_path_buf));
    dirs.extend(named_dirs(home, question));
    let mut seen = HashSet::new();
    dirs.retain(|dir| dir.is_dir() && seen.insert(dir_key(dir)));
    dirs
}

/// Discover only council/research stage layouts beneath authorised roots, not arbitrary
/// directories elsewhere on disk. Denies override broad ancestor evidence grants.
fn sibling_dirs(ask: &Ask, member: &str, extra: Option<&Path>) -> Vec<PathBuf> {
    seat_dirs(ask.cwd, ask.readable, Some(member), extra)
}

pub(super) fn private_seat_dirs(cwd: &Path, readable: &[PathBuf], work: &Path) -> Vec<PathBuf> {
    seat_dirs(cwd, readable, None, Some(work))
}

fn seat_dirs(cwd: &Path, readable: &[PathBuf], member: Option<&str>, extra: Option<&Path>) -> Vec<PathBuf> {
    let mut stages = Vec::new();
    for root in std::iter::once(cwd)
        .chain(readable.iter().map(PathBuf::as_path))
        .chain(extra)
    {
        stages.push(root.to_path_buf());
        if root
            .file_name()
            .is_some_and(|n| super::MEMBERS.iter().any(|m| n == *m))
        {
            stages.extend(root.parent().map(Path::to_path_buf));
        }
        for program in [root.join("research/program"), root.join("program")] {
            if program.is_dir() {
                if let Ok(entries) = std::fs::read_dir(program) {
                    for entry in entries.flatten().filter(|e| e.path().is_dir()) {
                        stages.push(entry.path());
                        stages.push(entry.path().join("council"));
                    }
                }
            }
        }
        stages.push(root.join("council"));
        stages.push(root.join("astra/council"));
        stages.push(root.join("scratch/council"));
    }
    let mut denied = Vec::new();
    for stage in stages {
        if member.is_some_and(|m| !stage.join(m).is_dir()) && !stage.ends_with("scratch/council") {
            continue;
        }
        for name in super::MEMBERS {
            let path = stage.join(name);
            if Some(name) != member && path.is_dir() && !denied.contains(&path) {
                denied.push(path);
            }
        }
    }
    denied
}

pub(super) fn deny_claude_siblings(argv: &mut Vec<String>, ask: &Ask, member: &str) {
    for dir in sibling_dirs(ask, member, ask.raw_path.and_then(Path::parent)) {
        for tool in ["Read", "Glob", "Grep"] {
            argv.extend([
                "--disallowedTools".into(),
                format!("{tool}({}/**)", plain_path(&dir).display()),
            ]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_paths_have_plain_cli_spelling() {
        for (source, windows) in [
            (r"\\?\C:\store\argon\schema.json", r"C:\store\argon\schema.json"),
            (r"\\?\UNC\server\share\argon", r"\\server\share\argon"),
            (r"C:\store\argon", r"C:\store\argon"),
        ] {
            let expected = if cfg!(windows) { windows } else { source };
            assert_eq!(plain_path(Path::new(source)), PathBuf::from(expected));
        }
    }

    #[test]
    fn evidence_is_the_project_the_home_the_store_and_what_the_question_names_under_home() {
        let root = tempfile::tempdir().unwrap();
        let (cwd, home) = (root.path().join("project"), root.path().join("home"));
        let store = home.join("orchestrate").join("proj").join("w-1-abc");
        let (refs, pstack, elsewhere) = (
            home.join("refs"),
            home.join("refs").join("pstack"),
            root.path().join("elsewhere"),
        );
        for dir in [&cwd, &store, &pstack, &elsewhere] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(refs.join("brief.md"), "brief").unwrap();
        let spell = |p: &Path| p.display().to_string().replace('\\', "/");
        let question = format!(
            "Read {} first; the foundation is Pstack at {} (adopt it). Not {}, not {}/../elsewhere, not {}/missing, and the home itself is {}.",
            spell(&refs.join("brief.md")),
            spell(&pstack),
            spell(&elsewhere),
            spell(&home),
            spell(&home),
            spell(&home)
        );
        assert_eq!(
            evidence_dirs(&cwd, &home, Some(&store), &question),
            vec![
                cwd.clone(),
                home.clone(),
                store.clone(),
                refs.clone(),
                pstack.clone()
            ]
        );
        assert_eq!(
            evidence_dirs(&cwd, &root.path().join("no-home"), Some(&cwd), ""),
            vec![cwd.clone()]
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_question_may_name_home_in_another_case_or_with_backslashes() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("Home");
        std::fs::create_dir_all(home.join("refs")).unwrap();
        let question = format!("see {}\\REFS\\.", home.display().to_string().to_uppercase());
        assert_eq!(named_dirs(&home, &question), vec![home.join("REFS")]);
    }
}

