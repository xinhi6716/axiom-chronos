//! What the engine's polls keep between them: directory listings, which only a change notice
//! makes stale, so a store nobody writes to is neither listed nor read again (AM-2026-12-02-256
//! (3)). When notices may have been lost, the listings they cover are forgotten and the loss is
//! recorded.
//!
//! The goals, the logs and the stores' root are watched each on their own, none with its subtree,
//! so that what the home holds besides (build caches, the engine's own files) shares no notice
//! buffer with them. Under the stores' root each directory a kept listing shows is watched by
//! itself: a project's directory, a store's own and its reports, astra and briefs. A writer's
//! worktree inside a store is listed by nobody, so however much a checkout writes there, none of
//! it reaches a buffer the wishes' notices pass through (AM-2026-12-02-257 (7)). A poll starts
//! or stops only the watches whose listings were made or forgotten, and takes only those that
//! kept something, so its work does not grow with the directories nothing changed in.
// The desktop engine is the only poller that keeps its listings.
#![cfg_attr(not(feature = "app"), allow(dead_code))]
use super::poller::Dirty;
use crate::base::{
    listing::{Backoff, Listings},
    watch::{Change, Changes, Noticed, Watch},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// The notice buffer of the watch on one directory under the stores' root: such a directory holds
/// few entries, and should its buffer overflow, only its own listing is made again.
const DIR_BUFFER: usize = 16 << 10;

fn every(_: &Path) -> bool {
    true
}

/// The names of the roots, which the home's own watch keeps.
const ROOTS: [&str; 3] = ["goals", "logs", "orchestrate"];

fn roots(path: &Path) -> bool {
    ROOTS.iter().any(|root| path == Path::new(root))
}

/// A watch of `root`, its subtree left out, with notice buffers of `buffer` when a test makes
/// them small.
fn watch_of(root: &Path, keep: fn(&Path) -> bool, buffer: Option<usize>) -> Watch {
    match buffer {
        Some(bytes) => Watch::with_buffer(root, false, keep, bytes),
        None => Watch::new(root, false, keep),
    }
}

/// What a watch's root holds.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Goals,
    Logs,
    Stores,
}

pub(super) struct Watched {
    /// The goals', the logs' and the stores' root watches, each with its root, and, while it
    /// cannot be watched, when it is tried again.
    watches: Vec<(PathBuf, Watch, Kind, Option<Backoff>)>,
    /// The home, a watch of its own entries named as the roots, and, while it cannot be watched,
    /// when it is tried again. A watch follows the directory it opened wherever it goes, so a
    /// root renamed, removed or made again (a sync tool restoring it) has its watch started anew
    /// (AM-2026-12-02-258 (8)).
    home: (PathBuf, Watch, Option<Backoff>),
    /// The stores' root.
    stores: PathBuf,
    /// A watch on each directory under the stores' root that a kept listing shows.
    dirs: BTreeMap<PathBuf, Watch>,
    /// The directories whose watches kept something since they were last taken.
    noticed: Noticed,
    /// The directories whose watches are not running, taken on every poll until they are.
    starting: BTreeSet<PathBuf>,
    /// The directories that can be listed but not watched (a share with notices off), each with
    /// when its watch is tried again; it is listed again at each try.
    unwatched: BTreeMap<PathBuf, Backoff>,
    /// The notice buffers' size, when a test makes them small.
    buffer: Option<usize>,
    /// Directory listings kept across polls.
    pub(super) listings: Listings,
    /// Why each watch last lost notices, by its directory, so a loss that lasts is recorded once.
    lost: BTreeMap<PathBuf, String>,
    /// Losses recorded and not yet taken.
    pub(super) rescans: Vec<String>,
}

