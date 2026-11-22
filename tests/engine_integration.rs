mod common;

use axiom::{base, orch};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "fixtures/orch_command_cost.rs"]
mod orch_command_cost;

const WISH: &str = "w-1234567890123-abcdef";
const INTEGRATION: &str = "refs/heads/integration/w-1234567890123-abcdef";
const HEADER: &str = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    store: PathBuf,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = common::temp();
        let home = temp.path().join("home");
        let store = home.join("orchestrate/demo").join(WISH);
        let repo = temp.path().join("repo");
        fs::create_dir_all(store.join("inbox")).unwrap();
        fs::create_dir_all(home.join("data")).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(repo.join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n",
        )
        .unwrap();
        fs::write(
            repo.join("Cargo.lock"),
            "version = 4\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n",
        )
        .unwrap();
        fs::write(store.join("units.tsv"), HEADER).unwrap();
        let fixture = Self {
            _temp: temp,
            home,
            store,
            repo,
        };
        fixture.git(&["init", "-qb", "main"]);
        fixture.git(&["config", "user.name", "Fixture"]);
        fixture.git(&["config", "user.email", "fixture@example.invalid"]);
        fixture.git(&["config", "commit.gpgsign", "false"]);
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-qm", "fixture"]);
        fixture.git(&["update-ref", INTEGRATION, "HEAD"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> String {
        let out = base::proc::cmd("git")
            .current_dir(&self.repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fixture git {args:?}: {}",
            detail(&out)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn map(&self, blocks: &str) {
        fs::write(self.store.join("modules.md"), blocks).unwrap();
    }

    fn unit(&self, id: &str, module: &str, state: &str, text: &str) -> PathBuf {
        use std::io::Write;
        let brief = self.store.join(format!("{id}.brief"));
        fs::write(&brief, text).unwrap();
        let mut units = fs::OpenOptions::new()
            .append(true)
            .open(self.store.join("units.tsv"))
            .unwrap();
        writeln!(units, "{id}\t{module}\t{state}\t\t\t\t{}", brief.display()).unwrap();
        brief
    }

    fn cli(&self) -> Command {
        let mut command = base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
        let log = format!("--fake-log={}", self.home.join("codex.jsonl").display());
        command
            .current_dir(&self.repo)
            .env("AXIOM_HOME", &self.home)
            .env_remove("AXIOM_DATA_HOME")
            .env("CLAUDE_PLUGIN_DATA", self.home.join("data"))
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env_remove("ORCH_STORE")
            .env(
                "AXIOM_CODEX_CMD",
                json!(common::fake_codex(&[&common::tested_codex_flag(), &log])).to_string(),
            )
            .env(
                "AXIOM_CLAUDE_CMD",
                json!(common::fake("fake_claude")).to_string(),
            )
            .env(
                "AXIOM_AGY_CMD",
                json!(common::fake("fake_member")).to_string(),
            )
            .env("FAKE_CLAUDE_RECORD", self.home.join("claude.json"));
        command
    }

    fn orch(&self) -> Command {
        let mut cli = self.cli();
        cli.args(["orch", "--store"]).arg(&self.store).arg("--json");
        cli
    }

    fn turns(&self) -> Vec<Value> {
        rows(&self.home.join("codex.jsonl"))
            .into_iter()
            .filter(|row| row["method"] == "turn/start")
            .collect()
    }
}

fn rows(path: &Path) -> Vec<Value> {
    match fs::read_to_string(path) {
        Ok(text) => text
            .split_inclusive('\n')
            .take_while(|line| line.ends_with('\n'))
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(33) => Vec::new(),
        Err(error) => panic!("read fixture output {}: {error}", path.display()),
    }
}

fn detail(output: &Output) -> String {
    format!(
        "{} stdout={} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn block(module: &str, paths: &str, depends: &str, accept: &str) -> String {
    format!("## {module}\nPURPOSE fixture {module}\nPATHS {paths}\nDEPENDS {depends}\nCONTRACT preserve each unit result\nACCEPT check `{accept}`\n")
}

fn brief(path: &str, context: &str) -> String {
    format!("GOAL implement {path}\nRISK trivial\nSCOPE {path}\nVERIFY echo verified\nCONTEXT\n{context}\n")
}

struct FixtureChild(Child);
impl Drop for FixtureChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn wait_until<T>(deadline: Instant, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    loop {
        if let Some(result) = check() {
            return Some(result);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

impl Fixture {
    fn start_supervisor(&self, slots: u64, mut cli: Command) -> FixtureChild {
        axiom::codex::slots::save_runtime(
            &self.home,
            &axiom::codex::slots::Runtime {
                codex_max_parallel: slots,
                codex_command: common::fake("fake_codex"),
            },
        )
        .unwrap();
        let log = File::create(self.home.join("supervisor.log")).unwrap();
        FixtureChild(
            cli.args(["supervise", "run", "--repo"])
                .arg(&self.repo)
                .stdout(Stdio::null())
                .stderr(log)
                .spawn()
                .unwrap(),
        )
    }

    fn supervisor_diagnostics(&self) -> String {
        let log = fs::read_to_string(self.home.join("supervisor.log")).unwrap();
        format!(
            "status={:?}, log={log}",
            orch::supervise::status(&self.store)
        )
    }

}

#[test]
#[ignore = "engine-integration ACCEPT after the accept-gate A11 fix (AM-2026-11-21-05)"]
fn accept_p95_on_150_units() {
    orch_command_cost::p95_on_150_units(true);
}

#[test]
fn real_slop_finding_reaches_the_worker_before_verify() {
    slop_correction(false);
}

#[test]
fn external_constraint_runs_comment_lane_and_returns_to_same_worker() {
    slop_correction(true);
}

fn slop_correction(external_constraint: bool) {
    let f = Fixture::new();
    let gate = f.home.join("slop");
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit(
        "one",
        "m",
        "pending",
        &brief("src/", &format!("FAKE_GATE {}", gate.display())),
    );
    let mut command = f.orch();
    if external_constraint {
        let reviewer = f.home.join("comment-review.py");
        fs::write(&reviewer, r#"
import json, os, pathlib, sys
assert os.environ['AXIOM_FAKE_CONFINED'] == '1'
assert 'Why record trail:' in sys.stdin.read()
snippet = '// Windows requires this order'
assert pathlib.Path('src/lib.rs').read_text().splitlines()[0] == snippet
print(json.dumps({'type':'result','subtype':'success','is_error':False,
    'structured_output':{'comments':[{'file':'src/lib.rs','line':1,'snippet':snippet,
      'verdict':'MUST KILL','directive':'Remove the unsupported Windows claim','encoding':None}]}}))
"#).unwrap();
        let python = common::compact_python(&f.home.join("fixture-python"));
        command.env("AXIOM_CLAUDE_CMD", json!([python, "-I", reviewer]).to_string());
    }
    let mut supervisor = f.start_supervisor(1, command);
    let writer = wait_until(Instant::now() + Duration::from_secs(30), || {
        if supervisor.0.try_wait().unwrap().is_some() {
            return Some(None);
        }
        if f.turns().is_empty() {
            return None;
        }
        orch::supervise::status(&f.store).unwrap()["steps"]["one"]["writer"]["path"]
            .as_str()
            .map(|p| Some(PathBuf::from(p)))
    })
    .flatten();
    if let Some(writer) = &writer {
        fs::write(
            writer.join("src/lib.rs"),
            if external_constraint {
                "// Windows requires this order\npub fn fixture() {}\n"
            } else {
                "pub fn fixture() {} // added narrative\n"
            },
        )
        .unwrap();
    }
    fs::write(&gate, "release first turn").unwrap();
    let observed = writer.as_ref().and_then(|_| {
        wait_until(Instant::now() + Duration::from_secs(30), || {
            let turns = f.turns();
            let status = orch::supervise::status(&f.store).unwrap();
            let terminal = status["steps"]["one"]["stage"]
                .as_str()
                .is_some_and(|s| matches!(s, "failed" | "done" | "interrupted"));
            (turns.len() > 1 || terminal || supervisor.0.try_wait().unwrap().is_some())
                .then_some(turns)
        })
    });
    orch::supervise::stop(&f.store).unwrap();
    let exit = wait_until(Instant::now() + Duration::from_secs(30), || {
        supervisor.0.try_wait().unwrap()
    });
    assert!(
        writer.is_some(),
        "the real supervisor must start the candidate writer: {}",
        f.supervisor_diagnostics()
    );
    let evidence = base::events::read_events(&f.store, 0).unwrap();
    if external_constraint {
        assert!(evidence.iter().any(|event| event.kind == "review_lane"
            && event.unit.as_deref() == Some("one")
            && event.data["lane"] == "comment_sicko" && event.data["status"] == "completed"),
            "unlinked external constraint must reach the real CommentSicko lane: {}",
            f.supervisor_diagnostics());
        assert!(evidence.iter().any(|event| event.kind == "why_trail"
            && event.unit.as_deref() == Some("one") && event.data["tree"].is_string()),
            "CommentSicko must receive and persist the candidate why trail");
    }
    assert!(
        observed
            .as_ref()
            .is_some_and(|turns| turns.iter().skip(1).any(|row| {
                turns[0]["params"]["threadId"].as_str().is_some_and(|thread| {
                    row["params"]["threadId"] == thread
                })
                    && row["params"]["input"][0]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("[RULE S01] at src/lib.rs")
                        && (!external_constraint || text.contains("Remove the unsupported Windows claim")))
            })),
        "real S01 correction must reach the fake worker on a subsequent turn: {}",
        f.supervisor_diagnostics()
    );
    assert!(
        !orch::evidence(&f.store, "one")
            .unwrap()
            .iter()
            .any(|row| row.kind == "verify"),
        "unfixed slop must not reach VERIFY"
    );
    assert!(evidence.iter().any(|event| {
        event.kind == "candidate_slop" && event.unit.as_deref() == Some("one")
            && event.data["detail"]["slop"] == json!({"rule_id": "S01", "location": "src/lib.rs:1"})
    }), "Watch must receive the S01 rule and location");
    assert!(
        exit.is_some_and(|status| status.success()),
        "the supervisor must stop after the lint check: {}",
        f.supervisor_diagnostics()
    );
}

fn open_fixture_goal(f: &mut Fixture) -> String {
    let goal = axiom::goal::open(
        &f.home,
        "engine-integration",
        "Keep the saved result in the engine fixture",
        f.repo.to_str(),
    )
    .unwrap();
    f.store = orch::store_for_goal(&f.home, &goal).unwrap();
    fs::create_dir_all(f.store.join("inbox")).unwrap();
    fs::write(f.store.join("units.tsv"), HEADER).unwrap();
    goal.wish_id.unwrap()
}

#[test]
fn selected_pstack_skill_reaches_the_real_core_packet() {
    let mut f = Fixture::new();
    open_fixture_goal(&mut f);
    let output = f.orch().arg("packet").output().unwrap();
    assert!(
        output.status.success(),
        "active wish must build a core packet: {}",
        detail(&output)
    );
    let value = serde_json::from_slice::<Value>(&output.stdout).unwrap();
    let text = value.as_str().unwrap().replace("\r\n", "\n");
    let selected = axiom::engine::pstack::skill("show-me-your-work")
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        text.contains(selected.trim()),
        "core packet must carry the selected dispatcher skill text"
    );
}

#[test]
fn hosted_wish_dispatches_with_and_without_a_saved_map() {
    use axiom::service::{client::Client, protocol::StartRequest};

    let mut f = Fixture::new();
    let dispatcher = f.home.join("dispatcher.py");
    fs::write(&dispatcher, r#"import json, sys
prompt = sys.stdin.read()
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'prompt': prompt}), file=sys.stderr, flush=True)
answer = {'decision':'continue', 'reason':'fixture dispatch'}
request = next(line for line in prompt.splitlines() if line.startswith('Request: '))
def module(name, path, depends):
    reason = '' if depends == 'none' else f'DEPENDS_REASON {depends} supplies the fixture API\n'
    return (f'## {name}\nPURPOSE fixture\nPATHS {path}\nDEPENDS {depends}\n{reason}'
            f'CONTRACT USAGE fixture()\nDOC {path}\nACCEPT {path} `echo accepted`\nSERVES P1\n\n')
if 'phase-write-plan' in request:
    answer = {'decision':'ruled plan', 'reason':'fixture planning', 'action':'plan',
              'content':'### P1 Fixture change\n\nChange the fixture.\n'}
elif 'phase-write-map' in request:
    answer = {'decision':'single-file map', 'reason':'fixture mapping', 'action':'map',
              'content':module('fixture-single', 'src/lib.rs', 'none')}
elif 'phase-reject-map' in request:
    answer = {'decision':'multi-module map', 'reason':'fixture mapping', 'action':'map',
              'content':'ALTERNATIVES one shared module\n' + module('fixture-parent', 'src/lib.rs', 'none') +
                        module('fixture-child', 'Cargo.toml', 'fixture-parent')}
print(json.dumps({'type':'result', 'subtype':'success', 'is_error':False,
    'result':json.dumps(answer)}))
"#).unwrap();
    let calls = f.home.join("dispatcher.jsonl");
    let flag = format!("--fake-log={}", calls.display());
    let python = common::compact_python(&f.home.join("fixture-python"));
    let mut command = f.cli();
    common::set_home(&mut command, &f.home);
    let process = FixtureChild(command.args(["serve", "--no-tray"])
        .env("AXIOM_CLAUDE_CMD", json!([python, "-I", dispatcher, flag]).to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn().unwrap());
    let deadline = || Instant::now() + Duration::from_secs(30);
    let client = wait_until(deadline(), || Client::connect(&f.home).ok()).unwrap();
    struct HostedFixture {
        client: Client,
        process: FixtureChild,
    }
    impl Drop for HostedFixture {
        fn drop(&mut self) {
            if self.client.quit(true).is_ok() {
                let _ = wait_until(Instant::now() + Duration::from_secs(30), || {
                    self.process.0.try_wait().ok().flatten()
                });
            }
        }
    }
    let mut service = HostedFixture { client, process };
    let client = &service.client;
    let wish = "Use autopilot-stack for the hosted fixture";
    let handle = client.start(StartRequest {
        wish: wish.into(),
        cwd: f.repo.display().to_string(),
        ..StartRequest::default()
    }).unwrap();
    let running = || wait_until(deadline(), || {
        let view = client.snapshot().unwrap().wishes.remove(0);
        (view.state == "running").then_some(view.session).flatten()
    });
    let id = running().unwrap_or_else(|| panic!("the service-hosted wish must start under its supervisor: {:?}", client.snapshot()));
    let goal = axiom::goal::load(&f.home, &id).unwrap().unwrap();
    f.store = orch::store_for_goal(&f.home, &goal).unwrap();
    assert_eq!(orch::supervise::status(&f.store).unwrap()["running"], true);
    assert!(!f.store.join("modules.md").exists());

    let check_decision = |marker: &str, count: usize, resolved: usize, module: Option<&str>| {
        client.interject(&handle, marker).unwrap();
        let call = wait_until(deadline(), || {
            rows(&calls).into_iter().find(|row| row["prompt"].as_str()
                .is_some_and(|prompt| prompt.contains(marker)))
        }).expect("the real supervisor must deliver the pending decision packet");
        let prompt = call["prompt"].as_str().unwrap();
        assert!(prompt.contains(wish));
        if let Some(module) = module {
            assert!(prompt.contains(module), "the dispatcher must see the persisted map: {module}");
        } else {
            assert!(!prompt.contains("- fixture-child [waiting fixture-parent]"));
        }
        wait_until(deadline(), || {
            let events = base::events::read_events(&f.store, 0).unwrap();
            (events.iter().filter(|event| event.kind == "decision_resolved").count() == resolved)
                .then_some(())
        }).expect("the supervisor must apply each core decision exactly once");
        let log = fs::read_to_string(f.store.join("decisions.tsv")).unwrap();
        assert_eq!(log.lines().filter(|line| line.contains("fixture dispatch")).count(), count);
    };
    check_decision("phase-unmapped-only", 1, 1, None);

    let apply = |marker: &str, decision: &str| {
        client.interject(&handle, marker).unwrap();
        wait_until(deadline(), || {
            let events = base::events::read_events(&f.store, 0).unwrap();
            let result = events.iter().find(|event| {
                event.kind == "supervisor_decision" && event.data["status"] == "RESULT"
                    && event.data["detail"]["row"]["answer"]["decision"] == decision
            })?.data["id"].clone();
            events.into_iter().find(|event| {
                event.kind == "supervisor_decision" && event.data["id"] == result
                    && matches!(event.data["status"].as_str(), Some("DONE" | "NOT_APPLIED"))
            }).map(|event| event.data)
        }).expect("the hosted supervisor must record the typed decision outcome")
    };
    assert_eq!(apply("phase-write-plan", "ruled plan")["status"], "DONE");
    assert_eq!(fs::read_to_string(f.store.join("astra/plan-final.md")).ok().as_deref(),
        Some("### P1 Fixture change\n\nChange the fixture.\n"),
        "the hosted typed plan must persist through orch decide");
    let refused = apply("phase-reject-map", "multi-module map");
    assert_eq!(refused["status"], "NOT_APPLIED");
    assert_eq!(refused["reason"], "arena_required", "{refused}");
    assert!(!f.store.join("modules.md").exists(), "refused map must stay unavailable to dispatch");
    let accepted = apply("phase-write-map", "single-file map");
    assert_eq!(accepted["status"], "DONE", "{accepted}");
    let mapped = fs::read_to_string(f.store.join("modules.md")).unwrap();
    assert_eq!(orch::parse_map(&mapped).unwrap().modules[0].id, "fixture-single");
    let decisions = fs::read_to_string(f.store.join("decisions.tsv")).unwrap();
    assert_eq!(decisions.lines().filter(|line| line.contains("\tplan\truled plan\t")).count(), 1);
    assert_eq!(decisions.lines().filter(|line| line.contains("\tmap\tsingle-file map\t")).count(), 1);
    check_decision("phase-with-typed-map", 2, 4, Some("- fixture-single ["));

    client.stop(&handle).unwrap();
    wait_until(deadline(), || {
        (client.snapshot().unwrap().wishes[0].state == "ended"
            && orch::supervise::status(&f.store).unwrap()["running"] == false).then_some(())
    }).expect("stopping the hosted wish must stop the real supervisor");

    f.map(&format!("{}{}",
        block("fixture-parent", "src/", "none", "echo accepted"),
        block("fixture-child", "tests/", "fixture-parent", "echo accepted"),
    ));
    assert_eq!(client.resume(&handle, None).unwrap(), handle);
    assert_eq!(running().as_deref(), Some(id.as_str()));
    check_decision("phase-with-saved-map", 3, 5, Some("- fixture-child [waiting fixture-parent]"));
    client.quit(true).unwrap();
    assert!(wait_until(deadline(), || service.process.0.try_wait().unwrap()).unwrap().success());
    assert_eq!(orch::supervise::status(&f.store).unwrap()["running"], false);
}

#[test]
fn a_cold_core_decision_is_replayed_after_the_real_supervisor_is_killed() {
    let mut f = Fixture::new();
    open_fixture_goal(&mut f);
    base::events::append_event(
        &f.store,
        "core_decision_pending",
        None,
        None,
        json!({"id":"restart-decision","message":"Resume this fixture decision"}),
    )
    .unwrap();
    let script = f.home.join("decision.py");
    fs::write(
        &script,
        r#"import json, sys, time
prompt = sys.stdin.read()
phase = sys.argv[1]
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'phase': phase, 'prompt': prompt}), file=sys.stderr, flush=True)
if phase == 'hold':
    time.sleep(60)
print(json.dumps({"type":"result","subtype":"success","is_error":False,
    "result":json.dumps({"decision":"continue","reason":"fixture recovery"})}))
"#,
    )
    .unwrap();
    let entered = f.home.join("decision-calls.jsonl");
    let flag = format!("--fake-log={}", entered.display());
    let start = |phase| {
        let mut cli = f.orch();
        cli.env(
            "AXIOM_CLAUDE_CMD",
            json!([common::python(), "-I", script, phase, flag]).to_string(),
        );
        f.start_supervisor(1, cli)
    };
    let mut first = start("hold");
    let open = wait_until(Instant::now() + Duration::from_secs(60), || {
        let observed = rows(&entered).iter().any(|row| row["phase"] == "hold");
        (observed || first.0.try_wait().unwrap().is_some()).then_some(observed)
    });
    assert_eq!(
        open,
        Some(true),
        "a pending decision must reach the fake CLI through the real supervisor: {}",
        format!(
            "{}; events={:?}",
            f.supervisor_diagnostics(),
            base::events::read_events(&f.store, 0)
                .unwrap()
                .into_iter()
                .filter(|row| row.data["id"] == "restart-decision")
                .collect::<Vec<_>>()
        )
    );
    let cut = Instant::now();
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    let mut second = start("resume");
    let recovered = wait_until(cut + Duration::from_secs(60), || {
        let events = base::events::read_events(&f.store, 0).unwrap();
        let terminal = events
            .iter()
            .filter(|event| {
                event.kind == "supervisor_decision"
                    && event.data["id"] == "restart-decision"
                    && event.data["status"] == "DONE"
            })
            .count();
        let calls = rows(&entered).len();
        ((terminal > 0 && calls > 0) || second.0.try_wait().unwrap().is_some())
            .then_some((calls, terminal))
    });
    let recovery = cut.elapsed();
    orch::supervise::stop(&f.store).unwrap();
    let exit = wait_until(Instant::now() + Duration::from_secs(30), || {
        second.0.try_wait().unwrap()
    });
    assert_eq!(recovered, Some((2, 1)),
        "the mid-call cut must replay one decision within 60 seconds and persist one completion: {:?}; {}",
        base::events::read_events(&f.store, 0).unwrap().into_iter().filter(|event| event.data["id"] == "restart-decision").collect::<Vec<_>>(), f.supervisor_diagnostics());
    assert!(
        exit.is_some_and(|status| status.success()),
        "the restarted supervisor must release its locks: {}",
        f.supervisor_diagnostics()
    );

    let log = fs::read_to_string(f.store.join("decisions.tsv")).unwrap();
    assert_eq!(log.lines().count(), 2, "replay must publish one decision row");
    let selected = axiom::engine::pstack::skill("show-me-your-work").unwrap();
    let digest = base::sha256_hex(selected.as_bytes());
    let selected = selected.replace("\r\n", "\n");
    let phases = rows(&entered);
    for row in &phases {
        let prompt = row["prompt"].as_str().unwrap().replace("\r\n", "\n");
        assert!(prompt.contains(selected.trim()),
            "each live supervisor dispatch must send the complete selected skill ({})",
            row["phase"]);
    }
    let max_prompt = phases.iter().map(|row| {
        base::estimate_context_tokens(row["prompt"].as_str().unwrap())
    }).max().unwrap();
    assert!(max_prompt < 200_000, "the fixture Claude context must stay below the ruled limit");
    let claims = base::events::read_events(&f.store, 0).unwrap().into_iter()
        .filter(|event| event.data["id"] == "restart-decision" && event.data["status"] == "STARTED")
        .collect::<Vec<_>>();
    assert_eq!(claims.len(), 2);
    assert_ne!(claims[0].data["session"], claims[1].data["session"]);
    for claim in claims {
        let id = claim.data["session"].as_str().unwrap();
        let manifest: Value = serde_json::from_slice(&fs::read(f.store.join("packets").join(format!("{id}.json"))).unwrap()).unwrap();
        assert!(manifest["leaves"].as_array().unwrap().iter().any(|leaf|
            leaf["path"] == "skills/show-me-your-work/SKILL.md" && leaf["sha256"] == digest
        ), "the dispatched decision must attest the whole selected leaf: {}", manifest["leaves"]);
    }
    eprintln!("mid-decision recovery {:.3}s, largest fake Claude prompt {} estimated tokens",
        recovery.as_secs_f64(), max_prompt);
}
