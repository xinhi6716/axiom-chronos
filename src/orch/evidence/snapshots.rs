use super::{invalid, io};
use crate::base::{self, Failure, Res};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    time::Instant,
};

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Paths<'a> {
    dirs: Vec<&'a str>,
    files: Vec<&'a str>,
}

impl<'a> Paths<'a> {
    fn existing(repo: &Path, scope: &'a [String]) -> Res<Self> {
        let mut paths = Self {
            dirs: Vec::new(),
            files: Vec::new(),
        };
        for path in scope {
            match repo.join(path).metadata() {
                Ok(meta) if meta.is_file() && !path.ends_with('/') => paths.files.push(path),
                Ok(_) => paths.dirs.push(path),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) => {}
                Err(error) => return Err(io(error)),
            }
        }
        Ok(paths)
    }
}

fn git_output(repo: &Path, index: Option<&Path>, args: &[&str]) -> Res<String> {
    let mut command = base::proc::cmd("git");
    command.current_dir(repo).args(args);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    read_git(command)
}

#[cfg(test)]
pub(crate) mod git_calls {
    use std::cell::Cell;
    thread_local! {
        static CALLS: Cell<usize> = const { Cell::new(0) };
    }
    pub(crate) fn add(calls: usize) {
        CALLS.with(|count| count.set(count.get() + calls));
    }
    /// Git processes this thread's snapshots started, including the workers it joined, since the last call.
    pub(crate) fn take() -> usize {
        CALLS.with(|count| count.replace(0))
    }
}

