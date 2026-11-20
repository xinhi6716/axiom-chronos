use super::member::Ask;
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    process::Command,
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

/// agy has no path-deny option. Give it a physical evidence view without sibling
/// directories or symlinks back into the original tree, and translate prompt paths.
pub(super) struct EvidenceCopy {
    root: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) readable: Vec<PathBuf>,
    pub(super) prompt: String,
}
impl Drop for EvidenceCopy {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("agy evidence cleanup failed ({}): {error}", self.root.display());
        }
    }
}
pub(super) fn agy_evidence(ask: &Ask, schema_path: &Path) -> std::io::Result<Option<EvidenceCopy>> {
    let denied = sibling_dirs(ask, "argon", schema_path.parent());
    if denied.is_empty() {
        return Ok(None);
    }
    let root = scratch(ask.cwd, schema_path, ".argon-evidence-")?;
    let mut view = EvidenceCopy {
        root,
        cwd: PathBuf::new(),
        readable: vec![],
        prompt: ask.prompt.clone(),
    };
    let excluded: Vec<_> = denied
        .iter()
        .chain(std::iter::once(&view.root))
        .map(|p| dir_key(&p.canonicalize().unwrap_or_else(|_| p.clone())))
        .collect();
    fn copy(src: &Path, dst: &Path, excluded: &[String]) -> std::io::Result<()> {
        if src.file_name().is_some_and(|n| {
            n.to_string_lossy().starts_with(".argon-evidence-")
                || n.to_string_lossy().starts_with(".agy-plan-temp-")
        }) {
            return Ok(());
        }
        let real = match src.canonicalize() {
            Ok(real) => real,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(std::io::Error::other(format!("{}: {e}", src.display()))),
        };
        let key = dir_key(&real);
        if excluded
            .iter()
            .any(|p| key == *p || key.starts_with(&format!("{p}/")))
        {
            return Ok(());
        }
        let meta = std::fs::symlink_metadata(src)?;
        if meta.file_type().is_symlink() {
            return Ok(());
        }
        if meta.is_dir() {
            std::fs::create_dir_all(dst)?;
            for entry in std::fs::read_dir(src)? {
                let entry = entry?;
                match copy(&entry.path(), &dst.join(entry.file_name()), excluded) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    other => other?,
                }
            }
        } else if meta.is_file() {
            if meta.len() == 0 && src.extension().is_some_and(|e| e == "lock") {
                return Ok(());
            }
            let mut input = std::fs::File::open(src)?;
            input.lock_shared()?;
            let mut output = std::fs::File::create(dst)?;
            std::io::copy(&mut input, &mut output)?;
        }
        Ok(())
    }
    let mut mappings = Vec::new();
    let mut copied: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (i, src) in std::iter::once(ask.cwd)
        .chain(ask.readable.iter().map(PathBuf::as_path))
        .enumerate()
    {
        let real = src.canonicalize()?;
        let dst = if let Some((base, dst)) = copied.iter().find(|(base, _)| real.starts_with(base))
        {
            dst.join(real.strip_prefix(base).unwrap())
        } else {
            let dst = view.root.join(format!("evidence-{i}"));
            copy(src, &dst, &excluded)?;
            copied.push((real, dst.clone()));
            dst
        };
        if !dst.is_dir() {
            continue;
        }
        if i == 0 {
            view.cwd = dst.clone();
        } else {
            view.readable.push(dst.clone());
        }
        mappings.push((
            src.to_string_lossy().into_owned(),
            dst.to_string_lossy().into_owned(),
        ));
    }
    fn replace_path(text: &str, path: &str, replacement: &str) -> String {
        let pattern = regex::escape(&path.replace('\\', "/")).replace('/', r"[/\\]+");
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(cfg!(windows))
            .build()
            .unwrap()
            .replace_all(text, regex::NoExpand(replacement))
            .into_owned()
    }
    let mut protected = Vec::new();
    for dir in &denied {
        for spelling in [
            dir.to_string_lossy().into_owned(),
            dir.to_string_lossy().replace('\\', "/"),
        ] {
            let placeholder = format!("__COUNCIL_DENIED_{}__", protected.len());
            view.prompt = replace_path(&view.prompt, &spelling, &placeholder);
            protected.push((placeholder, spelling));
        }
    }
    mappings.sort_by_key(|(src, _)| std::cmp::Reverse(src.len()));
    for (i, (src, _)) in mappings.iter().enumerate() {
        let placeholder = format!("__COUNCIL_EVIDENCE_{i}__");
        view.prompt = replace_path(&view.prompt, src, &placeholder);
    }
    for (i, (_, dst)) in mappings.iter().enumerate() {
        view.prompt = view
            .prompt
            .replace(&format!("__COUNCIL_EVIDENCE_{i}__"), dst);
    }
    for (placeholder, original) in protected {
        view.prompt = view.prompt.replace(&placeholder, &original);
    }
    Ok(Some(view))
}

