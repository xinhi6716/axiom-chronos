use axiom::base::{Failure, Res};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct CaptureReceipt {
    pub scratch: PathBuf,
    pub scope: String,
    pub label: String,
    pub artifact: PathBuf,
    pub sha256: String,
}

pub fn capture_variant(scratch: &Path, scope: &str, label: &str, artifact: &Path) -> Res<CaptureReceipt> {
    let _ = (scratch, scope, label, artifact);
    Err(Failure::new("not_implemented", "capture_variant"))
}

pub fn launch_with(
    scratch: &Path,
    scope: &str,
    label: &str,
    artifact: &Path,
    exe: &Path,
    run: impl FnOnce(std::process::Command, axiom::sandbox::Policy) -> Res<()>,
) -> Res<CaptureReceipt> {
    let _ = (scratch, scope, label, artifact, exe, run);
    Err(Failure::new("not_implemented", "launch_with"))
}
