use super::{invalid, super::policy};
use crate::base::{self, Res};
use std::path::Path;

#[derive(Default)]
pub struct ArenaModels {
    pub picker: String,
    pub arena_runners: Option<Vec<String>>,
    pub architect_runners: Option<Vec<String>>,
    pub cross_judge_pool: Option<Vec<String>>,
}

pub(super) fn configured_models(store: &Path) -> Res<ArenaModels> {
    let home = base::axiom_home()?;
    let policy::EffectiveModels { models, .. } = policy::effective_models(Some(&home), store)?;
    Ok(ArenaModels {
        picker: models.core.planning,
        arena_runners: Some(models.arena_runners),
        architect_runners: Some(models.architect_runners),
        cross_judge_pool: Some(models.cross_judge_pool),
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