impl Watched {
    /// Watches the goals, logs and stores of `home`; `buffer` makes the notice buffers small,
    /// for a test to see them overflow.
    pub(super) fn new(home: &Path, buffer: Option<usize>) -> Self {
        let watches = ROOTS
            .into_iter()
            .zip([Kind::Goals, Kind::Logs, Kind::Stores])
            .map(|(dir, kind)| {
                let root = home.join(dir);
                let watch = watch_of(&root, every, buffer);
                (root, watch, kind, None)
            })
            .collect();
        Self {
            watches,
            home: (home.to_path_buf(), watch_of(home, roots, buffer), None),
            stores: home.join("orchestrate"),
            dirs: BTreeMap::new(),
            noticed: Noticed::default(),
            starting: BTreeSet::new(),
            unwatched: BTreeMap::new(),
            buffer,
            listings: Listings::default(),
            lost: BTreeMap::new(),
            rescans: Vec::new(),
        }
    }

    /// Takes the notices since the last poll into `dirty`: the goals and the logs they name, and
    /// the paths in the stores whose change forgot a kept listing. A root watch that has just
    /// started, or that may have lost notices, forgets every listing and makes the next poll read
    /// the whole home again; a directory's watch does the same for that directory's listing.
    /// Only the directories' watches that kept something, or are not running, are taken. A root
    /// that cannot be watched is recorded once and tried again after waits that double, the goals
    /// or the logs read whole at each try; meanwhile no poll reads the whole home for it, nor
    /// starts the stores' watches again (AM-2026-12-02-258 (4)); at each try of the stores' root
    /// the projects kept as missing are listed again. So is a directory under the stores' root
    /// that can be listed but not watched, listed again at each try (AM-2026-12-02-260 (1)).
    pub(super) fn notice(&mut self, dirty: &mut Dirty) {
        self.follow_listings();
        // A change made before this poll is taken by it.
        crate::base::watch::catch_up();
        let Self { watches, home, dirs, noticed, starting, unwatched, listings, lost, rescans, buffer, .. } = self;
        let anew = roots_anew(home, lost, rescans);
        for (root, watch, kind, down) in watches.iter_mut() {
            if anew.contains(root) {
                *watch = watch_of(root, every, *buffer);
                *down = None;
            }
            if down.as_mut().is_some_and(|backoff| !backoff.due()) {
                continue;
            }
            match watch.take() {
                Changes::Started => {
                    *down = None;
                    listings.clear();
                    dirty.all = true;
                }
                // Not watched, nothing was lost: the stores keep their listings and watches, and
                // what the goals or the logs hold is read whole at each try. Nothing tells of a
                // project made, so at each try the stores' root is listed again where a store
                // without a wish id keeps its listing, and the projects kept as missing are
                // (AM-2026-12-02-260 (1)).
                Changes::Unwatched(reason) => {
                    record(lost, rescans, root, reason, "it is tried again now and then");
                    dirty.all |= down.is_some() && *kind != Kind::Stores;
                    if *kind == Kind::Stores {
                        if listings.relist(root) {
                            dirty.changed.push(root.clone());
                        }
                        dirty.changed.extend(listings.relist_missing(root));
                    }
                    down.get_or_insert_with(Backoff::default);
                }
                Changes::Lost(reason) => {
                    listings.clear();
                    record(lost, rescans, root, reason, "every wish is read again");
                    dirty.all = true;
                }
                Changes::Paths(changes) => {
                    lost.remove(root.as_path());
                    for change in changes {
                        file(*kind, root, change, listings, dirty);
                    }
                }
            }
        }
        let due: BTreeSet<PathBuf> = noticed.take().into_iter().chain(starting.iter().cloned()).collect();
        for dir in due {
            let Some(watch) = dirs.get_mut(&dir) else { continue };
            if unwatched.get_mut(&dir).is_some_and(|backoff| !backoff.due()) {
                continue;
            }
            crate::base::listing::note_work("watch taken");
            match watch.take() {
                // What changed before the watch started is not known: the directory is listed
                // again, and its wishes built again only if that shows a change, so the watches
                // started for a home just shown build nothing again (AM-2026-12-02-258 (1)).
                Changes::Started => {
                    unwatched.remove(&dir);
                    if listings.relist(&dir) {
                        dirty.changed.push(dir.clone());
                    }
                }
                // Not watched, nothing was lost: the directory keeps its listing, those under it
                // and its watch, is recorded once, and is listed again at each try, after waits
                // that double, its wishes built again only if that shows a change (review of
                // AM-2026-12-02-258 (4)); a directory made in it forgets what was kept as missing
                // there (AM-2026-12-02-260 (1)).
                Changes::Unwatched(reason) => {
                    if listings.relist(&dir) {
                        dirty.changed.push(dir.clone());
                    }
                    record(lost, rescans, &dir, reason, "it is listed again now and then");
                    unwatched.entry(dir.clone()).or_default();
                }
                Changes::Lost(reason) => {
                    // Notices lost may have told of a directory under it replaced, whose watch
                    // follows the old one: every listing under it is made again, and watched anew
                    // (AM-2026-12-02-258 (8)).
                    listings.forget(&dir, false);
                    dirty.changed.push(dir.clone());
                    // A directory removed ends its watch; its parent's watch tells of that.
                    if dir.is_dir() {
                        record(lost, rescans, &dir, reason, &format!("{} is listed again", dir.display()));
                    }
                }
                Changes::Paths(changes) => {
                    lost.remove(dir.as_path());
                    for change in changes {
                        file(Kind::Stores, &dir, change, listings, dirty);
                    }
                }
            }
            if watch.running() {
                starting.remove(&dir);
            } else {
                starting.insert(dir);
            }
        }
    }

