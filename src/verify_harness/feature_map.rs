use std::path::Path;

pub enum MapProfile {
    Verify,
    Repro,
}

pub struct MapIssue {
    pub file: String,
    pub rule: String,
}

pub fn lint(dir: &Path, profile: MapProfile) -> Vec<MapIssue> {
    let _ = (dir, profile);
    vec![]
}
