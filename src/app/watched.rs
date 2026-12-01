//! What the engine's polls keep between them: directory listings, which only a change notice
//! makes stale, so a store nobody writes to is neither listed nor read again (AM-2026-12-02-256
//! (3)). When notices may have been lost, every listing is forgotten and the loss is recorded.
// The desktop engine is the only poller that keeps its listings.
#![cfg_attr(not(feature = "app"), allow(dead_code))]
use crate::base::{
    listing::Listings,
    watch::{Change, Changes, Watch},
};
use std::path::Path;

/// The home's directories whose files make the wishes: their goals, run logs and stores.
const WISH_DIRS: [&str; 3] = ["goals", "logs", "orchestrate"];

pub(super) struct Watched {
    watch: Watch,
    /// Directory listings kept across polls.
    pub(super) listings: Listings,
    /// Why notices were last lost, so a loss that lasts is recorded once.
    lost: Option<String>,
    /// Losses recorded and not yet taken.
    pub(super) rescans: Vec<String>,
}

impl Watched {
    pub(super) fn new(watch: Watch) -> Self {
        Self {
            watch,
            listings: Listings::default(),
            lost: None,
            rescans: Vec::new(),
        }
    }

    /// Takes the notices since the last poll, forgets the listings they make stale, and says
    /// whether any concerns the wishes. A watch that has just started, or notices that may have
    /// been lost, forget every listing: the next poll reads the whole home again.
    pub(super) fn notice(&mut self, home: &Path) -> bool {
        match self.watch.take() {
            Changes::Started => {
                self.listings.clear();
                true
            }
            Changes::Lost(reason) => {
                self.listings.clear();
                if self.lost.as_ref() != Some(&reason) {
                    self.rescans.push(format!("{reason}; every wish is read again"));
                    self.lost = Some(reason);
                }
                true
            }
            Changes::Paths(changes) => {
                self.lost = None;
                let mut wishes = false;
                for Change { path, modified } in changes {
                    let mut parts = path.components().map(|part| part.as_os_str());
                    if !parts.next().is_some_and(|top| WISH_DIRS.iter().any(|dir| top == *dir)) {
                        continue;
                    }
                    // The times of the goals, logs or orchestrate directory changing say nothing
                    // of what they hold, and listing them can bring such a notice.
                    if modified && parts.next().is_none() {
                        continue;
                    }
                    wishes |= self.listings.forget(&home.join(&path), modified);
                }
                wishes
            }
        }
    }
}
