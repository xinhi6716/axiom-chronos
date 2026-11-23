use std::{
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    thread,
    time::Duration,
};

pub struct WindowWatch {
    stop: Arc<AtomicBool>,
    violations: Arc<Mutex<Vec<String>>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl WindowWatch {
    pub(super) fn polling(mut poll: impl FnMut() -> Vec<String> + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let violations = Arc::new(Mutex::new(Vec::new()));
        let worker_stop = Arc::clone(&stop);
        let worker_violations = Arc::clone(&violations);
        let worker = thread::spawn(move || {
            loop {
                let stopping = worker_stop.load(Ordering::Acquire);
                let errors = poll();
                {
                    let mut seen = worker_violations.lock().unwrap();
                    for error in errors {
                        if !seen.contains(&error) {
                            seen.push(error);
                        }
                    }
                }
                if stopping {
                    break;
                }
                thread::park_timeout(Duration::from_millis(10));
            }
        });
        Self {
            stop,
            violations,
            worker: Some(worker),
        }
    }
    pub fn check(&self) -> Result<(), String> {
        if self.worker.as_ref().is_some_and(thread::JoinHandle::is_finished) {
            return Err("window watch exited before shutdown".into());
        }
        let violations = self.violations.lock().unwrap_or_else(|e| e.into_inner());
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations.join("\n"))
        }
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            if worker.join().is_err() {
                self.violations
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push("window watch panicked".into());
            }
        }
        self.check()
    }
}
impl Drop for WindowWatch {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::geometry::{window_violations, Monitor, Place, WinInfo};
    use std::{sync::{atomic::AtomicUsize, mpsc}, time::Instant};

    #[test]
    fn window_watch_retains_late_windows_and_final_snapshot() {
        let stage = Arc::new(AtomicUsize::new(0));
        let worker_stage = Arc::clone(&stage);
        let (sent, received) = mpsc::channel();
        let test_thread = thread::current().id();
        let mut watch = WindowWatch::polling(move || {
            let stage = worker_stage.load(Ordering::Acquire);
            let monitors = [Monitor {
                rect: (0, 0, 1000, 800), primary: true,
                hz: 60, dpi: 96, device: "synthetic primary".into(),
            }, Monitor {
                rect: (-1000, 0, 0, 800), primary: false,
                hz: 60, dpi: 96, device: "synthetic secondary".into(),
            }];
            let windows = match stage {
                1 => vec![WinInfo { hwnd: 4usize as _, pid: 101,
                    rect: (10, 10, 50, 50), visible: true }],
                3 => vec![WinInfo { hwnd: 5usize as _, pid: 101,
                    rect: (-500, 10, -400, 50), visible: true }],
                _ => vec![WinInfo { hwnd: 6usize as _, pid: 202,
                    rect: (10, 10, 50, 50), visible: true },
                    WinInfo { hwnd: 7usize as _, pid: 101,
                    rect: (10, 10, 50, 50), visible: false }],
            };
            let violations = window_violations(&windows, &monitors, Place::Offscreen,
                if stage == 3 { 101 } else { 202 }, 101);
            sent.send((stage, thread::current().id())).unwrap();
            violations
        });
        assert!(watch.check().is_ok(), "watch must start successfully");
        let observed = |wanted| {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let (stage, id) = received.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("the watch must keep polling without an app launch");
                assert_ne!(id, test_thread, "poll on the worker thread");
                if stage == wanted { break; }
            }
        };
        observed(0);
        assert!(watch.check().is_ok());
        stage.store(1, Ordering::Release);
        observed(1);
        stage.store(2, Ordering::Release);
        observed(2);
        assert!(watch.check().is_err(), "a vanished late window must remain recorded");
        stage.store(3, Ordering::Release);
        let error = watch.finish().unwrap_err();
        assert_eq!(error.lines().count(), 4, "deduplicate repeats, retain both HWNDs and foreground: {error}");
        for message in ["primary", "offscreen", "foreground", "0x4", "0x5"] {
            assert!(error.contains(message), "missing {message}: {error}");
        }
        assert!(watch.worker.is_none(), "finish must join the worker");
        assert_eq!(watch.finish(), Err(error), "finish must retain the failure");
    }

    #[test]
    fn window_watch_reports_worker_panics() {
        let mut watch = WindowWatch::polling(|| panic!("synthetic sampler panic"));
        assert!(watch.finish().unwrap_err().contains("window watch panicked"));
        assert!(watch.worker.is_none());
    }

    #[test]
    fn window_watch_finish_during_poll_takes_final_snapshot() {
        let (entered, waiting) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let mut first = true;
        let mut watch = WindowWatch::polling(move || {
            if first {
                first = false;
                entered.send(()).unwrap();
                blocked.recv().unwrap();
                Vec::new()
            } else {
                vec!["late window observed during shutdown".into()]
            }
        });
        assert!(watch.check().is_ok(), "watch must start successfully");
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let stop = Arc::clone(&watch.stop);
        let finishing = thread::spawn(move || watch.finish());
        let deadline = Instant::now() + Duration::from_secs(2);
        while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::yield_now();
        }
        let stopped_during_poll = stop.load(Ordering::Acquire);
        release.send(()).unwrap();
        let result = finishing.join().unwrap();
        assert!(stopped_during_poll);
        assert_eq!(result.unwrap_err(), "late window observed during shutdown");
    }
}
