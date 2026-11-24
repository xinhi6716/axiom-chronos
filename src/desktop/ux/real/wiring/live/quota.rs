//! Quota I/O and refresh policy, independent of the UI.
use crate::{
    base::{self, Failure, Res},
    codex::AppServer,
};
use serde_json::Value;
use std::{
    sync::{mpsc::Receiver, Arc, Mutex},
    time::{Duration, Instant},
};

/// Rate limits are read again at least this often.
const REFRESH_SECS: u64 = 180;
/// While runs are active and have changed since the last read, they are read again this often.
const ACTIVE_REFRESH_SECS: u64 = 60;

pub(super) fn pool_snapshot(
    home: &std::path::Path,
    now_ms: i64,
) -> Vec<crate::usage::pools::PoolStatus> {
    crate::usage::pools::status(home, now_ms)
        .unwrap_or_else(|_| crate::desktop::quota::unknown_pools())
}

pub fn publish_pools(statuses: Vec<crate::usage::pools::PoolStatus>, cx: &mut gpui_kit::App) {
    cx.set_global(crate::usage::pools::PoolStrip(statuses));
}

pub(super) trait RateSource: Send + Sync {
    fn read(&self) -> Res<Value>;
    fn generation(&self) -> u64;
    fn events(&self) -> Res<Receiver<Value>>;
}

impl RateSource for AppServer {
    fn read(&self) -> Res<Value> {
        self.read_rate_limits()
    }
    fn generation(&self) -> u64 {
        AppServer::generation(self)
    }
    fn events(&self) -> Res<Receiver<Value>> {
        Ok(self.account_events())
    }
}

#[derive(Default)]
pub(super) struct SharedCodex {
    inner: Mutex<(Option<Arc<AppServer>>, bool)>,
    #[cfg(test)]
    pub(super) resolve_override: Mutex<Option<Res<Vec<String>>>>,
    #[cfg(test)]
    pub(super) on_close: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl SharedCodex {
    pub(super) fn server(&self) -> Res<Arc<AppServer>> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.1 {
            return Err(Failure::new("engine_stopped", "the engine worker stopped"));
        }
        if inner.0.is_none() {
            #[cfg(test)]
            let command = self
                .resolve_override
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| base::resolve_command("AXIOM_CODEX_CMD", "codex"))?;
            #[cfg(not(test))]
            let command = base::resolve_command("AXIOM_CODEX_CMD", "codex")?;
            inner.0 = Some(Arc::new(AppServer::new(command)));
        }
        Ok(inner.0.as_ref().unwrap().clone())
    }

    pub(super) fn close(&self) {
        #[cfg(test)]
        if let Some(hook) = self.on_close.lock().unwrap().as_ref() {
            hook();
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.1 = true;
        if let Some(server) = &inner.0 {
            server.close();
        }
    }

    #[cfg(test)]
    pub(super) fn created(&self) -> bool {
        self.inner.lock().unwrap().0.is_some()
    }
}

impl RateSource for SharedCodex {
    fn read(&self) -> Res<Value> {
        self.server()?.read_rate_limits()
    }
    fn generation(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .as_ref()
            .map_or(0, |s| s.generation())
    }
    fn events(&self) -> Res<Receiver<Value>> {
        Ok(self.server()?.account_events())
    }
}

/// `last` records the start, generation and runs revision of the previous read.
pub(super) fn due(
    now: Instant,
    started: Instant,
    last: Option<(Instant, u64, u64)>,
    generation: u64,
    revision: u64,
    active: bool,
) -> bool {
    match last {
        None => {
            active || now.saturating_duration_since(started) >= Duration::from_secs(REFRESH_SECS)
        }
        Some((at, old_generation, old_revision)) => {
            let elapsed = now.saturating_duration_since(at);
            generation != old_generation
                || elapsed >= Duration::from_secs(REFRESH_SECS)
                || (active
                    && revision != old_revision
                    && elapsed >= Duration::from_secs(ACTIVE_REFRESH_SECS))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_snapshot_reads_home_and_falls_back_on_error() {
        use crate::usage::pools::{self, Pool, Remaining};
        let home = tempfile::tempdir().unwrap();
        pools::charge(
            home.path(),
            "gemini-4-hydrogen-xhigh",
            Some(12_300),
            None,
            "test",
        )
        .unwrap();
        pools::charge(home.path(), "gemini-4-neon-high", Some(275), None, "test").unwrap();
        pools::mark_exhausted(home.path(), Pool::Argon, 10_000, "test").unwrap();
        let statuses = pool_snapshot(home.path(), 1_000);
        assert_eq!(statuses.iter().map(|status| status.pool).collect::<Vec<_>>(), Pool::ALL);
        assert_eq!(statuses[0].used_tokens, Some(12_300));
        assert_eq!(statuses[0].cost_usd, None);
        assert_eq!(statuses[1].used_tokens, Some(0));
        assert_eq!(statuses[1].exhausted_until_ms, Some(10_000));
        assert_eq!(statuses[2].used_tokens, Some(275));
        assert_eq!(statuses[2].exhausted_until_ms, None);
        std::fs::write(home.path().join("usage/pools.jsonl"), "bad json\n").unwrap();
        let statuses = pool_snapshot(home.path(), 1_000);
        assert_eq!(statuses.len(), Pool::ALL.len());
        for (status, pool) in statuses.iter().zip(Pool::ALL) {
            assert_eq!(status.pool, pool);
            assert_eq!(status.used_tokens, None);
            assert_eq!(status.cost_usd, None);
            assert_eq!(status.remaining, Remaining::Unknown);
            assert_eq!(status.exhausted_until_ms, None);
        }
    }

    #[test]
    fn refresh_boundaries() {
        let start = Instant::now();
        let last = Some((start, 1, 2));
        let at = |s| start + Duration::from_secs(s);
        assert!(!due(at(0), start, None, 0, 0, false));
        assert!(due(at(0), start, None, 0, 0, true));
        assert!(!due(at(179), start, None, 0, 0, false));
        assert!(due(at(180), start, None, 0, 0, false));
        assert!(!due(at(59), start, last, 1, 3, true));
        assert!(due(at(60), start, last, 1, 3, true));
        assert!(!due(at(60), start, last, 1, 3, false));
        assert!(!due(at(179), start, last, 1, 2, true));
        assert!(due(at(180), start, last, 1, 2, false));
        assert!(due(at(0), start, last, 2, 2, false));
    }
}
