use super::{catalog, classify, parse, Playbook};
use crate::base::{Failure, Res};
use serde::{de::DeserializeOwned, Deserialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

pub(super) fn read(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Failure::new(
            "playbook_io",
            format!("{}: {e}", path.display()),
        )),
    }
}

pub(super) fn record<T: DeserializeOwned>(store: &Path, name: &str) -> Res<Option<T>> {
    read(&store.join(name))?
        .map(|text| serde_json::from_str(&text).map_err(|e| invalid(name, e)))
        .transpose()
}

fn invalid(name: &str, e: serde_json::Error) -> Failure {
    Failure::new("invalid_playbook_record", format!("{name}: {e}"))
}

pub(super) fn jsonl<T: DeserializeOwned>(store: &Path, name: &str) -> Res<Vec<T>> {
    read(&store.join(name))?
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|e| invalid(name, e)))
        .collect()
}

pub(super) fn required<T: DeserializeOwned>(store: &Path, name: &str, kind: &str) -> Res<T> {
    record(store, name)?.ok_or_else(|| Failure::new(kind, format!("missing {name}")))
}

pub(super) fn ensure(condition: bool, kind: &str, message: impl Into<String>) -> Res<()> {
    if condition {
        Ok(())
    } else {
        Err(Failure::new(kind, message))
    }
}

pub(super) fn nonempty(s: &str) -> bool {
    !s.trim().is_empty()
}

pub(super) fn present(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

pub(super) fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

pub(super) fn under(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = Path::new(rel);
    if !relative(rel) {
        return None;
    }
    let real = root.join(rel).canonicalize().ok()?;
    real.starts_with(root.canonicalize().ok()?).then_some(real)
}

#[derive(Deserialize)]
#[serde(default)]
pub(super) struct Goal {
    pub playbook: Option<String>,
    pub mode: String,
    pub wish: String,
    pub headless: bool,
    design_checkpoint: DesignCheckpoint,
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum DesignCheckpoint {
    #[default]
    None,
    Requested,
}

impl Default for Goal {
    fn default() -> Self {
        Self {
            playbook: None,
            mode: "change".into(),
            wish: String::new(),
            headless: false,
            design_checkpoint: DesignCheckpoint::None,
        }
    }
}

impl Goal {
    pub fn requests_checkpoint(&self) -> bool {
        self.design_checkpoint == DesignCheckpoint::Requested
            || super::design_checkpoint(&self.wish)
    }

    pub fn load(store: &Path) -> Res<Self> {
        required(store, "goal.json", "playbook_goal_required")
    }

    pub fn entry(&self) -> Res<&'static catalog::Entry> {
        let playbook = match &self.playbook {
            Some(id) => parse(id).ok_or_else(|| {
                Failure::new("invalid_playbook_record", format!("unknown playbook {id}"))
            })?,
            None => classify(&self.wish, &self.mode).unwrap_or(Playbook::FigureItOut),
        };
        catalog::entry(playbook)
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Unit {
    pub id: String,
    pub kind: String,
    pub base: String,
    pub surface: String,
    pub head: String,
    pub changed_files: Vec<String>,
    pub risk: Vec<String>,
    pub hypothesis: Option<super::hillclimb::Hypothesis>,
    pub authored_skills: Vec<super::skills::AuthoredSkill>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Plan {
    pub verifies: Vec<Verify>,
    pub modules: Vec<String>,
    pub locations: Vec<String>,
    pub forks: Vec<String>,
    pub contested: bool,
    pub target_shape: Option<TargetShape>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Verify {
    pub id: String,
    pub command: String,
    pub covers: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct TargetShape {
    pub module_layout: String,
    pub types: String,
    pub call_graph: String,
}

#[derive(Deserialize)]
pub(super) struct Evidence {
    pub kind: String,
    pub command: String,
    pub exit_code: i32,
    pub commit: String,
    #[serde(rename = "ts")]
    pub timestamp: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub surface: String,
    #[serde(default)]
    pub output: String,
}

impl Evidence {
    pub fn valid(&self) -> bool {
        [&self.command, &self.commit, &self.timestamp]
            .into_iter()
            .all(|s| nonempty(s))
    }

    pub fn scoped(&self, unit: &Unit) -> bool {
        nonempty(&unit.id)
            && self.unit == unit.id
            && nonempty(&unit.surface)
            && self.surface == unit.surface
            && self.valid()
    }
}

pub(super) fn red_pair(store: &Path, unit: &Unit) -> Res<(Evidence, Option<Evidence>)> {
    let rows: Vec<Evidence> = jsonl(store, "evidence.jsonl")?;
    let Some(index) = rows.iter().rposition(|e| {
        e.kind == "red" && e.scoped(unit) && e.exit_code != 0 && e.commit == unit.base
    }) else {
        return Err(Failure::new(
            "red_required",
            "record a failing reproduction on this unit, base and surface before fixing",
        ));
    };
    let mut rows = rows.into_iter().skip(index);
    let red = rows.next().expect("index is a RED row");
    let verified = rows
        .filter(|e| {
            matches!(e.kind.as_str(), "verify" | "matrix")
                && e.scoped(unit)
                && e.command == red.command
                && e.commit != red.commit
        })
        .last()
        .filter(|e| e.exit_code == 0);
    Ok((red, verified))
}
