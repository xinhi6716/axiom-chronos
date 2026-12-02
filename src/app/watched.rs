//! What the engine's polls keep between them: directory listings, which only a change notice
//! makes stale, so a store nobody writes to is neither listed nor read again (AM-2026-12-02-256
//! (3)). When notices may have been lost, every listing is forgotten and the loss is recorded.
//!
//! The goals, the logs and the stores are watched each on their own, so that what the home holds
//! besides (build caches, the engine's own files) shares no notice buffer with them, and the
//! stores' watch keeps only what a store's listings can show: a writer's worktree inside a store
//! changes nothing the wishes show.
// The desktop engine is the only poller that keeps its listings.
#![cfg_attr(not(feature = "app"), allow(dead_code))]
use super::poller::Dirty;
use crate::base::{
    listing::Listings,
    watch::{Change, Changes, Watch},
};
use std::path::{Path, PathBuf};

/// Whether a change under orchestrate/, given relative to it, can be one a store's listings
/// show: a project or store directory, a store's own files, and those in its reports, astra and
/// briefs directories. A store is orchestrate/<project> or orchestrate/<project>/<wish>.
fn in_a_store(path: &Path) -> bool {
    let parts: Vec<_> = path.components().take(5).collect();
    match parts.len() {
        0..=3 => true,
        4 => ["reports", "astra", "briefs"].iter().any(|dir| parts[2].as_os_str() == *dir),
        _ => false,
    }
}
fn every(_: &Path) -> bool {
    true
}

/// What a watch's root holds.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Goals,
    Logs,
    Stores,
}

pub(super) struct Watched {
    /// The goals', the logs' and the stores' watches, each with its root.
    watches: Vec<(PathBuf, Watch, Kind)>,
    /// Directory listings kept across polls.
    pub(super) listings: Listings,
    /// Why each watch last lost notices, so a loss that lasts is recorded once.
    lost: Vec<Option<String>>,
    /// Losses recorded and not yet taken.
    pub(super) rescans: Vec<String>,
}

impl Watched {
    /// Watches the goals, logs and stores of `home`; `buffer` makes the notice buffers small,
    /// for a test to see them overflow.
    pub(super) fn new(home: &Path, buffer: Option<usize>) -> Self {
        let kinds = [("goals", Kind::Goals, every as fn(&Path) -> bool), ("logs", Kind::Logs, every), ("orchestrate", Kind::Stores, in_a_store)];
        let watches: Vec<(PathBuf, Watch, Kind)> = kinds
            .into_iter()
            .map(|(dir, kind, keep)| {
                let (root, subtree) = (home.join(dir), kind == Kind::Stores);
                let watch = match buffer {
                    Some(bytes) => Watch::with_buffer(&root, subtree, keep, bytes),
                    None => Watch::new(&root, subtree, keep),
                };
                (root, watch, kind)
            })
            .collect();
        Self {
            lost: vec![None; watches.len()],
            watches,
            listings: Listings::default(),
            rescans: Vec::new(),
        }
    }

    /// Takes the notices since the last poll into `dirty`: the goals and the logs they name, and
    /// the paths in the stores whose change forgot a kept listing. A watch that has just started,
    /// or notices that may have been lost, forget every listing and make the next poll read the
    /// whole home again.
    pub(super) fn notice(&mut self, dirty: &mut Dirty) {
        for ((root, watch, kind), lost) in self.watches.iter_mut().zip(&mut self.lost) {
            match watch.take() {
                Changes::Started => {
                    self.listings.clear();
                    dirty.all = true;
                }
                Changes::Lost(reason) => {
                    self.listings.clear();
                    if lost.as_ref() != Some(&reason) {
                        self.rescans.push(format!("{reason}; every wish is read again"));
                        *lost = Some(reason);
                    }
                    dirty.all = true;
                }
                Changes::Paths(changes) => {
                    *lost = None;
                    for Change { path, modified } in changes {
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
                                    dirty.logs.insert(root.join(logical));
                                }
                            }
                            // A store's listings are kept, and only a change to what one shows
                            // counts.
                            Kind::Stores => {
                                let path = root.join(&path);
                                if self.listings.forget(&path, modified) {
                                    dirty.changed.push(path);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
