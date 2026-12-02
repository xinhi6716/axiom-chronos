//! The engine's poller: what it keeps between polls, and how a poll brings the wishes up to date
//! (AM-2026-12-02-256 (3)). A poll reads only what something shows may have changed: a change
//! notice under the goals, logs or stores, a log a writer holds that changed, memory.db changing,
//! a newly followed session, or what the last poll left to read again. It then builds again only
//! the wishes those concern, so the work of a poll for a live writer does not grow with the wishes
//! nobody works on. The first poll, lost notices and memory.db changing read the whole home.
use super::{attention, empty, iso, log, memory, stages, store, typed::{Transcripts, Typed}, unix, watched, Run, Snapshot, Wish};
use crate::{
    base::{self, listing as cache, read_view::Stamp},
    goal::{self, Goal},
    orch,
    storage::archive::Listed,
};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Bound,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// What a poll brings up to date.
#[derive(Default)]
pub(super) struct Dirty {
    /// Everything: the goals and logs are listed again and every wish is built again.
    pub(super) all: bool,
    /// The sessions whose goal file is looked at.
    pub(super) goals: BTreeSet<String>,
    /// The logs looked at.
    pub(super) logs: BTreeSet<PathBuf>,
    /// Paths in the stores whose change forgot a kept listing.
    pub(super) changed: Vec<PathBuf>,
    /// Stores whose wishes are built again.
    pub(super) stores: BTreeSet<PathBuf>,
    /// Sessions built again besides, their logs looked at too.
    pub(super) sessions: BTreeSet<String>,
    /// memory.db may have changed: each wish's memory entries are asked again, and only the
    /// wishes whose entries changed are built again (AM-2026-12-02-257 (2)).
    pub(super) memory: bool,
}

impl Dirty {
    fn is_empty(&self) -> bool {
        !self.all
            && self.goals.is_empty()
            && self.logs.is_empty()
            && self.changed.is_empty()
            && self.stores.is_empty()
            && self.sessions.is_empty()
            && !self.memory
    }
}

/// Which wishes a refresh built again.
#[derive(Debug, PartialEq)]
enum Built {
    /// None: nothing shown may have changed.
    Nothing,
    /// These sessions' wishes, each built again or gone; the warnings may have changed besides.
    Sessions(BTreeSet<String>),
    /// Every wish.
    All,
}

/// What a refresh built again, and whether memory.db, which also holds the graph, may have
/// changed.
#[derive(Debug, PartialEq)]
pub(crate) struct Refreshed {
    built: Built,
    memory: bool,
}

impl Refreshed {
    /// Whether anything shown may have changed.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn any(&self) -> bool {
        self.built != Built::Nothing || self.memory
    }

    /// Whether every wish was built again.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn whole(&self) -> bool {
        self.built == Built::All
    }

    /// Whether memory.db may have changed since the last refresh, and the graph it holds with it.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn memory(&self) -> bool {
        self.memory || self.whole()
    }

    /// The wishes built again, short of all of them.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn sessions(&self) -> impl Iterator<Item = &str> {
        match &self.built {
            Built::Sessions(sessions) => Some(sessions),
            _ => None,
        }
        .into_iter()
        .flatten()
        .map(String::as_str)
    }
}

/// Where a warning came from, so that a poll that reads a source again replaces its warnings.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Goals,
    Goal(String),
    Logs,
    Log(PathBuf),
    Store(PathBuf),
    Memory(String),
    /// A directory that cannot be listed.
    Listing(PathBuf),
}

fn set_warned(warned: &mut BTreeMap<Source, Vec<String>>, source: Source, warnings: Vec<String>) {
    if warnings.is_empty() {
        warned.remove(&source);
    } else {
        warned.insert(source, warnings);
    }
}

