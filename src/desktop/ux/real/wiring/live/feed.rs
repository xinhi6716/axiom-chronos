use super::{
    activity::{ActivitySource, OrchActivitySource},
    council, events, *,
};
use super::publication::Stale;
use crate::base::listing as files;
use std::collections::BTreeSet;
use crate::base::events::Event as OrchEvent;
use crate::desktop::ux::{
    self, activity::Projection, celestial::CouncilView, events::Notice, usage::UsageSession,
};
use std::io::{Read, Seek, SeekFrom};

const READ_BUDGET: u64 = 4 << 20;
const MAX_NOTICES: usize = 2000;

#[cfg(test)]
thread_local! {
    pub(super) static RECEIVED: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn note_received(events: &[OrchEvent], after_seq: u64) {
    let mut last_seq = after_seq;
    for event in events {
        if event.seq > last_seq {
            last_seq = event.seq;
            crate::desktop::perf::event_received(event.seq);
            #[cfg(test)]
            RECEIVED.with(|received| received.borrow_mut().push(event.seq));
        }
    }
}

#[derive(Clone)]
pub(super) struct Row {
    session: String,
    activity: Vec<OrchEvent>,
    notices: Vec<Notice>,
    council: Option<CouncilView>,
    usage: Option<UsageSession>,
    wish_id: Option<String>,
    amendments: Option<Vec<String>>,
    launch: Option<ux::seams::launch::Seen>,
}

/// What applying a row leaves on screen besides its new events. `apply` merges the notices by key
/// and replaces the rest, and a launch seen with no new events only records its facts (a launch is
/// due only on a module claim among the events), so rows with no new events that show the same as
/// the last batch pushed change nothing.
struct Shown {
    session: String,
    notices: Vec<Notice>,
    council: Option<CouncilView>,
    usage: Option<UsageSession>,
    wish_id: Option<String>,
    amendments: Option<Vec<String>>,
    facts: Option<ux::seams::launch::LaunchFacts>,
}

impl Shown {
    fn of(row: &Row) -> Self {
        Self {
            session: row.session.clone(),
            notices: row.notices.clone(),
            council: row.council.clone(),
            usage: row.usage.clone(),
            wish_id: row.wish_id.clone(),
            amendments: row.amendments.clone(),
            facts: row.launch.as_ref().map(|seen| seen.facts.clone()),
        }
    }

    /// Whether `row` shows the same as this, compared in place. Every field is named, so a field
    /// added to `Shown` is compared too.
    fn shows(&self, row: &Row) -> bool {
        let Self { session, notices, council, usage, wish_id, amendments, facts } = self;
        *session == row.session
            && *notices == row.notices
            && *council == row.council
            && *usage == row.usage
            && *wish_id == row.wish_id
            && *amendments == row.amendments
            && facts.as_ref() == row.launch.as_ref().map(|seen| &seen.facts)
    }
}

/// What the rows pushed left on screen, by wish.
#[derive(Default)]
pub(super) struct Pushed(HashMap<String, Shown>);

impl Pushed {
    /// The rows that would change something on screen, each now the last pushed of its wish; a
    /// row with no new events that shows the same as the last pushed of its wish changes nothing
    /// (AM-2026-12-02-258 (2)). The wishes `gone` are forgotten.
    pub(super) fn changes(&mut self, rows: Vec<Row>, gone: &[String]) -> Vec<Row> {
        for session in gone {
            self.0.remove(session);
        }
        let pushed = &mut self.0;
        rows.into_iter()
            .filter(|row| {
                let same = row.activity.is_empty() && pushed.get(&row.session).is_some_and(|shown| shown.shows(row));
                if !same {
                    pushed.insert(row.session.clone(), Shown::of(row));
                }
                !same
            })
            .collect()
    }
}

#[derive(Default)]
struct Log {
    offset: u64,
    partial: Vec<u8>,
    dropping: bool,
    notices: Vec<Notice>,
    /// The run's length and time when last read, and whether that read stopped at its budget
    /// with more of the log still to read.
    seen: Option<(u64, Option<String>)>,
    more: bool,
}

fn merge_notices(to: &mut Vec<Notice>, from: impl IntoIterator<Item = Notice>) {
    for notice in from {
        if let Some(old) = to.iter_mut().find(|n| n.key == notice.key) {
            *old = notice;
        } else if to.len() < MAX_NOTICES {
            to.push(notice);
        }
    }
}

impl Log {
    /// Reads what the run's log gained, only when the poll shows its length or time changed, the
    /// last read stopped at its budget, or the last read failed (AM-2026-12-02-252). An archived
    /// log, as the logs listing shows it, is not there to open; what was read from it stays.
    fn follow(&mut self, path: &Path, bytes: u64, modified: Option<&str>, archived: bool) {
        let seen = (bytes, modified.map(str::to_owned));
        if self.seen.as_ref() == Some(&seen) && !self.more {
            return;
        }
        if archived {
            (self.seen, self.more) = (Some(seen), false);
            return;
        }
        let read = self.read(path);
        self.more = read.is_some_and(|read| read > 0) && self.offset < bytes;
        self.seen = read.map(|_| seen);
    }

    /// Reads up to the budget from where the last read stopped; returns the bytes read, or `None`
    /// when the log could not be read.
    fn read(&mut self, path: &Path) -> Option<u64> {
        files::note_open();
        let mut file = std::fs::File::open(path).ok()?;
        files::note_read();
        let meta = file.metadata().ok()?;
        if meta.len() < self.offset {
            *self = Self::default();
        }
        file.seek(SeekFrom::Start(self.offset)).ok()?;
        let mut bytes = Vec::new();
        (&mut file)
            .take(READ_BUDGET)
            .read_to_end(&mut bytes)
            .ok()?;
        let read = bytes.len() as u64;
        self.offset += read;
        for byte in bytes {
            if byte == b'\n' {
                if !self.dropping {
                    if let Ok(value) = serde_json::from_slice::<Value>(&self.partial) {
                        merge_notices(
                            &mut self.notices,
                            events::notices_from_values([(
                                value.get("ts_ms").and_then(Value::as_i64),
                                &value,
                            )]),
                        );
                    }
                }
                self.partial.clear();
                self.dropping = false;
            } else if !self.dropping {
                if self.partial.len() >= READ_BUDGET as usize {
                    self.partial.clear();
                    self.dropping = true;
                } else {
                    self.partial.push(byte);
                }
            }
        }
        Some(read)
    }
}

#[derive(Default)]
pub(super) struct Feed {
    projections: HashMap<String, Projection>,
    logs: HashMap<PathBuf, Log>,
    maps: super::launch_facts::MapCache,
    /// What each session's events, and each store's launch facts and council, showed when last
    /// read: each is read again only when its files show a change (AM-2026-12-02-252).
    events: HashMap<String, files::Seen>,
    facts: HashMap<PathBuf, (files::Seen, ux::seams::launch::LaunchFacts)>,
    councils: HashMap<PathBuf, (files::Seen, Option<CouncilView>)>,
    /// Each wish's row as last made, with no new events: a wish's row is made again only when
    /// something it shows may have changed (AM-2026-12-02-256 (3)).
    rows: HashMap<String, Row>,
    /// The wishes whose rows are to be made again.
    stale: Stale,
    /// The wishes whose last read must be done again with no change shown: a read failed, a file
    /// read had not settled, or a log was read only up to its budget.
    retry: BTreeSet<String>,
}

impl Feed {
    #[cfg(test)]
    pub(super) fn last_seq(&self, session: &str) -> Option<u64> {
        self.projections.get(session).map(|p| p.last_seq)
    }

    #[cfg(test)]
    pub(super) fn log_offset(&self, path: &Path) -> Option<u64> {
        self.logs.get(path).map(|log| log.offset)
    }

    /// The council last read for `store`.
    #[cfg(test)]
    pub(super) fn council(&self, store: &Path) -> Option<CouncilView> {
        self.councils.get(store).and_then(|(_, view)| view.clone())
    }

    /// The wishes `stale` names show something new: their rows are made again at the next poll.
    pub(super) fn mark(&mut self, stale: Stale) {
        match stale.is_all() {
            true => self.stale.all(),
            false => stale.sessions().for_each(|session| self.stale.mark(session)),
        }
    }

    /// Whether the next poll has rows to make again: a wish shows something new, or a read must
    /// be done again although nothing it reads shows a change.
    pub(super) fn pending(&self) -> bool {
        !self.stale.is_empty() || !self.retry.is_empty()
    }

    /// Whether a read of the wish's row is still to do although nothing it reads shows a change,
    /// as `due` tells of each file read: one that failed, or had not settled; and a log read only
    /// up to its budget, or not yet.
    fn again(&self, wish: &app::Wish, due: fn(&files::Seen) -> bool) -> bool {
        self.events.get(&wish.session).is_some_and(due)
            || wish.store.as_ref().is_some_and(|store| {
                self.facts.get(store).is_some_and(|(seen, _)| due(seen))
                    || self.councils.get(store).is_some_and(|(seen, _)| due(seen))
            })
            || wish.runs.iter().any(|run| self.logs.get(&run.log).is_some_and(|log| log.more || log.seen.is_none()))
    }

    pub(super) fn rename(&mut self, renames: &[(String, String)]) {
        for (old, new) in renames {
            if let Some(p) = self.projections.remove(old) {
                self.projections.entry(new.clone()).or_insert(p);
            }
        }
        if !renames.is_empty() {
            self.stale.all();
        }
    }

    /// Every wish's row: made again for the wishes marked stale and those with a read to do
    /// again, and as last made for the rest, which show no new events.
    pub(super) fn poll(
        &mut self,
        snapshot: &Snapshot,
        hosted: &HashMap<String, Hosted>,
        ledgers: &HashMap<String, LedgerEntry>,
        listings: &mut files::Listings,
    ) -> Vec<Row> {
        self.rows_of(snapshot, hosted, ledgers, listings, true).0
    }

    /// The rows made again, as `poll` makes them, without copying the rest, and the wishes gone
    /// since the last poll (AM-2026-12-02-258 (2)).
    pub(super) fn poll_changed(
        &mut self,
        snapshot: &Snapshot,
        hosted: &HashMap<String, Hosted>,
        ledgers: &HashMap<String, LedgerEntry>,
        listings: &mut files::Listings,
    ) -> (Vec<Row>, Vec<String>) {
        self.rows_of(snapshot, hosted, ledgers, listings, false)
    }

    /// The rows made again, and with `all` the rest as last made; and the wishes gone.
    fn rows_of(
        &mut self,
        snapshot: &Snapshot,
        hosted: &HashMap<String, Hosted>,
        ledgers: &HashMap<String, LedgerEntry>,
        listings: &mut files::Listings,
        all: bool,
    ) -> (Vec<Row>, Vec<String>) {
        let stale = std::mem::take(&mut self.stale);
        let mut rows = Vec::with_capacity(snapshot.wishes.len());
        let source = OrchActivitySource;
        let (mut paths, mut stores) = (HashSet::new(), HashSet::new());
        for wish in &snapshot.wishes {
            let session = &wish.session;
            // A read still to do waits for its files to settle; the row is made again then.
            let retry = self.retry.contains(session) && self.again(wish, files::Seen::ripe);
            let kept = self.rows.get(session).filter(|_| !stale.has(session) && !retry);
            if let Some(row) = kept {
                if all {
                    rows.push(row.clone());
                }
                continue;
            }
            let mut activity = Vec::new();
            let mut council_view = None;
            let mut launch = None;
            if let Some(store) = &wish.store {
                stores.insert(store.clone());
                let first = !self.projections.contains_key(session);
                let projection = self.projections.entry(session.clone()).or_default();
                // A missing store is seen in its parent's listing, without listing the store.
                let present = listings.has_dir(store);
                let file = |listings: &mut files::Listings, name: &str| {
                    present.then(|| listings.stamp(&store.join(name))).flatten()
                };
                // The upstream reader loads the file at once; bound that read on this thread.
                if let Some(stamp) = file(listings, "events.jsonl").filter(|s| s.len <= READ_BUDGET) {
                    let mut shown = files::Shown::default();
                    shown.add(store.join("events.jsonl"), Some(stamp));
                    let seen = self.events.entry(session.clone()).or_default();
                    if seen.due(&shown) {
                        let read_at = SystemTime::now();
                        files::note_read();
                        // Events that could not be read are read again on the next poll.
                        match source.events(store, projection.last_seq) {
                            Ok(events) => {
                                note_received(&events, projection.last_seq);
                                projection.apply(&events);
                                activity = events;
                                seen.read(shown, read_at, true);
                            }
                            Err(_) => seen.read(shown, read_at, false),
                        }
                    }
                }
                let mut shown = files::Shown::default();
                for name in ["modules.md", "claims.tsv"] {
                    shown.add(store.join(name), file(listings, name));
                }
                let (seen, facts) = self.facts.entry(store.clone()).or_default();
                if seen.due(&shown) {
                    let read_at = SystemTime::now();
                    files::note_read();
                    let (read, whole) = self.maps.facts(store);
                    *facts = read;
                    seen.read(shown, read_at, whole);
                }
                launch = Some(ux::seams::launch::Seen {
                    facts: facts.clone(),
                    claimed: activity.iter().any(|e| e.kind == crate::base::events::MODULE_CLAIMED),
                    first,
                });
                let astra = store.join("astra");
                let mut shown = files::Shown::default();
                if present && listings.has_dir(&astra) {
                    shown.add_dir(&astra, listings);
                }
                let (seen, view) = self.councils.entry(store.clone()).or_default();
                if seen.due(&shown) {
                    let read_at = SystemTime::now();
                    files::note_read();
                    let (read, whole) = council::council_read(&astra);
                    *view = read;
                    seen.read(shown, read_at, whole);
                }
                council_view = view.clone();
            }
            let mut notices = Vec::new();
            for run in &wish.runs {
                paths.insert(run.log.clone());
                let log = self.logs.entry(run.log.clone()).or_default();
                log.follow(&run.log, run.bytes, run.modified.as_deref(), run.archived);
                merge_notices(&mut notices, log.notices.clone());
            }
            if let Some(h) = hosted.get(session) {
                merge_notices(&mut notices, events::notices_from_log(&h.log));
            }
            let id = wish
                .goal
                .wish_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(session);
            let usage = usage_of(wish, ledgers.get(session).and_then(|e| e.ledger.as_ref()));
            let complete = usage.total_usd.is_some()
                && !usage.models.is_empty()
                && usage.models.iter().all(|m| {
                    m.usd.is_some()
                        && m.input.is_some()
                        && m.cached.is_some()
                        && m.output.is_some()
                        && m.total.is_some()
                })
                && !wish.runs.is_empty()
                && wish.runs.iter().all(|r| {
                    r.scan.as_ref().is_some_and(|s| {
                        s.complete && s.codex.values().all(|t| !t.missing.iter().any(|m| *m))
                    }) && r.summary.as_ref().is_some_and(|s| {
                        s.total_cost_usd.is_some()
                            && s.models.values().all(|m| {
                                m.input.is_some()
                                    && m.output.is_some()
                                    && m.cache_read.is_some()
                                    && m.cache_creation.is_some()
                                    && m.cost_usd.is_some()
                            })
                    })
                });
            files::note_work("feed row");
            let row = Row {
                session: session.clone(),
                activity,
                notices,
                council: council_view,
                usage: Some(UsageSession {
                    wish: id.to_owned().into(),
                    session: session.clone().into(),
                    label: wish.goal.wish.clone().into(),
                    usage,
                    complete,
                    started_at: wish
                        .runs
                        .iter()
                        .filter_map(|r| r.started_unix.and_then(|n| u64::try_from(n).ok()))
                        .min(),
                }),
                wish_id: Some(id.to_owned()),
                amendments: Some(wish.goal.amendments.clone()),
                launch,
            };
            match self.again(wish, files::Seen::pending) {
                true => self.retry.insert(session.clone()),
                false => self.retry.remove(session),
            };
            let mut kept = row.clone();
            kept.activity.clear();
            if let Some(seen) = &mut kept.launch {
                (seen.claimed, seen.first) = (false, false);
            }
            self.rows.insert(session.clone(), kept);
            rows.push(row);
        }
        let sessions: HashSet<&str> = snapshot.wishes.iter().map(|w| w.session.as_str()).collect();
        if stale.is_all() {
            self.logs.retain(|path, _| paths.contains(path));
            self.maps.retain(&stores);
            self.facts.retain(|store, _| stores.contains(store));
            self.councils.retain(|store, _| stores.contains(store));
        }
        let mut gone = Vec::new();
        if self.rows.len() != snapshot.wishes.len() {
            self.rows.retain(|session, _| {
                let present = sessions.contains(session.as_str());
                if !present {
                    gone.push(session.clone());
                }
                present
            });
            self.events.retain(|session, _| sessions.contains(session.as_str()));
            self.retry.retain(|session| sessions.contains(session.as_str()));
        }
        for (session, h) in hosted.iter().filter(|(s, _)| !sessions.contains(s.as_str())) {
            rows.push(Row {
                session: session.clone(),
                activity: vec![],
                notices: events::notices_from_log(&h.log),
                council: None,
                usage: None,
                wish_id: None,
                amendments: None,
                launch: None,
            });
        }
        (rows, gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn log_reads_are_bounded_and_recover_after_long_partial_and_truncated_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&vec![b'x'; READ_BUDGET as usize + 10])
            .unwrap();
        file.write_all(b"\n{\"type\":\"chronos\",\"subtype\":\"max_")
            .unwrap();
        let mut log = Log::default();
        log.read(&path);
        assert_eq!(log.offset, READ_BUDGET);
        assert_eq!(log.partial.len(), READ_BUDGET as usize);
        assert!(log.notices.is_empty());
        log.read(&path);
        assert!(log.offset > READ_BUDGET);
        assert!(!log.dropping);
        assert!(!log.partial.is_empty());
        assert!(log.notices.is_empty());
        file.write_all(b"turns\",\"turn_limit\":12}\n").unwrap();
        log.read(&path);
        assert_eq!(log.notices.len(), 1);
        assert_eq!(log.notices[0].key, "max_turns");
        std::fs::write(
            &path,
            b"{\"type\":\"council\",\"subtype\":\"member_degraded\",\"member\":\"fable\"}\n",
        )
        .unwrap();
        log.read(&path);
        assert_eq!(log.offset, std::fs::metadata(&path).unwrap().len());
        assert_eq!(log.notices.len(), 1);
        assert!(log.notices[0].key.starts_with("degraded:fable:"));
    }

    /// A log that could not be opened, as when another program holds it, is read again on the
    /// next poll although the run's length and time show no change.
    #[test]
    fn a_log_that_could_not_be_opened_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        std::fs::write(&path, b"{\"type\":\"chronos\",\"subtype\":\"max_turns\",\"turn_limit\":12}\n").unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        let mut log = Log::default();
        let held = super::super::tests::deny_reads(&path);
        log.follow(&path, bytes, Some("t"), false);
        drop(held);
        log.follow(&path, bytes, Some("t"), false);
        assert_eq!(log.notices.len(), 1, "the notice in the log unreadable on the last poll is shown once it can be read");
    }

    /// A store file the feed could not read is read again on the next poll although the store's
    /// listings show no change: the rows of a poll while `file` was held, and of the next one.
    fn rows_held_then_free(file: &str) -> (Row, Row) {
        let mut rig = super::super::tests::rig();
        let home = rig.engine.home.clone();
        let goal = serde_json::json!({"wish":"w","wish_id":"w-1762682400000-a00000","project":"proj","status":"done","cwd":"E:\\codex\\proj"});
        std::fs::create_dir_all(home.join("goals")).unwrap();
        std::fs::write(home.join("goals/s0.json"), goal.to_string()).unwrap();
        let store = home.join("orchestrate/proj/w-1762682400000-a00000");
        std::fs::create_dir_all(store.join("astra")).unwrap();
        let turn = serde_json::json!({"type":"council","subtype":"turn_start","member":"fable","phase":"A","round":1});
        std::fs::write(store.join("astra/council-events.jsonl"), format!("{turn}\n")).unwrap();
        std::fs::write(store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nu1\ta1\tsrc\t1\tm\tw\t41\t\n").unwrap();
        std::fs::write(store.join("modules.md"), "## m\nPURPOSE p\nKIND library\nPATHS src/\nDEPENDS none\nCONTRACT c\nACCEPT test, `cargo test`\n").unwrap();
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        for file in [home.join("goals/s0.json"), store.join("astra/council-events.jsonl"), store.join("claims.tsv"), store.join("modules.md")] {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(hour_ago).unwrap();
        }
        let snapshot = rig.engine.poller.poll();
        let mut feed = Feed::default();
        let poll = |feed: &mut Feed| feed.poll(&snapshot, &HashMap::new(), &HashMap::new(), &mut files::Listings::default()).remove(0);
        let held = super::super::tests::deny_reads(&store.join(file));
        let unread = poll(&mut feed);
        drop(held);
        (unread, poll(&mut feed))
    }

    #[test]
    fn a_council_that_could_not_be_read_is_read_again() {
        let (unread, row) = rows_held_then_free("astra/council-events.jsonl");
        assert_eq!(unread.council, None, "a council that cannot be read is not shown");
        assert!(row.council.is_some(), "the council unreadable on the last poll is shown once it can be read");
    }

    #[test]
    fn claims_that_could_not_be_read_are_read_again() {
        let workers = |row: Row| row.launch.map(|seen| seen.facts.workers);
        let (unread, row) = rows_held_then_free("claims.tsv");
        assert_eq!(workers(unread), Some(None), "claims that cannot be read are not shown");
        assert_eq!(workers(row), Some(Some(1)), "the claims unreadable on the last poll are shown once they can be read");
    }

    #[test]
    fn a_map_that_could_not_be_read_is_read_again() {
        let modules = |row: Row| row.launch.map(|seen| seen.facts.modules.map(|m| m.len()));
        let (unread, row) = rows_held_then_free("modules.md");
        assert_eq!(modules(unread), Some(None), "a map that cannot be read is not shown");
        assert_eq!(modules(row), Some(Some(1)), "the map unreadable on the last poll is shown once it can be read");
    }

    #[test]
    fn apply_ignores_replayed_and_out_of_order_activity() {
        let event = |seq, ts_ms| OrchEvent {
            seq,
            ts: String::new(),
            ts_ms,
            kind: "activity_start".into(),
            wish: "w".into(),
            module: Some("m".into()),
            unit: None,
            data: serde_json::json!({"activity":"a","actor":"core","phase":"brief"}),
        };
        let row = |activity| Row {
            session: "s".into(),
            activity,
            notices: vec![],
            council: None,
            usage: None,
            wish_id: None,
            amendments: None,
            launch: None,
        };
        let mut ux = ux::UxState::default();
        apply(&mut ux, vec![row(vec![event(1, 100), event(2, 200)])]);
        let before = ux.activity["s"].clone();
        apply(&mut ux, vec![row(vec![event(2, 999), event(1, 999)])]);
        assert_eq!(ux.activity["s"], before);
    }
}

pub(super) fn apply(ux: &mut ux::UxState, rows: Vec<Row>) {
    let sessions: HashSet<_> = rows
        .iter()
        .filter_map(|row| row.usage.as_ref().map(|u| u.session.clone()))
        .collect();
    let mut seen = HashSet::new();
    ux.usage_sessions
        .retain(|u| sessions.contains(&u.session) && seen.insert(u.session.clone()));
    apply_rows(ux, rows);
}

/// Applies the rows that show something new, and forgets the usage of the wishes `gone`; every
/// other wish's stays as it was, nothing rebuilt (AM-2026-12-02-258 (2)).
pub(super) fn apply_changed(ux: &mut ux::UxState, rows: Vec<Row>, gone: &[String]) {
    if !gone.is_empty() {
        ux.usage_sessions.retain(|u| !gone.iter().any(|session| session.as_str() == u.session.as_ref()));
    }
    apply_rows(ux, rows);
}

fn apply_rows(ux: &mut ux::UxState, rows: Vec<Row>) {
    for row in rows {
        let key: SharedString = row.session.into();
        if !row.activity.is_empty() {
            ux.activity
                .entry(key.clone())
                .or_default()
                .apply(&row.activity);
        }
        merge_notices(ux.notices.entry(key.clone()).or_default(), row.notices);
        if let Some(view) = row.council {
            ux.council.insert(key.clone(), view);
        }
        if let Some(id) = row.wish_id {
            ux.wish_ids.insert(key.clone(), id.into());
        }
        if let Some(amendments) = row.amendments {
            ux.amendments.insert(
                key.clone(),
                amendments.into_iter().map(Into::into).collect(),
            );
        }
        if let Some(seen) = row.launch {
            ux.launches.observe(key.clone(), seen);
        }
        if let Some(usage) = row.usage {
            if let Some(old) = ux.usage_sessions.iter_mut().find(|u| u.session == key) {
                *old = usage;
            } else {
                ux.usage_sessions.push(usage);
            }
        }
    }
}

pub(super) fn rename(ux: &mut ux::UxState, renames: &[(String, String)]) {
    for (old, new) in renames {
        let new_key: SharedString = new.clone().into();
        if let Some(value) = ux.activity.remove(old.as_str()) {
            ux.activity.entry(new_key.clone()).or_insert(value);
        }
        if let Some(value) = ux.notices.remove(old.as_str()) {
            merge_notices(ux.notices.entry(new_key.clone()).or_default(), value);
        }
        if let Some(value) = ux.council.remove(old.as_str()) {
            ux.council.entry(new_key.clone()).or_insert(value);
        }
        if let Some(value) = ux.wish_ids.remove(old.as_str()) {
            ux.wish_ids.entry(new_key.clone()).or_insert(value);
        }
        if let Some(value) = ux.amendments.remove(old.as_str()) {
            ux.amendments.entry(new_key.clone()).or_insert(value);
        }
        ux.launches.rename(old, &new_key);
        for usage in &mut ux.usage_sessions {
            if usage.session.as_ref() == old {
                usage.session = new_key.clone();
            }
        }
        let mut seen = HashSet::new();
        ux.usage_sessions.retain(|u| seen.insert(u.session.clone()));
    }
}
