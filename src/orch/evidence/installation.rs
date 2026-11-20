use crate::base::{self, Failure, Res};
use crate::orch::{report, validation, Brief};
use std::{fs, path::Path, process::Stdio, sync::OnceLock};

const CI_COMMAND: &str = "AXIOM_CI_FULL_PROVENANCE_CMD";
pub const TS_PATTERNS: &str = "typescript-best-practices/references/patterns.md";

/// The host's verifier receives a repository, run ID and platform. Its stdout is the
/// independently authenticated FullTestRecord. Candidate evidence is never sent to it.
fn verify_ci(repo: &Path, claim: &validation::FullTestRecord) -> Res<bool> {
    let Some(id) = claim.run_id.as_deref().filter(|id| !id.trim().is_empty()) else {
        return Ok(false);
    };
    if std::env::var_os(CI_COMMAND).is_none_or(|value| value.is_empty()) {
        return Ok(false);
    }
    let argv = base::resolve_command(CI_COMMAND, "")?;
    let program = Path::new(&argv[0]);
    if !program.is_absolute() {
        return Err(Failure::new(
            "config",
            format!("{CI_COMMAND} requires an absolute executable"),
        ));
    }
    let io = |error: std::io::Error| Failure::new("ci_provenance", error.to_string());
    let repo = fs::canonicalize(repo).map_err(io)?;
    let program = fs::canonicalize(program).map_err(io)?;
    if program.starts_with(&repo) {
        return Err(Failure::new(
            "config",
            "the CI verifier must be independent of the candidate repository",
        ));
    }
    let out = base::proc::cmd(&program)
        .args(&argv[1..])
        .arg(&repo)
        .arg(id)
        .arg(&claim.platform)
        .current_dir(
            program
                .parent()
                .ok_or_else(|| Failure::new("config", "CI verifier has no parent"))?,
        )
        .stdin(Stdio::null())
        .output()
        .map_err(io)?;
    if !out.status.success() {
        return Ok(false);
    }
    let attested: validation::FullTestRecord = serde_json::from_slice(&out.stdout)
        .map_err(|e| Failure::new("ci_provenance", format!("invalid CI verifier record: {e}")))?;
    Ok(attested == *claim)
}

#[doc(hidden)]
pub fn review_context(store: &Path) -> Res<(Option<String>, String, bool)> {
    let goals = super::runner::store_goals(store)?;
    let goal = goals
        .iter()
        .map(|(_, g)| g)
        .find(|g| g.status == "active")
        .or_else(|| goals.first().map(|(_, g)| g));
    let area = goal
        .and_then(|g| g.other.get("area")?.as_str())
        .map(str::to_owned);
    let mode = goal.and_then(|g| g.mode.clone()).unwrap_or_default();
    let unattended = std::env::var_os("AXIOM_HEADLESS").is_some_and(|v| !v.is_empty())
        || goal
            .and_then(|g| g.other.get("unattended")?.as_bool())
            .unwrap_or(false);
    Ok((area, mode, unattended))
}

#[doc(hidden)]
pub fn bind(
    reviewers: fn(&Path) -> Res<Vec<&'static str>>,
    fields: fn(&str) -> Option<(String, Vec<&'static str>)>,
    prose: fn(&str, &str) -> Vec<String>,
    material: fn(&Path, &str, &Brief) -> Res<String>,
) -> Res<()> {
    static INSTALLED: OnceLock<Res<()>> = OnceLock::new();
    INSTALLED
        .get_or_init(|| {
            if validation::CI_FULL_PROVENANCE.get().is_some()
                || validation::LINUX_RUNNER.get().is_some()
                || super::REQUIRED_REVIEWS.get().is_some()
                || report::PLAYBOOK_REPLY_FIELDS.get().is_some()
                || report::PROSE_CHECK.get().is_some()
                || report::REVIEW_MATERIAL.get().is_some()
            {
                return Err(Failure::new(
                    "seam_already_installed",
                    "an evidence gate was bound before composition",
                ));
            }
            let bound = [
                validation::CI_FULL_PROVENANCE.set(verify_ci).is_ok(),
                validation::LINUX_RUNNER
                    .set(crate::linux::run_validation)
                    .is_ok(),
                super::REQUIRED_REVIEWS.set(reviewers).is_ok(),
                report::PLAYBOOK_REPLY_FIELDS.set(fields).is_ok(),
                report::PROSE_CHECK.set(prose).is_ok(),
                report::REVIEW_MATERIAL.set(material).is_ok(),
            ];
            if bound.into_iter().all(|ok| ok) {
                Ok(())
            } else {
                Err(Failure::new(
                    "seam_already_installed",
                    "concurrent evidence gate registration",
                ))
            }
        })
        .clone()
}

/// Binds the owning modules at the host's composition boundary, before command dispatch.
#[macro_export]
macro_rules! install_accept_gates {
    ($policy:path, $skills:path, $playbook:path, $prose:path, $linux:path) => {{
        $crate::install_accept_gates!($policy, $skills, $playbook, $prose)
    }};
    ($policy:path, $skills:path, $playbook:path, $prose:path) => {{
        use $crate::orch::evidence::installation;
        use $playbook as playbook;
        use $policy as policy;
        use $prose as prose;
        use $skills as skills;

        installation::bind(
            |store| {
                use policy::ReviewerMode::{AstraMax, Both, Claude};
                let settings = policy::load(store)?;
                let mut required = Vec::new();
                if settings.reviewer != Claude || settings.pm_qa {
                    if matches!(settings.reviewer, Claude | Both) {
                        required.push("chronos:reviewer");
                    }
                    if matches!(settings.reviewer, AstraMax | Both) {
                        required.push("engine-astra:");
                    }
                    if settings.pm_qa {
                        required.push("chronos:pm-qa");
                    }
                }
                Ok(required)
            },
            |name| {
                let book = playbook::parse(name)?;
                Some((playbook::id(book).to_owned(), playbook::reply_fields(book)))
            },
            |text, digest| {
                prose::against_digest(text, digest)
                    .into_iter()
                    .map(|hit| hit.rule)
                    .collect()
            },
            |store, _, brief| {
                let (area, mode, unattended) = installation::review_context(store)?;
                let selected = skills::select(&skills::UnitAttrs {
                    risk: brief.risk.iter().cloned().collect(),
                    area,
                    scope: brief.scope.clone(),
                    mode,
                    role: "reviewer".into(),
                    unattended,
                });
                let mut sections: Vec<_> =
                    selected.into_iter().map(|s| (s.skill, s.text)).collect();
                if brief
                    .scope
                    .iter()
                    .any(|p| p.ends_with(".ts") || p.ends_with(".tsx"))
                {
                    sections.push((
                        installation::TS_PATTERNS.into(),
                        skills::skill(installation::TS_PATTERNS)?,
                    ));
                }
                if sections.is_empty() {
                    return Ok(
                        "\nReview skills: NOT_RUN (no material selected for this unit)\n".into(),
                    );
                }
                let mut text = String::new();
                for (name, body) in sections {
                    if body.trim().is_empty() {
                        return Err($crate::base::Failure::new(
                            "review_material",
                            format!("empty review material: {name}"),
                        ));
                    }
                    text.push_str(&format!("\n## {name}\n\n{body}\n"));
                }
                Ok(text)
            },
        )
    }};
}
