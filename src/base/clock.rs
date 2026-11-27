use super::{events, locks, Failure, Res};
use std::{
    cell::RefCell,
    fs,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicI64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) fn system_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

pub(crate) fn wall_ms() -> i64 {
    observe_wall(system_ms())
}

fn observe_wall(now: i64) -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    LAST.fetch_max(now, Ordering::Relaxed).max(now)
}

fn io_failure(e: io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

pub(crate) fn now_ms(store: Option<&Path>) -> Res<i64> {
    let sampled = wall_ms();
    match store {
        Some(store) => issue(store, sampled),
        None => Ok(sampled),
    }
}

fn evidence_max(store: &Path) -> io::Result<i64> {
    let entries = match fs::read_dir(store.join("reports")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut latest = 0;
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().as_encoded_bytes();
        let reader: Box<dyn Read> = if name.ends_with(b".evidence.tsv") {
            Box::new(fs::File::open(&path)?)
        } else if name.ends_with(b".evidence.tsv.gz") {
            Box::new(flate2::read::GzDecoder::new(fs::File::open(&path)?))
        } else {
            continue;
        };
        for line in BufReader::new(reader).lines() {
            if let Some((_, ts)) = line?.rsplit_once('\t') {
                if let Some(ms) = super::parse_timestamp(ts) {
                    latest = latest.max(ms);
                }
            }
        }
    }
    Ok(latest)
}

thread_local! {
    static SEEDED_STORE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub(crate) fn issue(store: &Path, sampled_ms: i64) -> Res<i64> {
    issue_with_history(store, sampled_ms, None)
}

pub(super) fn event_ms_locked(store: &Path, history: &[events::Event]) -> Res<i64> {
    issue_with_history(store, wall_ms(), Some(history))
}

pub(crate) fn read_floor(store: &Path) -> Res<Option<i64>> {
    match fs::read_to_string(store.join("timestamp.ms")) {
        Ok(text) => text.trim().parse::<i64>().map(Some)
            .map_err(|_| Failure::new("invalid_argument", "invalid store timestamp.ms")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_failure(e)),
    }
}

/// Issued times include samples not yet written to a receipt.
fn issue_with_history(
    store: &Path,
    sampled_ms: i64,
    history: Option<&[events::Event]>,
) -> Res<i64> {
    let _lock = locks::file(
        &store.join("timestamp.lock"),
        locks::Rank::Clock,
        "issue store timestamp",
        locks::Rank::Clock.deadline(),
    )?;
    let path = store.join("timestamp.ms");
    let previous = read_floor(store)?;
    let cold = previous.is_none() || SEEDED_STORE.with(|s| s.borrow().as_deref() != Some(store));
    let mut ms = sampled_ms.max(previous.unwrap_or(0));
    let persisted;
    let events = if cold && history.is_none() {
        persisted = events::read_events(store, 0)?;
        &persisted
    } else {
        history.unwrap_or_default()
    };
    if let Some(latest) = events.iter().map(|e| e.ts_ms).max() {
        ms = ms.max(latest);
    }
    if cold {
        ms = ms.max(evidence_max(store).map_err(io_failure)?);
    }
    if Some(ms) != previous {
        super::atomic_write(&path, ms.to_string().as_bytes()).map_err(io_failure)?;
    }
    if cold {
        SEEDED_STORE.with(|s| *s.borrow_mut() = Some(store.to_owned()));
    }
    Ok(ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::proc::cmd;
    use std::{fs, sync::Barrier, thread};

    #[test]
    fn heartbeat_times_respect_archived_evidence_after_restart() {
        use std::io::Write;
        let store = tempfile::tempdir().unwrap();
        let reports = store.path().join("reports");
        fs::create_dir(&reports).unwrap();
        let file = fs::File::create(reports.join("u.evidence.tsv.gz")).unwrap();
        let mut archive = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        writeln!(
            archive,
            "kind\tcommand\texit_code\tcommit\tts\nreview\tr\t0\tc\t2100-01-01T00:00:00.000Z"
        )
        .unwrap();
        archive.finish().unwrap();
        let event = events::heartbeat(store.path()).unwrap();
        let floor = 4_102_444_800_000;
        assert!(
            event.ts_ms >= floor,
            "event missed the archived evidence floor"
        );
        let emitted =
            super::super::parse_timestamp(event.data["emitted_at"].as_str().unwrap()).unwrap();
        assert!(
            emitted >= floor && emitted <= event.ts_ms,
            "heartbeat emission {emitted} is outside the store clock [{floor}, {}]",
            event.ts_ms
        );
    }

    #[test]
    fn store_samples_honor_wall_time_already_issued_to_evidence() {
        const CHILD: &str = "AXIOM_TEST_CLOCK_ROLLBACK_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let current = thread::current();
            let output = cmd(std::env::current_exe().unwrap())
                .args(["--exact", current.name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let store = tempfile::tempdir().unwrap();
        let prior = observe_wall(4_102_444_800_000);
        let evidence = super::super::now_iso();
        assert_eq!(super::super::parse_timestamp(&evidence), Some(prior));
        let claim = events::append_event(
            store.path(),
            events::MODULE_CLAIMED,
            Some("C"),
            None,
            serde_json::Value::Null,
        )
        .unwrap();
        assert!(
            claim.ts_ms >= prior,
            "claim {} precedes the issued evidence sample {prior}",
            claim.ts_ms
        );
        let other = tempfile::tempdir().unwrap();
        assert!(
            now_ms(Some(other.path())).unwrap() >= prior,
            "run clock lost the issued wall sample"
        );
    }

    #[test]
    fn concurrent_issuers_share_the_floor_and_forward_samples_are_exact() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path();
        assert_eq!(
            issue(store, 10).unwrap(),
            10,
            "first forward sample changed"
        );
        let ready = Barrier::new(2);
        thread::scope(|scope| {
            for sample in [20, 30] {
                let ready = &ready;
                scope.spawn(move || {
                    ready.wait();
                    let issued = issue(store, sample);
                    ready.wait();
                    assert!(issued.unwrap() >= sample);
                    assert_eq!(
                        issue(store, 15).unwrap(),
                        30,
                        "concurrent issuers lost the maximum"
                    );
                });
            }
        });
        assert_eq!(
            issue(store, 30).unwrap(),
            30,
            "equal samples must stay equal"
        );
        assert_eq!(
            issue(store, 41).unwrap(),
            41,
            "later forward sample changed"
        );
        let other = tempfile::tempdir().unwrap();
        assert_eq!(
            issue(other.path(), 12).unwrap(),
            12,
            "an independent store inherited another clock"
        );
    }

    #[test]
    fn restart_seeds_from_evidence_and_retains_unrecorded_samples_across_processes() {
        const STORE: &str = "AXIOM_TEST_RESTART_CLOCK_STORE";
        if let Some(path) = std::env::var_os(STORE) {
            let store = Path::new(&path);
            assert_eq!(
                issue(store, 10).unwrap(),
                80,
                "restart lost the previous issuer's time"
            );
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
        assert_eq!(
            issue(store, 10).unwrap(),
            60,
            "cold clock missed the latest persisted evidence"
        );
        assert_eq!(issue(store, 80).unwrap(), 80);
        let result = cmd(std::env::current_exe().unwrap())
            .args(["--exact", "base::clock::tests::restart_seeds_from_evidence_and_retains_unrecorded_samples_across_processes", "--nocapture"])
            .env(STORE, store)
            .output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            issue(store, 70).unwrap(),
            93,
            "parent missed the peer's later issue"
        );
    }
}

#[cfg(unix)]
pub fn local_offset_secs(unix_secs: i64) -> i32 {
    let t = unix_secs as libc::time_t;
    let mut result = std::mem::MaybeUninit::<libc::tm>::uninit();
    unsafe {
        if libc::localtime_r(&t, result.as_mut_ptr()).is_null() {
            0
        } else {
            (*result.as_ptr()).tm_gmtoff as i32
        }
    }
}
#[cfg(windows)]
pub fn local_offset_secs(unix_secs: i64) -> i32 {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        },
    };
    let Some(ticks) = unix_secs
        .checked_add(11644473600)
        .and_then(|v| v.checked_mul(10000000))
        .and_then(|v| u64::try_from(v).ok())
    else {
        return 0;
    };
    unsafe {
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        let mut local_file: FILETIME = std::mem::zeroed();
        if FileTimeToSystemTime(&file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
            || SystemTimeToFileTime(&local, &mut local_file) == 0
        {
            return 0;
        }
        let local_ticks =
            (u64::from(local_file.dwHighDateTime) << 32) | u64::from(local_file.dwLowDateTime);
        ((i128::from(local_ticks) - i128::from(ticks)) / 10000000) as i32
    }
}
