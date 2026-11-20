use super::Res;
use std::path::Path;

pub(crate) fn issue(_store: &Path, sampled_ms: i64) -> Res<i64> {
    Ok(sampled_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command, sync::Barrier, thread};

    #[test]
    fn concurrent_issuers_share_the_floor_and_forward_samples_are_exact() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        assert_eq!(issue(store, 10).unwrap(), 10, "first forward sample changed");
        let ready = Barrier::new(2);
        thread::scope(|scope| {
            for sample in [20, 30] {
                let ready = &ready;
                scope.spawn(move || {
                    ready.wait();
                    assert!(issue(store, sample).unwrap() >= sample);
                    ready.wait();
                    assert_eq!(issue(store, 15).unwrap(), 30, "concurrent issuers lost the maximum");
                });
            }
        });
        assert_eq!(issue(store, 30).unwrap(), 30, "equal samples must stay equal");
        assert_eq!(issue(store, 41).unwrap(), 41, "later forward sample changed");
    }

    #[test]
    fn restart_seeds_from_evidence_and_retains_unrecorded_samples_across_processes() {
        const STORE: &str = "AXIOM_TEST_RESTART_CLOCK_STORE";
        if let Some(path) = std::env::var_os(STORE) {
            let store = Path::new(&path);
            assert_eq!(issue(store, 10).unwrap(), 80, "restart lost the previous issuer's time");
            assert_eq!(issue(store, 93).unwrap(), 93);
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        let reports = store.join("reports");
        fs::create_dir(&reports).unwrap();
        fs::write(
            reports.join("u.evidence.tsv"),
            "kind\tcommand\texit_code\tcommit\tts\nreview\tr\t0\tc\t1970-01-01T00:00:00.060Z\nverify\tv\t0\tc\t1970-01-01T00:00:00.040Z\n",
        ).unwrap();
        assert_eq!(issue(store, 10).unwrap(), 60, "cold clock missed the latest persisted evidence");
        assert_eq!(issue(store, 80).unwrap(), 80);
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "base::clock::tests::restart_seeds_from_evidence_and_retains_unrecorded_samples_across_processes", "--nocapture"])
            .env(STORE, store)
            .output().unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        assert_eq!(issue(store, 70).unwrap(), 93, "parent missed the peer's later issue");
    }
}