    /// Watches each directory under the stores' root that a kept listing shows, and no other.
    /// The listings follow the wishes shown, so the watches do too, by what the listings made and
    /// forgot since the last poll: a poll whose listings changed nowhere does nothing here,
    /// however many directories are watched. A watch started here says so at its first take, and
    /// its directory is listed again then, so no change between the listing and the watch is
    /// missed. A watch follows the directory it opened wherever it goes, so a directory that may
    /// now be another (renamed or removed, perhaps made again at its path) is watched anew.
    fn follow_listings(&mut self) {
        let changed = self.listings.take_changed();
        if changed.cleared {
            let stores = &self.stores;
            self.lost.retain(|dir, _| !dir.starts_with(stores) || dir == stores);
            self.dirs.clear();
            self.starting.clear();
            self.unwatched.clear();
        }
        let stores = self.stores.clone();
        let under = |dir: &PathBuf| dir.starts_with(&stores) && *dir != stores;
        for dir in changed.replaced.iter().filter(|dir| under(dir)) {
            self.unwatch(dir);
        }
        let bytes = self.buffer.unwrap_or(DIR_BUFFER);
        for dir in changed.touched.into_iter().filter(under) {
            match (self.listings.lists(&dir), self.dirs.contains_key(&dir)) {
                (true, false) => {
                    crate::base::listing::note_work("watch followed");
                    let watch = Watch::with_buffer(&dir, false, every, bytes).telling(&self.noticed);
                    self.starting.insert(dir.clone());
                    self.dirs.insert(dir, watch);
                }
                (false, true) => {
                    crate::base::listing::note_work("watch followed");
                    self.unwatch(&dir);
                }
                _ => {}
            }
        }
    }

    /// Stops watching `dir`, and forgets why its watch last lost notices or could not start.
    fn unwatch(&mut self, dir: &Path) {
        self.dirs.remove(dir);
        self.starting.remove(dir);
        self.unwatched.remove(dir);
        self.lost.remove(dir);
    }
}

/// The roots whose watches are to start anew, as the home's own watch tells: those whose names
/// were made, removed or renamed, or every one when its notices were lost. Its watch that cannot
/// start is recorded once and tried again after waits that double.
fn roots_anew(home: &mut (PathBuf, Watch, Option<Backoff>), lost: &mut BTreeMap<PathBuf, String>, rescans: &mut Vec<String>) -> Vec<PathBuf> {
    let (dir, watch, down) = home;
    if down.as_mut().is_some_and(|backoff| !backoff.due()) {
        return Vec::new();
    }
    match watch.take() {
        Changes::Started => {
            *down = None;
            Vec::new()
        }
        Changes::Unwatched(reason) => {
            record(lost, rescans, dir, reason, "it is tried again now and then");
            down.get_or_insert_with(Backoff::default);
            Vec::new()
        }
        Changes::Lost(reason) => {
            record(lost, rescans, dir, reason, "the goals, logs and stores are watched anew");
            ROOTS.iter().map(|root| dir.join(root)).collect()
        }
        Changes::Paths(changes) => {
            lost.remove(dir.as_path());
            changes.into_iter().filter(|change| !change.modified).map(|change| dir.join(change.path)).collect()
        }
    }
}

