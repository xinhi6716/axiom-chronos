mod common;
use axiom::codex::{AppServer, RunRequest};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    ops::{Deref, DerefMut},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

// On Unix a child spawned by one test briefly holds a duplicate of another test's slot lock
// (flock follows the open file description until exec), so tests that assert an immediate
// release must not overlap with tests that spawn. Production only sees a momentary overcount.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

const PROGRESS_TIMEOUT: Duration = Duration::from_secs(120);

#[track_caller]
fn until(mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + PROGRESS_TIMEOUT;
    while !condition() {
        assert!(Instant::now() < end, "child did not make progress");
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn queued(home: &Path, id: &str) {
    // AppServer construction is not evidence that run_cancellable has captured cancellation
    // or tried the locks. This marker comes from acquire's existing full-pool progress event.
    until(|| home.join(format!("{id}.queued")).exists());
}
fn locked(home: &Path) -> File {
    fs::create_dir_all(home.join("codex-slots")).unwrap();
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("codex-slots/0.lock"))
        .unwrap();
    f.lock().unwrap();
    f
}
struct ChildGuard(Child);

impl Deref for ChildGuard {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}
impl DerefMut for ChildGuard {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        axiom::base::proc::kill_tree(&mut self.0);
    }
}

fn child(home: &Path, id: &str, cap: &str, action: &str) -> ChildGuard {
    child_with_stdout(home, id, cap, action, Stdio::null())
}
fn child_with_stdout(home: &Path, id: &str, cap: &str, action: &str, stdout: Stdio) -> ChildGuard {
    let ambient = home.join("ambient");
    ChildGuard(
        axiom::base::proc::spawn_group(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "slot_child", "--nocapture"])
                .env("SLOT_TEST_HOME", home)
                .env("SLOT_TEST_ID", id)
                .env("SLOT_TEST_ACTION", action)
                .env_remove("AXIOM_DATA_HOME")
                .env("AXIOM_HOME", if action == "explicit" { &ambient } else { home })
                .env("AXIOM_CODEX_MAX_PARALLEL", cap)
                .env("FAKE_CODEX_LOG", home.join(format!("{id}.log")))
                .stdout(stdout)
                .stderr(Stdio::null()),
        )
        .unwrap(),
    )
}
fn result(home: &Path, id: &str, c: &mut Child) -> Value {
    until(|| c.try_wait().unwrap().is_some());
    assert!(
        c.try_wait().unwrap().unwrap().success(),
        "slot child {id} failed"
    );
    serde_json::from_slice(&fs::read(home.join(format!("{id}.json"))).unwrap()).unwrap()
}
fn turns(home: &Path, id: &str) -> usize {
    fs::read_to_string(home.join(format!("{id}.log")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["method"] == "turn/start")
        .count()
}

#[test]
fn slot_child() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(home) = std::env::var_os("SLOT_TEST_HOME") else {
        return;
    };
    let home = Path::new(&home);
    let id = std::env::var("SLOT_TEST_ID").unwrap();
    let action = std::env::var("SLOT_TEST_ACTION").unwrap();
    if action == "success" {
        return;
    }
    if action == "spawner" {
        let descendant_id = format!("{id}-descendant");
        let descendant = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "slot_child", "--nocapture"])
            .env("SLOT_TEST_ID", &descendant_id)
            .env("SLOT_TEST_ACTION", "holder")
            .spawn()
            .unwrap();
        fs::write(home.join(format!("{id}.pid")), descendant.id().to_string()).unwrap();
        until(|| home.join(format!("{descendant_id}.ready")).exists());
        fs::write(home.join(format!("{id}.ready")), "").unwrap();
        loop {
            std::thread::park();
        }
    }
    if action == "holder" {
        let _lock = locked(home);
        fs::write(home.join(format!("{id}.ready")), "").unwrap();
        loop {
            // The parent deliberately kills this process to test OS lock recovery.
            std::thread::park();
        }
    }
    let active = action == "active";
    let command = if active {
        common::fake_codex(&[&format!(
            "--fake-interrupt-gate={}",
            home.join(format!("{id}.complete")).display()
        )])
    } else {
        common::fake_codex(&[])
    };
    let server = AppServer::new(command);
    let server = Arc::new(if action == "explicit" { server.with_slots_home(home.into()) } else { server });
    // Only the timeout test intentionally has a short call deadline; other calls must
    // survive both the 15-second full-pool progress interval and busy-machine startup.
    let timeout_s = if action == "timeout" { 1 } else { 120 };
    let waiting = home.join(format!("{id}.queued"));
    let progress = axiom::base::progress::Progress::new(Value::Null, move |event| {
        if event["params"]["message"] == "waiting for a Codex slot" {
            fs::write(&waiting, "").unwrap();
        }
    });
    let stop = Arc::new(AtomicBool::new(false));
    if action == "cancel" || action == "close" || action == "active" || action == "stop" {
        let s = server.clone();
        let stop = stop.clone();
        let signal = home.join(format!("{id}.signal"));
        std::thread::spawn(move || {
            until(|| signal.exists());
            if action == "close" {
                s.close();
            } else if action == "stop" {
                stop.store(true, Ordering::Release);
            } else {
                s.cancel_all();
            }
        });
    }
    let req = RunRequest {
        brief: if active { "HANG" } else { "ok" }.into(),
        cwd: home.to_string_lossy().into_owned(),
        model: "gpt-6.1-terra".into(),
        sandbox: "read-only".into(),
        effort: None,
        output_schema: None,
        developer_instructions: None,
        timeout_s,
        lean: false,
        keep_plugins: vec![],
        web_search: false,
    };
    let r = match axiom::base::progress::scope(Some(progress), || {
        server.run_cancellable(&req, None, Some(&stop))
    }) {
        Ok(v) => v,
        Err(e) => json!({"error":e.to_json()}),
    };
    fs::write(home.join(format!("{id}.json")), r.to_string()).unwrap();
}

