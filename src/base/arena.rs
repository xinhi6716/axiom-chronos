use super::{Failure, Res};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

pub const MAP_SUBJECT: &str = "map";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaKind { Design, Map, Prototype }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmStatus { Submitted, Dropout, Incumbent }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaStage { Build, Done }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmVerify {
    pub passed: bool,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArenaArm {
    pub label: String,
    pub status: ArmStatus,
    pub model: Option<String>,
    pub family: Option<String>,
    pub artifact_sha256: Option<String>,
    pub verify: Option<ArmVerify>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeFailure {
    pub model: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JudgeOutcome {
    Completed { model: String, base: String, failures: Vec<JudgeFailure> },
    Skipped { failures: Vec<JudgeFailure> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArenaGraft {
    pub source: String,
    pub change: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrototypeDecision {
    pub text: String,
    pub artifact: String,
    pub artifact_hashes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArenaSummary {
    pub id: String,
    pub subject: String,
    pub kind: ArenaKind,
    pub input_revision: Option<String>,
    pub current_revision: Option<String>,
    pub closed: bool,
    pub reframe: bool,
    pub one_way_door: bool,
    pub merge_eligible: bool,
    pub arms: Vec<ArenaArm>,
    pub judge: JudgeOutcome,
    pub base: Option<String>,
    pub base_artifact: Option<String>,
    pub grafts: Vec<ArenaGraft>,
    pub scratch: Option<PathBuf>,
    pub prototype: Option<PrototypeDecision>,
}

pub fn require_map(_: Option<&ArenaSummary>) -> Res<&ArenaSummary> {
    Err(Failure::new("not_implemented", "arena map validation"))
}
pub fn scratch_root(_: &Path) -> Res<PathBuf> {
    Err(Failure::new("not_implemented", "arena scratch root"))
}
