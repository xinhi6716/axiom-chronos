use super::{followup::FollowupState, validate, Cause, EventKind, LaunchRequest, Routine};
use crate::base::{atomic_write, Failure, Res};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PendingRetry {
    pub key: String,
    pub request: LaunchRequest,
    pub at_ms: i64,
    pub pid: u32,
    #[serde(default)]
    pub token: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub last_due_ms: BTreeMap<String, i64>,
    pub seen: BTreeSet<String>,
    pub log: Vec<LaunchRecord>,
    #[serde(default)]
    pub retried: BTreeSet<String>,
    #[serde(default)]
    pub launch_requests: BTreeMap<usize, LaunchRequest>,
    #[serde(default)]
    pub pending_retries: BTreeMap<String, PendingRetry>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LaunchRecord {
    pub routine: String,
    pub cause: Cause,
    pub outcome: Outcome,
    pub at_ms: i64,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outcome {
    Launched { id: String },
    Denied,
    Failed { message: String },
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

fn error(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
impl Store {
    pub fn open(home: impl AsRef<Path>) -> Res<Self> {
        let dir = home.as_ref().join("routines");
        fs::create_dir_all(&dir).map_err(error)?;
        Ok(Self { dir })
    }
    fn lock(&self) -> Res<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(self.dir.join("lock"))
            .map_err(error)?;
        file.lock().map_err(error)?;
        Ok(file)
    }
    fn read<T: DeserializeOwned + Default>(&self, name: &str) -> Res<T> {
        match fs::read(self.dir.join(name)) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| Failure::new("json", e.to_string()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
            Err(e) => Err(error(e)),
        }
    }
    fn write<T: Serialize>(&self, name: &str, value: &T) -> Res<()> {
        let bytes =
            serde_json::to_vec_pretty(value).map_err(|e| Failure::new("json", e.to_string()))?;
        atomic_write(&self.dir.join(name), &bytes).map_err(error)
    }
    pub fn routines(&self) -> Res<Vec<Routine>> {
        let _lock = self.lock()?;
        self.read("routines.json")
    }
    pub(super) fn insert_templates(&self, templates: Vec<Routine>) -> Res<()> {
        for template in &templates {
            validate(template)?;
        }
        let _lock = self.lock()?;
        let mut routines: Vec<Routine> = self.read("routines.json")?;
        for template in templates {
            if !routines.iter().any(|r| r.id == template.id) {
                routines.push(template);
            }
        }
        self.write("routines.json", &routines)
    }

    pub fn register_maintain_verify(
        &self, wish_store: &Path, repo: &Path, owner_enabled: bool, start_ms: i64,
    ) -> Res<()> {
        let repo = repo.canonicalize().map_err(|error| Failure::new("io", error.to_string()))?;
        let enabled = (super::ports()?.maintain_verify_enabled)(wish_store, &repo, owner_enabled)?;
        let routine = Routine {
            id: "maintain-verify".into(),
            project_dir: repo,
            wish: "Review the verification skill".into(),
            enabled,
            schedule: Some(super::Schedule { every_minutes: 1_440, start_ms }),
            triggers: Vec::new(),
        };
        validate(&routine)?;
        let _lock = self.lock()?;
        let mut routines: Vec<Routine> = self.read("routines.json")?;
        if let Some(current) = routines.iter_mut().find(|row| row.id == routine.id) {
            if current.project_dir != routine.project_dir
                || current.schedule.as_ref().map(|schedule| schedule.every_minutes) != Some(1_440)
                || !current.triggers.is_empty()
            {
                return Err(Failure::new("routine_conflict", "maintain-verify is tied to a different project or schedule"));
            }
            current.enabled |= enabled;
        } else {
            routines.push(routine);
        }
        self.write("routines.json", &routines)
    }

    pub(super) fn update_followup<T>(
        &self,
        update: impl FnOnce(&mut FollowupState) -> Res<T>,
    ) -> Res<T> {
        let _lock = self.lock()?;
        let mut state = self.read("followup.json")?;
        let result = update(&mut state)?;
        self.write("followup.json", &state)?;
        Ok(result)
    }
    pub(super) fn followup(&self) -> Res<FollowupState> {
        let _lock = self.lock()?;
        self.read("followup.json")
    }
    pub fn put(&self, routine: &Routine) -> Res<()> {
        validate(routine)?;
        let _lock = self.lock()?;
        let mut routines: Vec<Routine> = self.read("routines.json")?;
        if is_benny(&routine.id) && routine.enabled && !routines.iter().any(|r| r == routine) {
            return Err(benny_enable_required());
        }
        if let Some(existing) = routines.iter_mut().find(|r| r.id == routine.id) {
            *existing = routine.clone();
        } else {
            routines.push(routine.clone());
        }
        self.write("routines.json", &routines)
    }
    pub fn remove(&self, id: &str) -> Res<()> {
        let _lock = self.lock()?;
        let mut routines: Vec<Routine> = self.read("routines.json")?;
        routines.retain(|routine| routine.id != id);
        self.write("routines.json", &routines)
    }
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Res<()> {
        if enabled && is_benny(id) {
            return Err(benny_enable_required());
        }
        let _lock = self.lock()?;
        let mut routines: Vec<Routine> = self.read("routines.json")?;
        let routine = routines
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| Failure::new("not_found", "routine not found"))?;
        routine.enabled = enabled;
        self.write("routines.json", &routines)
    }
    pub(super) fn checked_enable_benny(&self, project: &Path, repo: &str) -> Res<()> {
        let _lock = self.lock()?;
        let mut routines: Vec<Routine> = self.read("routines.json")?;
        for id in ["triage", "repro"] {
            let routine = routines.iter_mut().find(|r| r.id == id && r.project_dir == project && r.schedule.is_none() &&
                r.triggers.len() == 1 && r.triggers[0].kind == EventKind::GithubIssue && r.triggers[0].repo.eq_ignore_ascii_case(repo))
                .ok_or_else(|| Failure::new("invalid_benny_template", "registered Benny templates must target the validated project and repository"))?;
            routine.enabled = true;
        }
        self.write("routines.json", &routines)
    }
    pub fn state(&self) -> Res<State> {
        let _lock = self.lock()?;
        self.read("state.json")
    }
    pub fn save_state(&self, state: &State) -> Res<()> {
        let _lock = self.lock()?;
        self.write("state.json", state)
    }
    pub(crate) fn update_state<T>(&self, update: impl FnOnce(&mut State) -> T) -> Res<T> {
        let _lock = self.lock()?;
        let mut state = self.read("state.json")?;
        let result = update(&mut state);
        self.write("state.json", &state)?;
        Ok(result)
    }
}

fn is_benny(id: &str) -> bool {
    matches!(id, "triage" | "repro")
}

fn benny_enable_required() -> Failure {
    Failure::new(
        "benny_enable_required",
        "use checked Benny enable to validate both routines before launching",
    )
}
