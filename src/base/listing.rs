//! What a poller read from files, kept while the files' stamps show them unchanged
//! (AM-2026-12-02-252: each idle engine tick read every wish's files again).
//!
//! Stamps come from directory listings, which on Windows carry each entry's length and times at
//! no cost beyond the listing, and each directory is listed at most once per poll. What was read
//! from a file that had changed too recently for its stamp to be sure to change again is read
//! again on the next poll.
use super::read_view::Stamp;

#[cfg(test)]
thread_local! {
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LISTED: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    static WORK: std::cell::RefCell<std::collections::BTreeMap<&'static str, usize>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}
/// Counts one piece of work done for one wish on this thread, of the kind named: a wish built, a
/// store's view taken, a run composed, a feed row made, a graph read, an entry of a directory
/// looked at. A test sees from these whether a tick's work grows with the wishes.
pub(crate) fn note_work(kind: &'static str) {
    #[cfg(test)]
    WORK.with_borrow_mut(|work| *work.entry(kind).or_default() += 1);
    let _ = kind;
}
/// The work counted on this thread since the last call, by kind.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
#[cfg(test)]
pub(crate) fn take_test_work() -> std::collections::BTreeMap<&'static str, usize> {
    WORK.take()
}
/// Counts one attempt to open a wish file to read it on this thread, whether or not it opens.
// Counted by the desktop feed only.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
pub(crate) fn note_open() {
    #[cfg(test)]
    OPENS.set(OPENS.get() + 1);
}
/// The attempts to open wish files counted on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_test_opens() -> usize {
    OPENS.replace(0)
}
/// The directories listed for wishes on this thread since the last call, in order.
#[cfg(test)]
pub(crate) fn take_test_listings() -> Vec<std::path::PathBuf> {
    LISTED.take()
}
/// Counts one read of a wish's files on this thread, so a test can see what an idle poll reads.
pub(crate) fn note_read() {
    #[cfg(test)]
    READS.set(READS.get() + 1);
}
/// Counts one look at a single wish file's metadata on this thread (opening it to measure it, or
/// asking whether it is there), apart from the directory listings that show many at once.
pub(crate) fn note_stat() {
    #[cfg(test)]
    STATS.set(STATS.get() + 1);
}
/// The reads counted on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_test_reads() -> usize {
    READS.replace(0)
}
/// The looks at single files' metadata counted on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_test_stats() -> usize {
    STATS.replace(0)
}
use std::{
    collections::{hash_map::Entry, BTreeMap, BTreeSet, HashMap},
    ffi::{OsStr, OsString},
    hash::Hash,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A directory's files with their stamps, and its subdirectories, as one listing gave them.
#[derive(Default, PartialEq)]
pub(crate) struct Listing {
    files: BTreeMap<OsString, Stamp>,
    dirs: BTreeSet<OsString>,
}

/// Counts one listing of a wish directory made without `Listings` (the goals and the logs).
pub(crate) fn note_listing(dir: &Path) {
    #[cfg(test)]
    LISTED.with_borrow_mut(|listed| listed.push(dir.to_path_buf()));
    let _ = dir;
}

impl Listing {
    fn of(dir: &Path) -> std::io::Result<Self> {
        note_listing(dir);
        let mut listing = Self::default();
        for entry in std::fs::read_dir(dir)?.flatten() {
            note_work("listed entry");
            let Ok(kind) = entry.file_type() else { continue };
            // A link is told by what it points to, as reading through it would.
            let (is_dir, meta) = if kind.is_symlink() {
                let meta = std::fs::metadata(entry.path()).ok();
                (meta.as_ref().is_some_and(|m| m.is_dir()), meta)
            } else {
                (kind.is_dir(), entry.metadata().ok())
            };
            if is_dir {
                listing.dirs.insert(entry.file_name());
            } else if let Some(meta) = meta {
                listing.files.insert(entry.file_name(), Stamp::of(&meta));
            }
        }
        Ok(listing)
    }

    pub(crate) fn files(&self) -> impl Iterator<Item = (&OsStr, &Stamp)> {
        self.files.iter().map(|(name, stamp)| (name.as_os_str(), stamp))
    }
}

/// How often something that keeps failing is tried again: on the next poll after it first fails,
/// then after waits that double, up to `Backoff::LONGEST` polls (AM-2026-12-02-257 (5)).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Backoff {
    tries: u32,
    wait: u32,
}

