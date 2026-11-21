use std::path::Path;

pub fn observe_until_exit(
    _record: &Path,
    _sample: impl FnMut() -> Result<(), String>,
    _exited: impl FnMut() -> Result<bool, String>,
) -> Result<(), String> {
    Err("not_implemented".into())
}
