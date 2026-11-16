use super::member::Ask;
use std::{path::{Path, PathBuf}, process::Command};

/// CLI paths use ordinary Windows spelling even when obtained from canonicalize().
pub(crate) fn plain_path(path: &Path) -> PathBuf {
    if cfg!(windows) {
        let text = path.to_string_lossy();
        PathBuf::from(if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else { text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned() })
    } else { path.to_path_buf() }
}

/// Discover only council/research stage layouts beneath authorised roots, not arbitrary
/// directories elsewhere on disk. Denies override broad ancestor evidence grants.
fn sibling_dirs(ask: &Ask, member: &str, extra: Option<&Path>) -> Vec<PathBuf> {
    let mut stages = Vec::new();
    for root in std::iter::once(ask.cwd)
        .chain(ask.readable.iter().map(PathBuf::as_path))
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
        if !stage.join(member).is_dir() && !stage.ends_with("scratch/council") {
            continue;
        }
        for name in super::MEMBERS {
            let path = stage.join(name);
            if name != member && path.is_dir() && !denied.contains(&path) {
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
        .map(|p| super::dir_key(&p.canonicalize().unwrap_or_else(|_| p.clone())))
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
        let key = super::dir_key(&real);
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
    if let Ok(home) = crate::base::data_home() { candidates.push(home.join("scratch/council/argon")); }
    let mut owner = None;
    for candidate in candidates {
        let real = resolved(&candidate)?;
        if !real.starts_with(&project) && !real.starts_with(&system) {
            owner = Some(real);
            break;
        }
    }
    let owner = owner.unwrap_or_else(|| system.parent().unwrap_or(&system).join(".axiom-council-scratch/argon"));
    let owner = if owner.file_name().is_some_and(|name| name == "argon") { owner } else { owner.join("argon") };
    let owner = plain_path(&owner);
    std::fs::create_dir_all(&owner)?;
    let path = owner.join(format!("{prefix}{}", crate::base::unique()));
    std::fs::create_dir(&path)?;
    Ok(path)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn canonical_paths_have_plain_cli_spelling() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\store\argon\schema.json")), PathBuf::from(r"C:\store\argon\schema.json"));
        assert_eq!(plain_path(Path::new(r"\\?\UNC\server\share\argon")), PathBuf::from(r"\\server\share\argon"));
        assert_eq!(plain_path(Path::new(r"C:\store\argon")), PathBuf::from(r"C:\store\argon"));
    }
}

