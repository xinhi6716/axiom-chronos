use super::store::{LaunchRecord, Outcome, Store};
use super::{Cause, Event, EventKind, Routine, Schedule, Trigger};
use crate::{
    base::{Failure, Res},
    seams::{sha256_hex, ApprovalRequest, Clock, Decision, PersonApproval},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

mod issues;
mod scheduled;

pub(super) fn builtin(id: &str) -> bool {
    matches!(id, "triage" | "repro" | "maintain-verify" | "laya-distill")
}

pub fn register_templates(store: &Store, project: &Path, repo: &str, start_ms: i64) -> Res<()> {
    if !valid_repo(repo) || !project.is_dir() {
        return Err(Failure::new(
            "invalid_project",
            "a project directory and GitHub owner/repo are required",
        ));
    }
    store.insert_templates(
        [
            ("triage", "Read and triage the GitHub issue", None),
            ("repro", "Investigate a confirmed ordinary regression", None),
            (
                "maintain-verify",
                "Review the verification skill",
                Some(1_440),
            ),
            (
                "laya-distill",
                "Measure calibration without applying it",
                Some(10_080),
            ),
        ]
        .into_iter()
        .map(|(id, wish, interval)| Routine {
            id: id.into(),
            project_dir: project.into(),
            wish: wish.into(),
            enabled: false,
            schedule: interval.map(|every_minutes| Schedule {
                every_minutes,
                start_ms,
            }),
            triggers: if interval.is_none() {
                vec![Trigger {
                    kind: EventKind::GithubIssue,
                    repo: repo.into(),
                }]
            } else {
                vec![]
            },
        })
        .collect(),
    )
}

pub fn check_playbook(playbook: &str) -> Res<()> {
    match playbook {
        "bug-fix" | "investigation" | "maintenance" => Ok(()),
        "feature" => Err(Failure::new(
            "routine_feature_refused",
            "routines cannot launch feature work",
        )),
        _ => Err(Failure::new(
            "routine_playbook_refused",
            "only bug-fix, investigation and maintenance are allowed",
        )),
    }
}

pub fn render_template(template: &str, fields: &[(&str, &str)]) -> Res<String> {
    let mut rest = template;
    let mut out = String::new();
    let failure = || {
        Failure::new(
            "unfilled_placeholder",
            "the shipped template contains an unresolved placeholder",
        )
    };
    while let Some((prefix, placeholder)) = rest.split_once("{{") {
        let (name, tail) = placeholder.split_once("}}").ok_or_else(failure)?;
        let (_, value) = fields
            .iter()
            .find(|(key, _)| *key == name)
            .ok_or_else(failure)?;
        if prefix.contains("}}") || value.contains("{{") || value.contains("}}") {
            return Err(failure());
        }
        out.push_str(prefix);
        out.push_str(value);
        rest = tail;
    }
    if rest.contains("}}") {
        return Err(failure());
    }
    out.push_str(rest);
    Ok(out)
}

pub(super) fn valid_repo(repo: &str) -> bool {
    repo.split_once('/').is_some_and(|(owner, name)| {
        [owner, name].iter().all(|p| {
            p.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                && !p.ends_with('.')
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
        })
    })
}

pub(super) fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| match part {
            Component::Normal(name) => name
                .to_str()
                .is_some_and(|name| !name.ends_with(['.', ' ']) && !name.contains([':', '\\'])),
            _ => false,
        })
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub repo: String,
    pub number: u64,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub issue: Issue,
    pub event_id: String,
}

#[derive(Debug, Clone)]
pub struct Comment {
    pub issue: Issue,
    pub author: String,
    pub body: String,
    pub at_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub body: String,
    pub attachments: Vec<String>,
    pub comments: Vec<Comment>,
    pub linked: bool,
    pub existing_fix: bool,
    pub assignees: Vec<String>,
}