fn read_git(mut command: Command) -> Res<String> {
    #[cfg(test)]
    git_calls::add(1);
    let output = command.output().map_err(io)?;
    if !output.status.success() {
        return Err(invalid(format!(
            "could not snapshot candidate tree: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout).map_err(|error| invalid(error.to_string()))
}

struct Index(PathBuf);

impl Drop for Index {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn tree(repo: &Path, paths: &Paths<'_>) -> Res<String> {
    if paths.dirs.is_empty() && paths.files.is_empty() {
        if let Some(tree) = configured_empty_tree(repo)? {
            return Ok(tree);
        }
        require_worktree(repo)?;
    }
    let index = Index(std::env::temp_dir().join(format!(
        "orch-index-{}-{}",
        std::process::id(),
        base::unique()
    )));
    let run = |args: &[&str]| git_output(repo, Some(&index.0), args);
    if !paths.dirs.is_empty() {
        let mut args = vec!["add", "-A", "--"];
        args.extend(&paths.dirs);
        run(&args)?;
    }
    if !paths.files.is_empty() {
        let mut args = vec!["--literal-pathspecs", "add", "-A", "--force", "--"];
        args.extend(&paths.files);
        run(&args)?;
    }
    let hash = run(&["write-tree"])?;
    if hash.trim().is_empty() {
        return Err(invalid("could not snapshot candidate tree: git returned no tree"));
    }
    Ok(format!("tree:{}", hash.trim()))
}

/// The empty tree of `repo`'s object format, read from its config without a git process when
/// `repo` is the top of a checkout git finds without environment overrides. `None` leaves the
/// answer to git (an unusual layout or config); an object format git may accept but this does
/// not know is an error.
fn configured_empty_tree(repo: &Path) -> Res<Option<String>> {
    if ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"].iter().any(|name| std::env::var_os(name).is_some()) {
        return Ok(None);
    }
    let dot = repo.join(".git");
    let git_dir = match dot.symlink_metadata() {
        Ok(meta) if meta.is_dir() => dot,
        Ok(meta) if meta.is_file() => {
            let link = fs::read_to_string(&dot).map_err(io)?;
            match link.trim_end().strip_prefix("gitdir: ") {
                Some(target) => repo.join(target),
                None => return Ok(None),
            }
        }
        Ok(_) => return Ok(None),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(None),
        Err(error) => return Err(io(error)),
    };
    let GitFile::Text(_) = read_git_file(&git_dir.join("HEAD"))? else {
        return Ok(None);
    };
    let common = match read_git_file(&git_dir.join("commondir"))? {
        GitFile::Text(relative) => git_dir.join(relative.trim_end()),
        GitFile::Missing => git_dir,
        GitFile::GitDecides => return Ok(None),
    };
    let GitFile::Text(config) = read_git_file(&common.join("config"))? else {
        return Ok(None);
    };
    let id = match object_format(&config) {
        Ok(Some("sha1")) => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
        Ok(Some("sha256")) => "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
        Ok(_) => return Ok(None),
        Err(format) => {
            return Err(invalid(format!(
                "could not snapshot candidate tree: unknown object format {format:?} in {}",
                common.join("config").display()
            )))
        }
    };
    Ok(Some(format!("tree:{id}")))
}

/// `extensions.objectFormat` of a repository config: `Ok(None)` when git must decide (includes,
/// continuations, bare or relocated work trees, or a known format without repository version 1);
/// `Err` names any other format.
fn object_format(config: &str) -> Result<Option<&'static str>, String> {
    let (mut section, mut version, mut format) = (String::new(), None, None);
    for line in config.lines().map(str::trim) {
        if line.ends_with('\\') {
            return Ok(None);
        }
        if let Some(header) = line.strip_prefix('[') {
            let Some((name, rest)) = header.rsplit_once(']') else { return Ok(None) };
            if !rest.trim().is_empty() && !rest.trim_start().starts_with(['#', ';']) {
                return Ok(None);
            }
            section = name.trim().to_ascii_lowercase();
            if section.starts_with("include") {
                return Ok(None);
            }
            continue;
        }
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        let (key, value) = line.split_once('=').unwrap_or((line, "true"));
        let value = value.split([';', '#']).next().unwrap_or("").trim().trim_matches('"').to_ascii_lowercase();
        match (section.as_str(), key.trim().to_ascii_lowercase().as_str()) {
            ("core", "bare") if !matches!(value.as_str(), "false" | "no" | "off" | "0") => return Ok(None),
            ("core", "worktree") => return Ok(None),
            ("core", "repositoryformatversion") => version = Some(value),
            ("extensions", "objectformat") => format = Some(value),
            _ => {}
        }
    }
    match format.as_deref() {
        None => Ok(Some("sha1")),
        Some(known @ ("sha1" | "sha256")) if version.as_deref() == Some("1") => {
            Ok(Some(if known == "sha1" { "sha1" } else { "sha256" }))
        }
        Some("sha1" | "sha256") => Ok(None),
        Some(other) => Err(other.to_owned()),
    }
}

enum GitFile {
    Text(String),
    Missing,
    /// Non-UTF-8 bytes or a directory: git's own reading decides.
    GitDecides,
}

fn read_git_file(path: &Path) -> Res<GitFile> {
    match fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8(bytes).map_or(GitFile::GitDecides, GitFile::Text)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(GitFile::Missing),
        Err(_) if path.is_dir() => Ok(GitFile::GitDecides),
        Err(error) => Err(io(error)),
    }
}

fn require_worktree(repo: &Path) -> Res<()> {
    if git_output(repo, None, &["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err(invalid("could not snapshot candidate tree outside a Git worktree"));
    }
    Ok(())
}

pub(in crate::orch) fn required_snapshot(repo: &Path, scope: &[String]) -> Res<String> {
    snapshot_in_worktree(repo, scope)
}

pub(in crate::orch) fn snapshot_in_worktree(repo: &Path, scope: &[String]) -> Res<String> {
    tree(repo, &Paths::existing(repo, scope)?)
}

pub(super) fn scoped_snapshots<'a>(
    repo: &Path,
    scopes: impl Iterator<Item = &'a Vec<String>>,
) -> Res<Vec<String>> {
    let scopes = scopes.map(|scope| Paths::existing(repo, scope)).collect::<Res<Vec<_>>>()?;
    let distinct: Vec<_> = scopes.iter().collect::<BTreeSet<_>>().into_iter().collect();
    let trees = parallel_trees(repo, &distinct)?;
    let by_paths: BTreeMap<_, _> = distinct.into_iter().zip(trees).collect();
    Ok(scopes.iter().map(|paths| by_paths[paths].clone()).collect())
}

fn parallel_trees(repo: &Path, paths: &[&Paths<'_>]) -> Res<Vec<String>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const MAX_GIT_WORKERS: usize = 8;
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, MAX_GIT_WORKERS)
        .min(paths.len());
    if workers <= 1 {
        return paths.iter().map(|paths| tree(repo, paths)).collect();
    }
    let next = AtomicUsize::new(0);
    let mut trees: Vec<Option<Res<String>>> = (0..paths.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| scope.spawn(|| {
                let mut done = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(paths) = paths.get(i) else { break };
                    done.push((i, tree(repo, paths)));
                }
                (done, worker_git_calls())
            }))
            .collect();
        for handle in handles {
            for (i, tree) in join_git_worker(handle)? {
                trees[i] = Some(tree);
            }
        }
        Ok::<_, Failure>(())
    })?;
    trees
        .into_iter()
        .map(|tree| tree.unwrap_or_else(|| Err(invalid("could not snapshot candidate tree: missing result"))))
        .collect()
}

