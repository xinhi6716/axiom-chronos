use super::{Failure, Family, Res};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

pub const MAP_SUBJECT: &str = "map";
pub const DEFAULT_PANEL: [&str; 2] = ["opus", "gpt-6.2-astra"];

pub(crate) fn default_runner(family: &str) -> Option<&'static str> {
    DEFAULT_PANEL
        .into_iter()
        .find(|model| runner_family(model) == family)
        .or_else(|| match family {
            "claude-fable" => Some(super::FABLE_MODEL),
            "gemini" => Some("gemini-4-neon-high"),
            _ => None,
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaKind {
    Design,
    Map,
    Prototype,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmStatus {
    Submitted,
    Dropout,
    Incumbent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaStage {
    Build,
    Done,
}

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
    Completed {
        model: String,
        base: String,
        failures: Vec<JudgeFailure>,
    },
    Skipped {
        failures: Vec<JudgeFailure>,
    },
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

impl ArenaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Design => "design",
            Self::Map => "map",
            Self::Prototype => "prototype",
        }
    }
}

impl ArenaSummary {
    pub fn is_current(&self) -> bool {
        self.input_revision
            .as_ref()
            .is_some_and(|input| !input.is_empty() && self.current_revision.as_ref() == Some(input))
    }

    pub fn packet(&self) -> Option<String> {
        if !self.closed || !self.is_current() {
            return None;
        }
        let base = self.base.as_deref()?;
        let artifact = self.base_artifact.as_deref()?;
        let mut packet = format!(
            "Arena {} ({})\nBase: {base}\n{artifact}",
            self.id,
            self.kind.as_str()
        );
        for graft in &self.grafts {
            packet.push_str(&format!("\nGraft from {}: {}", graft.source, graft.change));
        }
        Some(packet)
    }
}

fn normalized(model: &str) -> &str {
    model.strip_prefix("cursor-").unwrap_or(model)
}

pub fn vendor(model: &str) -> Family {
    super::family_of(normalized(model))
}

pub fn runner_family(model: &str) -> &str {
    let model = normalized(model);
    if model == "claude-fable" || model.starts_with("claude-fable-") {
        "claude-fable"
    } else if vendor(model) == Family::Anthropic {
        "claude"
    } else {
        model.split('-').next().unwrap_or(model)
    }
}

pub fn revision_of(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn map_input(store: &Path) -> PathBuf {
    store.join("astra/plan-final.md")
}

fn path_error(path: &Path, error: io::Error) -> Failure {
    Failure::new("io", format!("{}: {error}", path.display()))
}

pub(crate) fn scratch_home() -> Res<PathBuf> {
    let home = super::data_home()?;
    match fs::canonicalize(&home) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(home),
        Err(error) => Err(path_error(&home, error)),
    }
}

pub fn scratch_root(store: &Path) -> Res<PathBuf> {
    let store = fs::canonicalize(store).map_err(|error| path_error(store, error))?;
    let hash = revision_of(store.as_os_str().as_encoded_bytes());
    Ok(scratch_home()?.join("scratch/arena").join(hash))
}

pub fn require_map(active: Option<&ArenaSummary>) -> Res<&ArenaSummary> {
    require(active, MAP_SUBJECT, ArenaKind::Map)
}

pub fn require_unit<'a>(
    active: Option<&'a ArenaSummary>,
    unit: &str,
    prototype: bool,
) -> Res<&'a ArenaSummary> {
    let kind = if prototype {
        ArenaKind::Prototype
    } else {
        ArenaKind::Design
    };
    require(active, unit, kind)
}

pub fn gate_unit(
    active: Option<&ArenaSummary>,
    unit: &str,
    prototype: bool,
    stage: ArenaStage,
) -> Res<()> {
    if prototype && stage == ArenaStage::Build {
        return Ok(());
    }
    require_unit(active, unit, prototype).map(|_| ())
}

fn require<'a>(
    active: Option<&'a ArenaSummary>,
    subject: &str,
    kind: ArenaKind,
) -> Res<&'a ArenaSummary> {
    let fail = |kind, reason| Failure::new(kind, format!("arena for {subject}: {reason}"));
    let active = active.ok_or_else(|| fail("arena_required", "start an arena for this subject"))?;
    if active.subject != subject || active.kind != kind {
        return Err(fail("arena_scope", "subject or kind does not match"));
    }
    if active.reframe {
        return Err(fail("arena_reframe", "start a new frame"));
    }
    if !active.closed {
        return Err(fail("arena_open", "close the arena before using it"));
    }
    if !active.is_current() {
        return Err(fail("arena_stale", "input is unknown or has changed"));
    }
    let mut families = BTreeSet::new();
    let mut artifacts = BTreeSet::new();
    let submitted = || {
        active
            .arms
            .iter()
            .filter(|arm| arm.status == ArmStatus::Submitted)
    };
    for arm in &active.arms {
        let family = arm.model.as_deref().map(runner_family);
        if arm.family.as_deref() != family
            || (arm.status == ArmStatus::Submitted && family.is_none())
        {
            return Err(fail(
                "arena_inconsistent",
                "recorded family does not match the model",
            ));
        }
        if arm.status == ArmStatus::Submitted {
            if let Some(hash) = arm
                .artifact_sha256
                .as_deref()
                .filter(|hash| !hash.is_empty())
            {
                families.extend(family);
                artifacts.insert(hash);
            }
        }
    }
    let minimum = if active.one_way_door { 3 } else { 2 };
    if families.len() < 2 || artifacts.len() < minimum {
        return Err(fail(
            "arms_required",
            "more distinct submitted arms and runner families are required",
        ));
    }
    if kind != ArenaKind::Map
        && submitted().any(|arm| {
            arm.verify
                .as_ref()
                .is_none_or(|verify| !verify.passed || verify.result.trim().is_empty())
        })
    {
        return Err(fail(
            "arm_unverified",
            "each submitted arm needs passing VERIFY evidence",
        ));
    }
    if kind == ArenaKind::Prototype && (active.merge_eligible || active.prototype.is_none()) {
        return Err(fail(
            "prototype_decision_required",
            "a scratch-only prototype decision is required",
        ));
    }
    Ok(active)
}

pub fn require_prototype_scope(root: &Path, scope: &[String]) -> Res<()> {
    for entry in scope {
        let path = Path::new(entry);
        if !path.starts_with(root)
            || path.components().any(|part| part == std::path::Component::ParentDir)
        {
            return Err(Failure::new(
                "prototype_scope",
                format!("prototype SCOPE {entry} must be inside {}", root.display()),
            ));
        }
    }
    Ok(())
}