/// Owns agy's temporary files for the lifetime of a turn.
pub(super) struct PlanTemp {
    path: PathBuf,
}
impl PlanTemp {
    pub(super) fn path(&self) -> &Path { &self.path }

    pub(super) fn open(child: &mut Command, cwd: &Path, schema: &Path) -> std::io::Result<Self> {
        let path = scratch(cwd, schema, ".agy-plan-temp-")?;
        for key in ["TMP", "TEMP", "TMPDIR"] { child.env(key, &path); }
        Ok(Self { path })
    }
}
impl Drop for PlanTemp {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.path) {
            eprintln!("agy temp cleanup failed ({}): {error}", self.path.display());
        }
    }
}

fn scratch(cwd: &Path, schema: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    fn resolved(path: &Path) -> std::io::Result<PathBuf> {
        let path = std::path::absolute(path)?;
        let ancestor = path.ancestors().find(|p| p.exists())
            .ok_or_else(|| std::io::Error::other("scratch has no existing ancestor"))?;
        Ok(ancestor.canonicalize()?.join(path.strip_prefix(ancestor).unwrap()))
    }
    let project = cwd.canonicalize()?;
    let system = std::env::temp_dir().canonicalize()?;
    let mut candidates = vec![schema.parent().unwrap_or(cwd).to_path_buf()];
    let mut rejected = Vec::new();
    match crate::base::data_home() {
        Ok(home) => candidates.push(home.join("scratch/council/argon")),
        Err(error) => rejected.push(format!("data_home()/scratch/council/argon: {}", error.message)),
    }
    let mut owner = None;
    for candidate in candidates {
        let real = match resolved(&candidate) {
            Ok(real) => real,
            Err(error) => {
                rejected.push(format!("{}: cannot resolve: {error}", candidate.display()));
                continue;
            }
        };
        let reason = if real.starts_with(&project) {
            "inside project tree"
        } else if real == system {
            "system temp dir itself"
        } else {
            owner = Some(real); break;
        };
        rejected.push(format!("{}: {reason}", candidate.display()));
    }
    let owner = owner.ok_or_else(|| std::io::Error::other(format!("no engine-owned agy scratch candidate qualifies: {}", rejected.join("; "))))?;
    let owner = if owner.file_name().is_some_and(|name| name == "argon") { owner } else { owner.join("argon") };
    let owner = plain_path(&owner);
    std::fs::create_dir_all(&owner)?;
    let path = owner.join(format!("{prefix}{}", crate::base::unique()));
    std::fs::create_dir(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_rejects_shared_temp_and_project_without_external_fallback() {
        if crate::council::commands::isolated_home(concat!(module_path!(), "::scratch_rejects_shared_temp_and_project_without_external_fallback")) { return; }
        if std::env::var_os("AXIOM_SCRATCH_REJECTION_FIXTURE").is_none() {
            let fixture = tempfile::tempdir().unwrap();
            let system = fixture.path().join("system-temp");
            let project = fixture.path().join("project");
            std::fs::create_dir(&system).unwrap();
            std::fs::create_dir(&project).unwrap();
            let output = crate::base::proc::cmd(std::env::current_exe().unwrap())
                .args(["--exact", "council::evidence::tests::scratch_rejects_shared_temp_and_project_without_external_fallback", "--nocapture"])
                .env("AXIOM_SCRATCH_REJECTION_FIXTURE", &project)
                .env("TMP", &system).env("TEMP", &system).env("TMPDIR", &system)
                .env("AXIOM_HOME", &project).env("AXIOM_DATA_HOME", &project)
                .output().unwrap();
            assert!(output.status.success(), "scratch rejection test failed:\n{}{}",
                String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            return;
        }
        let project = PathBuf::from(std::env::var_os("AXIOM_SCRATCH_REJECTION_FIXTURE").unwrap());
        let system = std::env::temp_dir();
        let home_scratch = project.join("scratch/council/argon");
        for (candidate, reason) in [(&system, "system temp dir itself"), (&project, "inside project tree")] {
            let schema = candidate.join("schema.json");
            let result = scratch(&project, &schema, ".agy-plan-temp-");
            assert!(result.is_err(), "scratch must reject all unsafe candidates without an external fallback: {candidate:?}");
            let error = result.unwrap_err().to_string();
            for expected in [schema.parent().unwrap().display().to_string(), home_scratch.display().to_string(), reason.into(), "inside project tree".into()] {
                assert!(error.contains(&expected), "scratch error must name each rejected candidate and reason: missing {expected:?} in {error:?}");
            }
        }
        assert!(!system.parent().unwrap().join(".axiom-council-scratch").exists(), "rejected scratch must never create an external fallback");
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_have_plain_cli_spelling() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\store\argon\schema.json")), PathBuf::from(r"C:\store\argon\schema.json"));
        assert_eq!(plain_path(Path::new(r"\\?\UNC\server\share\argon")), PathBuf::from(r"\\server\share\argon"));
        assert_eq!(plain_path(Path::new(r"C:\store\argon")), PathBuf::from(r"C:\store\argon"));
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

