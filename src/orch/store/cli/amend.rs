use super::{fail, io, read_file, write};
use crate::base::{Failure, Res};
use std::path::Path;

pub(super) fn amend_map(store: &Path, repo: Option<&Path>, module: &str, amendment: &str) -> Res<()> {
    let text = read_file(store, "modules.md")?;
    let marker = format!("## {module}");
    let mut offset = 0;
    let mut in_module = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("## ") {
            if in_module {
                break;
            }
            in_module = line.trim_end() == marker;
        }
        offset += line.len();
    }
    if !in_module {
        return Err(Failure::new("not_found", format!("module {module} not found")));
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut draft = text[..offset].trim_end_matches(['\r', '\n']).to_owned();
    let mut lines = amendment.trim().lines();
    draft.push_str(newline);
    draft.push_str("AMENDMENT ");
    draft.push_str(lines.next().unwrap_or_default().trim());
    draft.push_str(newline);
    for line in lines {
        draft.push_str("  ");
        draft.push_str(line.trim());
        draft.push_str(newline);
    }
    if offset != text.len() {
        draft.push_str(newline);
        draft.push_str(&text[offset..]);
    }
    let plan = match std::fs::read_to_string(store.join("astra/plan-final.md")) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    let problems = crate::orch::lint_map(&draft, plan.as_deref(), repo);
    if !problems.is_empty() {
        return Err(fail(format!("modules.md has problems: {}", problems.into_iter().map(|p| p.message).collect::<Vec<_>>().join("; "))));
    }
    let map = crate::orch::parse_map(&draft).map_err(fail)?;
    let amended = map.modules.iter().find(|entry| entry.id == module)
        .ok_or_else(|| Failure::new("not_found", format!("module {module} not found")))?;
    let paths: Vec<_> = amended.paths.iter().chain(&amended.new_paths)
        .map(|path| path.strip_suffix('/').map_or_else(|| path.clone(), |dir| format!("{dir}/**")))
        .collect();
    let cwd = std::env::current_dir().map_err(io)?;
    crate::orch::hooks::on_registry_change(
        repo.unwrap_or(&cwd),
        &serde_json::json!({"op":"module_paths", "paths":paths}),
    )?;
    write(store, "modules.md", &draft)
}
