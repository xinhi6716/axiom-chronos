use std::path::Path;

pub fn verify_build(
    _running_image: &Path,
    _built_exe: &Path,
    _id: &dyn Fn(&Path) -> Option<String>,
) -> Result<(), String> {
    Ok(())
}