impl Backoff {
    const LONGEST: u32 = 64;

    /// Counts one poll; true when it is to try again, and the wait after it starts.
    pub(crate) fn due(&mut self) -> bool {
        if self.wait > 0 {
            self.wait -= 1;
            return false;
        }
        self.wait = (1u32 << self.tries.min(6)).min(Self::LONGEST);
        self.tries += 1;
        true
    }
}

/// A directory that could not be listed for a reason other than its being missing, why, and when
/// it is tried again.
struct Failed {
    error: String,
    backoff: Backoff,
}

/// Directory listings; a directory that cannot be listed counts as missing. One that could not be
/// listed for a reason other than its being missing (a share that did not answer, access denied
/// for a while) is recorded, so that a poller keeping listings lists it again now and then, and
/// warns of it once. Ordered by path, so a directory's listing and those under it are found
/// together. What it made and forgot since a poller last asked is kept for that poller to follow.
#[derive(Default)]
pub(crate) struct Listings(BTreeMap<PathBuf, Option<Listing>>, BTreeMap<PathBuf, Failed>, BTreeSet<PathBuf>, Changed);

/// The directories whose kept listings were made or forgotten since a poller last asked, those
/// among them that may now be another directory than the one listed (renamed or removed, and
/// perhaps made again at the same path), and whether every listing was forgotten.
#[derive(Default)]
pub(crate) struct Changed {
    pub(crate) touched: BTreeSet<PathBuf>,
    pub(crate) replaced: BTreeSet<PathBuf>,
    pub(crate) cleared: bool,
}

