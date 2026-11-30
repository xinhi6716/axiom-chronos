use super::{fixtures, isolation, parse, session_feed};
use crate::{perf_support::{retention, setup}, release_support};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

pub(super) fn release_executable() -> PathBuf {
    let exe = std::env::var_os("AXIOM_PERF_EXE").map(PathBuf::from);
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    setup::measured_executable(&release_support::repo(), exe.as_deref(), target.as_deref())
        .unwrap_or_else(|e| panic!("{e}"))
}

pub(super) fn archive_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("AXIOM_PERF_LOG_DIR").expect("run through the F3 script"))
}

pub(super) struct App {
    pub(super) launched: isolation::Launched,
    watch: isolation::WindowWatch,
    home: PathBuf,
    start: u64,
    pub(super) log: PathBuf,
    archive: PathBuf,
    name: String,
    target: String,
    finished: bool,
    verified: bool,
}
impl App {
    pub(super) fn start(exe: &Path, home: &Path, target: &str, name: &str) -> Self {
        for key in ["AXIOM_CODEX_CMD", "AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD"] {
            assert_eq!(
                std::env::var(key).as_deref(),
                Ok("[]"),
                "{name}: real model commands must be disabled"
            );
        }
        let archive = archive_dir();
        let logs = archive.join("raw/final/logs");
        fs::create_dir_all(&logs).expect("create app log archive");
        let log = home.join(format!("{name}.jsonl"));
        let log_arg = log.to_str().expect("perf log path is not UTF-8");
        let fixture_id = match target {
            "chat" => Some(fixtures::CHAT_THREAD),
            "session" => Some(session_feed::SESSION_ID),
            _ => None,
        };
        if let Some(id) = fixture_id {
            let fixture = serde_json::json!({"source":target,"id":id});
            fs::write(log.with_extension("target"), fixture.to_string())
                .expect("write isolated target selection");
        }
        assert!(
            isolation::try_monitors()
                .expect("read monitor layout")
                .iter()
                .any(|m| !m.primary),
            "{name}: F3 requires a secondary monitor"
        );
        let (launched, start, watch) = isolation::launch_watched(
            exe,
            home,
            &["--target", target, "--state", "live", "--perf-log", log_arg],
            Stdio::inherit(),
            &archive.join("app-pids.jsonl"),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let app = Self {
            launched,
            watch,
            start,
            home: home.into(),
            log,
            archive: logs.join(format!("{name}.jsonl")),
            name: name.into(),
            target: target.into(),
            finished: false,
            verified: false,
        };
        assert_eq!(
            app.launched.place,
            isolation::Place::Secondary,
            "{name}: secondary monitor required"
        );
        app
    }

    pub(super) fn check(&mut self) {
        setup::check_watch(&self.name, || self.watch.check()).unwrap_or_else(|e| panic!("{e}"));
        assert!(
            self.launched
                .child
                .try_wait()
                .expect("check app process")
                .is_none(),
            "{}: app exited",
            self.name
        );
    }

    pub(super) fn ready(&mut self, needs_interactive: bool) -> (u64, isolation::Shown, Instant) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut next_click = Instant::now();
        let mut interactive = None;
        let role = axiom::desktop::targets::place::WindowRole::for_target(Some(&self.target));
        loop {
            self.check();
            if let Ok(window) = isolation::target_window(self.launched.child.id(), role) {
                let shown = isolation::shown(&self.launched, window)
                    .unwrap_or_else(|e| panic!("{}: {e}", self.name));
                let text = match fs::read_to_string(&self.log) {
                    Ok(text) => text,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(e) => panic!("{}: read perf log: {e}", self.name),
                };
                if let Some(t) = parse(&text, false).expect("parse app perf log").interactive {
                    interactive.get_or_insert_with(|| (t, Instant::now()));
                }
                if needs_interactive && interactive.is_none() && Instant::now() >= next_click {
                    isolation::input::post_click(window, (100, 100)).expect("post click");
                    next_click = Instant::now() + Duration::from_millis(200);
                }
                if setup::ready(&text) && (!needs_interactive || interactive.is_some()) {
                    self.verify()
                        .unwrap_or_else(|e| panic!("{}: {e}", self.name));
                    self.check();
                    let (stamp, seen) = interactive.unwrap_or_else(|| (0, Instant::now()));
                    return (stamp, shown, seen);
                }
            }
            assert!(
                Instant::now() < deadline,
                "{}: missing first_frame then content_ready or requested interactive record",
                self.name
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn verify(&mut self) -> Result<(), String> {
        if !self.verified {
            self.verified = true;
            self.launched.verify_build()?;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        self.finished = true;
        let verified = self.verify();
        let pid = self.launched.child.id();
        let stopped = isolation::stop_instance(pid, self.start, &self.home);
        let watch = setup::check_watch(&self.name, || self.watch.finish());
        let archived = fs::copy(&self.log, &self.archive)
            .map_err(|e| format!("{}: archive app perf log: {e}", self.name));
        let drops = (|| {
            let path = self.archive.with_extension("drops");
            fs::copy(self.log.with_extension("drops"), &path)
                .map_err(|e| format!("{}: archive perf drop count: {e}", self.name))?;
            let count = retention::drop_count(&fs::read(path).map_err(|e| e.to_string())?)
                .ok_or_else(|| format!("{}: invalid perf drop count", self.name))?;
            if count > 0 {
                return Err(format!("void: {} dropped {count} perf records; rerun F3", self.name));
            }
            Ok(())
        })();
        drops.and(verified).and(stopped).and(watch).and(archived.map(|_| ()))
    }

    pub(super) fn finish(mut self) {
        self.close().unwrap_or_else(|e| panic!("{e}"));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if !self.finished {
            if let Err(error) = self.close() {
                eprintln!("{}: {error}", self.name);
            }
        }
    }
}