pub struct Poller {
    home: PathBuf,
    budget: u64,
    logs: HashMap<PathBuf, log::State>,
    follow: BTreeSet<String>,
    goals: HashMap<PathBuf, cache::Kept<Result<Option<Goal>, String>>>,
    stores: HashMap<PathBuf, cache::Kept<(Option<store::View>, Vec<String>)>>,
    memory: memory::Recorded,
    /// The engine's listings and change notices, from its first `refresh`.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    watched: Option<watched::Watched>,
    /// What the last poll left to read again with no change shown: a file read before it settled,
    /// a read that failed, a scan stopped at its budget.
    again: Dirty,
    /// The sessions followed at the last poll.
    followed: BTreeSet<String>,
    /// Each goal there, by session, with its file's time.
    loaded: HashMap<String, (Goal, Option<SystemTime>)>,
    /// Each log's run as last brought up to date, and each session's logs.
    runs: HashMap<PathBuf, Run>,
    session_logs: HashMap<String, BTreeSet<PathBuf>>,
    /// The store each wish was last built with, and the wishes of each store.
    session_store: HashMap<String, PathBuf>,
    store_sessions: BTreeMap<PathBuf, BTreeSet<String>>,
    /// The warnings of each source that has any.
    warned: BTreeMap<Source, Vec<String>>,
    /// While the goals or the logs cannot be listed, when the whole home is read again.
    unlisted: Option<cache::Backoff>,
    /// Claude Code's projects directory, where the transcripts of sessions typed into it are.
    transcripts: Option<Transcripts>,
    /// Each open wish with no run log, a session typed into Claude Code, with its transcript.
    interactive: BTreeMap<String, Typed>,
}

