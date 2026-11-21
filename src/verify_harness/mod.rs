use crate::base::{self, proc, Failure, Res};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io as stdio,
    path::{Path, PathBuf},
};

pub mod feature_map;
mod maintain;
mod project;
mod repro;
mod run;

pub use maintain::{maintenance, maintenance_policy};
pub use repro::{repro_enabled, repro_gate, verify_existing_fix};
pub use run::{proof, run, setup, smoke_ok};

#[doc(hidden)]
pub fn verify_existing_fix_with_timeout(
    store: &Path, project: &Path, base: &str, patched: &str, argv: &[String],
    _timeout: std::time::Duration,
) -> Res<Value> {
    verify_existing_fix(store, project, base, patched, argv)
}

pub(crate) use run::setup_available;

pub struct Harness {
    pub dir: PathBuf,
    pub features: Vec<String>,
}

pub fn detect(project: &Path) -> Option<Harness> {
    let root = fs::canonicalize(project).ok()?;
    let found = project::locate(&root).ok().flatten()?;
    let relative = found.dir.strip_prefix(&root).ok()?;
    Some(Harness {
        dir: project.join(relative),
        features: found.features,
    })
}

fn error(kind: &str, message: impl Into<String>) -> Failure {
    Failure::new(kind, message)
}

fn io(err: impl ToString) -> Failure {
    error("io", err.to_string())
}

fn optional<T>(result: stdio::Result<T>) -> Res<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == stdio::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io(error)),
    }
}

fn read_json(path: &Path) -> Res<Option<Value>> {
    optional(fs::read(path))?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|e| error("verify_record", format!("{}: {e}", path.display())))
        })
        .transpose()
}

fn write_json(path: &Path, value: &Value) -> Res<()> {
    base::atomic_write(path, &serde_json::to_vec(value).map_err(io)?).map_err(io)
}

fn store_lock(store: &Path, name: &str) -> Res<File> {
    let dir = store.join("verify");
    fs::create_dir_all(&dir).map_err(io)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(name))
        .map_err(io)?;
    file.lock().map_err(io)?;
    Ok(file)
}

fn relative(path: &str) -> Res<&Path> {
    if path.is_empty()
        || path.contains(['\\', ':', '\0'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(error(
            "verify_scope",
            format!("invalid project-relative path: {path:?}"),
        ));
    }
    Ok(Path::new(path))
}

fn portable(path: &Path) -> Res<String> {
    path.iter()
        .map(|part| {
            part.to_str()
                .ok_or_else(|| error("verify_scope", "non-UTF-8 verification path"))
        })
        .collect::<Res<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

fn artifact(root: &Path, path: &str) -> Res<Vec<u8>> {
    let resolved = fs::canonicalize(root.join(relative(path)?)).map_err(io)?;
    let root = fs::canonicalize(root).map_err(io)?;
    if !resolved.starts_with(root) || !fs::metadata(&resolved).map_err(io)?.is_file() {
        return Err(error(
            "verify_scope",
            format!("invalid verification artifact {path}"),
        ));
    }
    let bytes = fs::read(&resolved).map_err(io)?;
    if bytes.is_empty() {
        return Err(error(
            "verify_record",
            format!("empty verification artifact {path}"),
        ));
    }
    Ok(bytes)
}

fn hash(bytes: &[u8]) -> String {
    crate::seams::sha256_hex(bytes)
}

fn argv_ok(argv: &[String]) -> Res<()> {
    if argv.first().is_none_or(|s| s.trim().is_empty()) || argv.iter().any(|s| s.contains('\0')) {
        return Err(error("verify_driver", "invalid driver command"));
    }
    Ok(())
}

fn git(repo: &Path, args: &[&str]) -> Res<Vec<u8>> {
    let output = proc::checked_cmd("git")?
        .current_dir(repo)
        .args(args)
        .output()
        .map_err(|e| error("git", format!("git {args:?}: {e}")))?;
    if !output.status.success() {
        return Err(error(
            "git",
            format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(output.stdout)
}

fn commit(repo: &Path, reference: &str) -> Res<String> {
    git_oid(repo, &format!("{reference}^{{commit}}"))
}

fn git_oid(repo: &Path, reference: &str) -> Res<String> {
    let output = git(
        repo,
        &["rev-parse", "--verify", "--end-of-options", reference],
    )?;
    let oid = String::from_utf8(output).map_err(io)?;
    let oid = oid.trim();
    if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error("git", "invalid Git object id"));
    }
    Ok(oid.into())
}

fn project_and_store(project: &Path, store: &Path) -> Res<(PathBuf, PathBuf)> {
    let project = fs::canonicalize(project).map_err(io)?;
    let store = resolved_path(store)?;
    if store.starts_with(&project) || project.starts_with(&store) {
        return Err(error(
            "verify_scope",
            "verification store and project must be separate",
        ));
    }
    Ok((project, store))
}

fn run_dir(store: &Path, family: &str) -> Res<PathBuf> {
    let dir = store.join("verify").join(family).join(base::unique());
    let (home, owner) = crate::orch::store::storage_context(store)?;
    crate::storage::ensure_dir(&home, &dir, crate::storage::Class::Evidence, &owner)?;
    Ok(dir)
}

pub(crate) fn resolved_path(path: &Path) -> Res<PathBuf> {
    let path = std::path::absolute(path).map_err(io)?;
    let mut ancestor = path.as_path();
    let mut suffix = Vec::new();
    let mut root = loop {
        if let Some(existing) = optional(fs::canonicalize(ancestor))? {
            break existing;
        }
        let name = ancestor
            .file_name()
            .ok_or_else(|| error("verify_scope", "invalid path"))?;
        suffix.push(name);
        ancestor = ancestor
            .parent()
            .ok_or_else(|| error("verify_scope", "invalid path"))?;
    };
    for name in suffix.into_iter().rev() {
        root.push(name);
    }
    Ok(root)
}
