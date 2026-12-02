use crate::{
    base,
    goal::{self, Goal},
    orch,
};
use serde::Serialize;
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

mod log;
#[cfg(test)]
mod log_tests;
mod memory;
#[cfg(test)]
mod poll_tests;
mod store;
mod watched;
pub use log::{AgentView, ModelUsage, OpenCall, Run, Scan, Summary, Tokens};
pub use store::{AstraFiles, Claim, Counts, GoalView, ModuleView, UnitView};

use crate::base::listing::{self as cache, note_read};

pub const STAGES: [&str; 7] = [
    "astra",
    "critic",
    "architect",
    "build",
    "full_test",
    "memory",
    "report",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    NotStarted,
    Running,
    Done,
    Failed,
    Skipped,
}
#[derive(Debug, Clone, Serialize)]
pub struct Stage {
    pub name: &'static str,
    pub status: Status,
    pub detail: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct MemoryEntry {
    pub id: i64,
    pub unit: String,
    pub title: String,
    pub created: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Attention {
    pub session: String,
    pub project: Option<String>,
    pub kind: String,
    pub note: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Wish {
    pub session: String,
    pub goal: Goal,
    pub modified: Option<String>,
    /// Newest of the goal file and this wish's logs; an `active` goal whose
    /// activity is old belongs to a process that died without closing it.
    pub last_activity: Option<String>,
    pub store: Option<PathBuf>,
    pub astra: AstraFiles,
    /// Items of the final plan with the modules serving each; empty without a plan.
    pub goals: Vec<GoalView>,
    pub stages: Vec<Stage>,
    pub modules: Vec<ModuleView>,
    pub units: Vec<UnitView>,
    pub counts: Counts,
    pub decisions: Vec<String>,
    /// Memory entries recorded for this wish's project while its logs ran, or for its wish text.
    pub memory: Vec<MemoryEntry>,
    pub runs: Vec<Run>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub home: PathBuf,
    pub taken: String,
    pub live: Option<String>,
    pub wishes: Vec<Wish>,
    pub needs_you: Vec<Attention>,
    pub warnings: Vec<String>,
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
    /// The last poll left something to read again with no change shown: a file read before it
    /// settled, or a read that failed.
    pending: bool,
    /// How many sessions were followed at the last poll.
    followed: usize,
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
            pending: false,
            followed: 0,
        }
    }
    /// The engine's poll. It brings `snapshot` up to date only when something it shows may have
    /// changed, and says whether it did: a change notice under the goals, logs or stores, a log a
    /// writer holds that changed, memory.db changing, a newly followed session, or something the
    /// last poll must read again. Otherwise it lists and reads nothing, and costs nothing per wish
    /// (AM-2026-12-02-256 (3)). Listings are kept between polls; a notice forgets those it makes
    /// stale, and lost notices forget them all and are recorded for `take_rescans`.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn refresh(&mut self, snapshot: &mut Option<Snapshot>) -> bool {
        let mut watched = self.watched.take().unwrap_or_else(|| self.watch(None));
        let noticed = watched.notice(&self.home);
        // A directory that could not be listed, by this poll or by a reader after it, is listed
        // again rather than kept as missing.
        let unlisted = watched.listings.forget_failed();
        let changed = noticed
            || unlisted
            || snapshot.is_none()
            || self.pending
            || self.followed != self.follow.len()
            || log::live_changed(&self.logs)
            || self.memory.changed(&self.home);
        if changed {
            *snapshot = Some(self.poll_listed(&mut watched.listings));
        }
        self.watched = Some(watched);
        changed
    }
    /// The listings the last `refresh` kept, for a reader of the same stores in the same tick.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn listings(&mut self) -> &mut cache::Listings {
        let watched = self.watched.get_or_insert_with(|| watched::Watched::new(base::watch::Watch::new(&self.home)));
        &mut watched.listings
    }
    /// Makes the next `refresh` list and read the whole home again, as the user asked, whatever
    /// the change notices showed.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn rescan(&mut self) {
        if let Some(watched) = &mut self.watched {
            watched.listings.clear();
        }
        self.pending = true;
    }
    /// Why change notices were lost since the last call; each loss made the poll after it read
    /// every wish again.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn take_rescans(&mut self) -> Vec<String> {
        self.watched.as_mut().map(|watched| std::mem::take(&mut watched.rescans)).unwrap_or_default()
    }
    /// The engine's watch on the home; a test may make its notice buffer small.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    fn watch(&self, buffer: Option<usize>) -> watched::Watched {
        let watch = match buffer {
            Some(bytes) => base::watch::Watch::with_buffer(&self.home, bytes),
            None => base::watch::Watch::new(&self.home),
        };
        watched::Watched::new(watch)
    }
    /// Watches the home with a notice buffer of `bytes`, so a test can make notices overflow.
    #[cfg(test)]
    pub(crate) fn watch_with_buffer(&mut self, bytes: usize) {
        self.watched = Some(self.watch(Some(bytes)));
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
        let mut warnings = Vec::new();
        let mut again = false;
        let goals = goals(&self.home, &mut self.goals, &mut warnings, &mut again);
        let live = goals
            .iter()
            .find(|g| g.goal.status == "active")
            .map(|g| g.session.clone());
        let deep: BTreeSet<String> = goals
            .iter()
            .filter(|g| g.goal.status == "active")
            .map(|g| g.session.clone())
            .chain(self.follow.iter().cloned())
            .collect();
        let runs = log::refresh(
            &mut self.logs,
            &self.home.join("logs"),
            &|s| deep.contains(s),
            self.budget,
            &mut warnings,
            &mut again,
        );
        let mut by_session: HashMap<String, Vec<Run>> = HashMap::new();
        for run in runs {
            if let Some(s) = run.session.clone() {
                by_session.entry(s).or_default().push(run);
            }
        }
        let mut stores: HashMap<PathBuf, Option<store::View>> = HashMap::new();
        let mut wishes = Vec::new();
        let mut needs_you = Vec::new();
        self.memory.begin(&self.home);
        for g in goals {
            let store = orch::store_for_goal(&self.home, &g.goal).ok();
            let view = match &store {
                Some(path) => stores
                    .entry(path.clone())
                    .or_insert_with(|| store_view(&mut self.stores, path, listings, &mut warnings))
                    .clone(),
                _ => None,
            };
            let mut runs = by_session.remove(&g.session).unwrap_or_default();
            runs.sort_by(|a, b| a.log.cmp(&b.log));
            let scan = runs.last().and_then(|r| r.scan.as_ref());
            let start = runs.iter().filter_map(|r| r.started_unix).min();
            let end = runs
                .iter()
                .filter_map(|r| r.modified_unix)
                .chain(g.modified.and_then(unix))
                .max();
            let window = start
                .zip(end)
                .map(|(s, e)| (s as f64 - 60.0, e as f64 + 60.0));
            let memory = match &g.goal.project {
                Some(p) => self.memory.of(p, &g.goal.wish, window, &mut warnings),
                None => None,
            };
            let stages = stages(&g.goal, view.as_ref(), scan, memory.as_deref());
            attention(&g.session, &g.goal, &mut needs_you);
            let view = view.unwrap_or_else(empty);
            let modified = g.modified.map(iso);
            let last_activity = runs
                .iter()
                .filter_map(|r| r.modified.clone())
                .chain(modified.clone())
                .max();
            wishes.push(Wish {
                session: g.session,
                goal: g.goal,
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
            });
        }
        self.memory.end();
        self.stores.retain(|path, _| stores.contains_key(path));
        self.pending = again
            || !self.memory.settled()
            || self.goals.values().any(|kept| !kept.settled())
            || self.stores.values().any(|kept| !kept.settled());
        self.followed = self.follow.len();
        Snapshot {
            home: self.home.clone(),
            taken: base::now_iso(),
            live,
            wishes,
            needs_you,
            warnings,
        }
    }
}
/// One read-only snapshot; a GUI that polls should keep a `Poller` instead.
pub fn snapshot(home: &Path) -> Snapshot {
    Poller::new(home).poll()
}

