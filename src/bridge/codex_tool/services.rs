use crate::{
    base::{Failure, Res},
    codex,
    engine::{policy, pstack, self_check},
    graph::code,
    orch::supervise::cycle::{self, Services},
    usage::price::{self, CodexUsage},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub(crate) fn install_unit_services() {
    codex::install_graph_server(graph_server);
    cycle::install_services(Services {
        worker_skills: |brief, role, unattended| {
            let selected = pstack::select(&pstack::UnitAttrs {
                risk: brief.risk.iter().cloned().collect(),
                area: None,
                scope: brief.scope.clone(),
                mode: "change".into(),
                role: role.into(),
                unattended,
            });
            std::iter::once(pstack::worker_rules().expect("worker.md is embedded"))
                .chain(selected.into_iter().map(|skill| skill.text))
                .collect()
        },
        tdd_skill: || pstack::skill("tdd"),
        finish_matrix: self_check::finish_matrix,
        run_selfcheck: |server, home, store, unit, attempt, repo| {
            crate::engine::budgets::check(store, crate::engine::budgets::Role::Dispatcher, "selfcheck")?;
            let check = self_check::run_settled(server, Some(home), store, unit, attempt, repo)?;
            if check.status != "pass" {
                return Err(self_check::block(store, unit, attempt, &check.tree)?);
            }
            Ok(())
        },
        run_review: crate::review::roles::supervised_review,
        classify_new_task: crate::engine::interjections::classify_supervised_task,
        decision_model: |home, store, role| {
            let models = policy::effective_models(Some(home), store)?.models.core;
            Ok(match role {
                "architect" => models.planning,
                "adjudicator" => models.escalation,
                _ => models.build,
            })
        },
        run_map_arena: crate::engine::arena::supervised::run_map,
        close_map_arena: crate::engine::arena::supervised::close_map,
        model_settings_version: |home, store| {
            policy::effective_models(Some(home), store).map(|settings| settings.version)
        },
        worker_price: |model, input, cached_input, output| {
            price::codex_usd(
                model,
                &CodexUsage {
                    input,
                    cached_input,
                    output,
                },
            )
        },
    });
}

fn graph_server(home: &Path, repo: &Path) -> Res<Option<Value>> {
    let health = code::health(home, repo)?;
    if health.files == 0 || !matches!(health.state.as_str(), "ready" | "partial") {
        return Ok(None);
    }
    let exe = std::env::current_exe().map_err(|e| Failure::new("io", e.to_string()))?;
    let bin = if exe.file_stem().is_some_and(|s| s == "axiom") {
        exe
    } else {
        std::env::var_os("AXIOM_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("axiom"))
    };
    Ok(Some(
        json!({"command":bin,"args":["bridge"],"enabled_tools":["graph_explore"],
        "enabled":true,"cwd":repo,"env":{"AXIOM_DATA_HOME":home}}),
    ))
}
