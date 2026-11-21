use crate::{
    base::{self, Failure, Res},
    codex,
    seams::TtyApproval,
    workshop::{
        api::Api,
        host::{Host, HostConfig, Status},
        router::BackendRouter,
        services::{
            BackendHeldSlots, ClaudeBackend, CodexBackend, ModelBackend, ModelCall, ModelReply,
            NoNetwork, Services,
        },
    },
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

struct LazyBackend {
    codex: bool,
    backend: Mutex<Option<Arc<dyn ModelBackend>>>,
}
impl ModelBackend for LazyBackend {
    fn call(&self, call: &ModelCall, cancel: &AtomicBool) -> Res<ModelReply> {
        let backend = {
            let mut slot = self.backend.lock().unwrap();
            if slot.is_none() {
                let (env, executable) = if self.codex {
                    ("AXIOM_CODEX_CMD", "codex")
                } else {
                    ("AXIOM_CLAUDE_CMD", "claude")
                };
                let command = base::resolve_command(env, executable)
                    .map_err(|e| Failure::new("unavailable", e.message))?;
                *slot = Some(if self.codex {
                    Arc::new(CodexBackend {
                        server: Arc::new(codex::AppServer::new(command)),
                    })
                } else {
                    Arc::new(ClaudeBackend { command })
                });
            }
            slot.as_ref().unwrap().clone()
        };
        backend.call(call, cancel)
    }
}
fn host() -> Res<Host> {
    let backend = |codex| {
        Arc::new(LazyBackend {
            codex,
            backend: Mutex::new(None),
        }) as Arc<dyn ModelBackend>
    };
    let home = base::axiom_home()?;
    let engine_home = codex::slots::home()?;
    let laya_home = engine_home.clone();
    let claude = backend(false);
    let router = BackendRouter {
        backend: claude.clone(),
        model: std::env::var("AXIOM_WORKSHOP_ROUTER_MODEL").unwrap_or_else(|_| "sonnet".into()),
        engine_home: engine_home.clone(),
        cwd: std::env::current_dir().unwrap_or_else(|_| home.clone()),
        laya_home,
        timeout_s: 120,
    };
    let services = Services {
        engine_home,
        // CodexBackend already acquires the global Codex slot.
        slots: Arc::new(BackendHeldSlots),
        claude,
        codex: backend(true),
        router: Arc::new(router),
        network: Arc::new(NoNetwork),
    };
    Ok(Host::new(
        HostConfig {
            home,
            python: None,
        },
        Arc::new(Api::new(services)),
        Arc::new(TtyApproval),
    ))
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static SIGNAL_LOCK: Mutex<()> = Mutex::new(());
#[cfg(unix)]
extern "C" fn interrupt(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}
#[cfg(windows)]
unsafe extern "system" fn interrupt(kind: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT {
        INTERRUPTED.store(true, Ordering::SeqCst);
        1
    } else {
        0
    }
}
struct Signals {
    #[cfg(unix)]
    old_int: libc::sigaction,
    #[cfg(unix)]
    old_term: libc::sigaction,
}
impl Signals {
    fn install() -> Self {
        INTERRUPTED.store(false, Ordering::SeqCst);
        #[cfg(unix)]
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = interrupt as usize;
            libc::sigemptyset(&mut action.sa_mask);
            let mut old_int = std::mem::zeroed();
            let mut old_term = std::mem::zeroed();
            libc::sigaction(libc::SIGINT, &action, &mut old_int);
            libc::sigaction(libc::SIGTERM, &action, &mut old_term);
            Self { old_int, old_term }
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(interrupt), 1);
            Self {}
        }
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::sigaction(libc::SIGINT, &self.old_int, std::ptr::null_mut());
            libc::sigaction(libc::SIGTERM, &self.old_term, std::ptr::null_mut());
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(interrupt), 0);
        }
    }
}
fn run(host: &Host, name: &str) -> Res<i32> {
    let _lock = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _signals = Signals::install();
    println!("{}", serde_json::to_string(&host.start(name)?).unwrap());
    loop {
        if INTERRUPTED.load(Ordering::SeqCst) {
            if let Err(e) = host.stop(name) {
                eprintln!("axiom: {}", e.message);
            }
            return Ok(130);
        }
        let state = host.status(name)?;
        if state.status != Status::Running {
            return Ok(
                if state.status == Status::Stopped
                    || (state.status == Status::Exited && state.exit_code == Some(0))
                {
                    0
                } else {
                    1
                },
            );
        }
        thread::sleep(Duration::from_millis(200));
    }
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::workshop::permissions::Provider;

    #[test]
    fn workshop_role_refuses_to_start_when_sandbox_unavailable() {
        const CHILD: &str = "AXIOM_WORKSHOP_SANDBOX_FIXTURE";
        if let Some(home) = std::env::var_os(CHILD).map(std::path::PathBuf::from) {
            super::super::compose::compose();
            let _probe = crate::council::sandbox_guard::install_test_hook(Arc::new(|_, _| {
                Err(Failure::new("sandbox_unavailable", "Workshop fixture disabled confinement"))
            }));
            let role = LazyBackend { codex: true, backend: Mutex::new(None) };
            let result = role.call(&ModelCall {
                provider: Provider::Codex,
                model: "gpt-6-astra".into(),
                prompt: "fixture packet".into(),
                timeout_s: 15,
                cwd: home.clone(),
            }, &AtomicBool::new(false));
            assert_eq!(result.err().map(|err| err.kind).as_deref(), Some("sandbox_unavailable"),
                "Workshop must surface a sandbox refusal at its real CLI backend");
            assert!(!home.join("fake-cli-ran").exists(), "Workshop must start no CLI after sandbox refusal");
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("fake.py");
        std::fs::write(&script, "import pathlib,sys\npathlib.Path(sys.argv[1]).touch()\n").unwrap();
        crate::council::sandbox_guard::set_opt_out(home.path(), true).unwrap();
        let args = serde_json::json!([std::env::var("AXIOM_TEST_PYTHON").unwrap(),
            script, home.path().join("fake-cli-ran")]);
        let test = std::thread::current();
        let output = base::proc::cmd(std::env::current_exe().unwrap())
            .args(["--exact", test.name().unwrap(), "--nocapture"])
            .env(CHILD, home.path())
            .env("AXIOM_HOME", home.path())
            .env_remove("AXIOM_DATA_HOME")
            .env("AXIOM_CODEX_CMD", args.to_string())
            .output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && stdout.contains("1 passed"), "{stdout}{}",
            String::from_utf8_lossy(&output.stderr));
    }
}

pub(super) fn command(args: &[String]) -> i32 {
    let valid = match args {
        [action] => action == "list",
        [action, name] => {
            matches!(action.as_str(), "status" | "kill" | "revive" | "run")
                && !name.starts_with('-')
        }
        _ => false,
    };
    if !valid {
        return super::usage("workshop: invalid command or arguments");
    }
    let host = match host() {
        Ok(host) => host,
        Err(e) => {
            eprintln!("axiom: {e}");
            return 1;
        }
    };
    let result = match args[0].as_str() {
        "list" => host.list().map(|state| {
            println!("{}", serde_json::to_string(&state).unwrap());
            0
        }),
        "run" => run(&host, &args[1]),
        action => {
            let state = match action {
                "status" => host.status(&args[1]),
                "kill" => host.kill(&args[1]),
                _ => host.revive(&args[1]),
            };
            state.map(|state| {
                println!("{}", serde_json::to_string(&state).unwrap());
                0
            })
        }
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
    }
}
