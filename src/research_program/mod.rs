pub mod adjudication;
pub(crate) mod bridge_tools;
pub mod budget;
pub mod dossier;
pub mod history;
pub mod investigation;
mod location_history;
pub mod plan_schema;
pub mod runner;
pub mod state;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Investigation,
    Dossier,
    Council,
    RedTeam,
    PreMortem,
    Synthesis,
    Adjudication,
}

impl Stage {
    pub const ALL: [Stage; 7] = [
        Self::Investigation,
        Self::Dossier,
        Self::Council,
        Self::RedTeam,
        Self::PreMortem,
        Self::Synthesis,
        Self::Adjudication,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Investigation => "investigation",
            Self::Dossier => "dossier",
            Self::Council => "council",
            Self::RedTeam => "red_team",
            Self::PreMortem => "pre_mortem",
            Self::Synthesis => "synthesis",
            Self::Adjudication => "adjudication",
        }
    }
    pub fn artifact(self) -> &'static str {
        match self {
            Self::Investigation => "01-investigation/",
            Self::Dossier => "02-dossier.json",
            Self::Council => "03-council/",
            Self::RedTeam => "04-red_team.json",
            Self::PreMortem => "05-pre_mortem.json",
            Self::Synthesis => "06-synthesis.json",
            Self::Adjudication => "07-adjudication.json",
        }
    }
}
pub const PROGRAM_TYPE: &str = "wish_program";
pub fn program_dir(store: &Path) -> PathBuf {
    store.join("research").join("program")
}
pub use state::gate;

pub(crate) fn install_domain() {
    crate::seams::domain::install(std::sync::Arc::new(ResearchProgram));
}

struct ResearchProgram;

impl crate::seams::domain::DomainProgram for ResearchProgram {
    fn id(&self) -> &'static str {
        "research_program"
    }

    fn gate(&self, store: &Path) -> crate::base::Res<()> {
        gate(store)
    }

    fn tools(&self) -> Vec<String> {
        vec!["program".into(), "record_council".into()]
    }

    fn call(
        &self,
        tool: &str,
        args: &serde_json::Value,
        host: &dyn crate::seams::domain::DomainHost,
    ) -> crate::base::Res<serde_json::Value> {
        let text = |key: &str| args[key].as_str().filter(|s| !s.is_empty())
            .ok_or_else(|| crate::base::Failure::new("invalid_argument", format!("{key} is required")));
        match tool {
            "program" => {
                let question = text("brief")?;
                let cwd = text("cwd")?;
                crate::base::require_directory(cwd)?;
                let sources = match args.get("sources") {
                    None => Vec::new(),
                    Some(serde_json::Value::Array(items)) => items.iter().map(|item| {
                        item.as_str().map(str::to_owned).ok_or_else(|| {
                            crate::base::Failure::new("invalid_argument", "sources must be an array of strings")
                        })
                    }).collect::<crate::base::Res<_>>()?,
                    Some(_) => return Err(crate::base::Failure::new(
                        "invalid_argument", "sources must be an array of strings"
                    )),
                };
                let cfg = runner::ProgramConfig {
                    store: host.store().into(),
                    cwd: cwd.into(),
                    question: question.into(),
                    sources,
                    home: host.home()?.into(),
                    initial_cap_usd: 0.0,
                };
                bridge_tools::run_program(host.setup(), &cfg, &|request, evidence| {
                    host.cross(&cfg.cwd, request, evidence)
                }, host.stop())
            }
            "record_council" => {
                budget::record_council(host.store(), Path::new(text("path")?), "council")?;
                Ok(serde_json::Value::Null)
            }
            _ => Err(crate::base::Failure::new("unknown_tool", tool)),
        }
    }
}
