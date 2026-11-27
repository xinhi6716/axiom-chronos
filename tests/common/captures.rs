use std::path::{Path, PathBuf};

pub fn expand(path: &str) -> Option<PathBuf> {
    axiom::base::axiom_home().ok().map(|home| home.join(path))
}

pub fn folders_exist(paths: &[Option<PathBuf>]) -> bool {
    if paths.iter().all(|path| path.as_deref().is_some_and(Path::is_dir)) {
        true
    } else {
        eprintln!("skipping capture file checks: capture folders or home directory are unavailable");
        false
    }
}
