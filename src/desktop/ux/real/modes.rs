//! Real ModeEngine over src/modes (chat, plaza, quick, promotion).
use crate::{
    base::{self, Failure, Res},
    desktop::ux::seams::modes::{
        ChatThread, Message, ModeEngine, ModeRef, Pin, PlazaAsk, PlazaRoom, PlazaSeat,
        QuickRequest, QuickStep, QuickTask, RouteDecision, Speaker,
    },
    modes::{
        self,
        chat::{Chat, ChatOptions},
        context,
        launch::{LaunchKind, LaunchRequest, Launcher},
        plaza::{
            self, access,
            pins::{self, ConclusionSink, PinKind},
            router::{Pick, Router},
        },
        promotion,
        providers::{Member, Provider},
        quick::{Brief, QuickConfig, QuickLauncher},
        readonly::ReadOnly,
        runs,
        store::Transcript,
        Mode, Snapshot,
    },
    service::launcher::ServiceLauncher,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const MAIN_THREAD: &str = "main";

fn member(s: Speaker) -> Option<Member> {
    match s {
        Speaker::You => None,
        Speaker::Core => Some(Member::Opus),
        Speaker::Astra => Some(Member::Astra),
        Speaker::Fable => Some(Member::Fable),
        Speaker::Argon => Some(Member::Argon),
    }
}
fn speaker(m: Member) -> Speaker {
    match m {
        Member::Opus => Speaker::Core,
        Member::Astra => Speaker::Astra,
        Member::Fable => Speaker::Fable,
        Member::Argon => Speaker::Argon,
    }
}
fn author(name: &str) -> Option<Speaker> {
    if name == "person" {
        Some(Speaker::You)
    } else {
        Member::parse(name).map(speaker)
    }
}

/// Builds the quick launcher from the environment when a task starts, using the session project.
pub struct LazyQuick {
    pub home: PathBuf,
}
impl Launcher for LazyQuick {
    fn launch(&self, req: &LaunchRequest) -> Res<modes::launch::Launched> {
        let project = runs::load_session(&self.home, &req.session)?
            .project
            .ok_or_else(|| Failure::new("invalid_argument", "quick requires a project"))?;
        let mut cfg = QuickConfig::from_env(&project)?;
        cfg.home = self.home.clone();
        QuickLauncher { cfg }.launch(req)
    }
}

struct AcceptPin;
impl ConclusionSink for AcceptPin {
    fn accept(&self, _: &pins::Pin) -> Res<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct QuickMeta {
    session: String,
    run: String,
}
#[derive(Default)]
struct Tasks {
    tasks: HashMap<String, QuickTask>,
    meta: HashMap<String, QuickMeta>,
}

struct PlazaScratch {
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
struct MemorySnapshot {
    root: PathBuf,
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
    fn capture(home: &Path, scratch_root: &Path) -> Res<Self> {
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
fn plaza_io(error: std::io::Error) -> Failure {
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

pub struct ModesEngine {
    pub home: PathBuf,
    pub provider: Arc<dyn Provider + Send + Sync>,
    pub router: Arc<dyn Router + Send + Sync>,
    pub wish: Arc<ServiceLauncher>,
    pub quick: Arc<dyn Launcher + Send + Sync>,
    state: Arc<Mutex<Tasks>>,
    alias_lock: Mutex<()>,
    plaza_scratch: Mutex<Option<PlazaScratch>>,
    plaza_root: Option<PathBuf>,
}

/// Kept: the seam has only a text field, so `SCOPE` and `VERIFY` lines carry the required brief.
pub fn parse_brief(text: &str, review: bool) -> Brief {
    let mut goal = Vec::new();
    let mut scope = Vec::new();
    let mut verify = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("SCOPE ") {
            scope.extend(rest.split_whitespace().map(str::to_owned));
        } else if let Some(rest) = line.strip_prefix("VERIFY ") {
            verify = rest.trim().to_owned();
        } else {
            goal.push(line);
        }
    }
    Brief {
        goal: goal.join("\n").trim().to_owned(),
        scope,
        verify,
        review,
    }
}

fn set_step(state: &Mutex<Tasks>, id: &str, step: QuickStep) {
    if let Some(t) = state.lock().unwrap().tasks.get_mut(id) {
        t.step = step;
    }
}

impl ModesEngine {
    pub fn new(
        home: &Path,
        provider: Arc<dyn Provider + Send + Sync>,
        router: Arc<dyn Router + Send + Sync>,
        wish: Arc<ServiceLauncher>,
        quick: Arc<dyn Launcher + Send + Sync>,
    ) -> Self {
        Self {
            home: home.into(),
            provider,
            router,
            wish,
            quick,
            state: Arc::default(),
            alias_lock: Mutex::new(()),
            plaza_scratch: Mutex::default(),
            plaza_root: None,
        }
    }
    pub fn with_plaza_root(mut self, root: PathBuf) -> Self {
        self.plaza_root = Some(root);
        self
    }
    fn aliases_path(&self) -> PathBuf {
        self.home.join("desktop").join("modes").join("aliases.json")
    }
    fn read_aliases(&self) -> Res<BTreeMap<String, String>> {
        match std::fs::read(self.aliases_path()) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| Failure::new("io", e.to_string()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(Failure::new("io", e.to_string())),
        }
    }
    fn lookup(&self, key: &str, id: &str) -> Option<String> {
        let _g = self.alias_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = self.read_aliases().ok()?.get(key) {
            return Some(s.clone());
        }
        runs::load_session(&self.home, id).ok().map(|s| s.id)
    }
    fn session_for(
        &self,
        kind: &str,
        id: &str,
        create: impl FnOnce() -> Res<String>,
    ) -> Res<String> {
        let key = format!("{kind}:{id}");
        if let Some(s) = self.lookup(&key, id) {
            return Ok(s);
        }
        let _g = self.alias_lock.lock().unwrap_or_else(|e| e.into_inner());
        let dir = self.aliases_path().parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new("io", e.to_string()))?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("aliases.lock"))
            .map_err(|e| Failure::new("io", e.to_string()))?;
        lock.lock().map_err(|e| Failure::new("io", e.to_string()))?;
        let mut all = self.read_aliases()?;
        if let Some(s) = all.get(&key) {
            return Ok(s.clone());
        }
        let session = create()?;
        all.insert(key, session.clone());
        base::atomic_write(
            &self.aliases_path(),
            &serde_json::to_vec(&all).map_err(|e| Failure::new("io", e.to_string()))?,
        )
        .map_err(|e| Failure::new("io", e.to_string()))?;
        Ok(session)
    }
    fn chat_session(&self, id: &str) -> Res<String> {
        self.session_for("chat", id, || {
            Ok(Chat::open(&self.home, None, &[], ChatOptions::default())?
                .session
                .id)
        })
    }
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
    fn plaza_record(&self, id: &str) -> Res<Option<(PathBuf, String)>> {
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
    fn plaza_room(&self, id: &str) -> Res<plaza::Room> {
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
    fn tools(&self, session: &str) -> ReadOnly {
        let project = runs::load_session(&self.home, session)
            .ok()
            .and_then(|s| s.project);
        ReadOnly::new(project.as_deref(), &self.home)
    }
    fn recent_texts(
        home: &Path,
        session: &str,
        kinds: &[&str],
        before: Option<u64>,
        limit: usize,
    ) -> Res<(Vec<Message>, bool, Option<modes::Message>)> {
        runs::load_session(home, session)?;
        let path = home.join("modes/sessions").join(session).join("transcript.jsonl");
        let io = |e: std::io::Error| Failure::new("io", format!("{}: {e}", path.display()));
        let mut file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
            Err(e) => return Err(io(e)),
        };
        let metadata = file.metadata().map_err(io)?;
        if !metadata.is_file() {
            return Err(Failure::new("io", format!("Expected a transcript file at {}", path.display())));
        }
        let mut pos = metadata.len();
        const CHUNK: u64 = 64 * 1024;
        let need_route = kinds.contains(&"text");
        let mut messages = Vec::with_capacity(limit.min(256));
        let mut older = false;
        let mut route = None;
        let mut carry = Vec::new();
        'chunks: while pos > 0 {
            let take = pos.min(CHUNK);
            pos -= take;
            file.seek(SeekFrom::Start(pos)).map_err(io)?;
            let mut buf = vec![0u8; take as usize];
            file.read_exact(&mut buf).map_err(io)?;
            buf.extend_from_slice(&carry);
            carry.clear();
            let slice = if pos > 0 {
                match buf.iter().position(|&b| b == b'\n') {
                    Some(split) => {
                        carry.extend_from_slice(&buf[..split]);
                        &buf[split + 1..]
                    }
                    None => {
                        carry = buf;
                        continue;
                    }
                }
            } else {
                &buf[..]
            };
            for line in slice.rsplit(|&b| b == b'\n') {
                if line.is_empty() {
                    continue;
                }
                let Ok(m) = serde_json::from_slice::<modes::Message>(line) else {
                    continue;
                };
                if m.kind == "router" {
                    if route.is_none() {
                        route = Some(m);
                    }
                    if older {
                        break 'chunks;
                    }
                    continue;
                }
                if before.is_some_and(|id| m.seq >= id) || !kinds.contains(&m.kind.as_str()) {
                    continue;
                }
                let Some(from) = author(&m.author) else {
                    continue;
                };
                if messages.len() < limit {
                    messages.push(Message {
                        id: m.seq,
                        from,
                        text: m.text,
                        at_ms: 0,
                    });
                } else {
                    older = true;
                }
                if older && (!need_route || route.is_some()) {
                    break 'chunks;
                }
            }
        }
        messages.reverse();
        Ok((messages, older, route))
    }
    fn snapshot_text(home: &Path, session: &str) -> Res<String> {
        runs::load_session(home, session)?;
        let file = std::fs::File::open(
            home.join("modes/sessions")
                .join(session)
                .join("transcript.jsonl"),
        )
        .map_err(plaza_io)?;
        let mut msgs = Vec::new();
        for line in BufReader::new(file).split(b'\n') {
            let line = line.map_err(plaza_io)?;
            if let Ok(m) = serde_json::from_slice::<modes::Message>(&line) {
                if matches!(m.kind.as_str(), "message" | "reply" | "text" | "vote") {
                    msgs.push(m);
                }
            }
        }
        Ok(context::bounded(&msgs, context::DEFAULT_CONTEXT_BYTES))
    }
    /// Promote a mode to a wish through the 2a service; returns the service handle.
    pub fn promote_wish(&self, from: &ModeRef, goal: &str) -> Res<String> {
        let (home, session, run) = match from {
            ModeRef::Chat(id) => {
                let sid = self
                    .lookup(&format!("chat:{id}"), id)
                    .ok_or_else(|| Failure::new("not_found", "Mode not found"))?;
                let run = Chat::resume(&self.home, &sid, ChatOptions::default())?.run;
                (self.home.clone(), sid, run)
            }
            ModeRef::Plaza(id) => {
                self.plaza_record(id)?
                    .ok_or_else(|| Failure::new("not_found", "Mode not found"))?;
                let room = self.plaza_room(id)?;
                (room.home, room.session.id, room.run)
            }
            ModeRef::Quick(id) => {
                let meta = self
                    .state
                    .lock()
                    .unwrap()
                    .meta
                    .get(id)
                    .cloned()
                    .ok_or_else(|| Failure::new("not_found", "Mode not found"))?;
                (self.home.clone(), meta.session, runs::load_run(&self.home, &meta.run)?)
            }
        };
        let session = runs::load_session(&home, &session)?;
        let snapshot: Snapshot = Transcript::open(&home, &session.id)?.snapshot(None)?;
        let launcher = ServiceLauncher {
            home: home.clone(),
            start: self.wish.start.clone(),
        };
        let p = promotion::promote(
            &home,
            &session,
            &run,
            LaunchKind::Wish,
            goal,
            None,
            snapshot,
            if matches!(from, ModeRef::Plaza(_)) {
                &launcher
            } else {
                &*self.wish
            },
        )?;
        Ok(p.child.detail["handle"].as_str().unwrap_or_default().into())
    }
    fn picks(picks: &[Pick]) -> (Vec<Speaker>, String) {
        (
            picks.iter().map(|p| speaker(p.member)).collect(),
            picks
                .iter()
                .map(|p| format!("{}: {}", p.member.name(), p.reason))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

impl ModesEngine {
    fn plaza_view(&self, room: &str, before: Option<u64>, limit: usize) -> Res<PlazaRoom> {
        let Some((home, sid)) = self.plaza_record(room)? else {
            return Ok(PlazaRoom {
                id: room.into(),
                ..Default::default()
            });
        };
        let budgets = access::load(&home, &sid).ok();
        let spend = access::spend(&home, &sid).ok();
        let seats = Member::ALL
            .into_iter()
            .map(|m| PlazaSeat {
                member: speaker(m),
                budget_usd: budgets
                    .as_ref()
                    .and_then(|b| b.0.get(&m))
                    .and_then(|b| b.max_usd),
                spent_usd: spend.as_ref().and_then(|spend| match spend.get(&m) {
                    Some(s) if s.unpriced_calls > 0 => None,
                    Some(s) => Some(s.usd),
                    None => Some(0.0),
                }),
            })
            .collect();
        let (messages, older, route) =
            Self::recent_texts(&home, &sid, &["text", "vote"], before, limit)?;
        let last_route = route
            .and_then(|m| {
                serde_json::from_value::<Vec<Pick>>(m.data["picks"].clone())
                    .ok()
                    .map(|p| (p, m.text))
            })
            .map(|(picks, note)| {
                let (picked, why) = Self::picks(&picks);
                RouteDecision {
                    picked,
                    reason: if note.is_empty() { why } else { note },
                }
            });
        Ok(PlazaRoom {
            id: room.into(),
            seats,
            messages,
            speaker: None,
            last_route,
            pins: pins::pins(&home, &sid)
                .unwrap_or_default()
                .into_iter()
                .map(|p| Pin {
                    text: p.text,
                    sources: p.sources.iter().map(|s| s.seq).collect(),
                })
                .collect(),
            older,
        })
    }
}

fn decision(picked: Vec<Speaker>, reason: &str, skipped: usize) -> RouteDecision {
    RouteDecision {
        picked,
        reason: if skipped > 0 {
            format!("{reason}; over-budget member skipped")
        } else {
            reason.into()
        },
    }
}

impl ModeEngine for ModesEngine {
    fn chat_send(&self, thread: &str, text: &str) -> Res<()> {
        let sid = self.chat_session(thread)?;
        let chat = Chat::resume(&self.home, &sid, ChatOptions::default())?;
        chat.say(&*self.provider, &self.tools(&sid), text)
            .map(|_| ())
    }
    fn chat(&self, thread: &str) -> ChatThread {
        self.chat_recent(thread, usize::MAX)
    }
    fn chat_recent(&self, thread: &str, limit: usize) -> ChatThread {
        self.chat_page(thread, None, limit)
            .unwrap_or_else(|_| ChatThread { id: thread.into(), ..Default::default() })
    }
    fn chat_page(&self, thread: &str, before: Option<u64>, limit: usize) -> Res<ChatThread> {
        let (messages, older, _) = self
            .lookup(&format!("chat:{thread}"), thread)
            .map(|sid| Self::recent_texts(&self.home, &sid, &["message", "reply"], before, limit))
            .transpose()?
            .unwrap_or_default();
        Ok(ChatThread {
            id: thread.into(),
            messages,
            busy: false,
            older,
        })
    }
    fn quick_start(&self, r: &QuickRequest) -> Res<String> {
        let brief = parse_brief(&r.text, r.review);
        brief.validate()?;
        let session = runs::create_session(&self.home, r.cwd.as_deref(), &brief.scope)?;
        let origin = runs::start_run(&self.home, &session.id, Mode::Chat, None, None)?;
        let transcript = Transcript::open(&self.home, &session.id)?;
        if let Some(context) = &r.context {
            transcript.append("person", "message", context, None, serde_json::Value::Null)?;
        }
        transcript.append(
            "person",
            "message",
            &brief.goal,
            None,
            serde_json::Value::Null,
        )?;
        let snapshot = r.context.as_ref().map(|c| Snapshot {
            session: session.id.clone(),
            upto_seq: 0,
            thread: None,
            messages: vec![modes::Message {
                seq: 0,
                ts: base::now_iso(),
                author: "person".into(),
                kind: "message".into(),
                text: c.clone(),
                thread: None,
                data: serde_json::Value::Null,
            }],
        });
        let id = format!("quick-{}", base::unique());
        {
            let mut s = self.state.lock().unwrap();
            s.tasks.insert(
                id.clone(),
                QuickTask {
                    id: id.clone(),
                    request: r.clone(),
                    step: QuickStep::Queued,
                    unit: None,
                },
            );
            s.meta.insert(
                id.clone(),
                QuickMeta {
                    session: session.id.clone(),
                    run: origin.id.clone(),
                },
            );
        }
        let (state, launcher, tid) = (self.state.clone(), self.quick.clone(), id.clone());
        let request = LaunchRequest {
            kind: LaunchKind::Quick,
            session: session.id,
            parent_run: origin.id,
            goal: brief.goal.clone(),
            scope: brief.scope.clone(),
            verify: Some(brief.verify.clone()),
            review: brief.review,
            context: snapshot,
            sources: vec![],
        };
        std::thread::spawn(move || {
            set_step(&state, &tid, QuickStep::Building);
            let result = launcher.launch(&request);
            if let Ok(launched) = &result {
                if let Some(meta) = state.lock().unwrap().meta.get_mut(&tid) {
                    meta.run = launched.run.id.clone();
                }
            }
            let step = match result {
                Ok(l) if l.detail["passed"].as_bool().unwrap_or(false) => QuickStep::Done {
                    summary: if request.review {
                        "Changes verified and reviewed.".into()
                    } else {
                        "Changes verified.".into()
                    },
                },
                Ok(l) => QuickStep::Failed {
                    reason: format!(
                        "Quick task ended in state {}.",
                        l.detail["state"].as_str().unwrap_or("failed")
                    ),
                },
                Err(e) => QuickStep::Failed { reason: e.message },
            };
            set_step(&state, &tid, step);
        });
        Ok(id)
    }
    fn quick(&self, id: &str) -> Option<QuickTask> {
        self.state.lock().unwrap().tasks.get(id).cloned()
    }
    fn plaza_send(&self, room: &str, ask: &PlazaAsk) -> Res<RouteDecision> {
        let r = self.plaza_room(room)?;
        let memory = MemorySnapshot::capture(&self.home, &r.home)?;
        let tools = ReadOnly::new(r.session.project.as_deref(), &memory.root);
        let (provider, router) = (&*self.provider, &*self.router);
        let person = |text: &str| -> Res<()> {
            Transcript::open(&r.home, &r.session.id)?.append(
                "person",
                "text",
                text,
                Some(MAIN_THREAD),
                serde_json::Value::Null,
            )?;
            Ok(())
        };
        match ask {
            PlazaAsk::Say { text, mentions } => {
                let mut text = text.clone();
                for m in mentions.iter().filter_map(|s| member(*s)) {
                    if !plaza::protocol::mentions(&text).contains(&m) {
                        text.push_str(&format!(" @{}", m.name()));
                    }
                }
                let out = r.post(&text, Some(MAIN_THREAD), router, provider, &tools)?;
                Ok(match &out.routing {
                    Some(routing) => {
                        let (picked, why) = Self::picks(&routing.picks);
                        let why = if routing.note.is_empty() {
                            why
                        } else {
                            routing.note.clone()
                        };
                        decision(picked, &why, out.skipped.len())
                    }
                    None => decision(
                        plaza::protocol::mentions(&text)
                            .into_iter()
                            .map(speaker)
                            .collect(),
                        "Selected mentioned members",
                        out.skipped.len(),
                    ),
                })
            }
            PlazaAsk::Round { text } => {
                person(text)?;
                let replies = r.round(MAIN_THREAD, text, &[], provider, &tools)?;
                let skipped = Member::ALL.len() - replies.len();
                Ok(decision(
                    replies.iter().filter_map(|m| author(&m.author)).collect(),
                    "Asked every member",
                    skipped,
                ))
            }
            PlazaAsk::Debate { text, a, b, judge } => {
                let (Some(a), Some(b), Some(j)) = (member(*a), member(*b), member(*judge)) else {
                    return Err(Failure::new(
                        "invalid_argument",
                        "debate needs three members",
                    ));
                };
                person(text)?;
                let replies = r.debate(MAIN_THREAD, text, a, b, j, provider, &tools)?;
                Ok(decision(
                    replies.iter().filter_map(|m| author(&m.author)).collect(),
                    "Selected debate participants",
                    3 - replies.len().min(3),
                ))
            }
            PlazaAsk::Vote { question } => {
                let result = r.vote(
                    MAIN_THREAD,
                    question,
                    &["yes".to_owned(), "no".to_owned()],
                    &Member::ALL,
                    provider,
                )?;
                Ok(decision(
                    result.ballots.iter().map(|(m, _)| speaker(*m)).collect(),
                    "Selected council members for vote",
                    Member::ALL.len() - result.ballots.len(),
                ))
            }
        }
    }
    fn plaza(&self, room: &str) -> PlazaRoom {
        self.plaza_recent(room, usize::MAX)
    }
    fn plaza_recent(&self, room: &str, limit: usize) -> PlazaRoom {
        self.plaza_page(room, None, limit)
            .unwrap_or_else(|_| PlazaRoom { id: room.into(), ..Default::default() })
    }
    fn plaza_page(&self, room: &str, before: Option<u64>, limit: usize) -> Res<PlazaRoom> {
        self.plaza_view(room, before, limit)
    }
    fn pin(&self, room: &str, message: u64) -> Res<()> {
        let r = self.plaza_room(room)?;
        pins::pin(
            &r.home,
            &r.session.id,
            message,
            PinKind::Decision,
            "person",
            &AcceptPin,
        )
        .map(|_| ())
    }
    fn handoff(&self, from: &ModeRef) -> Res<String> {
        let not_found = || Failure::new("not_found", "Mode not found");
        match from {
            ModeRef::Chat(id) => Self::snapshot_text(
                &self.home,
                &self
                    .lookup(&format!("chat:{id}"), id)
                    .ok_or_else(not_found)?,
            ),
            ModeRef::Plaza(id) => {
                let (home, sid) = self.plaza_record(id)?.ok_or_else(not_found)?;
                Self::snapshot_text(&home, &sid)
            }
            ModeRef::Quick(id) => self
                .state
                .lock()
                .unwrap()
                .tasks
                .get(id)
                .map(|t| t.request.text.clone())
                .ok_or_else(not_found),
        }
    }
}
