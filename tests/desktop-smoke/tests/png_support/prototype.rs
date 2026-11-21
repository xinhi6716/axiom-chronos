use axiom::base::{Failure, Res};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct CaptureReceipt {
    pub scratch: PathBuf,
    pub scope: String,
    pub label: String,
    pub artifact: PathBuf,
    pub sha256: String,
}

pub fn capture_variant(scratch: &Path, scope: &str, label: &str, artifact: &Path) -> Res<CaptureReceipt> {
    let scratch = frame_scratch(scratch, scope, label)?;
    let artifact = artifact_path(&scratch, artifact)?;
    if !fs::symlink_metadata(&artifact).map_err(io_failure)?.is_file() {
        return Err(invalid("observation must be a regular file"));
    }
    let bytes = fs::read(&artifact).map_err(io_failure)?;
    if bytes.is_empty() {
        return Err(invalid("observation is empty"));
    }
    let relative = artifact.strip_prefix(&scratch).map_err(|_| invalid("observation escapes frame scratch"))?;
    Ok(CaptureReceipt {
        scratch: scratch.clone(),
        scope: scope.into(),
        label: label.into(),
        artifact: relative.to_owned(),
        sha256: super::hash(&bytes),
    })
}

fn frame_scratch(scratch: &Path, scope: &str, label: &str) -> Res<PathBuf> {
    axiom::base::require_slug("arena scope", scope)?;
    axiom::base::require_slug("prototype label", label)?;
    let canonical = scratch.canonicalize().map_err(io_failure)?;
    if !canonical.is_dir() || canonical.file_name().and_then(|name| name.to_str()) != Some(scope) {
        return Err(invalid("scratch directory does not belong to the arena scope"));
    }
    Ok(canonical)
}

fn artifact_path(scratch: &Path, artifact: &Path) -> Res<PathBuf> {
    let candidate = scratch.join(artifact);
    let name = candidate.file_name().ok_or_else(|| invalid("observation needs a file name"))?;
    let parent = candidate.parent().ok_or_else(|| invalid("observation needs a directory"))?;
    let parent = parent.canonicalize().map_err(io_failure)?;
    if !parent.starts_with(scratch) {
        return Err(invalid("observation escapes frame scratch"));
    }
    if name.to_string_lossy().contains(':') {
        return Err(invalid("observation needs a regular file name"));
    }
    Ok(parent.join(name))
}

fn invalid(message: &str) -> Failure {
    Failure::new("prototype_capture", message)
}

fn io_failure(error: io::Error) -> Failure {
    Failure::new("prototype_capture", error.to_string())
}

#[cfg(windows)]
pub fn launch_variant(scratch: &Path, scope: &str, label: &str, artifact: &Path, exe: &Path) -> Res<CaptureReceipt> {
    use axiom::sandbox;
    use super::native::isolation;
    launch_with(scratch, scope, label, artifact, exe, |mut command, policy| {
        let placement = isolation::try_monitors().and_then(|monitors| isolation::launch_place(&monitors))
            .map_err(|message| Failure::new("no_display", message))?;
        command.args(isolation::place_args(placement));
        let home = tempfile::tempdir().map_err(io_failure)?;
        command.env("AXIOM_HOME", home.path())
            .env_remove("AXIOM_DATA_HOME")
            .env_remove("CLAUDE_PLUGIN_DATA");
        let (mut child, guard) = sandbox::spawn_in(command, &policy, home.path())?;
        if guard.opted_out_reason().is_some() {
            return Err(invalid("prototype capture requires a sandbox"));
        }
        let mut watch = isolation::WindowWatch::start(child.id(), placement);
        let stdout = child.stdout.take().ok_or_else(|| invalid("switcher has no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| invalid("switcher has no stderr"))?;
        let status = std::thread::scope(|scope| {
            let output = scope.spawn(move || io::copy(&mut &stdout, &mut io::sink()));
            let errors = scope.spawn(move || io::copy(&mut &stderr, &mut io::sink()));
            let status = child.wait();
            if status.is_err() {
                drop(child);
            }
            output.join().map_err(|_| invalid("reading switcher stdout failed"))?.map_err(io_failure)?;
            errors.join().map_err(|_| invalid("reading switcher stderr failed"))?.map_err(io_failure)?;
            status.map_err(io_failure)
        })?;
        watch.finish().map_err(|message| Failure::new("prototype_isolation", message))?;
        if !status.success() {
            return Err(Failure::new("prototype_capture", format!("switcher failed: {status}")));
        }
        Ok(())
    })
}


pub fn launch_with(
    scratch: &Path,
    scope: &str,
    label: &str,
    artifact: &Path,
    exe: &Path,
    run: impl FnOnce(std::process::Command, axiom::sandbox::Policy) -> Res<()>,
) -> Res<CaptureReceipt> {
    let scratch = frame_scratch(scratch, scope, label)?;
    let lease = File::options().read(true).write(true).create(true).truncate(false)
        .open(scratch.with_file_name(format!(".{scope}.capture.lock"))).map_err(io_failure)?;
    lease.lock().map_err(io_failure)?;
    let artifact = artifact_path(&scratch, artifact)?;
    match fs::symlink_metadata(&artifact) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_failure(error)),
        Ok(_) => return Err(invalid("refusing a pre-existing observation")),
    }
    let exe = exe.canonicalize().map_err(io_failure)?;
    if !exe.is_file() {
        return Err(invalid("switcher is not a regular file"));
    }
    let read = if exe.starts_with(&scratch) { vec![] } else { vec![exe.clone()] };
    let mut command = axiom::base::proc::checked_cmd(&exe)?;
    command.current_dir(&scratch)
        .args(["--scope", scope, "--variant", label, "--capture"])
        .arg(&artifact);
    run(command, axiom::sandbox::Policy { read, write: vec![scratch.clone()], network: false })?;
    capture_variant(&scratch, scope, label, &artifact)
}
