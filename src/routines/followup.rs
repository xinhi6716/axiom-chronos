use super::store::Store;
use super::{Event, Routine};
use crate::{
    base::{Failure, Res},
    seams::{Clock, PersonApproval},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

fn stub<T>() -> Res<T> {
    Err(Failure::new("not_implemented", "routine followup"))
}

pub fn register_templates(_: &Store, _: &Path, _: &str, _: i64) -> Res<()> {
    stub()
}
pub fn check_playbook(_: &str) -> Res<()> {
    stub()
}
pub fn render_template(_: &str, _: &[(&str, &str)]) -> Res<String> {
    stub()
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
    fn skill(&self, name: &str) -> Res<String>;
    fn wish(&self, routine: &Routine, mode: Mode, text: &str) -> Res<String>;
    fn distill(&self, args: &[&str]) -> Res<Ece>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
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

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Repro {
    Waiting,
    NoVerdict,
    QualifiedForRepro,
    NotABug,
    Owned,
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

impl Run<'_> {
    pub fn begin_triage(&self, _: &Routine, _: &Event) -> Res<Source> {
        stub()
    }
    pub fn post_verdict(&self, _: &Source, _: &Issue, _: Verdict<'_>) -> Res<()> {
        stub()
    }
    pub fn reply(&self, _: &Source, _: &Comment, _: &str, _: &str) -> Res<()> {
        stub()
    }
    pub fn begin_repro(&self, _: &Routine, _: &Event, _: i64) -> Res<Source> {
        stub()
    }
    pub fn poll_repro(&self, _: &Source, _: &str, _: &[String]) -> Res<Repro> {
        stub()
    }
    pub fn open_draft(
        &self,
        _: &Source,
        _: &str,
        _: &[String],
        _: &Path,
        _: FixProof<'_>,
        _: bool,
    ) -> Res<()> {
        stub()
    }
    pub fn begin_maintenance(&self, _: &Routine, _: &Path) -> Res<String> {
        stub()
    }
    pub fn maintain(
        &self,
        _: &str,
        _: &Path,
        _: &Path,
        _: &[(PathBuf, Vec<u8>)],
    ) -> Res<Maintenance> {
        stub()
    }
    pub fn distill(&self, _: &str) -> Res<Ece> {
        stub()
    }
}