/// The store's view, read again only when a file it reads shows a change: the store's files and
/// those in its reports, astra and briefs directories. Its warnings come again with it each poll.
fn store_view(
    kept: &mut HashMap<PathBuf, cache::Kept<(Option<store::View>, Vec<String>)>>,
    store: &Path,
    listings: &mut cache::Listings,
    warnings: &mut Vec<String>,
) -> Option<store::View> {
    if !listings.has_dir(store) {
        return None;
    }
    let mut shown = cache::Shown::default();
    for dir in ["", "reports", "astra", "briefs"] {
        shown.add_dir(&store.join(dir), listings);
    }
    let (view, said) = cache::reuse(kept, store.to_path_buf(), shown, || {
        note_read();
        let mut said = store::Said::default();
        let view = store::view(store, &mut said);
        ((view, said.warnings), !said.unreadable)
    });
    warnings.extend(said.iter().cloned());
    view.clone()
}

struct Loaded {
    session: String,
    goal: Goal,
    modified: Option<SystemTime>,
}
/// Every goal in the home, newest first. A goal file is read again only when its listing shows
/// a change, or when it had changed too recently for that to be sure. `again` is set when the
/// goals could not be listed: the next poll lists them again.
fn goals(
    home: &Path,
    kept: &mut HashMap<PathBuf, cache::Kept<Result<Option<Goal>, String>>>,
    warnings: &mut Vec<String>,
    again: &mut bool,
) -> Vec<Loaded> {
    cache::note_listing(&home.join("goals"));
    let entries = match std::fs::read_dir(home.join("goals")) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            kept.clear();
            return vec![];
        }
        Err(e) => {
            warnings.push(format!("goals: {e}"));
            *again = true;
            return vec![];
        }
    };
    // A goal that could not be read is read again next poll; one that does not parse is kept.
    let load = |session: &str| {
        note_read();
        let loaded = goal::load(home, session);
        let whole = !matches!(&loaded, Err(e) if e.kind == "io");
        (loaded.map_err(|e| e.message), whole)
    };
    let mut out = Vec::new();
    let mut present = BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(session) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let meta = entry.metadata().ok();
        let loaded = match &meta {
            Some(meta) => {
                let mut shown = cache::Shown::default();
                shown.add(path.clone(), Some(base::read_view::Stamp::of(meta)));
                present.insert(path.clone());
                cache::reuse(kept, path.clone(), shown, || load(session)).clone()
            }
            None => load(session).0,
        };
        match loaded {
            Ok(Some(goal)) => out.push(Loaded {
                session: session.into(),
                goal,
                modified: meta.and_then(|m| m.modified().ok()),
            }),
            Ok(None) => {}
            Err(message) => warnings.push(format!("goals/{session}.json: {message}")),
        }
    }
    kept.retain(|path, _| present.contains(path));
    out.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.session.cmp(&b.session))
    });
    out
}
fn empty() -> store::View {
    store::View {
        goals: vec![],
        map: None,
        map_error: None,
        units: vec![],
        modules: vec![],
        counts: Counts::default(),
        stages: vec![],
        full: vec![],
        decisions: vec![],
        astra: Default::default(),
        verdict: None,
    }
}
fn attention(session: &str, goal: &Goal, out: &mut Vec<Attention>) {
    if let Some(i) = &goal.interjection {
        out.push(Attention {
            session: session.into(),
            project: goal.project.clone(),
            kind: "interjection".into(),
            note: i.prompt.clone(),
        });
    }
    if goal.status == "blocked" || goal.status == "waiting" {
        out.push(Attention {
            session: session.into(),
            project: goal.project.clone(),
            kind: goal.status.clone(),
            note: goal.note.clone().unwrap_or_default(),
        });
    }
}
pub(crate) fn unmarked(wish: &str) -> &str {
    let mut rest = wish.trim_start();
    while rest.starts_with('[') {
        let Some(end) = rest.find(']') else { break };
        rest = rest[end + 1..].trim_start();
    }
    rest.trim()
}
fn stages(
    goal: &Goal,
    store: Option<&store::View>,
    scan: Option<&Scan>,
    memory: Option<&[MemoryEntry]>,
) -> Vec<Stage> {
    use Status::*;
    let open =
        |kind: &str| scan.is_some_and(|s| s.open.iter().any(|c| c.kind.as_deref() == Some(kind)));
    let finished = |kind: &str| scan.is_some_and(|s| s.finished.get(kind).is_some_and(|n| *n > 0));
    let closed = goal.status != "active";
    let rows = store.map_or(&[][..], |s| s.stages.as_slice());
    let units = store.map_or(&[][..], |s| s.units.as_slice());
    let counts = store.map(|s| s.counts.clone()).unwrap_or_default();
    let mut out = Vec::with_capacity(STAGES.len());
    let mut push = |name: &'static str, status: Status, detail: Option<String>| {
        out.push(Stage {
            name,
            status,
            detail,
        })
    };

    let astra = rows.iter().filter(|r| r.kind == "astra").last();
    let (status, detail) = if open("chronos:astra") {
        (Running, None)
    } else if let Some(r) = astra {
        (
            if r.exit_code == 0 { Done } else { Failed },
            Some(r.command.clone()),
        )
    } else if store.is_some_and(|s| s.astra.plan) {
        (Done, Some("astra/plan.json".into()))
    } else {
        (NotStarted, None)
    };
    push("astra", status, detail);

    let old = rows
        .iter()
        .filter(|r| r.kind == "second_review" || r.kind == "rewrite")
        .last();
    let (status, detail) = if open("chronos:critic") {
        (Running, None)
    } else if let Some(v) = store.and_then(|s| s.verdict.clone()) {
        (Done, Some(v))
    } else if store.is_some_and(|s| s.astra.review) {
        (Done, None)
    } else if let Some(r) = old {
        (
            if r.exit_code == 0 { Done } else { Failed },
            Some(format!("{} {}", r.kind, r.command)),
        )
    } else {
        (NotStarted, None)
    };
    push("critic", status, detail);

    let (status, detail) = if open("chronos:architect") {
        (Running, None)
    } else if let Some(map) = store.and_then(|s| s.map.as_ref()) {
        (Done, Some(format!("{} modules", map.modules.len())))
    } else if let Some(e) = store.and_then(|s| s.map_error.clone()) {
        (Failed, Some(e))
    } else if !units.is_empty() {
        (Skipped, Some("no module map".into()))
    } else if goal.wish.trim_start().starts_with("[no-architect]") {
        (Skipped, Some("[no-architect]".into()))
    } else {
        (NotStarted, None)
    };
    push("architect", status, detail);

    let memory_status = if open("chronos:memory-keeper") {
        Running
    } else if finished("chronos:memory-keeper") || memory.is_some_and(|m| !m.is_empty()) {
        Done
    } else {
        NotStarted
    };
    let progress = format!(
        "{}/{} verified, {} failed, {} built, {} running, {} pending",
        counts.verified,
        counts.total,
        counts.failed,
        counts.unreviewed,
        counts.in_progress,
        counts.pending
    );
    let (status, detail) = if units.is_empty() {
        if open("chronos:dispatcher") {
            (Running, None)
        } else if goal.status == "done" {
            (Skipped, Some("no units".into()))
        } else {
            (NotStarted, None)
        }
    } else if counts.in_progress > 0 || open("chronos:dispatcher") {
        (Running, Some(progress))
    } else if counts.verified == counts.total {
        (Done, Some(progress))
    } else if closed || memory_status != NotStarted {
        (Failed, Some(progress))
    } else {
        (Running, Some(progress))
    };
    push("build", status, detail);

    let full = store.and_then(|s| s.full.iter().filter(|r| r.kind == "full").last());
    let (status, detail) = if open("orch:fulltest") {
        (Running, None)
    } else if let Some(r) = full {
        let newest = units
            .iter()
            .flat_map(|u| u.evidence.iter())
            .map(|e| e.ts.as_str())
            .max()
            .unwrap_or("");
        let stale = if newest > r.ts.as_str() {
            "; stale: units changed since"
        } else {
            ""
        };
        (
            if r.exit_code == 0 { Done } else { Failed },
            Some(format!("exit {} {}{stale}", r.exit_code, r.command)),
        )
    } else if units.is_empty() && goal.status == "done" {
        (Skipped, Some("no units".into()))
    } else {
        (NotStarted, None)
    };
    push("full_test", status, detail);

    push(
        "memory",
        memory_status,
        memory.map(|m| format!("{} entries", m.len())),
    );

    let (status, detail) = match goal.status.as_str() {
        "done" => (Done, None),
        "blocked" | "waiting" => match goal.reason.as_deref() {
            Some(r @ ("interrupted" | "user_stop" | "disk_space")) => (Failed, Some(r.into())),
            _ => (Done, Some(goal.status.clone())),
        },
        _ if memory_status != NotStarted => (Running, None),
        _ => (NotStarted, None),
    };
    push("report", status, detail);
    out
}
pub(crate) fn unix(t: SystemTime) -> Option<u64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}
pub(crate) fn iso(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let days = secs.div_euclid(86400);
    let time = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        time / 3600,
        time / 60 % 60,
        time % 60,
        d.subsec_millis()
    )
}
