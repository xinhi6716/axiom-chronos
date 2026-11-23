use crate::{
    base::{self, Failure, Res},
    orch::{self, events},
};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub(crate) const PLAN_TICKET: &str = "plan/start";
const MAP_TICKET: &str = "map/start";

pub(crate) fn request_plan(store: &Path) -> Res<()> {
    let _lock = orch::lock_store(store)?;
    for artifact in ["astra/plan-final.md", "modules.md"] {
        if exists(store, artifact)? {
            return Ok(());
        }
    }
    enqueue(store, "core_decision_pending", None, json!({
        "id": PLAN_TICKET, "phase": "plan",
        "message": "Produce the ruled plan for this wish. Return action plan and the complete plan."
    }), false)
}

pub(super) fn advance(store: &Path) -> Res<()> {
    if !exists(store, "astra/plan-final.md")? {
        return Ok(());
    }
    let Some(text) = read_map(store)? else {
        return enqueue(store, "core_decision_pending", None, json!({
            "id": MAP_TICKET, "phase": "map",
            "message": "Produce the module map for the saved plan. Return action map and the complete modules.md; SERVES names the saved plan item IDs."
        }), true);
    };
    let map = orch::parse_map(&text).map_err(|why| Failure::new("invalid_map", why))?;
    let units = orch::read_units(store)?;
    for module in &map.modules {
        if units.iter().any(|unit| unit.track == module.id) {
            continue;
        }
        enqueue(store, "module_brief_pending", Some(&module.id), json!({
            "id": format!("brief/{}", module.id), "role": "architect", "module": module.id,
            "message": format!("Write the unit brief for module {}. Return action brief and the complete brief; SCOPE stays inside the module PATHS and SERVES names its plan items.", module.id)
        }), true)?;
    }
    Ok(())
}

pub(super) fn apply_brief(store: &Path, module: &str, answer: &Value) -> Res<()> {
    base::require_slug("module", module)?;
    if answer["action"] != "brief" {
        return Err(Failure::new("invalid_decision", "architect answer must use action brief"));
    }
    let text = answer["content"].as_str().filter(|text| !text.trim().is_empty())
        .ok_or_else(|| Failure::new("invalid_decision", "brief content must not be empty"))?;
    let map = read_map(store)?.ok_or_else(|| Failure::new("invalid_map", "module brief requires the saved map"))?;
    let map = orch::parse_map(&map).map_err(|why| Failure::new("invalid_map", why))?;
    if !map.modules.iter().any(|entry| entry.id == module) {
        return Err(Failure::new("invalid_decision", format!("module {module} is not in the saved map")));
    }
    orch::brief_gate::check_brief(store, module, text)?;
    let folder = store.join("inbox");
    let path = folder.join(format!("{module}.brief"));
    if let Some(unit) = orch::read_units(store)?.into_iter().find(|unit| unit.id == module) {
        return if unit.track == module && Path::new(&unit.brief) == path {
            Ok(())
        } else {
            Err(Failure::new("conflict", format!("unrelated unit already uses {module}")))
        };
    }
    fs::create_dir_all(&folder).map_err(super::io)?;
    base::atomic_write(&path, text.as_bytes()).map_err(super::io)?;
    let args = ["unit", "add", module, "--track", module, "--brief", &path.to_string_lossy()]
        .map(str::to_owned);
    let out = orch::run(store, &args, false, false);
    if out.exit_code != 0 {
        return Err(Failure::new("register_brief", out.stderr));
    }
    Ok(())
}

fn enqueue(store: &Path, kind: &str, module: Option<&str>, data: Value, planned_only: bool) -> Res<()> {
    let id = data["id"].clone();
    let result = events::append_if(store, kind, module, None, data, |rows| {
        let pending = |id: &Value| rows.iter().any(|row| row.kind.ends_with("_pending") && &row.data["id"] == id);
        if planned_only && !pending(&json!(PLAN_TICKET)) {
            return Err(Failure::new("not_planned", "the wish did not start with a planning ticket"));
        }
        if pending(&id) {
            return Err(Failure::new("already_pending", "planning step was requested"));
        }
        Ok(())
    });
    match result {
        Ok(_) => Ok(()),
        Err(error) if matches!(error.kind.as_str(), "already_pending" | "not_planned") => Ok(()),
        Err(error) => Err(error),
    }
}

fn read_map(store: &Path) -> Res<Option<String>> {
    match fs::read_to_string(store.join("modules.md")) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(super::io(error)),
    }
}

fn exists(store: &Path, artifact: &str) -> Res<bool> {
    store.join(artifact).try_exists().map_err(super::io)
}

pub(super) fn module_entry(store: &Path, module: &str) -> Res<String> {
    let text = read_map(store)?.ok_or_else(|| Failure::new("invalid_map", "module brief requires the saved map"))?;
    let heading = format!("## {module}");
    let mut lines = text.lines().skip_while(|line| line.trim_end() != heading);
    let entry: Vec<_> = lines.next().into_iter()
        .chain(lines.take_while(|line| !line.starts_with("## ")))
        .collect();
    if entry.is_empty() {
        return Err(Failure::new("invalid_map", format!("module {module} is not in the saved map")));
    }
    Ok(entry.join("\n").trim_end().to_owned())
}
