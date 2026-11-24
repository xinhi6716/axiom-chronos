#![allow(dead_code)]
use axiom::base::proc;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub const FAKE: &str = r#"
import json, sys, time
from pathlib import Path
config = Path(sys.argv[1].split('=', 1)[1])
if '--version' in sys.argv:
    print('2.1.281 (Claude Code)')
    sys.exit()
model = sys.argv[sys.argv.index('--model') + 1]
cwd = Path.cwd()
prompt = sys.stdin.buffer.read().decode('utf-8')
replies = json.loads(config.read_text(encoding='utf-8'))
def log(event):
    print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({
        'provider':'claude','event':event,'seat':cwd.name,'model':model,
        'prompt':prompt,'cwd':str(cwd)
    }), file=sys.stderr, flush=True)
log('start')
if replies.get('hold') and cwd.name.startswith('candidate-'):
    time.sleep(3)
log('finish')
reply = replies.get(model, replies.get(cwd.name))
if model == 'claude-unavailable':
    print(json.dumps({'type':'result','subtype':'error_during_execution','is_error':True,'result':'model_not_found'}), flush=True)
    sys.exit()
if reply == 'forbidden':
    print(json.dumps({'type':'result','subtype':'error_during_execution','is_error':True,'result':'403 Forbidden'}), flush=True)
    sys.exit()
if reply is None:
    sys.exit(6)
print(json.dumps({'type':'system','subtype':'init','session_id':'fake'}), flush=True)
print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':json.dumps(reply),
                  'usage': {'input_tokens': 4, 'output_tokens': 2}}), flush=True)
"#;

pub const FAKE_AGY: &str = r#"
import json, sys
from pathlib import Path
config = Path(sys.argv[1].split('=', 1)[1])
model = sys.argv[sys.argv.index('--model') + 1]
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({
    'provider':'agy','event':'start','model':model,'seat':Path.cwd().name,'argv':sys.argv[2:]
}), file=sys.stderr, flush=True)
replies = json.loads(config.read_text(encoding='utf-8'))
reply = replies.get(model, replies.get(Path.cwd().name))
if reply is None:
    sys.exit(6)
result = {'error':reply['error']} if 'error' in reply else {
    'response':reply,'usage':replies.get('agy_usage', {'totalTokenCount':6})
}
print(json.dumps({'event':'result','result':result} if '--input-format' in sys.argv else result))
"#;

const CRITERIA: [&str; 3] = ["correctness", "clarity", "depth"];

pub fn write_providers(home: &Path) {
    axiom::council::sandbox_guard::set_opt_out(home, true).unwrap();
    write_provider_scripts(home);
}

fn write_provider_scripts(work: &Path) {
    fs::write(work.join("provider.py"), FAKE).unwrap();
    fs::write(work.join("agy.py"), FAKE_AGY).unwrap();
}

pub fn command(home: &Path, store: &Path, codex: &Value) -> Command {
    let python = std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    let provider = |script| {
        json!([
            python,
            "-I",
            home.join(script),
            format!(
                "--fake-input-replies={}",
                home.join("replies.json").display()
            ),
            format!("--fake-log={}", home.join("provider.log").display())
        ])
    };
    let mut cmd = proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    cmd.arg("orch")
        .current_dir(home)
        .env("ORCH_STORE", store)
        .env("AXIOM_HOME", home)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("AXIOM_CONFIG_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA")
        .env("AXIOM_CLAUDE_CMD", provider("provider.py").to_string())
        .env("AXIOM_AGY_CMD", provider("agy.py").to_string())
        .env("AXIOM_CODEX_CMD", codex.to_string());
    cmd
}

struct FixtureSettings {
    originals: [(PathBuf, Option<Vec<u8>>); 2],
    _lock: File,
}

impl FixtureSettings {
    fn save(home: &Path) -> Self {
        fs::create_dir_all(home.join("settings")).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.join(".arena-fixture.lock"))
            .unwrap();
        lock.lock().unwrap();
        let originals = ["settings/models.json", "config.toml"].map(|name| {
            let path = home.join(name);
            let original = match fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => panic!("read fixture settings at {}: {error}", path.display()),
            };
            (path, original)
        });
        Self { originals, _lock: lock }
    }
}

impl Drop for FixtureSettings {
    fn drop(&mut self) {
        for (path, original) in &self.originals {
            let result = match original {
                Some(bytes) => axiom::base::atomic_write(path, bytes),
                None => fs::remove_file(path),
            };
            if let Err(error) = result {
                if original.is_none() && error.kind() == io::ErrorKind::NotFound {
                    continue;
                }
                let message = format!("restore fixture settings at {}: {error}", path.display());
                if !std::thread::panicking() {
                    panic!("{message}");
                }
                eprintln!("{message}");
            }
        }
    }
}

