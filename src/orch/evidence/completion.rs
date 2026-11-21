use super::{append_evidence, invalid, io, row, rows, runner};
use crate::{
    base::{self, Failure, Res},
    orch::{read_claims, read_units, standing_unit, validation},
};
use std::path::{Path, PathBuf};

pub fn record_stage(store: &Path, kind: &str, model: &str, ok: bool) -> Res<()> {
    if !["astra", "second_review"].contains(&kind) {
        return Err(invalid("invalid stage"));
    }
    append_evidence(
        store,
        "_stages",
        &row(kind, model, if ok { 0 } else { 1 }, String::new()),
    )
}
pub fn astra_gate(store: &Path) -> Res<()> {
    let stages = rows(store, "_stages")?;
    let astra = stages.iter().rposition(|r| {
        r.kind == "astra"
            && r.exit_code == 0
            && base::family_of(&r.command) == base::Family::OpenAi
            && r.command.ends_with("-astra")
    });
    astra.ok_or_else(|| Failure::new("astra_gate", "missing successful OpenAI -astra stage"))?;
    for file in [
        "astra/plan.json",
        "astra/review.json",
        "astra/ruling.md",
        "astra/plan-final.md",
    ] {
        if !store.join(file).is_file() {
            return Err(Failure::new("astra_gate", format!("missing {file}")));
        }
    }
    for file in ["astra/review.json", "astra/ruling.md"] {
        let contents = std::fs::read_to_string(store.join(file)).map_err(io)?;
        if contents.trim().is_empty() {
            return Err(Failure::new("astra_gate", format!("empty {file}")));
        }
    }
    let programs = crate::seams::domain::installed();
    if programs.is_empty()
        || (store.join("research/program").exists()
            && !programs.iter().any(|p| p.id() == "research_program"))
    {
        return Err(Failure::new(
            "seam_not_installed",
            "Missing required research domain gate",
        ));
    }
    for program in programs {
        program
            .gate(store)
            .map_err(|e| Failure::new("astra_gate", e.message))?;
    }
    Ok(())
}
pub fn done_gate(store: &Path, change_mode: bool) -> Res<()> {
    let units = if !store.join("units.tsv").try_exists().map_err(io)? {
        vec![]
    } else {
        read_units(store)?
    };
    if units.is_empty() {
        return if change_mode {
            Err(Failure::new("not_done", "no verified units"))
        } else {
            Ok(())
        };
    }
    let unfinished: Vec<_> = units
        .iter()
        .filter(|u| standing_unit(&units, u).is_none_or(|s| s.state != "verified"))
        .map(|u| format!("{}={}", u.id, u.state))
        .collect();
    if !unfinished.is_empty() {
        return Err(Failure::new("not_done", unfinished.join(", ")));
    }
    let running: Vec<_> = read_claims(store)?
        .into_iter()
        .map(|c| format!("{} is running attempt {}", c.unit, c.attempt))
        .collect();
    if !running.is_empty() {
        return Err(Failure::new("not_done", running.join(", ")));
    }
    let repo = goal_repository(store)?;
    validation::done_gate(store, &repo).map_err(|e| Failure::new("not_done", e.message))
}

fn goal_repository(store: &Path) -> Res<PathBuf> {
    let mut repo = None;
    for (_, goal) in runner::store_goals(store)? {
        let cwd = goal
            .cwd
            .as_deref()
            .map(Path::new)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| Failure::new("not_done", "goal has no absolute repository path"))?;
        let candidate = cwd.canonicalize().map_err(|e| {
            Failure::new(
                "not_done",
                format!("cannot resolve goal repository {}: {e}", cwd.display()),
            )
        })?;
        if repo.as_ref().is_some_and(|current| current != &candidate) {
            return Err(Failure::new(
                "not_done",
                "conflicting goal repositories for this store",
            ));
        }
        repo = Some(candidate);
    }
    repo.ok_or_else(|| Failure::new("not_done", "no goal repository for this store"))
}
