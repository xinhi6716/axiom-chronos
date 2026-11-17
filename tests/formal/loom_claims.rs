//! loom check of the in-process claims mutex (PB-8). Compiled only with `--cfg loom`, which
//! needs loom 0.7.2 and generator 0.8.11 as dev-dependencies (the release-owned deps commit).
//! Run: RUSTFLAGS="--cfg loom" cargo test --locked --offline --release --test formal_models loom_
//!
//! The claim protocol below mirrors orch::lifecycle::begin_inner and release_claim (the
//! claims mutex, then the store lock, then the on-disk claim). It moves onto the real code
//! once orch-core adds the seam that swaps in loom primitives under cfg(loom).

use loom::sync::{Arc, Mutex};
use loom::thread;
use std::collections::HashMap;

struct Claims {
    active: Mutex<HashMap<String, String>>,
    store: Mutex<Vec<(String, String)>>,
}

impl Claims {
    fn new() -> Self {
        Claims { active: Mutex::new(HashMap::new()), store: Mutex::new(Vec::new()) }
    }

    fn begin(&self, unit: &str, attempt: &str) -> bool {
        let mut active = self.active.lock().unwrap();
        let mut disk = self.store.lock().unwrap();
        if active.contains_key(unit) || disk.iter().any(|(u, _)| u == unit) {
            return false;
        }
        disk.push((unit.into(), attempt.into()));
        active.insert(unit.into(), attempt.into());
        true
    }

    fn release(&self, unit: &str, attempt: &str) {
        let mut active = self.active.lock().unwrap();
        let mut disk = self.store.lock().unwrap();
        if active.get(unit).map(String::as_str) == Some(attempt) {
            active.remove(unit);
            disk.retain(|(u, a)| !(u == unit && a == attempt));
        }
    }

    fn begin_reversed(&self, unit: &str, attempt: &str) -> bool {
        let mut disk = self.store.lock().unwrap();
        let mut active = self.active.lock().unwrap();
        if active.contains_key(unit) || disk.iter().any(|(u, _)| u == unit) {
            return false;
        }
        disk.push((unit.into(), attempt.into()));
        active.insert(unit.into(), attempt.into());
        true
    }
}

#[test]
fn loom_two_threads_claim_one_unit_once() {
    loom::model(|| {
        let claims = Arc::new(Claims::new());
        let other = claims.clone();
        let a = thread::spawn(move || other.begin("u1", "a1"));
        let b = claims.begin("u1", "b1");
        let a = a.join().unwrap();
        assert!(a ^ b, "exactly one of two concurrent claims wins: a={a} b={b}");
        assert_eq!(claims.store.lock().unwrap().len(), 1, "one claim on disk");
    });
}

#[test]
fn loom_release_never_drops_another_attempts_claim() {
    loom::model(|| {
        let claims = Arc::new(Claims::new());
        assert!(claims.begin("u1", "a1"));
        let other = claims.clone();
        let late = thread::spawn(move || other.release("u1", "stale"));
        claims.release("u1", "a1");
        let again = claims.begin("u1", "a2");
        late.join().unwrap();
        assert!(again, "the unit can be claimed again after its own release");
        let disk = claims.store.lock().unwrap();
        assert_eq!(disk.as_slice(), &[("u1".to_string(), "a2".to_string())], "a stale release leaves the new claim");
    });
}

#[test]
#[should_panic]
fn loom_reversed_acquire_deadlocks() {
    loom::model(|| {
        let claims = Arc::new(Claims::new());
        let other = claims.clone();
        let a = thread::spawn(move || other.begin("u1", "a1"));
        let _ = claims.begin_reversed("u2", "b1");
        let _ = a.join().unwrap();
    });
}
