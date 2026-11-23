use serde_json::Value;
use std::{
    fs, thread,
    time::{Duration, Instant},
};

pub fn capture_when_ready<T>(
    log_path: &str,
    deadline: Instant,
    check: impl FnMut() -> Result<(), String>,
    snapshot: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    wait_ready_checked(log_path, deadline, check)?;
    snapshot()
}

pub fn wait_ready(log_text_or_path: &str, deadline: Instant) -> Result<(), String> {
    wait_ready_checked(log_text_or_path, deadline, || Ok(()))
}

pub fn wait_ready_checked(
    log_text_or_path: &str,
    deadline: Instant,
    check: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    wait_ready_with_clock(log_text_or_path, deadline, check, Instant::now, thread::sleep)
}

pub fn wait_ready_with_clock(
    log_text_or_path: &str,
    deadline: Instant,
    mut check: impl FnMut() -> Result<(), String>,
    now: impl Fn() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<(), String> {
    loop {
        check()?;
        if now() >= deadline {
            return Err("content_ready timed out".into());
        }
        let log =
            fs::read_to_string(log_text_or_path).unwrap_or_else(|_| log_text_or_path.to_owned());
        let mut first_frame = false;
        for line in log.lines() {
            if now() >= deadline {
                return Err("content_ready timed out".into());
            }
            let Ok(record) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            match record["t"].as_str() {
                Some("first_frame") => first_frame = true,
                Some("content_ready") if first_frame => return Ok(()),
                _ => {}
            }
        }
        sleep(Duration::from_millis(10).min(deadline.saturating_duration_since(now())));
    }
}
