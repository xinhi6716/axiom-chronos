use std::path::Path;

pub fn verify_build(
    running_image: &Path,
    built_exe: &Path,
    id: &dyn Fn(&Path) -> Option<String>,
) -> Result<(), String> {
    let running = id(running_image).ok_or_else(|| {
        format!("stale_build: cannot read the running image {}", running_image.display())
    })?;
    let built = id(built_exe).ok_or_else(|| {
        format!("stale_build: cannot read the built executable {}", built_exe.display())
    })?;
    if running == built {
        Ok(())
    } else {
        Err(format!(
            "stale_build: running image {} has binary_id {running}, built executable {} has binary_id {built}",
            running_image.display(),
            built_exe.display()
        ))
    }
}
