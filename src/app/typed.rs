//! The open wishes typed into Claude Code, which only their transcripts show at work
//! (AM-2026-12-02-257 (8)). A transcript is found as the ledger finds it: in the directory
//! Claude Code gives the session's directory, or else in any of its project directories, since
//! Claude Code names the directory after where it was started and a session may move before the
//! wish is typed.
// The desktop engine is the only poller that measures transcripts.
#![cfg_attr(not(feature = "app"), allow(dead_code))]
use crate::base::listing::{self as cache, Backoff};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A transcript's length and modification time.
pub(super) type Size = (u64, Option<SystemTime>);

/// One typed wish's transcript: where it was found, and what it measured.
#[derive(Default)]
pub(super) struct Typed {
    path: Option<PathBuf>,
    /// The transcript's length and time as last measured; `None` while it has none.
    pub(super) seen: Option<Size>,
    /// While the transcript is not found, when it is looked for again.
    search: Backoff,
}

impl Typed {
    /// Measures the transcript of `session`, typed in `cwd`, under Claude Code's `projects`
    /// directory, and says whether it changed since it was last measured. One not found is looked
    /// for again after waits that double, as a look may list every project directory.
    pub(super) fn changed(&mut self, projects: &Path, session: &str, cwd: &str) -> bool {
        if self.path.is_none() && !self.search.due() {
            return false;
        }
        let now = self.measure(projects, session, cwd);
        if now == self.seen {
            return false;
        }
        self.seen = now;
        true
    }

    /// The transcript's length and time now, where it was found, or found again.
    fn measure(&mut self, projects: &Path, session: &str, cwd: &str) -> Option<Size> {
        let size = |meta: std::fs::Metadata| (meta.len(), meta.modified().ok());
        if let Some(path) = &self.path {
            cache::note_stat();
            if let Ok(meta) = std::fs::metadata(path) {
                return Some(size(meta));
            }
        }
        cache::note_stat();
        self.path = crate::usage::find_transcript(projects, session, Some(cwd)).ok().flatten();
        let path = self.path.as_ref()?;
        cache::note_stat();
        std::fs::metadata(path).ok().map(size)
    }
}
