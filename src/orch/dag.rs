use super::{lifecycle, parse_map, read_units};
use crate::base::{Failure, Res};
use std::path::Path;
pub fn ready_units(store: &Path, free: usize) -> Res<Vec<String>> {
    let mut units = lifecycle::ready_units(store)?;
    units.truncate(free);
    Ok(units)
}
pub fn unit_inputs(store: &Path, unit: &str) -> Res<Vec<String>> {
    let units = read_units(store)?;
    let u = units
        .iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let path = store.join("modules.md");
    if !path.exists() {
        return Ok(vec![]);
    }
    let text = std::fs::read_to_string(path).map_err(|e| Failure::new("io", e.to_string()))?;
    let map = parse_map(&text).map_err(|e| Failure::new("invalid_argument", e))?;
    let deps = map
        .modules
        .iter()
        .find(|m| m.id == u.track)
        .map(|m| m.depends.as_slice())
        .unwrap_or(&[]);
    Ok(deps
        .iter()
        .flat_map(|dep| {
            units
                .iter()
                .filter(move |u| &u.track == dep)
                .map(|u| u.id.clone())
        })
        .collect())
}