/// Records a loss of notices from the watch of `dir`, once while the same reason lasts.
fn record(lost: &mut BTreeMap<PathBuf, String>, rescans: &mut Vec<String>, dir: &Path, reason: String, then: &str) {
    if lost.get(dir) != Some(&reason) {
        rescans.push(format!("{reason}; {then}"));
        lost.insert(dir.to_path_buf(), reason);
    }
}

/// Whether a notice's name may be a short (8.3) name, which the system may give instead of the
/// long one and which nothing kept is listed by.
fn may_be_short(name: &Path) -> bool {
    name.as_os_str().to_string_lossy().contains('~')
}

/// Files one change in the directory `dir`, which holds what `kind` names, into `dirty`. A change
/// named by what may be a short name cannot be matched, so its directory is listed again: the
/// goals or the logs with the whole home, or the store directory with everything kept under it
/// (AM-2026-12-02-257 (6)).
fn file(kind: Kind, dir: &Path, Change { path, modified }: Change, listings: &mut Listings, dirty: &mut Dirty) {
    if may_be_short(&path) {
        match kind {
            Kind::Goals | Kind::Logs => dirty.all = true,
            Kind::Stores => {
                listings.forget(dir, false);
                dirty.changed.push(dir.to_path_buf());
            }
        }
        return;
    }
    match kind {
        Kind::Goals => {
            if path.extension().is_some_and(|ext| ext == "json") {
                dirty.goals.extend(path.file_stem().and_then(|s| s.to_str()).map(str::to_owned));
            }
        }
        Kind::Logs => {
            let name = path.as_os_str().to_string_lossy();
            let logical = name.strip_suffix(crate::storage::archive::SUFFIX).unwrap_or(&name);
            if logical.ends_with(".jsonl") {
                dirty.logs.insert(dir.join(logical));
            }
        }
        // A store's listings are kept, and only a change to what one shows counts.
        Kind::Stores => {
            let path = dir.join(&path);
            if listings.forget(&path, modified) {
                dirty.changed.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! A notice may name a file by its short (8.3) name, which the system may give instead of
    //! the long one; one that cannot be matched makes its directory listed again rather than
    //! being dropped (AM-2026-12-02-257 (6)).
    use super::*;

    fn by_short_name(name: &str, modified: bool) -> Change {
        Change { path: PathBuf::from(name), modified }
    }

    #[test]
    fn a_goal_noticed_by_its_short_name_has_the_goals_listed_again() {
        let home = tempfile::tempdir().unwrap();
        let mut dirty = Dirty::default();
        file(Kind::Goals, &home.path().join("goals"), by_short_name("S-LONG~1.JSO", true), &mut Listings::default(), &mut dirty);
        assert!(dirty.all, "the goal noticed by its short name was dropped");
    }

    #[test]
    fn a_log_noticed_by_its_short_name_has_the_logs_listed_again() {
        let home = tempfile::tempdir().unwrap();
        let mut dirty = Dirty::default();
        file(Kind::Logs, &home.path().join("logs"), by_short_name("202611~1.JSO", true), &mut Listings::default(), &mut dirty);
        assert!(dirty.all, "the log noticed by its short name was dropped");
    }

    #[test]
    fn a_store_noticed_by_its_short_name_is_listed_again() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("orchestrate/proj");
        let store = project.join("w-1762682400000-a00000");
        std::fs::create_dir_all(&store).unwrap();
        let mut listings = Listings::default();
        listings.of(&project);
        listings.of(&store);
        let mut dirty = Dirty::default();
        file(Kind::Stores, &project, by_short_name("W-1762~1", false), &mut listings, &mut dirty);
        assert!(!listings.listed_under(&project).any(|dir| dir == store), "the store noticed by its short name kept its listing");
        assert!(dirty.changed.contains(&project), "the wishes of the stores under the project are built again: {:?}", dirty.changed);
    }
}