#[test]
fn explicit_slot_home_supplies_runtime_settings() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = common::temp();
    let home = dir.path();
    axiom::codex::slots::save_runtime(home, &axiom::codex::slots::Runtime {
        codex_max_parallel: 1,
        codex_command: Vec::new(),
    }).unwrap();
    let mut probe = child(home, "explicit", "invalid", "explicit");
    let report = result(home, "explicit", &mut probe);
    assert_eq!(report["status"], "completed", "the explicit home supplies runtime settings: {report}");
    assert!(!home.join("ambient/codex-slots").exists());
}

// If tree termination itself regresses, don't leave this test's descendant behind.
// Assertions record the guard's outcome before this fallback runs.
struct DescendantCleanup<'a> {
    home: &'a Path,
    id: &'a str,
    armed: bool,
}
impl Drop for DescendantCleanup<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Ok(contents) = fs::read_to_string(self.home.join(format!("{}.pid", self.id))) else {
            return;
        };
        let Ok(pid) = contents.parse::<u32>() else {
            return;
        };
        if !axiom::base::proc::pid_alive(pid) {
            return;
        }
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE},
            };
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !handle.is_null() {
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
        #[cfg(unix)]
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
        let _ = axiom::base::proc::wait_pid_exit(pid, Duration::from_secs(15));
    }
}

#[test]
fn child_guard_cleans_up_on_panic() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let home = t.path();
    let mut cleanup = DescendantCleanup {
        home,
        id: "panic",
        armed: true,
    };
    let mut pids = None;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let c = child(home, "panic", "1", "spawner");
        until(|| home.join("panic.ready").exists());
        let descendant: u32 = fs::read_to_string(home.join("panic.pid"))
            .unwrap()
            .parse()
            .unwrap();
        pids = Some((c.id(), descendant));
        assert!(axiom::base::proc::pid_alive(c.id()));
        assert!(axiom::base::proc::pid_alive(descendant));
        panic!("forced panic");
    }));
    let panic = outcome.expect_err("expected forced panic");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"forced panic"));
    let (pid, descendant) = pids.unwrap();
    let child_exited = axiom::base::proc::wait_pid_exit(pid, Duration::from_secs(15));
    let descendant_exited = axiom::base::proc::wait_pid_exit(descendant, Duration::from_secs(15));
    cleanup.armed = !descendant_exited;
    drop(cleanup);
    assert!(
        child_exited && descendant_exited,
        "child exited: {child_exited}, descendant exited: {descendant_exited}"
    );
}

#[test]
fn child_guard_cleans_up_on_timeout_and_closes_stdout() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let home = t.path();
    let mut cleanup = DescendantCleanup {
        home,
        id: "guard-timeout",
        armed: true,
    };
    let mut c = child_with_stdout(home, "guard-timeout", "1", "spawner", Stdio::piped());
    until(|| home.join("guard-timeout.ready").exists());
    let descendant: u32 = fs::read_to_string(home.join("guard-timeout.pid"))
        .unwrap()
        .parse()
        .unwrap();
    let pid = c.id();
    assert!(axiom::base::proc::pid_alive(pid));
    assert!(axiom::base::proc::pid_alive(descendant));
    let mut stdout = c.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = tx.send(stdout.read_to_end(&mut bytes));
    });
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline && c.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(c.try_wait().unwrap().is_none(), "child exited before timeout");
    drop(c);
    let child_exited = axiom::base::proc::wait_pid_exit(pid, Duration::from_secs(15));
    let descendant_exited = axiom::base::proc::wait_pid_exit(descendant, Duration::from_secs(15));
    let eof = rx.recv_timeout(Duration::from_secs(5));
    cleanup.armed = !descendant_exited;
    drop(cleanup);
    if eof.is_ok() || rx.recv_timeout(Duration::from_secs(5)).is_ok() {
        reader.join().unwrap();
    }
    assert!(
        child_exited && descendant_exited,
        "child exited: {child_exited}, descendant exited: {descendant_exited}"
    );
    assert!(matches!(eof, Ok(Ok(_))), "stdout did not reach EOF: {eof:?}");
}