impl Listings {
    pub(crate) fn of(&mut self, dir: &Path) -> Option<&Listing> {
        let (failed, told, changed) = (&mut self.1, &mut self.2, &mut self.3);
        let kept = match self.0.entry(dir.to_path_buf()) {
            std::collections::btree_map::Entry::Occupied(kept) => kept.into_mut(),
            std::collections::btree_map::Entry::Vacant(vacant) => {
                changed.touched.insert(dir.to_path_buf());
                vacant.insert(match Listing::of(dir) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        let failure = failed.entry(dir.to_path_buf()).or_insert(Failed { error: String::new(), backoff: Backoff::default() });
                        failure.error = e.to_string();
                        None
                    }
                    listed => {
                        failed.remove(dir);
                        told.remove(dir);
                        listed.ok()
                    }
                })
            }
        };
        kept.as_ref()
    }

    /// Whether a listing of `dir` is kept, and showed it there.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn lists(&self, dir: &Path) -> bool {
        self.0.get(dir).is_some_and(Option::is_some)
    }

    /// What the listings made and forgot since the last call.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn take_changed(&mut self) -> Changed {
        std::mem::take(&mut self.3)
    }

    /// Counts one poll for each directory that could not be listed, and forgets the listing of
    /// each whose wait is over, so that it is made again when next asked for; gives those
    /// directories. One nobody asked for since its last try is no longer tried, nor warned of.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn retry_failed(&mut self) -> Vec<PathBuf> {
        let (listings, changed) = (&mut self.0, &mut self.3);
        self.1.retain(|dir, _| listings.contains_key(dir));
        let mut due = Vec::new();
        for (dir, failed) in &mut self.1 {
            if failed.backoff.due() {
                listings.remove(dir);
                changed.touched.insert(dir.clone());
                due.push(dir.clone());
            }
        }
        due
    }

    /// Each directory that cannot be listed now, with why.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn failed(&self) -> impl Iterator<Item = (&Path, &str)> {
        self.1.iter().map(|(dir, failed)| (dir.as_path(), failed.error.as_str()))
    }

    /// The directories that started failing since the last call, with why, so that each failure
    /// is recorded once while it lasts.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn take_new_failures(&mut self) -> Vec<(PathBuf, String)> {
        let told = &mut self.2;
        self.1
            .iter()
            .filter(|(dir, _)| told.insert((*dir).clone()))
            .map(|(dir, failed)| (dir.clone(), failed.error.clone()))
            .collect()
    }

    /// The file's stamp as its directory's listing shows it; `None` when it is not there.
    // Read by the desktop feed only.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn stamp(&mut self, file: &Path) -> Option<Stamp> {
        let (dir, name) = (file.parent()?, file.file_name()?);
        self.of(dir)?.files.get(name).cloned()
    }

    pub(crate) fn has_dir(&mut self, path: &Path) -> bool {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        self.of(dir).is_some_and(|listing| listing.dirs.contains(name))
    }

    /// Forgets the listings a change at `path` can have made stale: its directory's, and, should
    /// it be or have been a directory, its own and every one under it. They are listed again when
    /// next asked for (AM-2026-12-02-256 (3)). A directory whose times alone changed (`modified`)
    /// makes none stale: its directory keeps it by name, and a change to what it holds comes with
    /// a notice of its own. Listing a directory can itself bring such a notice. Says whether a
    /// kept listing was forgotten: a change in a directory nobody listed makes none stale. `path`
    /// and every directory under it may now be other directories than those listed.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn forget(&mut self, path: &Path, modified: bool) -> bool {
        if modified && self.shows_dir(path) {
            return false;
        }
        let forgot = path.parent().is_some_and(|dir| self.forget_listing(dir));
        self.forget_under(path) | forgot
    }

    /// Forgets the listings of `path` and of every directory under it, which may now be other
    /// directories than those listed; says whether one was kept.
    fn forget_under(&mut self, path: &Path) -> bool {
        // Paths order by their parts, so `path` and every path under it come together.
        let under: Vec<PathBuf> = self
            .0
            .range::<Path, _>((std::ops::Bound::Included(path), std::ops::Bound::Unbounded))
            .map(|(dir, _)| dir)
            .take_while(|dir| dir.starts_with(path))
            .cloned()
            .collect();
        let forgot = !under.is_empty();
        for dir in under {
            self.0.remove(&dir);
            self.3.touched.insert(dir.clone());
            self.3.replaced.insert(dir);
        }
        forgot
    }

    /// Lists `dir` again now and keeps what it shows; says whether that differs from the listing
    /// kept, so that only a change is followed. A directory in `dir` that came or went forgets
    /// what was kept of it and under it: one kept as missing that is now there is listed when
    /// next asked for (AM-2026-12-02-260 (1)). One not kept, or that cannot be listed now, is
    /// forgotten, to be listed again when next asked for, as `forget_listing` does.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn relist(&mut self, dir: &Path) -> bool {
        let Some(Some(kept)) = self.0.get(dir) else {
            return self.forget_listing(dir);
        };
        match Listing::of(dir) {
            Ok(listing) if listing == *kept => false,
            Ok(listing) => {
                let moved: Vec<PathBuf> = kept.dirs.symmetric_difference(&listing.dirs).map(|name| dir.join(name)).collect();
                self.0.insert(dir.to_path_buf(), Some(listing));
                self.3.touched.insert(dir.to_path_buf());
                for path in moved {
                    self.forget_under(&path);
                }
                true
            }
            Err(_) => self.forget_listing(dir),
        }
    }

    /// Lists again each directory right under `root` that is kept as missing, and keeps those now
    /// there; gives them. Under a root whose listing is mostly not kept (the stores' root, listed
    /// only for stores without a wish id) no relisting shows that one came, so where the root's
    /// watch cannot start, this is done at each try instead (AM-2026-12-02-260 (1)).
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn relist_missing(&mut self, root: &Path) -> Vec<PathBuf> {
        let missing: Vec<PathBuf> = self
            .0
            .range::<Path, _>((std::ops::Bound::Excluded(root), std::ops::Bound::Unbounded))
            .take_while(|(dir, _)| dir.starts_with(root))
            .filter(|(dir, listing)| listing.is_none() && dir.parent() == Some(root))
            .map(|(dir, _)| dir.clone())
            .collect();
        missing
            .into_iter()
            .filter(|dir| {
                self.0.remove(dir);
                self.of(dir).is_some()
            })
            .collect()
    }

    /// Forgets the listing of `dir` alone, so that it is made again when next asked for; says
    /// whether one was kept.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn forget_listing(&mut self, dir: &Path) -> bool {
        let forgot = self.0.remove(dir).is_some();
        if forgot {
            self.3.touched.insert(dir.to_path_buf());
        }
        forgot
    }

    /// The directories under `root`, not `root` itself, whose listings are kept and showed them
    /// there.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn listed_under<'a>(&'a self, root: &'a Path) -> impl Iterator<Item = &'a Path> + 'a {
        self.0
            .range::<Path, _>((std::ops::Bound::Excluded(root), std::ops::Bound::Unbounded))
            .take_while(move |(dir, _)| dir.starts_with(root))
            .filter(|(_, listing)| listing.is_some())
            .map(|(dir, _)| dir.as_path())
    }

    /// Whether a kept listing shows `path` as a directory; nothing is listed to tell.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    fn shows_dir(&self, path: &Path) -> bool {
        let shown = |dir: &Path, name: &OsStr| self.0.get(dir).and_then(Option::as_ref).is_some_and(|l| l.dirs.contains(name));
        self.0.contains_key(path) || path.parent().zip(path.file_name()).is_some_and(|(dir, name)| shown(dir, name))
    }

    /// Forgets every listing.
    #[cfg_attr(not(feature = "app"), allow(dead_code))]
    pub(crate) fn clear(&mut self) {
        self.0.clear();
        self.1.clear();
        self.3 = Changed { cleared: true, ..Changed::default() };
    }
}

