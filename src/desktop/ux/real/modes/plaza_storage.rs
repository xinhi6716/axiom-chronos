use super::ModesEngine;
use crate::{
    base::{self, Failure, Res},
    modes::{
        plaza::{self, access},
        providers::Member,
    },
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) struct PlazaScratch {
    root: PathBuf,
    rooms: HashMap<String, String>,
    ephemeral: bool,
}
impl Drop for PlazaScratch {
    fn drop(&mut self) {
        if self.ephemeral {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}
pub(super) struct MemorySnapshot {
    pub(super) root: PathBuf,
}
impl Drop for MemorySnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        if let Some(parent) = self.root.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
}
impl MemorySnapshot {
    pub(super) fn capture(home: &Path, scratch_root: &Path) -> Res<Self> {
        let root = scratch_root.join("memory-snapshots").join(base::unique());
        let src_dir = home.join("memory");
        let src_db = src_dir.join("memory.db");
        if src_db.is_file() {
            let dst_dir = root.join("memory");
            fs::create_dir_all(&dst_dir).map_err(plaza_io)?;
            fs::copy(&src_db, dst_dir.join("memory.db")).map_err(plaza_io)?;
            for sidecar in ["memory.db-wal", "memory.db-journal"] {
                let src = src_dir.join(sidecar);
                if src.is_file() {
                    fs::copy(&src, dst_dir.join(sidecar)).map_err(plaza_io)?;
                }
            }
        }
        Ok(Self { root })
    }
}
pub(super) fn plaza_io(error: std::io::Error) -> Failure {
    Failure::new("io", error.to_string())
}
fn normalize_path(path: &Path) -> Res<PathBuf> {
    let abs = std::path::absolute(path).map_err(plaza_io)?;
    match abs.ancestors().find(|p| p.exists()) {
        Some(base) => Ok(base.canonicalize().map_err(plaza_io)?.join(abs.strip_prefix(base).unwrap())),
        None => Ok(abs),
    }
}
fn default_plaza_root(home: &Path) -> Res<(PathBuf, bool)> {
    let norm_home = normalize_path(home)?;
    let temp = std::env::temp_dir();
    if normalize_path(&temp).is_ok_and(|dir| norm_home != dir && norm_home.starts_with(dir)) {
        return Ok((temp.join(format!("axiom-plaza-{}", base::unique())), true));
    }
    let hash = norm_home.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    let suffix = Path::new("axiom-chronos").join("plaza").join(format!("{hash:016x}"));
    let outside_home = |base: &Path| -> Res<bool> {
        let norm_base = normalize_path(base)?;
        Ok(!norm_base.starts_with(&norm_home) && !norm_base.join(&suffix).starts_with(&norm_home))
    };
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(data_home) = var("AXIOM_DATA_HOME").map(PathBuf::from) {
        if outside_home(&data_home)? {
            return Ok((data_home.join(&suffix), false));
        }
    }
    let base = if cfg!(windows) {
        var("LOCALAPPDATA").map(PathBuf::from)
    } else {
        var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    }
    .ok_or_else(|| Failure::new("config", "Plaza needs AXIOM_DATA_HOME, LOCALAPPDATA (Windows) or XDG_DATA_HOME or HOME to keep its rooms outside home"))?;
    Ok((base.join(&suffix), false))
}
impl PlazaScratch {
    fn aliases_file(root: &Path) -> PathBuf {
        root.join("aliases.json")
    }
    fn session(&self, id: &str, legacy: Option<&str>) -> Option<&str> {
        self.rooms
            .get(id)
            .or_else(|| self.rooms.values().find(|sid| Some(sid.as_str()) == legacy))
            .map(String::as_str)
    }
    fn read_rooms(root: &Path) -> Res<HashMap<String, String>> {
        match fs::read(Self::aliases_file(root)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| Failure::new("io", format!("Plaza room index is damaged: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(e) => Err(plaza_io(e)),
        }
    }
    fn existing(root: &Path) -> Res<Option<Self>> {
        if !Self::aliases_file(root).exists() {
            return Ok(None);
        }
        Ok(Some(Self { root: root.to_path_buf(), rooms: Self::read_rooms(root)?, ephemeral: false }))
    }
    fn persist(&self) -> Res<()> {
        let bytes = serde_json::to_vec(&self.rooms).map_err(|e| Failure::new("io", e.to_string()))?;
        base::atomic_write(&Self::aliases_file(&self.root), &bytes).map_err(plaza_io)
    }
    fn new(root: &Path, project: Option<&Path>, ephemeral: bool) -> Res<Self> {
        if project.map(normalize_path).transpose()?.is_some_and(|p| root.starts_with(p)) {
            return Err(Failure::new("io", "Plaza store must be outside the project"));
        }
        fs::create_dir_all(root).map_err(plaza_io)?;
        let root = root.canonicalize().map_err(plaza_io)?;
        let rooms = Self::read_rooms(&root)?;
        Ok(Self { root, rooms, ephemeral })
    }
    fn copy_room(&self, room: plaza::Room) -> Res<plaza::Room> {
        if room.session.project.as_ref().and_then(|p| p.canonicalize().ok()).is_some_and(|p| self.root.starts_with(p)) {
            return Err(Failure::new("io", "Plaza store must be outside the project"));
        }
        let session_dir = Path::new("modes/sessions").join(&room.session.id);
        fs::create_dir_all(self.root.join(&session_dir)).map_err(plaza_io)?;
        for name in ["session.json", "budgets.json", "spend.json", "transcript.jsonl", "pins.jsonl"] {
            let relative = session_dir.join(name);
            match fs::copy(room.home.join(&relative), self.root.join(&relative)) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !matches!(name, "session.json" | "budgets.json") => {}
                Err(e) => return Err(plaza_io(e)),
            }
        }
        base::require_slug("run", &room.run.id)?;
        let runs = self.root.join("modes/runs");
        fs::create_dir_all(&runs).map_err(plaza_io)?;
        let file = format!("{}.json", room.run.id);
        fs::copy(room.home.join("modes/runs").join(&file), runs.join(file)).map_err(plaza_io)?;
        plaza::resume(&self.root, &room.session.id)
    }
}

impl ModesEngine {
    fn plaza_root(&self) -> Res<(PathBuf, bool)> {
        let (root, ephemeral) = match &self.plaza_root {
            Some(root) => (root.clone(), false),
            None => default_plaza_root(&self.home)?,
        };
        let root = normalize_path(&root)?;
        if root.starts_with(normalize_path(&self.home)?) {
            return Err(Failure::new("io", "Plaza store must be outside home"));
        }
        Ok((root, ephemeral))
    }
    pub(super) fn plaza_record(&self, id: &str) -> Res<Option<(PathBuf, String)>> {
        let legacy = self.lookup(&format!("plaza:{id}"), id);
        let mut scratch = self
            .plaza_scratch
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if scratch.is_none() {
            let (root, ephemeral) = self.plaza_root()?;
            if !ephemeral {
                *scratch = PlazaScratch::existing(&root)?;
            }
        }
        if let Some(scratch) = scratch.as_ref() {
            if let Some(sid) = scratch.session(id, legacy.as_deref()) {
                return Ok(Some((scratch.root.clone(), sid.to_owned())));
            }
        }
        Ok(legacy.map(|sid| (self.home.clone(), sid)))
    }
    pub(super) fn plaza_room(&self, id: &str) -> Res<plaza::Room> {
        let legacy = self.lookup(&format!("plaza:{id}"), id);
        let mut scratch = self
            .plaza_scratch
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut resolved = None;
        if scratch.is_none() {
            let (root, ephemeral) = self.plaza_root()?;
            if !ephemeral {
                *scratch = PlazaScratch::existing(&root)?;
            }
            resolved = Some((root, ephemeral));
        }
        if let Some(scratch) = scratch.as_ref() {
            if let Some(sid) = scratch.session(id, legacy.as_deref()) {
                return plaza::resume(&scratch.root, sid);
            }
        }
        let legacy = legacy.map(|sid| plaza::resume(&self.home, &sid)).transpose()?;
        let scratch = match &mut *scratch {
            Some(scratch) => scratch,
            slot @ None => {
                let (root, ephemeral) = match resolved {
                    Some(pair) => pair,
                    None => self.plaza_root()?,
                };
                slot.insert(PlazaScratch::new(
                    &root,
                    legacy.as_ref().and_then(|room| room.session.project.as_deref()),
                    ephemeral,
                )?)
            }
        };
        let room = if let Some(legacy) = legacy {
            scratch.copy_room(legacy)?
        } else {
            let budgets = access::Budgets(
                Member::ALL
                    .into_iter()
                    .map(|m| {
                        (
                            m,
                            access::Budget {
                                max_calls: 20,
                                max_usd: Some(5.0),
                            },
                        )
                    })
                    .collect(),
            );
            plaza::open(&scratch.root, None, &[], budgets)?
        };
        scratch.rooms.insert(id.to_owned(), room.session.id.clone());
        scratch.persist()?;
        Ok(room)
    }
}
