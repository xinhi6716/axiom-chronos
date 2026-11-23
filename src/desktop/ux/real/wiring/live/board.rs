//! Serial summary work, independent of GPUI.
use crate::{
    base::{Failure, Res},
    board::{self, Cache, Choice, Lang, Model, Request, Summary},
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// How long one summary job may run before it gives up.
const JOB_DEADLINE_SECS: u64 = 60;

pub(super) struct Job {
    pub session: String,
    pub revision: u64,
    pub choice: Choice,
    pub lang: Lang,
    pub store: Option<PathBuf>,
    pub repo: Option<PathBuf>,
    pub events: Vec<String>,
    pub cancel: Arc<AtomicBool>,
}

pub(super) fn execute(
    job: &Job,
    cache: &Mutex<Cache>,
    model: &mut Option<Arc<dyn Model>>,
    build: &dyn Fn() -> Res<Arc<dyn Model>>,
) -> (Res<Summary>, bool) {
    let deadline = Instant::now() + Duration::from_secs(JOB_DEADLINE_SECS);
    if job.cancel.load(Ordering::Acquire) {
        return (Err(Failure::new("cancelled", "request cancelled")), false);
    }
    let digest = match (&job.store, &job.repo) {
        (Some(store), Some(repo)) => match crate::orch::digest(store, repo, None) {
            Ok(digest) => digest,
            Err(error) => return (Err(error), false),
        },
        _ => String::new(),
    };
    if job.cancel.load(Ordering::Acquire) {
        return (Err(Failure::new("cancelled", "request cancelled")), false);
    }
    let request = Request::new(&job.session, job.lang, &digest, &job.events);
    let key = request.key(job.choice);
    if let Some(summary) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        return (Ok(summary), false);
    }
    if job.cancel.load(Ordering::Acquire) {
        return (Err(Failure::new("cancelled", "request cancelled")), false);
    }
    if model.is_none() {
        match build() {
            Ok(built) => *model = Some(built),
            Err(e) => return (Err(e), false),
        }
    }
    let result = board::summarize(
        model.as_ref().unwrap().as_ref(),
        job.choice,
        &request,
        deadline,
        &job.cancel,
    );
    if let Ok(summary) = &result {
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .put(key, summary.clone());
    }
    (result, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct Fake(AtomicUsize);
    impl Model for Fake {
        fn luna(&self, _: &str, _: Instant, _: &AtomicBool) -> Res<(String, board::TokenUse)> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok((
                "RECENT: work\nNEXT: unknown".into(),
                board::TokenUse::default(),
            ))
        }
        fn haiku(&self, _: &str, _: Instant, _: &AtomicBool) -> Res<(String, board::TokenUse)> {
            panic!("unexpected haiku")
        }
    }

    #[test]
    fn cancelled_job_never_builds_a_model() {
        let mut model = None;
        let cache = Mutex::new(Cache::new());
        let job = Job {
            session: "a".into(),
            revision: 1,
            choice: Choice::Luna,
            lang: Lang::En,
            store: None,
            repo: None,
            events: vec![],
            cancel: Arc::new(AtomicBool::new(true)),
        };
        let (result, called) = execute(&job, &cache, &mut model, &|| panic!("must not build"));
        assert_eq!(result.unwrap_err().kind, "cancelled");
        assert!(!called);
    }

    #[test]
    fn execute_caches_bounded_request_without_calling_the_model_again() {
        let fake = Arc::new(Fake::default());
        let mut model: Option<Arc<dyn Model>> = Some(fake.clone());
        let cache = Mutex::new(Cache::new());
        let build = || -> Res<Arc<dyn Model>> { panic!("model already provided") };
        let job = Job {
            session: "a".into(),
            revision: 1,
            choice: Choice::Luna,
            lang: Lang::En,
            store: None,
            repo: None,
            events: vec!["event".into()],
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (first, called) = execute(&job, &cache, &mut model, &build);
        assert!(called);
        let (second, called) = execute(&job, &cache, &mut model, &build);
        assert!(!called);
        assert_eq!(first.unwrap(), second.unwrap());
        assert_eq!(fake.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_corrupt_store_digest_does_not_call_or_fill_the_summary_cache() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("units.tsv"), "broken unit header\n").unwrap();
        let expected = crate::orch::digest(dir.path(), dir.path(), None).unwrap_err();
        let fake = Arc::new(Fake::default());
        let mut model: Option<Arc<dyn Model>> = None;
        let cache = Mutex::new(Cache::new());
        let job = Job {
            session: "broken".into(),
            revision: 1,
            choice: Choice::Luna,
            lang: Lang::En,
            store: Some(dir.path().into()),
            repo: Some(dir.path().into()),
            events: vec![],
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (result, called) = execute(&job, &cache, &mut model, &|| Ok(fake.clone()));
        let empty_key = Request::new(&job.session, job.lang, "", &job.events).key(job.choice);
        assert_eq!(
            (result.err(), called, model.is_some(), fake.0.load(Ordering::SeqCst),
             cache.lock().unwrap().get(empty_key).is_some()),
            (Some(expected), false, false, 0, false),
            "a corrupt units.tsv must return the digest error without building, calling or caching a model"
        );
    }
}
