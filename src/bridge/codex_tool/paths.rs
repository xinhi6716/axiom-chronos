use super::invalid;
use crate::{base::{Failure, Res}, codex, orch};
use std::path::{Component, Path, PathBuf};

pub(super) fn brief_has_luna_tier(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false; };
    let mut in_settings = false;
    let mut past_context = false;
    let mut found = false;
    let mut normalized = String::new();
    for line in text.lines() {
        let field = |name: &str| {
            line.strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        };
        if !in_settings && !past_context && field("GOAL") {
            in_settings = true;
        } else if in_settings && field("CONTEXT") {
            in_settings = false;
            past_context = true;
        }
        if in_settings && field("TIER") && line["TIER".len()..].trim() == "luna" {
            found = true;
            normalized.push_str("TIER terra");
        } else {
            normalized.push_str(line);
        }
        normalized.push('\n');
    }
    found && orch::parse_brief(&normalized).is_ok()
}

pub(in crate::bridge) fn destination(root: &Path, path: &str) -> Res<PathBuf> {
    let dest = Path::new(path);
    if !dest.is_absolute() {
        return Err(invalid("save_to must be absolute and inside store"));
    }
    let relative = dest.strip_prefix(root).map_err(|_| invalid("save_to must be inside store"))?;
    if relative.as_os_str().is_empty() || relative.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(invalid("save_to must be inside store"));
    }
    let io = |e: std::io::Error| Failure::new("io", e.to_string());
    std::fs::create_dir_all(root).map_err(io)?;
    let canonical_root = std::fs::canonicalize(root).map_err(io)?;
    let mut parent = root.to_path_buf();
    let components: Vec<_> = relative.components().collect();
    for c in &components[..components.len() - 1] {
        parent.push(c.as_os_str());
        std::fs::create_dir_all(&parent).map_err(io)?;
        if !std::fs::canonicalize(&parent).map_err(io)?.starts_with(&canonical_root) {
            return Err(invalid("save_to must be inside store"));
        }
    }
    if dest.is_symlink() { return Err(invalid("save_to must be inside store")); }
    Ok(dest.to_path_buf())
}

pub(super) fn register(store: &Path, unit: &str, track: &str, brief_file: &str) -> Res<bool> {
    if let Some(existing) = orch::read_units(store)?.iter().find(|u| u.id == unit) {
        if existing.track != track {
            return Err(invalid(&format!("unit {unit} is registered under track {}, not {track}", existing.track)));
        }
        return Ok(false);
    }
    let args = ["unit", "add", unit, "--track", track, "--brief", brief_file].map(str::to_owned);
    let out = orch::run(store, &args, false, false);
    if out.exit_code != 0 {
        if brief_has_luna_tier(Path::new(brief_file)) {
            codex::routing::check_floor(Some(codex::routing::Tier::Luna), "")?;
        }
        let text = if out.stderr.is_empty() { out.stdout } else { out.stderr };
        return Err(Failure::new("orch_failed", text.trim().to_string()));
    }
    Ok(true)
}