fn worker_git_calls() -> usize {
    #[cfg(test)]
    return git_calls::take();
    #[cfg(not(test))]
    0
}

fn join_git_worker<T>(handle: std::thread::ScopedJoinHandle<'_, (T, usize)>) -> Res<T> {
    let (value, _calls) = handle
        .join()
        .map_err(|_| invalid("could not snapshot candidate tree: git worker panicked"))?;
    #[cfg(test)]
    git_calls::add(_calls);
    Ok(value)
}

#[derive(PartialEq, Eq)]
enum FileStamp {
    Directory,
    File([u8; 32], bool),
    Link(PathBuf),
}

type FileStamps = BTreeMap<PathBuf, FileStamp>;

pub(in crate::orch) struct PublicationFence {
    roots: BTreeSet<PathBuf>,
    ignored: BTreeMap<PathBuf, bool>,
    files: FileStamps,
    converted: Option<ConvertedScopes>,
}

struct ConvertedScopes {
    repo: PathBuf,
    scopes: Vec<Vec<String>>,
    trees: Vec<String>,
}

impl PublicationFence {
    pub(in crate::orch) fn capture<'a>(
        repo: &Path,
        scopes: impl Iterator<Item = &'a Vec<String>>,
    ) -> Res<(Self, Vec<String>)> {
        let repo = std::path::absolute(repo).map_err(io)?;
        let scopes = scopes.collect::<Vec<_>>();
        let mut roots: BTreeSet<_> = scopes.iter().flat_map(|scope| scope.iter())
            .map(|path| repo.join(path)).collect();
        let mut controls = BTreeSet::from([repo.join(".gitignore"), repo.join(".gitattributes")]);
        for scope in &roots {
            if scope.strip_prefix(&repo).is_err()
                || scope.components().any(|part| part == Component::ParentDir)
            {
                return Err(invalid(format!(
                    "could not snapshot candidate tree: scope {} is outside the Git worktree",
                    scope.display()
                )));
            }
            for dir in scope.ancestors().skip(1).take_while(|dir| dir.starts_with(&repo)) {
                controls.insert(dir.join(".gitignore"));
                controls.insert(dir.join(".gitattributes"));
            }
        }
        let scan_ignored = roots.iter().any(|path| path.is_dir());
        let scope_roots = roots.clone();
        roots.extend(controls);
        if repo.join(".git").is_file() {
            roots.insert(repo.join(".git"));
            let config = git_output(
                &repo,
                None,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "config",
                    "--git-path",
                    "info/exclude",
                    "--git-path",
                    "info/attributes",
                    "--git-path",
                    "config.worktree",
                ],
            )?;
            roots.extend(config.lines().map(PathBuf::from));
        } else {
            roots.extend(
                ["config", "info/exclude", "info/attributes"]
                    .map(|path| repo.join(".git").join(path)),
            );
        }
        let ignored = if scan_ignored {
            git_output(
                &repo,
                None,
                &[
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "--directory",
                    "-z",
                ],
            )?
            .split_terminator('\0')
            .map(|path| (repo.join(path), path.ends_with('/')))
            .collect()
        } else {
            BTreeMap::new()
        };
        let files = file_stamps(&roots, &ignored)?;
        let (uses_filter, trees) = std::thread::scope(|scope| {
            let filter = scope.spawn(|| (has_external_filter(&repo, &scope_roots, &files), worker_git_calls()));
            let trees = scoped_snapshots(&repo, scopes.iter().copied());
            Ok::<_, Failure>((join_git_worker(filter)??, trees?))
        })?;
        let converted = uses_filter.then(|| ConvertedScopes {
            repo,
            scopes: scopes.into_iter().cloned().collect(),
            trees: trees.clone(),
        });
        Ok((Self {
            roots,
            ignored,
            files,
            converted,
        }, trees))
    }

    pub(in crate::orch) fn with_lock<T>(&self, store: &Path, publish: impl FnMut() -> Res<T>) -> Res<T> {
        Self::with_fences(store, &[self], publish)
    }

    pub(in crate::orch) fn with_fences<T>(
        store: &Path,
        fences: &[&Self],
        mut publish: impl FnMut() -> Res<T>,
    ) -> Res<T> {
        use crate::orch::store::{try_with_lock, with_lock, with_lock_until, LOCK_TIMEOUT};

        if fences.iter().all(|fence| fence.converted.is_none()) {
            return with_lock(store, false, publish);
        }
        let deadline = base::locks::Rank::Store.deadline();
        loop {
            base::locks::child_allowed()?;
            for converted in fences.iter().filter_map(|fence| fence.converted.as_ref()) {
                if scoped_snapshots(&converted.repo, converted.scopes.iter())? != converted.trees {
                    return Err(candidate_changed());
                }
            }
            match try_with_lock(store, || Ok(publish())) {
                Ok(outcome) => return outcome,
                Err(error) if error.kind == LOCK_TIMEOUT && Instant::now() < deadline => {
                    with_lock_until(store, deadline, || Ok(()))?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub(in crate::orch) fn check(&self) -> Res<()> {
        if file_stamps(&self.roots, &self.ignored)? != self.files {
            return Err(candidate_changed());
        }
        Ok(())
    }
}

fn candidate_changed() -> Failure {
    Failure::new(
        "validation_key_stale",
        "ACCEPT candidate changed before evidence publication",
    )
}

fn has_external_filter(repo: &Path, scopes: &BTreeSet<PathBuf>, files: &FileStamps) -> Res<bool> {
    let config = git_output(repo, None, &["config", "--null", "--list"])?;
    let drivers: BTreeSet<_> = config
        .split_terminator('\0')
        .filter_map(|entry| {
            let (key, value) = entry.split_once('\n')?;
            let (driver, operation) = key.strip_prefix("filter.")?.rsplit_once('.')?;
            (!value.is_empty() && matches!(operation, "clean" | "process")).then_some(driver)
        })
        .collect();
    if drivers.is_empty() {
        return Ok(false);
    }
    let paths = Index(std::env::temp_dir().join(format!(
        "orch-filter-paths-{}-{}",
        std::process::id(),
        base::unique()
    )));
    let mut input = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&paths.0)
        .map_err(io)?;
    for (path, stamp) in files {
        if matches!(stamp, FileStamp::Directory)
            || !path.ancestors().any(|ancestor| scopes.contains(ancestor))
        {
            continue;
        }
        let relative = path.strip_prefix(repo).map_err(|error| invalid(error.to_string()))?;
        let relative = relative
            .to_str()
            .ok_or_else(|| invalid("cannot check Git attributes on a non-UTF-8 candidate path"))?;
        #[cfg(windows)]
        let relative = relative.replace('\\', "/");
        write!(input, "{relative}\0").map_err(io)?;
    }
    input.rewind().map_err(io)?;
    let mut cmd = base::proc::cmd("git");
    cmd.current_dir(repo)
        .args(["check-attr", "-z", "--stdin", "filter"])
        .stdin(input);
    let attributes = read_git(cmd)?;
    let mut fields = attributes.split_terminator('\0');
    while let Some(_path) = fields.next() {
        let _name = fields.next();
        let driver = fields.next().ok_or_else(|| invalid("incomplete Git attributes"))?;
        if drivers.contains(driver) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn file_stamps(roots: &BTreeSet<PathBuf>, ignored: &BTreeMap<PathBuf, bool>) -> Res<FileStamps> {
    let mut files = BTreeMap::new();
    for path in roots {
        stamp(path, ignored, &mut files)?;
    }
    Ok(files)
}

fn stamp(path: &Path, ignored: &BTreeMap<PathBuf, bool>, files: &mut FileStamps) -> Res<()> {
    if files.contains_key(path) {
        return Ok(());
    }
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(());
        }
        Err(error) => return Err(io(error)),
    };
    let kind = metadata.file_type();
    let value = if kind.is_symlink() {
        FileStamp::Link(path.read_link().map_err(io)?)
    } else if kind.is_dir() {
        for entry in path.read_dir().map_err(io)? {
            let entry = entry.map_err(io)?;
            let child = entry.path();
            if entry.file_name() == ".git" {
                continue;
            }
            if let Some(is_dir) = ignored.get(&child) {
                if entry.file_type().map_err(io)?.is_dir() == *is_dir {
                    continue;
                }
            }
            stamp(&child, ignored, files)?;
        }
        FileStamp::Directory
    } else if kind.is_file() {
        let mut file = fs::File::open(path).map_err(io)?;
        let mut hash = Sha256::new();
        let mut data = [0; 16 * 1024];
        loop {
            let size = file.read(&mut data).map_err(io)?;
            if size == 0 {
                break;
            }
            hash.update(&data[..size]);
        }
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        FileStamp::File(hash.finalize().into(), executable)
    } else {
        return Err(invalid(format!(
            "cannot fence candidate path {}",
            path.display()
        )));
    };
    files.insert(path.to_owned(), value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(repo: &Path, args: &[&str]) -> String {
        let out = base::proc::cmd("git").args(args).current_dir(repo).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn written_empty_tree(repo: &Path) -> String {
        let index = Index(std::env::temp_dir().join(format!("orch-empty-index-{}", base::unique())));
        let out = base::proc::cmd("git").arg("write-tree").env("GIT_INDEX_FILE", &index.0)
            .current_dir(repo).output().unwrap();
        assert!(out.status.success());
        format!("tree:{}", String::from_utf8(out.stdout).unwrap().trim())
    }

    #[test]
    fn an_empty_scope_names_the_empty_tree_without_a_git_process() {
        for format in ["sha1", "sha256"] {
            let temp = tempfile::tempdir().unwrap();
            let repo = temp.path().join("repo");
            fs::create_dir_all(&repo).unwrap();
            git(&repo, &["init", "-q", &format!("--object-format={format}")]);
            git(&repo, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "base"]);
            git(&repo, &["worktree", "add", "-q", "--detach", "../linked"]);
            for checkout in [repo.clone(), temp.path().join("linked")] {
                let expected = written_empty_tree(&checkout);
                git_calls::take();
                let tree = snapshot_in_worktree(&checkout, &["missing.rs".into()]).unwrap();
                assert_eq!(
                    (tree, git_calls::take()),
                    (expected, 0),
                    "an empty scope in a {format} checkout {} is the fixed empty tree, read with no git process",
                    checkout.display()
                );
            }
        }
    }

    #[test]
    fn a_config_with_non_utf8_bytes_leaves_the_empty_tree_to_git() {
        let temp = tempfile::tempdir().unwrap();
        git(temp.path(), &["init", "-q"]);
        let config = temp.path().join(".git/config");
        let mut bytes = fs::read(&config).unwrap();
        bytes.extend_from_slice(b"# \xff\xfe\n");
        fs::write(&config, bytes).unwrap();
        let expected = written_empty_tree(temp.path());
        let snapshot = snapshot_in_worktree(temp.path(), &[]);
        assert_eq!(
            snapshot.as_ref().ok(),
            Some(&expected),
            "git reads a config with non-UTF-8 bytes, so an empty scope is git's empty tree, not an error: {snapshot:?}"
        );
    }

    #[test]
    fn a_directory_at_head_leaves_the_empty_tree_to_git() {
        let temp = tempfile::tempdir().unwrap();
        git(temp.path(), &["init", "-q"]);
        let inner = temp.path().join("inner");
        fs::create_dir_all(inner.join(".git/HEAD")).unwrap();
        let expected = written_empty_tree(temp.path());
        let snapshot = snapshot_in_worktree(&inner, &[]);
        assert_eq!(
            snapshot.as_ref().ok(),
            Some(&expected),
            "git skips a .git whose HEAD is a directory and finds the outer repository, so an empty scope is \
             its empty tree, not an error: {snapshot:?}"
        );
    }

    #[test]
    fn a_directory_at_commondir_is_left_to_git_and_fails_as_git_fails() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "base"]);
        git(&repo, &["worktree", "add", "-q", "--detach", "../linked"]);
        let commondir = repo.join(".git/worktrees/linked/commondir");
        fs::remove_file(&commondir).unwrap();
        fs::create_dir(&commondir).unwrap();
        fs::copy(repo.join(".git/config"), repo.join(".git/worktrees/linked/config")).unwrap();
        let snapshot = snapshot_in_worktree(&temp.path().join("linked"), &[]);
        assert!(
            snapshot.is_err(),
            "git cannot read a commondir that is a directory, so an empty scope there is an error, never the \
             linked worktree's own config read as if it had no commondir: {snapshot:?}"
        );
    }

    #[test]
    fn an_unknown_object_format_fails_closed() {
        let temp = tempfile::tempdir().unwrap();
        git(temp.path(), &["init", "-q"]);
        let config = temp.path().join(".git/config");
        let text = fs::read_to_string(&config).unwrap();
        fs::write(&config, format!("{text}[extensions]\n\tobjectFormat = sha512\n")).unwrap();
        let snapshot = snapshot_in_worktree(temp.path(), &[]);
        assert!(
            snapshot.as_ref().is_err_and(|error| error.message.contains("object format")),
            "an empty scope in a repository of unknown object format is an error, never a guessed tree: {snapshot:?}"
        );
    }
}