impl Poller {
    pub fn new(home: &Path) -> Self {
        Self::with_budget(home, log::BUDGET)
    }
    /// `budget` bounds the bytes read from each followed log per poll.
    pub fn with_budget(home: &Path, budget: u64) -> Self {
        Self {
            home: home.to_path_buf(),
            budget: budget.max(1),
            logs: HashMap::new(),
            follow: BTreeSet::new(),
            goals: HashMap::new(),
            stores: HashMap::new(),
            memory: memory::Recorded::default(),
            watched: None,
            again: Dirty::default(),
            followed: BTreeSet::new(),
            loaded: HashMap::new(),
            runs: HashMap::new(),
            session_logs: HashMap::new(),
            session_store: HashMap::new(),
            store_sessions: BTreeMap::new(),
            warned: BTreeMap::new(),
            unlisted: None,
            transcripts: None,
            interactive: BTreeMap::new(),
        }
    }
    /// Measures the transcripts in Claude Code's `projects` directory of the open wishes with no
    /// run log, which only their transcripts show at work, so that a change to one builds its
    /// wish again and moves its last activity (AM-2026-12-02-257 (8)). One not written for
    /// longer than `quiet`, the time the session's process may go quiet and live, is measured on
    /// a backoff.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn with_transcripts(mut self, projects: PathBuf, quiet: std::time::Duration, idle: std::time::Duration) -> Self {
        self.transcripts = Some(Transcripts { projects, quiet, idle });
        self
    }
    /// `refreshed`, saying only whether anything shown may have changed.
    #[cfg(test)]
    pub(crate) fn refresh(&mut self, snapshot: &mut Option<Snapshot>) -> bool {
        self.refreshed(snapshot).any()
    }
    /// The engine's poll. It brings `snapshot` up to date only where something it shows may have
    /// changed, and says which wishes it built again. Listings are kept between polls; a notice
    /// forgets those it makes stale, and lost notices forget them all and are recorded for
    /// `take_rescans`.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn refreshed(&mut self, snapshot: &mut Option<Snapshot>) -> Refreshed {
        let mut watched = self.watched.take().unwrap_or_else(|| watched::Watched::new(&self.home, None));
        let mut dirty = std::mem::take(&mut self.again);
        let waiting = self.waiting(&mut dirty);
        watched.notice(&mut dirty);
        // A directory that could not be listed, by the last poll or a reader after it, is listed
        // again now and then by itself, as are the goals or the logs with the whole home; nothing
        // is read again on every poll for it (AM-2026-12-02-257 (5)).
        dirty.changed.extend(watched.listings.retry_failed());
        dirty.all |= self.unlisted.as_mut().is_some_and(cache::Backoff::due);
        // A write to memory.db asks each wish's memory entries again; it reads no goal, log or
        // store again (AM-2026-12-02-257 (2)).
        dirty.memory = self.memory.changed(&self.home);
        let memory = dirty.memory;
        dirty.sessions.extend(self.follow.difference(&self.followed).cloned());
        dirty.sessions.extend(self.transcripts_changed());
        let (runs, loaded, follow) = (&self.runs, &self.loaded, &self.follow);
        let open = |path: &Path| {
            let session = runs.get(path).and_then(|run| run.session.as_deref());
            session.is_some_and(|session| follow.contains(session) || loaded.get(session).is_some_and(|(goal, _)| goal.status == "active"))
        };
        dirty.logs.extend(log::live_changed(&self.logs, open));
        let built = match snapshot {
            Some(snapshot) if !dirty.all => match dirty.is_empty() {
                true => Built::Nothing,
                false => self.poll_some(snapshot, dirty, &mut watched.listings).map_or(Built::Nothing, Built::Sessions),
            },
            _ => {
                *snapshot = Some(self.poll_listed(&mut watched.listings));
                Built::All
            }
        };
        let refreshed = Refreshed { built, memory };
        self.again.goals.extend(waiting.goals);
        self.again.stores.extend(waiting.stores);
        self.record_unlisted(&mut watched);
        self.watched = Some(watched);
        refreshed
    }

    /// Takes out of `dirty` the goals and stores read before their files settled, which wait for
    /// them to: each is read again once they have, not on every poll before then, so a home
    /// written just before the engine started is read once more, not once per poll
    /// (AM-2026-12-02-258 (1)).
    fn waiting(&self, dirty: &mut Dirty) -> Dirty {
        fn waits<T>(kept: Option<&cache::Kept<T>>) -> bool {
            kept.is_some_and(|kept| !kept.settled() && !kept.ripe())
        }
        let goals = self.home.join("goals");
        let (goals, due): (BTreeSet<String>, _) =
            std::mem::take(&mut dirty.goals).into_iter().partition(|session| waits(self.goals.get(&goals.join(format!("{session}.json")))));
        dirty.goals = due;
        let (stores, due): (BTreeSet<PathBuf>, _) = std::mem::take(&mut dirty.stores).into_iter().partition(|store| waits(self.stores.get(store)));
        dirty.stores = due;
        Dirty { goals, stores, ..Dirty::default() }
    }

    /// Records once each directory that started failing to list, the goals and the logs among
    /// them, and starts waiting to read the whole home again while those two cannot be listed.
    fn record_unlisted(&mut self, watched: &mut watched::Watched) {
        let mut failures: Vec<String> = watched.listings.take_new_failures().into_iter().map(|(dir, error)| format!("{}: {error}", dir.display())).collect();
        let roots: Vec<String> = [Source::Goals, Source::Logs].iter().filter_map(|source| self.warned.get(source)).flatten().cloned().collect();
        match (roots.is_empty(), &self.unlisted) {
            (true, _) => self.unlisted = None,
            (false, None) => {
                self.unlisted = Some(cache::Backoff::default());
                failures.extend(roots);
            }
            (false, Some(_)) => {}
        }
        watched.rescans.extend(failures.into_iter().map(|failure| format!("cannot list {failure}; it is listed again now and then")));
    }

    /// Warns of each directory that cannot be listed now.
    fn warn_unlisted(&mut self, listings: &cache::Listings) {
        self.warned.retain(|source, _| !matches!(source, Source::Listing(_)));
        for (dir, error) in listings.failed() {
            self.warned.insert(Source::Listing(dir.to_path_buf()), vec![format!("{}: {error}", dir.display())]);
        }
    }
    /// The listings the last `refresh` kept, for a reader of the same stores in the same tick.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn listings(&mut self) -> &mut cache::Listings {
        let watched = self.watched.get_or_insert_with(|| watched::Watched::new(&self.home, None));
        &mut watched.listings
    }
    /// Makes the next `refresh` list and read the whole home again, as the user asked, whatever
    /// the change notices showed.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn rescan(&mut self) {
        if let Some(watched) = &mut self.watched {
            watched.listings.clear();
        }
        self.again.all = true;
    }
    /// Why change notices were lost since the last call; each loss made the poll after it read
    /// every wish again.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn take_rescans(&mut self) -> Vec<String> {
        self.watched.as_mut().map(|watched| std::mem::take(&mut watched.rescans)).unwrap_or_default()
    }
    /// Watches the home with notice buffers of `bytes`, so a test can make notices overflow.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    #[cfg(test)]
    pub(crate) fn watch_with_buffer(&mut self, bytes: usize) {
        self.watched = Some(watched::Watched::new(&self.home, Some(bytes)));
    }
    /// Scan this session's logs fully as well; active goals are always followed.
    pub fn follow(&mut self, session: &str) {
        self.follow.insert(session.into());
    }
    /// Reads what changed since the last poll and gives the whole home as it is now.
    pub fn poll(&mut self) -> Snapshot {
        self.poll_listed(&mut cache::Listings::default())
    }
    /// `poll`, taking directory listings from `listings` and leaving there the ones it makes, so
    /// that a reader of the same stores later in the tick lists none of them again.
    pub(crate) fn poll_listed(&mut self, listings: &mut cache::Listings) -> Snapshot {
        let mut again = Dirty::default();
        self.warned.clear();
        self.followed = self.follow.clone();
        self.list_goals(&mut again);
        // While the logs cannot be listed, the runs read before are kept, and warned of.
        match log::list(&self.home.join("logs")) {
            Ok(entries) => {
                self.runs.clear();
                self.session_logs.clear();
                for entry in entries {
                    self.refresh_log(entry.path.clone(), Some(entry), &mut again, &mut BTreeSet::new());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.runs.clear();
                self.session_logs.clear();
            }
            Err(e) => {
                self.warned.insert(Source::Logs, vec![format!("logs: {e}")]);
            }
        }
        let runs = &self.runs;
        self.logs.retain(|path, _| runs.contains_key(path));
        self.memory.begin(&self.home);
        self.session_store.clear();
        self.store_sessions.clear();
        let sessions: Vec<String> = self.loaded.keys().cloned().collect();
        let mut wishes: Vec<Wish> = sessions.iter().filter_map(|session| self.build(session, listings, &mut again)).collect();
        let loaded = &self.loaded;
        self.memory.retain(|session| loaded.contains_key(session));
        let store_sessions = &self.store_sessions;
        self.stores.retain(|path, _| store_sessions.contains_key(path));
        self.memory.end();
        wishes.sort_by(|a, b| self.order(a, b));
        self.again = again;
        self.warn_unlisted(listings);
        self.snapshot(wishes)
    }

    /// Brings up to date what `dirty` names, builds again the wishes it concerns and gives their
    /// sessions; `None` when nothing shown changed.
    fn poll_some(&mut self, snapshot: &mut Snapshot, dirty: Dirty, listings: &mut cache::Listings) -> Option<BTreeSet<String>> {
        let mut again = Dirty::default();
        let warned = self.warned.clone();
        let mut touched = BTreeSet::new();
        for session in &dirty.goals {
            self.load_goal(session, &mut again);
            touched.insert(session.clone());
        }
        // A goal that changed, or a session newly followed, may change how deep its logs are read.
        let mut logs = dirty.logs;
        for session in dirty.goals.iter().chain(&dirty.sessions) {
            logs.extend(self.session_logs.get(session).into_iter().flatten().cloned());
        }
        for path in logs {
            self.refresh_log(path, None, &mut again, &mut touched);
        }
        for path in &dirty.changed {
            touched.extend(self.sessions_shown_by(path));
        }
        for store in &dirty.stores {
            touched.extend(self.store_sessions.get(store).into_iter().flatten().cloned());
        }
        touched.extend(dirty.sessions);
        if dirty.memory {
            self.memory.begin(&self.home);
            touched.extend(self.memory_changed(snapshot, &touched));
        }
        self.followed = self.follow.clone();
        snapshot.wishes.retain(|wish| !touched.contains(&wish.session));
        for session in &touched {
            if let Some(wish) = self.build(session, listings, &mut again) {
                let at = snapshot.wishes.partition_point(|shown| self.order(shown, &wish) == Ordering::Less);
                snapshot.wishes.insert(at, wish);
            }
        }
        self.memory.end();
        self.again = again;
        self.warn_unlisted(listings);
        if touched.is_empty() && warned == self.warned {
            return None;
        }
        *snapshot = self.snapshot(std::mem::take(&mut snapshot.wishes));
        Some(touched)
    }

    /// The snapshot of `wishes`, in order, with what follows from them.
    fn snapshot(&self, wishes: Vec<Wish>) -> Snapshot {
        let live = wishes.iter().find(|w| w.goal.status == "active").map(|w| w.session.clone());
        let mut needs_you = Vec::new();
        for wish in &wishes {
            attention(&wish.session, &wish.goal, &mut needs_you);
        }
        Snapshot {
            home: self.home.clone(),
            taken: base::now_iso(),
            live,
            wishes,
            needs_you,
            warnings: self.warned.values().flatten().cloned().collect(),
        }
    }

    /// Newest goal first, then by session.
    fn order(&self, a: &Wish, b: &Wish) -> Ordering {
        let modified = |wish: &Wish| self.loaded.get(&wish.session).and_then(|(_, modified)| *modified);
        modified(b).cmp(&modified(a)).then_with(|| a.session.cmp(&b.session))
    }

    /// Every goal in the home. A goal file is read again only when its listing shows a change, or
    /// when it had changed too recently for that to be sure. While the goals cannot be listed, the
    /// goals read before are kept, and warned of.
    fn list_goals(&mut self, again: &mut Dirty) {
        let dir = self.home.join("goals");
        cache::note_listing(&dir);
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.loaded.clear();
                self.goals.clear();
                return;
            }
            Err(e) => {
                self.warned.insert(Source::Goals, vec![format!("goals: {e}")]);
                return;
            }
        };
        self.loaded.clear();
        let mut present = BTreeSet::new();
        for entry in entries.flatten() {
            cache::note_work("goal entry");
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(session) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
                continue;
            };
            let meta = entry.metadata().ok();
            if meta.is_some() {
                present.insert(path.clone());
            }
            self.take_goal(&session, &path, meta, again);
        }
        self.goals.retain(|path, _| present.contains(path));
    }

    /// Reads the goal of `session` again if its file shows a change, or drops it when it is gone.
    fn load_goal(&mut self, session: &str, again: &mut Dirty) {
        let path = self.home.join("goals").join(format!("{session}.json"));
        cache::note_stat();
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.warned.remove(&Source::Goal(session.to_owned()));
                self.goals.remove(&path);
                self.loaded.remove(session);
            }
            meta => self.take_goal(session, &path, meta.ok(), again),
        }
    }

    /// Takes the goal of `session` from its file at `path`, shown with `meta`, as kept while the
    /// file shows no change. A goal that could not be read is read again next poll; one that does
    /// not parse is kept, and warned of.
    fn take_goal(&mut self, session: &str, path: &Path, meta: Option<std::fs::Metadata>, again: &mut Dirty) {
        let home = &self.home;
        let load = || {
            cache::note_read();
            let loaded = goal::load(home, session);
            let whole = !matches!(&loaded, Err(e) if e.kind == "io");
            (loaded.map_err(|e| e.message), whole)
        };
        let (loaded, settled) = match &meta {
            Some(meta) => {
                let mut shown = cache::Shown::default();
                shown.add(path.to_path_buf(), Some(Stamp::of(meta)));
                let loaded = cache::reuse(&mut self.goals, path.to_path_buf(), shown, load).clone();
                (loaded, self.goals.get(path).is_some_and(cache::Kept::settled))
            }
            None => load(),
        };
        if !settled {
            again.goals.insert(session.to_owned());
        }
        self.warned.remove(&Source::Goal(session.to_owned()));
        match loaded {
            Ok(Some(goal)) => {
                self.loaded.insert(session.to_owned(), (goal, meta.and_then(|m| m.modified().ok())));
            }
            Ok(None) => {
                self.loaded.remove(session);
            }
            Err(message) => {
                self.warned.insert(Source::Goal(session.to_owned()), vec![format!("goals/{session}.json: {message}")]);
                self.loaded.remove(session);
            }
        }
    }

    /// Brings the log at `path` up to date, as `entry` lists it or, without one, as it is found,
    /// and files its run under its session. The sessions whose runs it changes go to `touched`.
    fn refresh_log(&mut self, path: PathBuf, entry: Option<Listed>, again: &mut Dirty, touched: &mut BTreeSet<String>) {
        let entry = entry.or_else(|| log::listed_one(&path));
        let (loaded, follow) = (&self.loaded, &self.follow);
        let deep = |session: &str| follow.contains(session) || loaded.get(session).is_some_and(|(goal, _)| goal.status == "active");
        let (mut warnings, mut unfinished) = (Vec::new(), false);
        let run = entry.and_then(|entry| {
            let state = self.logs.entry(path.clone()).or_default();
            log::refresh_one(state, entry, &deep, self.budget, &mut warnings, &mut unfinished)
        });
        set_warned(&mut self.warned, Source::Log(path.clone()), warnings);
        if unfinished {
            again.logs.insert(path.clone());
        }
        if let Some(old) = self.runs.remove(&path).and_then(|run| run.session) {
            if let Some(logs) = self.session_logs.get_mut(&old) {
                logs.remove(&path);
                if logs.is_empty() {
                    self.session_logs.remove(&old);
                }
            }
            touched.insert(old);
        }
        match run {
            Some(run) => {
                if let Some(session) = &run.session {
                    self.session_logs.entry(session.clone()).or_default().insert(path.clone());
                    touched.insert(session.clone());
                }
                self.runs.insert(path, run);
            }
            None => {
                self.logs.remove(&path);
            }
        }
    }

    /// The sessions of the stores a change at `path` can concern: the store whose own files, or
    /// whose reports, astra or briefs, it is among, and every store at or under it.
    fn sessions_shown_by(&self, path: &Path) -> BTreeSet<String> {
        let mut stores: Vec<&Path> = path.parent().into_iter().collect();
        if let Some(dir) = path.parent().filter(|dir| dir.file_name().is_some_and(|name| ["reports", "astra", "briefs"].iter().any(|d| name == *d))) {
            stores.extend(dir.parent());
        }
        let mut sessions: BTreeSet<String> = stores.into_iter().filter_map(|store| self.store_sessions.get(store)).flatten().cloned().collect();
        let under = self.store_sessions.range::<Path, _>((Bound::Included(path), Bound::Unbounded));
        for (_, shown) in under.take_while(|(store, _)| store.starts_with(path)) {
            sessions.extend(shown.iter().cloned());
        }
        sessions
    }

    /// The length and time of the transcript of `session`, typed into Claude Code in `cwd`, as last
    /// measured; it is measured when the wish is first built. `None` while it has none.
    fn typed(&mut self, session: &str, cwd: &str) -> Option<(u64, Option<SystemTime>)> {
        let transcripts = self.transcripts.as_ref()?;
        let typed = self.interactive.entry(session.to_owned()).or_insert_with(|| {
            let mut typed = Typed::default();
            typed.changed(transcripts, session, cwd);
            typed
        });
        typed.seen
    }

    /// The sessions typed into Claude Code whose transcripts changed since they were measured.
    fn transcripts_changed(&mut self) -> Vec<String> {
        let (Some(transcripts), loaded) = (&self.transcripts, &self.loaded) else { return Vec::new() };
        self.interactive
            .iter_mut()
            .filter_map(|(session, typed)| {
                let cwd = loaded.get(session)?.0.cwd.as_deref()?;
                typed.changed(transcripts, session, cwd).then(|| session.clone())
            })
            .collect()
    }

    /// The wishes shown, besides those in `touched`, whose memory entries read differently now,
    /// or could not be read, or could not be read before.
    fn memory_changed(&mut self, snapshot: &Snapshot, touched: &BTreeSet<String>) -> Vec<String> {
        let mut changed = Vec::new();
        for wish in snapshot.wishes.iter().filter(|wish| !touched.contains(&wish.session)) {
            let Some((goal, modified)) = self.loaded.get(&wish.session) else { continue };
            let Some(project) = goal.project.clone() else { continue };
            let (text, window) = (goal.wish.clone(), window(&wish.runs, *modified));
            let mut warnings = Vec::new();
            let entries = self.memory.of(&wish.session, &project, &text, window, &mut warnings);
            let warned = self.warned.contains_key(&Source::Memory(wish.session.clone()));
            if entries.as_deref() != Some(wish.memory.as_slice()) || warned {
                changed.push(wish.session.clone());
            }
        }
        changed
    }

    /// Builds the wish of `session` from its goal, its logs' runs and its store as last read;
    /// `None` when it has no goal.
    fn build(&mut self, session: &str, listings: &mut cache::Listings, again: &mut Dirty) -> Option<Wish> {
        if let Some(old) = self.session_store.remove(session) {
            if let Some(sessions) = self.store_sessions.get_mut(&old) {
                sessions.remove(session);
                if sessions.is_empty() {
                    self.store_sessions.remove(&old);
                }
            }
        }
        let Some((goal, modified)) = self.loaded.get(session).cloned() else {
            self.warned.remove(&Source::Memory(session.to_owned()));
            self.memory.forget(session);
            self.interactive.remove(session);
            return None;
        };
        cache::note_work("wish built");
        let store = orch::store_for_goal(&self.home, &goal).ok();
        let view = match &store {
            Some(path) => {
                self.session_store.insert(session.to_owned(), path.clone());
                self.store_sessions.entry(path.clone()).or_default().insert(session.to_owned());
                let mut warnings = Vec::new();
                let (view, settled) = store_view(&mut self.stores, path, listings, &mut warnings);
                set_warned(&mut self.warned, Source::Store(path.clone()), warnings);
                if !settled {
                    again.stores.insert(path.clone());
                }
                view
            }
            None => None,
        };
        let runs: Vec<Run> = self.session_logs.get(session).into_iter().flatten().filter_map(|path| self.runs.get(path).cloned()).collect();
        let scan = runs.last().and_then(|r| r.scan.as_ref());
        let window = window(&runs, modified);
        let mut warnings = Vec::new();
        let memory = goal.project.as_deref().and_then(|project| self.memory.of(session, project, &goal.wish, window, &mut warnings));
        set_warned(&mut self.warned, Source::Memory(session.to_owned()), warnings);
        let stages = stages(&goal, view.as_ref(), scan, memory.as_deref());
        let view = view.unwrap_or_else(empty);
        // A session typed into Claude Code is at work while its transcript changes.
        let typed = goal.status == "active" && runs.is_empty() && self.transcripts.is_some();
        let transcript = match goal.cwd.as_deref().filter(|_| typed) {
            Some(cwd) => self.typed(session, cwd),
            None => {
                self.interactive.remove(session);
                None
            }
        };
        let modified = modified.map(iso);
        let typed_at = transcript.and_then(|(_, at)| at).map(iso);
        let last_activity = runs.iter().filter_map(|r| r.modified.clone()).chain(modified.clone()).chain(typed_at).max();
        Some(Wish {
            session: session.to_owned(),
            goal,
            modified,
            last_activity,
            store,
            astra: view.astra,
            goals: view.goals,
            stages,
            modules: view.modules,
            units: view.units,
            counts: view.counts,
            decisions: view.decisions,
            memory: memory.unwrap_or_default(),
            runs,
        })
    }
}

