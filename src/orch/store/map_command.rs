use super::*;
use crate::base::arena::{self, JudgeOutcome};
use serde_json::json;

pub(super) fn map(store: &Path, args: &[String], json: bool, note: &mut String) -> Res<String> {
    let map_path = store.join("modules.md");
    #[cfg(test)]
    crate::orch::evidence::read_count::map();
    let text = crate::base::read_view::read_to_string(&map_path).map_err(|e| {
        Failure::new("io", format!("cannot read {}: {e}", map_path.display()))
    })?;
    let plan_path = store.join("astra").join("plan-final.md");
    let plan = match std::fs::read_to_string(&plan_path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(Failure::new(
                "io",
                format!("cannot read {}: {e}", plan_path.display()),
            ))
        }
    };
    let repo = option(args, "--repo")?.map(Path::new);
    if repo.is_some_and(|p| !p.is_dir()) {
        return Err(fail("--repo must be an existing directory"));
    }
    let problems = crate::orch::lint_map(&text, plan.as_deref(), repo);
    if !problems.is_empty() {
        let mut message = format!(
            "modules.md has {} problems; fix them all, then run orch map again:",
            problems.len()
        );
        for p in problems {
            message.push_str(&format!(
                "\n- {}{}: {}",
                p.module.map(|m| format!("{m}: ")).unwrap_or_default(),
                p.kind,
                p.message
            ));
        }
        return Err(fail(message));
    }
    if repo.is_none() {
        note.push_str("paths not checked: pass --repo <dir>\n");
    }
    let map = crate::orch::parse_map(&text).map_err(fail)?;
    record_architecture(store, &map)?;
    let mut map_json = serde_json::to_value(&map).unwrap();
    for module in map_json["modules"].as_array_mut().unwrap() {
        let module = module.as_object_mut().unwrap();
        module.remove("new_paths");
        module.remove("shared_owner");
    }
    Ok(emit(
        map_json,
        map.modules
            .iter()
            .map(|m| {
                format!("{}\t{}\t{}", m.id, m.depends.join(","), m.paths.join(","))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        json,
    ))
}

fn record_architecture(store: &Path, map: &crate::orch::Map) -> Res<()> {
    let row = match map.modules.as_slice() {
        [module] if matches!(module.paths.as_slice(), [path] if !path.ends_with('/')) => json!({
            "phase": "map",
            "decision": format!("architect exemption: single change {}", module.paths[0]),
            "why": "one module with one file path",
            "evidence": "modules.md",
            "result": "exempt"
        }),
        _ => {
            let active = crate::seams::arena_record::active(store, arena::MAP_SUBJECT)?;
            let selected = arena::require_map(active.as_ref())
                .map_err(|error| Failure::new(&error.kind, format!("{}: {}", error.kind, error.message)))?;
            let base = selected.base.as_deref().ok_or_else(|| {
                Failure::new("arena_inconsistent", "closed map arena must name its base")
            })?;
            let why = match &selected.judge {
                JudgeOutcome::Completed { model, .. } => format!("judge completed by {model}"),
                JudgeOutcome::Skipped { .. } => "judge skipped".into(),
            };
            json!({
                "phase": "map",
                "decision": format!("map arena {} selected base {base} with {} grafts", selected.id, selected.grafts.len()),
                "why": why,
                "evidence": format!("arena/{}/closed.json", selected.id),
                "result": "accepted"
            })
        }
    };
    crate::orch::decide::decide_once(store, &row)?;
    Ok(())
}
