use crate::{
    base::{self, Failure, Res},
    orch,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub(super) fn consume(store: &Path, cursor: &mut u64) -> Res<()> {
    for event in orch::events::read_events(store, *cursor)? {
        if event.kind == "tool_gap" {
            handle(store, &event)?;
        }
        *cursor = event.seq;
    }
    Ok(())
}

fn handle(store: &Path, event: &orch::events::Event) -> Res<()> {
    let unit = event
        .unit
        .as_deref()
        .ok_or_else(|| Failure::new("invalid_tool_gap", "missing unit"))?;
    let module = event
        .module
        .as_deref()
        .ok_or_else(|| Failure::new("invalid_tool_gap", "missing module"))?;
    base::require_slug("unit", unit)?;
    base::require_slug("module", module)?;
    let field = |key: &str| {
        event.data[key]
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.contains(['\r', '\n']))
            .ok_or_else(|| Failure::new("invalid_tool_gap", format!("missing or multiline {key}")))
    };
    let check = field("check")?;
    let tool = field("missing_tool")?;
    let hash = crate::seams::sha256_hex(format!("{module}\0{unit}\0{check}\0{tool}").as_bytes());
    let id = format!("tool-{}", &hash[..16]);
    let person = |reason: &str| {
        let data = json!({"id":id,"check":check,"missing_tool":tool,"reason":reason});
        match orch::events::append_if(
            store,
            "person_request",
            Some(module),
            Some(unit),
            data,
            |rows| {
                if rows
                    .iter()
                    .any(|r| r.kind == "person_request" && r.data["id"] == id)
                {
                    Err(Failure::new("already_requested", "request exists"))
                } else {
                    Ok(())
                }
            },
        ) {
            Ok(_) => Ok(()),
            Err(e) if e.kind == "already_requested" => Ok(()),
            Err(e) => Err(e),
        }
    };
    if ["requires_download", "requires_owner", "owner_action"]
        .iter()
        .any(|k| event.data[*k] == Value::Bool(true))
    {
        return person("the missing check requires an owner action");
    }
    let units = orch::read_units(store)?;
    let folder = store.join("inbox");
    let path = folder.join(format!("{id}.brief"));
    if let Some(existing) = units.iter().find(|u| u.id == id) {
        if existing.track == module && Path::new(&existing.brief) == path {
            return Ok(());
        }
        return Err(Failure::new(
            "conflict",
            format!("unrelated unit already uses {id}"),
        ));
    }
    let original = orch::unit_brief(store, unit)?;
    let scope = format!("tools/{id}/");
    let map = store.join("modules.md");
    if map.try_exists().map_err(super::io)? {
        let map =
            orch::parse_map(&fs::read_to_string(map).map_err(super::io)?).map_err(super::io)?;
        if !map
            .modules
            .iter()
            .any(|m| m.id == module && orch::covers(&m.paths, &scope))
        {
            return person("the harness needs an amendment to the module's authorized paths");
        }
    }
    let brief = format!("GOAL Build the missing {tool} harness for {unit} and demonstrate the {check} check.\nRISK standard\nSCOPE {scope}\nVERIFY {}\nCONTEXT\nOriginal unit {unit}. Preserve the blocked check until its evidence passes.\n", original.verify);
    fs::create_dir_all(&folder).map_err(super::io)?;
    base::atomic_write(&path, brief.as_bytes()).map_err(super::io)?;
    let args = [
        "unit",
        "add",
        &id,
        "--track",
        module,
        "--brief",
        &path.to_string_lossy(),
    ]
    .map(str::to_owned);
    let out = orch::run(store, &args, false, false);
    if out.exit_code != 0 {
        return Err(Failure::new("register_tool_gap", out.stderr));
    }
    Ok(())
}