/// The window of a wish's runs, a minute wider each side, for its memory query: from its first
/// run's start to the last change of its runs or its goal file.
fn window(runs: &[Run], modified: Option<SystemTime>) -> Option<(f64, f64)> {
    let start = runs.iter().filter_map(|r| r.started_unix).min();
    let end = runs.iter().filter_map(|r| r.modified_unix).chain(modified.and_then(unix)).max();
    start.zip(end).map(|(s, e)| (s as f64 - 60.0, e as f64 + 60.0))
}

/// The store's view, read again only when a file it reads shows a change: the store's files and
/// those in its reports, astra and briefs directories; and whether what it gives stands while they
/// show none. Its warnings come again with it each time.
fn store_view(
    kept: &mut HashMap<PathBuf, cache::Kept<(Option<store::View>, Vec<String>)>>,
    store: &Path,
    listings: &mut cache::Listings,
    warnings: &mut Vec<String>,
) -> (Option<store::View>, bool) {
    cache::note_work("store view");
    if !listings.has_dir(store) {
        return (None, true);
    }
    let mut shown = cache::Shown::default();
    for dir in ["", "reports", "astra", "briefs"] {
        shown.add_dir(&store.join(dir), listings);
    }
    let (view, said) = cache::reuse(kept, store.to_path_buf(), shown, || {
        cache::note_read();
        let mut said = store::Said::default();
        let view = store::view(store, &mut said);
        ((view, said.warnings), !said.unreadable)
    });
    warnings.extend(said.iter().cloned());
    let view = view.clone();
    (view, kept.get(store).is_some_and(cache::Kept::settled))
}