pub fn open_arena(
    store: &Path,
    subject: &str,
    id: &str,
    kind: &str,
    seats: &[(&str, &str)],
    pool: &[&str],
) -> Output {
    run_arena(store, subject, id, kind, seats, pool, false)
}

pub fn closed_arena(
    store: &Path,
    subject: &str,
    id: &str,
    kind: &str,
    seats: &[(&str, &str)],
    pool: &[&str],
) -> Output {
    run_arena(store, subject, id, kind, seats, pool, true)
}

fn run_arena(
    store: &Path,
    subject: &str,
    id: &str,
    kind: &str,
    seats: &[(&str, &str)],
    pool: &[&str],
    close: bool,
) -> Output {
    let store = fs::canonicalize(store).unwrap();
    let home = if std::env::var("AXIOM_TEST_FORBID_DEFAULT_HOME").as_deref() == Ok("1")
        && std::env::var_os("AXIOM_HOME").is_some_and(|value| !value.is_empty())
    {
        axiom::base::axiom_home().unwrap()
    } else {
        store.join(".arena-fixture")
    };
    let _settings = FixtureSettings::save(&home);
    let home = fs::canonicalize(home).unwrap();
    axiom::council::sandbox_guard::set_opt_out(&home, true).unwrap();
    let work = tempfile::tempdir().unwrap();
    write_provider_scripts(work.path());
    let runners: Vec<_> = seats.iter().map(|&(model, _)| model).collect();
    let entries = seats
        .iter()
        .enumerate()
        .map(|(index, &(_, artifact))| {
            (
                format!("candidate-{index}"),
                json!({
                    "artifact": artifact, "rationale": "fixture rationale", "red_flags": "screened"
                }),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let write = |name: &str, value: &Value| {
        fs::write(work.path().join(name), value.to_string()).unwrap();
    };
    let models = json!({"version":1,"models":{
            "core":{"planning":"opus"},"arena_runners":runners, "architect_runners":runners,
            "cross_judge_pool":pool
        }});
    axiom::base::atomic_write(
        &home.join("settings/models.json"),
        models.to_string().as_bytes(),
    )
    .unwrap();
    write("replies.json", &json!(entries));
    write(
        "task.json",
        &json!({"brief":"Compare the supplied alternatives."}),
    );
    write("rubric.json", &json!(CRITERIA));
    let cli = || {
        let mut cmd = command(work.path(), &store, &json!([work.path().join("absent-codex")]));
        cmd.env("AXIOM_HOME", &home).arg("--store").arg(&store).arg("arena");
        cmd
    };
    let start = cli()
        .args([
            "start",
            "--id",
            id,
            "--scope",
            subject,
            "--kind",
            kind,
            "--task",
            "task.json",
            "--rubric",
            "rubric.json",
        ])
        .output()
        .unwrap();
    if !start.status.success() || !close {
        return start;
    }

    let ready: Value =
        serde_json::from_slice(&fs::read(store.join("arena").join(id).join("ready.json")).unwrap())
            .unwrap();
    let labels: Vec<_> = ready["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|arm| arm["status"] == "submitted")
        .filter_map(|arm| arm["label"].as_str())
        .collect();
    let scores: Vec<_> = labels
        .iter()
        .flat_map(|label| {
            CRITERIA.map(|criterion| json!({
        "candidate":label, "criterion":criterion, "score":2, "reason":"checked this alternative"
    }))
        })
        .collect();
    let verify = json!({"passed":true,"result":"fixture checked the artifact"});
    let arm_verify = labels
        .iter()
        .map(|&label| (label, verify.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut note = json!({"base":labels.first(), "scores":scores, "grafts":[], "rejections":[],
        "reason":"fits the brief", "convergence":"compared the alternatives", "verify":verify, "arm_verify":arm_verify});
    if kind == "prototype" {
        let reply: Value = serde_json::from_slice(&start.stdout).unwrap();
        let scratch = Path::new(reply["scratch"].as_str().unwrap());
        fs::write(scratch.join("observation.txt"), "fixture observation").unwrap();
        note["prototype"] = json!({
            "variants":[{"label":"observed","kind":"observation","artifact":"observation.txt"}],
            "decision":{"text":"keep the observed interaction","artifact":"observation.txt"}
        });
    }
    write("synthesis.json", &note);
    cli()
        .args(["close", "--id", id, "--synthesis", "synthesis.json"])
        .output()
        .unwrap()
}

pub fn close_design(store: &Path, unit: &str) {
    close_design_with_id(store, unit, unit);
}

pub fn close_design_with_id(store: &Path, unit: &str, id: &str) {
    let closed = closed_arena(store, unit, id, "design",
        &[("opus", "Keep the shared boundary"), ("claude-fable-5-2", "Split the boundary")], &[]);
    assert!(closed.status.success(), "arena for {unit}: {}", String::from_utf8_lossy(&closed.stderr));
}