#[test]
fn child_guard_is_harmless_after_success() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let mut c = child(t.path(), "success", "1", "success");
    let pid = c.id();
    assert!(c.wait().unwrap().success());
    drop(c);
    assert!(axiom::base::proc::wait_pid_exit(pid, Duration::from_secs(15)));
}

#[test]
fn another_process_waits_then_reports_its_wait() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let home = t.path();
    let lock = locked(home);
    let mut c = child(home, "wait", "1", "run");
    queued(home, "wait");
    let started = turns(home, "wait");
    drop(lock);
    let r = result(home, "wait", &mut c);
    assert_eq!(started, 0, "Codex started before a slot was free");
    assert_eq!(r["status"], "completed", "{r}");
    assert!(r["slot_wait_ms"].as_u64().unwrap_or(0) >= 200, "{r}");
    assert!(
        r["slot_wait"].as_str().unwrap_or("").contains("1 in use"),
        "{r}"
    );
}

#[test]
fn unreadable_runtime_is_not_overwritten_as_version_one() {
    let t = common::temp();
    let settings = t.path().join("settings");
    fs::create_dir(&settings).unwrap();
    let path = settings.join("runtime.json");
    let original = br#"{"codex_max_parallel":4,"version":8}"#;
    fs::write(&path, original).unwrap();
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::PermissionsExt;
        let prior = fs::metadata(&path).unwrap().permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0)).unwrap();
        prior
    };
    #[cfg(windows)]
    let reading_denied = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_WRITE};
        OpenOptions::new().read(true).share_mode(FILE_SHARE_DELETE | FILE_SHARE_WRITE).open(&path).unwrap()
    };
    assert!(fs::read(&path).is_err(), "fixture must deny reads of its original runtime");
    let result = axiom::codex::slots::save_runtime(t.path(), &axiom::codex::slots::Runtime {
        codex_max_parallel: 2,
        codex_command: vec![],
    });
    #[cfg(unix)]
    fs::set_permissions(&path, permissions).unwrap();
    #[cfg(windows)]
    drop(reading_denied);
    assert!(result.is_err(), "an unreadable saved runtime must not be overwritten: {result:?}");
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn queued_calls_honour_cancel_and_close_without_starting_codex() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for action in ["cancel", "close", "stop"] {
        let t = common::temp();
        let home = t.path();
        let _lock = locked(home);
        let mut c = child(home, action, "1", action);
        queued(home, action);
        fs::write(home.join(format!("{action}.signal")), "").unwrap();
        let r = result(home, action, &mut c);
        assert_eq!(turns(home, action), 0, "{r}");
        assert_eq!(r["status"], "interrupted", "{r}");
        assert!(r["slot_wait_ms"].as_u64().unwrap_or(0) > 0, "{r}");
    }
}

#[test]
fn waiting_obeys_the_call_timeout() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let home = t.path();
    let _lock = locked(home);
    let mut c = child(home, "timeout", "1", "timeout");
    let r = result(home, "timeout", &mut c);
    assert_eq!(turns(home, "timeout"), 0, "{r}");
    assert_eq!(r["status"], "timeout", "{r}");
}

#[test]
fn crash_releases_os_lock_and_stale_files_are_free() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let home = t.path();
    let mut holder = child(home, "holder", "1", "holder");
    until(|| home.join("holder.ready").exists());
    let mut c = child(home, "crash", "1", "run");
    queued(home, "crash");
    let started = turns(home, "crash");
    holder.kill().unwrap();
    holder.wait().unwrap();
    let r = result(home, "crash", &mut c);
    assert_eq!(started, 0);
    assert_eq!(r["status"], "completed", "{r}");
    let mut next = child(home, "next", "1", "run");
    assert_eq!(result(home, "next", &mut next)["status"], "completed");
}

