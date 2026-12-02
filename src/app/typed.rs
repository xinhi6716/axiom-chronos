//! The open wishes typed into Claude Code, which only their transcripts show at work
//! (AM-2026-12-02-257 (8)). A transcript is found as the ledger finds it: in the directory
//! Claude Code gives the session's directory, or else in any of its project directories, since
//! Claude Code names the directory after where it was started and a session may move before the
//! wish is typed. One quiet for longer than its session's process may be is measured on a
//! backoff, so wishes left open when their window closed cost the idle polls almost nothing.
// The desktop engine is the only poller that measures transcripts.
#![cfg_attr(not(feature = "app"), allow(dead_code))]
use crate::base::listing::{self as cache, Backoff};
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// A transcript's length and modification time.
pub(super) type Size = (u64, Option<SystemTime>);

/// Where Claude Code keeps its transcripts, and how long a session's process may go quiet and
/// live.
pub(super) struct Transcripts {
    pub(super) projects: PathBuf,
    pub(super) quiet: Duration,
}

/// One typed wish's transcript: where it was found, and what it measured.
#[derive(Default)]
pub(super) struct Typed {
    path: Option<PathBuf>,
    /// The transcript's length and time as last measured; `None` while it has none.
    pub(super) seen: Option<Size>,
    /// While the transcript is quiet, or not found, when it is measured or looked for again.
    backoff: Backoff,
}

impl Typed {
    /// Measures the transcript of `session`, typed in `cwd`, and says whether it changed since it
    /// was last measured. It is measured on every poll while it was written within the time a
    /// session's process may go quiet; one quiet for longer, or not found, is measured or looked
    /// for again after waits that double, up to the longest, a look listing every project
    /// directory at worst.
    pub(super) fn changed(&mut self, transcripts: &Transcripts, session: &str, cwd: &str) -> bool {
        if self.quiet(transcripts.quiet) && !self.backoff.due() {
            return false;
        }
        let now = self.measure(&transcripts.projects, session, cwd);
        if now == self.seen {
            return false;
        }
        self.seen = now;
        self.backoff = Backoff::default();
        true
    }

    /// Whether the transcript is not found, or was last written more than `quiet` ago.
    fn quiet(&self, quiet: Duration) -> bool {
        let written = self.seen.and_then(|(_, at)| at);
        written.is_none_or(|at| at.elapsed().is_ok_and(|elapsed| elapsed > quiet))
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
