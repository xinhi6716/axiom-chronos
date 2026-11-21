use super::stats::now_unix_secs;
use crate::base::proc::{cmd, kill_pid_tree};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

static CALL_LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn python_exe() -> String {
    if let Ok(path) = std::env::var("AXIOM_TEST_PYTHON") {
        if !path.trim().is_empty() {
            return path;
        }
    }
    let candidates: &[&str] = if cfg!(windows) {
        &["python", "python3"]
    } else {
        &["python3", "python"]
    };
    for candidate in candidates {
        if cmd(candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return (*candidate).to_owned();
        }
    }
    candidates[0].to_owned()
}

pub fn resolve_command(path: &Path) -> Vec<String> {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    });
    let text = strip_verbatim_prefix(&resolved);
    if resolved
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
    {
        vec![python_exe(), text]
    } else {
        vec![text]
    }
}

pub fn strip_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        return stripped.to_owned();
    }
    raw.into_owned()
}

pub fn isolated_env(
    home: &Path,
    store: &Path,
    repo_root: Option<&Path>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in std::env::vars() {
        let upper = k.to_ascii_uppercase();
        if upper.starts_with("AXIOM_")
            || upper.starts_with("CLAUDE_")
            || upper.starts_with("FAKE_")
            || upper == "ORCH_STORE"
            || upper == "CODEX_HOME"
        {
            continue;
        }
        env.insert(k, v);
    }
    let home_str = strip_verbatim_prefix(home);
    for key in [
        "AXIOM_HOME",
        "AXIOM_DATA_HOME",
        "HOME",
        "USERPROFILE",
        "CODEX_HOME",
    ] {
        env.insert(key.into(), home_str.clone());
    }
    env.insert("ORCH_STORE".into(), strip_verbatim_prefix(store));
    if let Some(root) = repo_root {
        let fake_codex = root.join("tests/fakes/fake_codex.py");
        let fake = json!([
            python_exe(),
            "-I",
            strip_verbatim_prefix(&fake_codex),
            "--fake-version=codex-cli 0.159.3"
        ])
        .to_string();
        for key in ["AXIOM_CODEX_CMD", "AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD"] {
            env.insert(key.into(), fake.clone());
        }
    }
    env
}

pub struct CallRow {
    pub elapsed_ms: f64,
    pub status: String,
    pub exit_code: i32,
    pub stdout: String,
}

pub fn execute(
    argv: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    calls_log: &Path,
    errors: &Mutex<Vec<Value>>,
    label: &str,
    input_text: Option<&str>,
    deadline: Option<Instant>,
) -> CallRow {
    let started_at = now_unix_secs();
    let started = Instant::now();
    let mut pid: Option<u32> = None;
    let mut code: i32 = -1;
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut status = "error".to_owned();

    if argv.is_empty() {
        stderr = "empty command".into();
    } else if deadline.is_some_and(|dl| Instant::now() >= dl) {
        status = "timeout".into();
        stderr = "repeat deadline expired before command start".into();
    } else {
        let mut command = cmd(&argv[0]);
        command
            .args(&argv[1..])
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter())
            .stdin(if input_text.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        match command.spawn() {
            Ok(mut child) => {
                pid = Some(child.id());
                let out_pipe = child.stdout.take();
                let err_pipe = child.stderr.take();
                let in_pipe = child.stdin.take();
                let input_owned = input_text.map(str::to_owned);

                let out_handle = std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    if let Some(mut r) = out_pipe {
                        let _ = r.read_to_end(&mut buf);
                    }
                    String::from_utf8_lossy(&buf).into_owned()
                });
                let err_handle = std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    if let Some(mut r) = err_pipe {
                        let _ = r.read_to_end(&mut buf);
                    }
                    String::from_utf8_lossy(&buf).into_owned()
                });
                let in_handle = std::thread::spawn(move || {
                    if let (Some(mut w), Some(text)) = (in_pipe, input_owned) {
                        let _ = w.write_all(text.as_bytes());
                        let _ = w.flush();
                    }
                });

                if let Some(dl) = deadline {
                    loop {
                        match child.try_wait() {
                            Ok(Some(exit)) => {
                                code = exit.code().unwrap_or(-1);
                                break;
                            }
                            Ok(None) => {
                                let now = Instant::now();
                                if now >= dl {
                                    status = "timeout".into();
                                    let _ = kill_pid_tree(child.id());
                                    let _ = child.kill();
                                    let _ = child.wait();
                                    break;
                                }
                                let rem = dl.saturating_duration_since(now);
                                std::thread::sleep(rem.min(Duration::from_millis(20)));
                            }
                            Err(e) => {
                                stderr = format!("wait failed: {e}");
                                let _ = kill_pid_tree(child.id());
                                let _ = child.kill();
                                let _ = child.wait();
                                break;
                            }
                        }
                    }
                } else {
                    match child.wait() {
                        Ok(exit) => code = exit.code().unwrap_or(-1),
                        Err(e) => stderr = format!("wait failed: {e}"),
                    }
                }

                let _ = in_handle.join();
                stdout = out_handle.join().unwrap_or_default();
                let captured_err = err_handle.join().unwrap_or_default();
                if stderr.is_empty() {
                    stderr = captured_err;
                } else if !captured_err.is_empty() {
                    stderr.push('\n');
                    stderr.push_str(&captured_err);
                }
            }
            Err(e) => {
                stderr = e.to_string();
            }
        }
    }

    if code == 0 && status != "timeout" {
        status = "completed".into();
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let row = json!({
        "command": label,
        "argv": argv,
        "started_at": started_at,
        "elapsed_ms": elapsed_ms,
        "pid": pid,
        "status": status,
        "exit_code": code,
        "stdout": stdout,
        "stderr": stderr,
    });
    let logged = (|| -> std::io::Result<()> {
        let _guard = CALL_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = calls_log.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(calls_log)?;
        writeln!(file, "{row}")
    })();
    if let Err(e) = logged {
        errors.lock().unwrap_or_else(|e| e.into_inner()).push(json!({
            "command": label,
            "error": format!("write {}: {e}", calls_log.display()),
        }));
    }
    if code != 0 || status == "timeout" {
        errors.lock().unwrap_or_else(|e| e.into_inner()).push(row.clone());
    }
    CallRow {
        elapsed_ms,
        status,
        exit_code: code,
        stdout,
    }
}

pub fn default_repo_root() -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            if ancestor.join("tools/bench/limits.json").is_file() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            if ancestor.join("tools/bench/limits.json").is_file() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    None
}