/// Some files as their stamps show them, in the order they were added; `None` is a missing file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown(Vec<(PathBuf, Option<Stamp>)>);

impl Shown {
    pub(crate) fn add(&mut self, file: PathBuf, stamp: Option<Stamp>) {
        self.0.push((file, stamp));
    }

    /// Every file under `dir` that `listings` shows, recursing into none.
    pub(crate) fn add_dir(&mut self, dir: &Path, listings: &mut Listings) {
        if let Some(listing) = listings.of(dir) {
            for (name, stamp) in listing.files() {
                self.0.push((dir.join(name), Some(stamp.clone())));
            }
        }
    }

    /// Whether a later change to any file shown must change what is shown: each had settled by
    /// `read_at`. A missing file changes what is shown by appearing.
    pub(crate) fn settled_at(&self, read_at: SystemTime) -> bool {
        self.0
            .iter()
            .all(|(_, stamp)| stamp.as_ref().is_none_or(|stamp| stamp.settled_at(read_at)))
    }

    /// `settled_at` now.
    pub(crate) fn settled(&self) -> bool {
        self.settled_at(SystemTime::now())
    }

    /// When every file shown, read at `read_at`, will have settled; `None` when a file's time is
    /// not known or lies ahead of `read_at`, which no wait makes sure of.
    fn settles(&self, read_at: SystemTime) -> Option<SystemTime> {
        let mut at = read_at;
        for (_, stamp) in &self.0 {
            if let Some(stamp) = stamp {
                at = at.max(stamp.settles().filter(|settles| *settles <= read_at + super::read_view::SETTLE)?);
            }
        }
        Some(at)
    }
}

/// A read whose files had not settled is read again once they have, not on every poll before
/// then: a change shown in between is read at once, and one that no stamp shows is made by then
/// (AM-2026-12-02-258 (1)).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fresh {
    /// Whole, and every file had settled: it stands while the files show no change.
    Settled,
    /// Whole, its files settling: it stands until then, and is read again after.
    Until(SystemTime),
    /// Read again on the next poll: a read failed, or a file's time cannot be waited out.
    Stale,
}

impl Fresh {
    fn of(shown: &Shown, read_at: SystemTime, whole: bool) -> Self {
        match (whole, shown.settled_at(read_at)) {
            (false, _) => Self::Stale,
            (true, true) => Self::Settled,
            (true, false) => shown.settles(read_at).map_or(Self::Stale, Self::Until),
        }
    }

    /// Whether what was read stands now, while its files show no change.
    fn stands(self) -> bool {
        match self {
            Self::Settled => true,
            Self::Until(at) => SystemTime::now() < at,
            Self::Stale => false,
        }
    }
}

/// An SQLite database and its write-ahead log, when it has frames, as measured now; `None`
/// without the database. A process holding the database open writes through a handle it keeps, so
/// the files are measured themselves rather than by their directory listing; an empty write-ahead
/// log holds nothing, so only one with frames counts.
pub(crate) fn database(db: &Path) -> Option<Shown> {
    let meta = std::fs::metadata(db).ok().filter(|meta| meta.is_file())?;
    let mut shown = Shown::default();
    shown.add(db.to_path_buf(), Some(Stamp::of(&meta)));
    let mut wal = db.to_path_buf().into_os_string();
    wal.push("-wal");
    let wal = PathBuf::from(wal);
    if let Some(meta) = std::fs::metadata(&wal).ok().filter(|meta| meta.len() > 0) {
        shown.add(wal, Some(Stamp::of(&meta)));
    }
    Some(shown)
}