#[test]
fn invalid_caps_name_the_variable_and_value() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for value in ["", "0", "-1", "1.5", "NaN", "text", "18446744073709551616"] {
        let t = common::temp();
        let mut c = child(t.path(), "invalid", value, "run");
        let r = result(t.path(), "invalid", &mut c);
        assert_eq!(turns(t.path(), "invalid"), 0, "{r}");
        assert_eq!(r["error"]["kind"], "invalid_argument", "{r}");
        let msg = r["error"]["message"].as_str().unwrap();
        assert!(
            msg.contains("AXIOM_CODEX_MAX_PARALLEL") && msg.contains(&format!("{value:?}")),
            "{msg}"
        );
    }
}

#[test]
fn concurrent_processes_share_the_pool_and_reuse_released_slots() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    let home = t.path();
    let mut a = child(home, "a", "2", "active");
    let mut b = child(home, "b", "2", "active");
    until(|| turns(home, "a") == 1 && turns(home, "b") == 1);
    assert_eq!(axiom::codex::slots::in_use(home).unwrap(), 2);
    for index in 0..2 {
        let path = home.join(format!("codex-slots/{index}.json"));
        let record: Value = serde_json::from_slice(&fs::read(&path).expect("occupied slot records its model")).unwrap();
        assert_eq!(record["model"], "gpt-6.1-terra");
    }

    let mut c = child(home, "c", "2", "run");
    queued(home, "c");
    let started = turns(home, "c");
    fs::write(home.join("a.signal"), "").unwrap();
    until(|| {
        fs::read_to_string(home.join("a.log"))
            .unwrap_or_default()
            .contains("fake/interrupt-ack")
    });
    assert_eq!(
        axiom::codex::slots::in_use(home).unwrap(),
        2,
        "interrupt acknowledgement must retain the slot until turn/completed"
    );
    assert!(
        a.try_wait().unwrap().is_none(),
        "interrupted call returned before completion"
    );
    assert_eq!(turns(home, "c"), 0, "queued call started before completion");
    fs::write(home.join("a.complete"), "").unwrap();
    let ar = result(home, "a", &mut a);
    let cr = result(home, "c", &mut c);
    fs::write(home.join("b.signal"), "").unwrap();
    fs::write(home.join("b.complete"), "").unwrap();
    let br = result(home, "b", &mut b);
    assert_eq!(started, 0);
    assert_eq!(ar["status"], "interrupted");
    assert_eq!(br["status"], "interrupted");
    assert_eq!(cr["status"], "completed");
    assert!(cr["slot_wait_ms"].as_u64().unwrap() >= 100);
    assert_eq!(axiom::codex::slots::in_use(home).unwrap(), 0);
}

#[test]
fn counting_uses_locks_and_propagates_unreadable_folders() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = common::temp();
    assert_eq!(axiom::codex::slots::in_use(t.path()).unwrap(), 0);
    let f = locked(t.path());
    fs::write(t.path().join("codex-slots/unused.lock"), "unrelated").unwrap();
    assert_eq!(axiom::codex::slots::in_use(t.path()).unwrap(), 1);
    drop(f);
    assert_eq!(axiom::codex::slots::in_use(t.path()).unwrap(), 0);
    let bad = t.path().join("bad");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("codex-slots"), "file").unwrap();
    assert!(axiom::codex::slots::in_use(&bad).is_err());
    assert_eq!(axiom::codex::slots::parse(None).unwrap(), 48);
    assert_eq!(axiom::codex::slots::parse(Some("50".into())).unwrap(), 50);
}

#[test]
fn model_occupancy_ignores_released_slots_and_hides_failed_model_reads() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t=common::temp(); let home=t.path();
    let first=axiom::codex::slots::acquire(home,2,&mut Default::default(),||Ok(())).unwrap();
    first.model("gpt-6.1-terra").unwrap();
    let second=axiom::codex::slots::acquire(home,2,&mut Default::default(),||Ok(())).unwrap();
    second.model("unknown-full-model-id").unwrap();
    let reading=axiom::codex::slots::occupancy(home).unwrap();
    assert_eq!(reading.total,2);
    assert_eq!(reading.models.unwrap().into_iter().collect::<Vec<_>>(),vec![("gpt-6.1-terra".into(),1),("unknown-full-model-id".into(),1)]);
    drop(second);
    assert_eq!(axiom::codex::slots::occupancy(home).unwrap().models.unwrap().len(),1);
    fs::write(home.join("codex-slots/0.json"),"bad").unwrap();
    let reading=axiom::codex::slots::occupancy(home).unwrap();
    assert_eq!(reading.total,1); assert!(reading.models.is_none());
    drop(first); assert_eq!(axiom::codex::slots::occupancy(home).unwrap().total,0);
}