pub trait Gh: Send + Sync {
    fn check_repo(&self, _: &str) -> Res<()> {
        Err(Failure::new(
            "tracker_access_unverified",
            "read access to the configured GitHub repository must be verified",
        ))
    }
    fn read(&self, issue: &Issue) -> Res<Report>;
    fn post(&self, issue: &Issue, body: &str) -> Res<()>;
    fn pr(&self, args: &[String]) -> Res<()>;
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Mode {
    Answer,
    Review,
}

pub trait RoutineWork: Send + Sync {
    fn skill(&self, name: &str) -> Res<String> {
        let template = match name {
            "benny/triage-automation-prompt" => {
                "pstack/automations/benny/templates/triage-automation-prompt.md"
            }
            "benny/reproduce-automation-prompt" => {
                "pstack/automations/benny/templates/reproduce-automation-prompt.md"
            }
            _ => return crate::engine::pstack::skill(name),
        };
        crate::engine::pstack_files::FILES
            .iter()
            .find(|(path, _)| *path == template)
            .map(|(_, text)| (*text).to_owned())
            .ok_or_else(|| Failure::new("missing_template", format!("missing shipped {template}")))
    }
    fn check_verify_harness(&self, _: &Path) -> Res<()> {
        Err(Failure::new(
            "missing_verify_harness",
            "verified control adapter and rehearsal required",
        ))
    }
    fn check_feature_map(&self, _: &Path) -> Res<()> {
        Err(Failure::new(
            "missing_feature_map",
            "feature map validation is not wired",
        ))
    }
    fn check_benny_rehearsal(&self, _: &Path, _: &str) -> Res<()> {
        Err(Failure::new(
            "rehearsal_unverified",
            "a harmless thread-safety rehearsal is required",
        ))
    }
    fn check_fix_evidence(&self, _: &Source, _: &FixProof<'_>) -> Res<()> {
        Err(Failure::new(
            "unverified_fix_evidence",
            "fix evidence must resolve to trusted harness and RED records",
        ))
    }
    fn maintenance_directory(&self, _: &Path) -> Res<PathBuf> {
        Err(Failure::new(
            "missing_verify_skill",
            "verification skill discovery is not wired",
        ))
    }
    fn wish(&self, routine: &Routine, mode: Mode, text: &str) -> Res<String>;
    fn distill(&self, args: &[&str]) -> Res<Ece>;
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ece {
    pub before: Option<f64>,
    pub after: Option<f64>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Maintenance {
    Clean,
    Changed,
    Blocked,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repro {
    Waiting,
    NoVerdict,
    QualifiedForRepro,
    NotABug,
    Owned,
    Blocked,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Class {
    Bug,
    Performance,
    Feature,
    Question,
    Reroute,
}

pub struct Verdict<'a> {
    pub class: Class,
    pub evidence: &'a str,
    pub body: &'a str,
    pub area: Option<&'a str>,
    pub code_path: Option<&'a str>,
    pub measurements: &'a [Measurement<'a>],
}

pub struct Measurement<'a> {
    pub metric: &'a str,
    pub value: f64,
    pub unit: &'a str,
    pub quote: &'a str,
}

pub struct FixProof<'a> {
    pub red: &'a str,
    pub matching_repros: [&'a str; 2],
    pub broken_image: &'a str,
    pub root_cause: &'a str,
    pub paths: &'a [PathBuf],
    pub after: &'a str,
}

pub struct Run<'a> {
    pub store: &'a Store,
    pub clock: &'a dyn Clock,
    pub gh: &'a dyn Gh,
    pub work: &'a dyn RoutineWork,
    pub approval: &'a dyn PersonApproval,
}

pub struct Services<'a> {
    pub gh: &'a dyn Gh,
    pub work: &'a dyn RoutineWork,
}

impl<'a> Services<'a> {
    pub(super) fn run(
        self,
        store: &'a Store,
        clock: &'a dyn Clock,
        approval: &'a dyn PersonApproval,
    ) -> Run<'a> {
        Run {
            store,
            clock,
            approval,
            gh: self.gh,
            work: self.work,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct FollowupState {
    triage: BTreeMap<String, issues::TriageRun>,
    verdict_claims: BTreeSet<String>,
    repro: BTreeMap<String, issues::ReproRun>,
    maintenance: BTreeMap<String, scheduled::MaintenanceRun>,
    distill: BTreeMap<String, Option<Ece>>,
}

impl FollowupState {
    pub(super) fn outcome(&self, record: &LaunchRecord) -> Option<&'static str> {
        match (record.routine.as_str(), &record.cause, &record.outcome) {
            ("repro", Cause::Event { id, .. }, _) => match self.repro.get(id)?.status {
                Repro::Waiting => Some("waiting_for_verdict"),
                Repro::NoVerdict => Some("no_verdict"),
                Repro::QualifiedForRepro => None,
                Repro::NotABug => Some("not_a_bug"),
                Repro::Owned => Some("owned"),
                Repro::Blocked => Some("blocked"),
            },
            ("maintain-verify", _, Outcome::Launched { id }) => {
                Some(match self.maintenance.get(id)?.outcome? {
                    Maintenance::Clean => "clean",
                    Maintenance::Changed => "changed",
                    Maintenance::Blocked => "blocked",
                })
            }
            _ => None,
        }
    }
}

impl Run<'_> {
    pub fn enable_benny(&self, project: &Path, repo: &str) -> Res<()> {
        let source = Source {
            issue: Issue {
                repo: repo.into(),
                number: 1,
            },
            event_id: String::new(),
        };
        super::benny_config::BennyConfig::load(project, &source.issue, self.work)?;
        self.gh.check_repo(repo)?;
        self.issue_wish(&source, "triage-automation-prompt")?;
        self.issue_wish(&source, "reproduce-automation-prompt")?;
        self.work.check_benny_rehearsal(project, repo)?;
        self.approve(
            &format!("benny:{repo}"),
            "enable_benny",
            &format!("Enable triage and repro in {}", project.display()),
        )?;
        self.store.checked_enable_benny(project, repo)
    }

    fn approve(&self, subject: &str, action: &str, summary: &str) -> Res<()> {
        let payload = serde_json::to_vec(&(subject, action, summary))
            .map_err(|e| Failure::new("json", e.to_string()))?;
        let request = ApprovalRequest {
            subject: subject.into(),
            action: action.into(),
            summary: summary.into(),
            digest: sha256_hex(&payload),
        };
        if self.approval.decide(&request) != Decision::Approved {
            return Err(Failure::new("denied", format!("approval denied: {action}")));
        }
        Ok(())
    }
}