/// What was read from some files, with what they showed then.
pub(crate) struct Kept<T> {
    shown: Shown,
    fresh: Fresh,
    value: T,
}

impl<T> Kept<T> {
    /// `read` gives what it read and whether it could read every file it opened. What a failed
    /// read gave is read again on the next poll: the failure (a file held by another program, a
    /// share that did not answer) says nothing about the file, and the file may never change.
    fn read(shown: Shown, read: impl FnOnce() -> (T, bool)) -> Self {
        let read_at = SystemTime::now();
        let (value, whole) = read();
        Self {
            fresh: Fresh::of(&shown, read_at, whole),
            shown,
            value,
        }
    }

    fn current(&self, shown: &Shown) -> bool {
        self.fresh.stands() && self.shown == *shown
    }

    /// Whether what was read stands while its files show no change: they had settled when it was
    /// read, and the read was whole. Otherwise it is read again: on the next poll after a failed
    /// read, and once its files have settled after one made while they settled.
    pub(crate) fn settled(&self) -> bool {
        self.fresh == Fresh::Settled
    }

    /// Whether it is to be read again now although its files show no change: a read that failed,
    /// or one made before its files settled, which they now have.
    pub(crate) fn ripe(&self) -> bool {
        !self.fresh.stands()
    }
}

/// What some files showed when they were last read, for a reader that keeps what it read itself.
#[derive(Default)]
// Kept by the desktop feed only.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
pub(crate) struct Seen(Option<Kept<()>>);

#[cfg_attr(not(feature = "app"), allow(dead_code))]
impl Seen {
    /// Whether reading again could give something new: the files show a change since the last
    /// read, or had not settled by then.
    pub(crate) fn due(&self, shown: &Shown) -> bool {
        !self.0.as_ref().is_some_and(|kept| kept.current(shown))
    }

    /// Records a read, begun at `read_at`, of the files showing `shown`; `whole` is whether it
    /// could read every file it opened. After a failed read, reading again is due.
    pub(crate) fn read(&mut self, shown: Shown, read_at: SystemTime, whole: bool) {
        self.0 = whole.then(|| Kept {
            fresh: Fresh::of(&shown, read_at, whole),
            shown,
            value: (),
        });
    }

    /// Whether a poll is still to read again although no file shows a change: the last read
    /// failed, or its files had not settled.
    pub(crate) fn pending(&self) -> bool {
        !self.0.as_ref().is_some_and(Kept::settled)
    }

    /// Whether the read still to do is due now: the last read failed, or its files, which had not
    /// settled then, have now.
    pub(crate) fn ripe(&self) -> bool {
        self.0.as_ref().is_none_or(Kept::ripe)
    }
}

/// The value kept under `key` while its files show `shown` as when it was read, had settled by
/// then and the read was whole; otherwise `read` again and kept. `read` gives what it read and
/// whether it could read every file it opened.
pub(crate) fn reuse<'a, K: Eq + Hash, T>(
    kept: &'a mut HashMap<K, Kept<T>>,
    key: K,
    shown: Shown,
    read: impl FnOnce() -> (T, bool),
) -> &'a T {
    match kept.entry(key) {
        Entry::Occupied(mut entry) => {
            if !entry.get().current(&shown) {
                entry.insert(Kept::read(shown, read));
            }
            &entry.into_mut().value
        }
        Entry::Vacant(entry) => &entry.insert(Kept::read(shown, read)).value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A change forgets the listing of its directory and every listing under it, and no other: a
    /// sibling whose name starts the same is kept, and a change nobody's listing shows forgets none.
    #[test]
    fn a_change_forgets_its_directory_and_the_listings_under_it_only() {
        let root = tempfile::tempdir().unwrap();
        let dirs = ["a", "a/b", "a/b/c", "a/b0", "a/b.x"].map(|dir| root.path().join(dir));
        for dir in &dirs {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut listings = Listings::default();
        for dir in &dirs {
            listings.of(dir);
        }
        take_test_listings();
        assert!(!listings.forget(&root.path().join("elsewhere/x.json"), false), "a change in a directory nobody listed forgets nothing");
        assert!(listings.forget(&root.path().join("a/b"), false), "a change to a listed directory forgets listings");
        for dir in &dirs {
            listings.of(dir);
        }
        let again: Vec<PathBuf> = take_test_listings();
        assert_eq!(again, dirs[..3].to_vec(), "listed again after a/b changed");
    }
}
