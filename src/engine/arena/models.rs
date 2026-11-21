use super::{invalid, load};
use crate::base::{self, arena::DEFAULT_PANEL, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Models {
    core: super::super::policy::CoreModels,
    #[serde(flatten)]
    rosters: ArenaModels,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ArenaModels {
    #[serde(skip)]
    pub picker: String,
    pub arena_runners: Option<Vec<String>>,
    pub architect_runners: Option<Vec<String>>,
    pub cross_judge_pool: Option<Vec<String>>,
}

pub(super) fn configured_models(store: &Path) -> Res<ArenaModels> {
    let local = load::<BTreeMap<String, Value>>(&store.join("policy.json"))?;
    let document = match local
        .and_then(|mut policy| policy.remove("models"))
        .filter(|value| !value.is_null())
    {
        Some(models) => models,
        None => {
            let home = base::axiom_home()?;
            load::<Value>(&home.join("settings/models.json"))?
                .map(|value| {
                    value
                        .get("models")
                        .cloned()
                        .ok_or_else(|| invalid("settings/models.json requires models"))
                })
                .transpose()?
                .unwrap_or_else(|| json!({}))
        }
    };
    let Models { core, rosters } = serde_json::from_value(document)
        .map_err(|error| invalid(format!("models.json: {error}")))?;
    let panel = DEFAULT_PANEL.map(str::to_owned).to_vec();
    Ok(ArenaModels {
        picker: core.planning,
        arena_runners: rosters.arena_runners.or_else(|| Some(panel.clone())),
        architect_runners: rosters.architect_runners.or_else(|| Some(panel.clone())),
        cross_judge_pool: rosters.cross_judge_pool.or(Some(panel)),
    })
}

pub(super) fn resolved_rosters(
    arena: Option<Vec<String>>,
    architect: Option<Vec<String>>,
    judges: Option<Vec<String>>,
) -> Res<(Vec<String>, Vec<String>, Vec<String>)> {
    let required = |value: Option<Vec<String>>, role| {
        value.ok_or_else(|| invalid(format!("arena requires a resolved {role} roster")))
    };
    Ok((
        required(arena, "arena_runners")?,
        required(architect, "architect_runners")?,
        required(judges, "cross_judge_pool")?,
    ))
}
