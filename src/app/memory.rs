//! The memory entries shown with each wish, read from memory.db.
use super::{iso, unmarked, MemoryEntry};
use crate::base::listing::{database, note_read, Shown};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// What one query asks: the project, the wish and the wish's run window.
type Query = (String, String, Option<(u64, u64)>);

/// The entries each wish's query gave, kept while memory.db and its write-ahead log show the
/// same stamps (AM-2026-12-02-252). Each session keeps its last query only: a live run's window
/// moves on with each poll that builds its wish again. A poll asks all its queries on one
/// connection (AM-2026-12-02-257 (2)).
#[derive(Default)]
pub(super) struct Recorded {
    db: Option<PathBuf>,
    shown: Option<Shown>,
    settled: bool,
    kept: HashMap<String, (Query, Vec<MemoryEntry>)>,
    /// The connection this poll's queries share, closed by `end`.
    conn: Option<rusqlite::Connection>,
}

impl Recorded {
    /// Whether a poll now could read entries other than those kept: the database shows a change
    /// since it was last read, or was read before its stamps settled and they have settled since,
    /// so it is read once more then, not on every poll until then.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(super) fn changed(&self, home: &Path) -> bool {
        let now = database(&home.join("memory").join("memory.db"));
        now != self.shown || (!self.settled && now.as_ref().is_some_and(Shown::settled))
    }

    /// Starts a poll that reads memory.db: forgets every entry read if the database changed
    /// since. A poll that builds only some wishes, and reads no change of memory.db, does not
    /// start here, so that a change it does not see shows to the next one.
    pub(super) fn begin(&mut self, home: &Path) {
        let db = home.join("memory").join("memory.db");
        let Some(shown) = database(&db) else {
            self.db = None;
            self.shown = None;
            self.settled = true;
            self.kept.clear();
            return;
        };
        if !self.settled || self.shown.as_ref() != Some(&shown) {
            self.kept.clear();
            self.settled = shown.settled_at(SystemTime::now());
            self.shown = Some(shown);
        }
        self.db = Some(db);
    }

    /// Closes the connection the poll's queries shared.
    pub(super) fn end(&mut self) {
        self.conn = None;
    }

    /// Entries recorded for `project` inside the wish's run window, or whose wish text contains
    /// (or is contained in) this wish; None when memory.db cannot be read.
    pub(super) fn of(
        &mut self,
        session: &str,
        project: &str,
        wish: &str,
        window: Option<(f64, f64)>,
        warnings: &mut Vec<String>,
    ) -> Option<Vec<MemoryEntry>> {
        let Some(db) = &self.db else {
            return Some(vec![]);
        };
        let query = (
            project.to_owned(),
            wish.to_owned(),
            window.map(|(from, to)| (from.to_bits(), to.to_bits())),
        );
        if let Some((asked, entries)) = self.kept.get(session) {
            if *asked == query {
                return Some(entries.clone());
            }
        }
        let conn = match self.conn.take() {
            Some(conn) => Ok(conn),
            None => connect(db),
        };
        let read = conn.and_then(|conn| {
            let read = recorded(&conn, project, wish, window);
            self.conn = Some(conn);
            read
        });
        match read {
            Ok(entries) => {
                self.kept.insert(session.to_owned(), (query, entries.clone()));
                Some(entries)
            }
            Err(e) => {
                self.kept.remove(session);
                self.conn = None;
                warnings.push(format!("memory.db: {e}"));
                None
            }
        }
    }
    /// Drops what was kept for the sessions `present` does not hold.
    pub(super) fn retain(&mut self, present: impl Fn(&str) -> bool) {
        self.kept.retain(|session, _| present(session));
    }

    /// Drops what was kept for `session`, whose wish is gone.
    pub(super) fn forget(&mut self, session: &str) {
        self.kept.remove(session);
    }
}

fn connect(db: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let conn = rusqlite::Connection::open_with_flags(
        db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(250))?;
    Ok(conn)
}

fn recorded(
    conn: &rusqlite::Connection,
    project: &str,
    wish: &str,
    window: Option<(f64, f64)>,
) -> rusqlite::Result<Vec<MemoryEntry>> {
    note_read();
    let mut stmt = conn.prepare_cached(
        "SELECT id, unit, title, created FROM entries WHERE project = ?1 AND \
         ((?2 IS NOT NULL AND created BETWEEN ?2 AND ?3) OR \
          (?4 <> '' AND (instr(wish, ?4) > 0 OR instr(?4, wish) > 0))) ORDER BY id",
    )?;
    let rows = stmt.query_map(
        rusqlite::params![
            project,
            window.map(|w| w.0),
            window.map(|w| w.1),
            unmarked(wish)
        ],
        |r| {
            let created: f64 = r.get(3)?;
            let created = Duration::try_from_secs_f64(created)
                .ok()
                .and_then(|d| UNIX_EPOCH.checked_add(d))
                .unwrap_or(UNIX_EPOCH);
            Ok(MemoryEntry {
                id: r.get(0)?,
                unit: r.get(1)?,
                title: r.get(2)?,
                created: iso(created),
            })
        },
    )?;
    rows.collect()
}
