use crate::base::{self, proc, Failure, Res};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io as stdio,
    path::{Path, PathBuf},
};

mod driver;
pub mod feature_map;
mod maintain;
mod project;
mod repro;
mod run;

pub use driver::{poll_child, DriverControl, DriverExit, Execution};
pub use maintain::{maintenance, maintenance_policy};
pub use repro::{repro_enabled, repro_gate, verify_existing_fix};
pub use crate::base::verify::Surface;
pub use run::{run, setup, smoke_ok_for, UnitProof};
pub(crate) use run::unit_proof;
pub use crate::base::verify::ProofBinding;

pub(crate) use project::recovery_cleanup;
pub(crate) use run::{cleanup_interrupted, setup_available, setup_with_policy};

const PROOF: &str = "verify/proof.json";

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

/// Offers a generation module for a caller planning a surface change.
pub fn generation_module(repo: &Path) -> Res<Option<String>> {
    let root = fs::canonicalize(repo).map_err(io)?;
    if project::locate(&root)?.is_some() {
        return Ok(None);
    }
    Ok(Some(
        r#"## verify-harness
PURPOSE    Create and prove the project's verification skill.
PATHS      .axiom/verify/
NEW_PATHS  .axiom/verify/
DEPENDS    none
CONTRACT   Use the shipped create-verification-skill to write SKILL.md (Launch, Doctor, Drive, Evidence, Cleanup, Helpers), driver.json and a feature map under .axiom/verify/.
           The evidence command emits JSON to stdout with the observed end_state and Boolean writes. For writes, include side_effects with checked=true and the observed store_diff or file_diff. Retain the declared artifact and evidence stdout through cleanup.
           The ACCEPT runner passes the wish store to setup prove, which launches the app, runs Doctor, drives one mapped feature, captures evidence and cleans up.
           Require the verify-harness step to report succeeded and retain its PASS proof in the store after cleanup.
ACCEPT     .axiom/verify/SKILL.md `axiom orch setup prove --repo .`
"#
        .into(),
    ))
}

pub fn proof(store: &Path) -> Res<Option<Value>> {
    let record = read_json(&store.join(PROOF))?;
    if let Some(record) = &record {
        run::retained(record, store)?;
    }
    Ok(record)
}

fn proof_for_reuse(store: &Path) -> Res<Option<Value>> {
    match proof(store) {
        Err(err) if invalid_retained_proof(&err) => Ok(None),
        result => result,
    }
}

fn invalid_retained_proof(err: &Failure) -> bool {
    matches!(
        err.kind.as_str(),
        "verify_record" | "verify_scope" | "verify_artifact_missing"
    )
}

/// The scaffold entry lacks an authoritative tree and attempt, so it fails closed.
pub fn smoke_ok(store: &Path, unit: &str) -> Res<()> {
    smoke_ok_for(store, unit, "", None)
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
    if resolved_path(&dir)? != dir {
        return Err(error(
            "verify_scope",
            "verification directory is redirected",
        ));
    }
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
    read_artifact(&artifact_path(root, path)?)
}

fn artifact_path(root: &Path, path: &str) -> Res<PathBuf> {
    let resolved = fs::canonicalize(root.join(relative(path)?)).map_err(artifact_io)?;
    let root = fs::canonicalize(root).map_err(io)?;
    if !resolved.starts_with(root) || !fs::metadata(&resolved).map_err(artifact_io)?.is_file() {
        return Err(error(
            "verify_scope",
            format!("invalid verification artifact {path}"),
        ));
    }
    Ok(resolved)
}

fn artifact_io(err: stdio::Error) -> Failure {
    if err.kind() == stdio::ErrorKind::NotFound {
        error("verify_artifact_missing", err.to_string())
    } else {
        io(err)
    }
}

fn read_artifact(path: &Path) -> Res<Vec<u8>> {
    let bytes = fs::read(path).map_err(artifact_io)?;
    if bytes.is_empty() {
        return Err(error(
            "verify_record",
            format!("empty verification artifact {}", path.display()),
        ));
    }
    Ok(bytes)
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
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
    if !valid_oid(oid) {
        return Err(error("git", "invalid Git object id"));
    }
    Ok(oid.into())
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

fn tree_id(tree: &str) -> bool {
    tree.strip_prefix("tree:").is_some_and(valid_oid)
}

fn project_and_store(project: &Path, store: &Path) -> Res<(PathBuf, PathBuf)> {
    let project = fs::canonicalize(project).map_err(io)?;
    let store = resolved_path(store)?;
    if store.starts_with(&project)
        || (project.starts_with(&store) && !registered_writer(&project, &store)?)
    {
        return Err(error(
            "verify_scope",
            "verification store and project must be separate",
        ));
    }
    Ok((project, store))
}

fn registered_writer(project: &Path, store: &Path) -> Res<bool> {
    if project.parent() != Some(store.join("writer-worktrees").as_path()) {
        return Ok(false);
    }
    let Some(unit) = project.file_name().and_then(|name| name.to_str()) else {
        return Ok(false);
    };
    Ok(base::require_slug("unit", unit).is_ok()
        && optional(fs::symlink_metadata(project.join(".git")))?
            .is_some_and(|metadata| metadata.is_file())
        && repro::registered(project, project)?)
}

fn run_dir(store: &Path, family: &str) -> Res<PathBuf> {
    let dir = store.join("verify").join(family);
    if resolved_path(&dir)? != dir {
        return Err(error(
            "verify_scope",
            "verification evidence directory is redirected",
        ));
    }
    Ok(dir.join(base::unique()))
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
