mod common;

use axiom::{base, orch, service::{client::Client, protocol::StartRequest}};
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

struct HostedFixture {
    client: Client,
    process: FixtureChild,
}

impl Drop for HostedFixture {
    fn drop(&mut self) {
        if self.client.quit(true).is_ok() {
            let _ = wait_until(hosted_deadline(), || self.process.0.try_wait().ok().flatten());
        }
    }
}

fn hosted_deadline() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

fn hosted_fixture(f: &Fixture, script: &str) -> HostedFixture {
    let dispatcher = f.home.join("dispatcher.py");
    fs::write(&dispatcher, script).unwrap();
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
    let client = wait_until(hosted_deadline(), || Client::connect(&f.home).ok()).unwrap();
    HostedFixture { client, process }
}

fn start_hosted(client: &Client, f: &mut Fixture, wish: &str) -> (String, String) {
    let handle = client.start(StartRequest {
        wish: wish.into(),
        cwd: f.repo.display().to_string(),
        ..StartRequest::default()
    }).unwrap();
    let id = hosted_running(client).unwrap_or_else(|| {
        panic!("the service-hosted wish must start under its supervisor: {:?}", client.snapshot())
    });
    let goal = axiom::goal::load(&f.home, &id).unwrap().unwrap();
    f.store = orch::store_for_goal(&f.home, &goal).unwrap();
    assert_eq!(orch::supervise::status(&f.store).unwrap()["running"], true);
    (handle, id)
}

fn hosted_running(client: &Client) -> Option<String> {
    wait_until(hosted_deadline(), || {
        let view = client.snapshot().unwrap().wishes.remove(0);
        (view.state == "running").then_some(view.session).flatten()
    })
}

fn stop_hosted(client: &Client, handle: &str, store: &Path) {
    client.stop(handle).unwrap();
    wait_until(hosted_deadline(), || {
        (client.snapshot().unwrap().wishes[0].state == "ended"
            && orch::supervise::status(store).unwrap()["running"] == false).then_some(())
    }).expect("stopping the hosted wish must stop the real supervisor");
}

#[test]
fn hosted_start_persists_one_planning_ticket_without_interjection() {
    let mut f = Fixture::new();
    let service = hosted_fixture(&f, r#"import json, sys
prompt = sys.stdin.read()
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'prompt': prompt}), file=sys.stderr, flush=True)
answer = {'decision':'initial plan', 'reason':'fixture planning', 'action':'plan',
          'content':'### Boot17 The first plan\n\nPlan from start.\n'}
print(json.dumps({'type':'result', 'subtype':'success', 'is_error':False,
    'result':json.dumps(answer)}))
"#);
    let client = &service.client;
    let wish = "Use autopilot-stack to plan this fixture";
    let (handle, id) = start_hosted(client, &mut f, wish);
    let read_events = || base::events::read_events(&f.store, 0).unwrap();
    let plan = f.store.join("astra/plan-final.md");
    let ticket = wait_until(Instant::now() + Duration::from_secs(10), || {
        read_events().into_iter().find(|event| event.kind == "core_decision_pending")
    }).expect("IPC start alone must durably enqueue the first planning ticket");
    let ticket_id = ticket.data["id"].as_str().unwrap();
    wait_until(hosted_deadline(), || read_events().into_iter().find(|event| {
        event.kind == "supervisor_decision" && event.data["id"] == ticket_id
            && event.data["status"] == "DONE"
    })).expect("the initial plan must apply through the real supervisor");
    assert!(fs::read_to_string(plan).unwrap().contains("### Boot17 The first plan"));
    let calls = f.home.join("dispatcher.jsonl");
    assert!(rows(&calls)[0]["prompt"].as_str().unwrap().contains(wish));

    stop_hosted(client, &handle, &f.store);
    assert_eq!(client.resume(&handle, None).unwrap(), handle);
    assert_eq!(hosted_running(client).as_deref(), Some(id.as_str()));
    stop_hosted(client, &handle, &f.store);
    let events = read_events();
    let planning = |kind: &str| events.iter()
        .filter(|event| event.kind == kind && event.data["id"] == "plan/start").count();
    assert_eq!(planning("core_decision_pending"), 1);
    assert_eq!(planning("decision_resolved"), 1);
    assert_eq!(rows(&calls).iter().filter(|row| row["prompt"].as_str()
        .is_some_and(|prompt| prompt.contains("Decision: plan/start"))).count(), 1,
        "replay must not dispatch the initial planning ticket again");
}

#[test]
fn hosted_wish_dispatches_with_and_without_a_saved_map() {
    let mut f = Fixture::new();
    let mut service = hosted_fixture(&f, r#"import json, re, sys
prompt = sys.stdin.read()
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'prompt': prompt}), file=sys.stderr, flush=True)
answer = {'decision':'continue', 'reason':'fixture dispatch'}
request = next(line for line in prompt.splitlines() if line.startswith('Request: '))
def module(name, path, depends, serves):
    reason = '' if depends == 'none' else f'DEPENDS_REASON {depends} supplies the fixture API\n'
    return (f'## {name}\nPURPOSE fixture\nPATHS {path}\nDEPENDS {depends}\n{reason}'
            f'CONTRACT USAGE fixture()\nDOC {path}\nACCEPT {path} `echo accepted`\nSERVES {serves}\n\n')
if 'phase-write-plan' in request or json.loads(request[9:]).get('phase') == 'plan':
    answer = {'decision':'ruled plan', 'reason':'fixture planning', 'action':'plan',
              'content':'### Ship17 Change the fixture\n\n' + 'Background detail. ' * 5000 +
                        '\n\n### Fixture29 Verify the change\n\nVerify the fixture.\n'}
elif 'phase-write-map' in request or 'phase-reject-map' in request:
    plan = re.search(r'(?m)^PLAN ITEMS \(astra/plan-final\.md\):\n((?:- [^\n]+\n)+)', prompt)
    items = re.findall(r'(?m)^- (\S+)', plan[1]) if plan else []
    serves = ' '.join(items) or 'missing-plan-items'
    if 'phase-write-map' in request:
        answer = {'decision':'single-file map', 'reason':'fixture mapping', 'action':'map',
                  'content':module('fixture-single', 'src/lib.rs', 'none', serves)}
    else:
        answer = {'decision':'multi-module map', 'reason':'fixture mapping', 'action':'map',
                  'content':'ALTERNATIVES one shared module\n' +
                            module('fixture-parent', 'src/lib.rs', 'none', serves) +
                            module('fixture-child', 'Cargo.toml', 'fixture-parent', serves)}
elif json.loads(request[9:]).get('phase') == 'map':
    answer = {'decision':'map deferred', 'reason':'fixture waits for the owner map'}
print(json.dumps({'type':'result', 'subtype':'success', 'is_error':False,
    'result':json.dumps(answer)}))
"#);
    let calls = f.home.join("dispatcher.jsonl");
    let client = &service.client;
    let wish = "Use autopilot-stack for the hosted fixture";
    let (handle, id) = start_hosted(client, &mut f, wish);
    let deadline = hosted_deadline;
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
            (events.iter().filter(|event| event.kind == "decision_resolved"
                && !matches!(event.data["id"].as_str(), Some("plan/start" | "map/start"))).count() == resolved)
                .then_some(())
        }).expect("the supervisor must apply each core decision exactly once");
        let log = fs::read_to_string(f.store.join("decisions.tsv")).unwrap();
        assert_eq!(log.lines().filter(|line| line.contains("fixture dispatch")).count(), count);
    };
    check_decision("phase-unmapped-only", 1, 1, None);

    let apply = |marker: Option<&str>, decision: &str| {
        if let Some(marker) = marker {
            client.interject(&handle, marker).unwrap();
        }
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
    let startup_ticket = base::events::read_events(&f.store, 0).unwrap().iter()
        .any(|event| event.kind == "core_decision_pending" && event.data["phase"] == "plan");
    assert_eq!(apply((!startup_ticket).then_some("phase-write-plan"), "ruled plan")["status"], "DONE");
    let plan = fs::read_to_string(f.store.join("astra/plan-final.md"))
        .expect("the hosted typed plan must persist through orch decide");
    assert_eq!(plan, format!("### Ship17 Change the fixture\n\n{}\n\n### Fixture29 Verify the change\n\nVerify the fixture.\n",
        "Background detail. ".repeat(5000)), "the complete typed plan must persist through orch decide");
    let expected: Vec<_> = orch::parse_plan(&plan).into_iter().map(|item| item.id).collect();
    assert_eq!(expected, ["Ship17", "Fixture29"]);
    wait_until(deadline(), || f.store.join("arena/map/ready.json").exists().then_some(()))
        .expect("the supervisor must run the map arena for the saved plan before any map is ruled");
    let refused = apply(Some("phase-reject-map"), "multi-module map");
    assert_eq!(refused["reason"], "arena_reframe", "the map dispatcher must see the saved plan items before arena validation: {refused}");
    assert_eq!(refused["status"], "NOT_APPLIED");
    let ready: Value = serde_json::from_slice(&fs::read(f.store.join("arena/map/ready.json")).unwrap()).unwrap();
    assert_eq!(ready["reframe"], true, "failed map runners must leave a reframed arena, not an unrefereed map: {ready}");
    assert!(!f.store.join("arena/map/closed.json").exists(), "a reframed map arena must never close");
    assert!(!f.store.join("modules.md").exists(), "refused map must stay unavailable to dispatch");
    let accepted = apply(Some("phase-write-map"), "single-file map");
    assert_eq!(accepted["status"], "DONE", "{accepted}");
    let mapped = fs::read_to_string(f.store.join("modules.md")).unwrap();
    let map = orch::parse_map(&mapped).unwrap();
    assert_eq!(map.modules[0].id, "fixture-single");
    assert_eq!(map.modules[0].serves, expected);
    let dispatch = rows(&calls).into_iter().find(|row| {
        row["prompt"].as_str().is_some_and(|prompt| prompt.contains("phase-write-map"))
    }).unwrap();
    let packet = dispatch["prompt"].as_str().unwrap().split_once("\n\n").unwrap().1;
    assert!(base::estimate_context_tokens(packet) <= 4000);
    assert!(packet.contains("Change the fixture") && packet.contains("Verify the change"));
    let decisions = fs::read_to_string(f.store.join("decisions.tsv")).unwrap();
    assert_eq!(decisions.lines().filter(|line| line.contains("\tplan\truled plan\t")).count(), 1);
    assert_eq!(decisions.lines().filter(|line| line.contains("\tmap\tsingle-file map\t")).count(), 1);
    let extra = usize::from(!startup_ticket);
    check_decision("phase-with-typed-map", 2, 3 + extra, Some("- fixture-single ["));

    stop_hosted(client, &handle, &f.store);

    f.map(&format!("{}{}",
        block("fixture-parent", "src/", "none", "echo accepted"),
        block("fixture-child", "tests/", "fixture-parent", "echo accepted"),
    ));
    assert_eq!(client.resume(&handle, None).unwrap(), handle);
    assert_eq!(hosted_running(client).as_deref(), Some(id.as_str()));
    check_decision("phase-with-saved-map", 3, 4 + extra, Some("- fixture-child [waiting fixture-parent]"));
    client.quit(true).unwrap();
    assert!(wait_until(deadline(), || service.process.0.try_wait().unwrap()).unwrap().success());
    assert_eq!(orch::supervise::status(&f.store).unwrap()["running"], false);
}

#[test]
fn hosted_new_task_turn_uses_the_committed_checkout_and_playbook() {
    let mut f = Fixture::new();
    let service = hosted_fixture(&f, r#"import json, os, sys
prompt = sys.stdin.read()
request = json.loads(next(line[9:] for line in prompt.splitlines() if line.startswith('Request: ')))
schema = next((json.loads(line.split(': ', 1)[1]) for line in prompt.splitlines()
               if line.startswith('Respond with a JSON object matching: ')), {})
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'prompt': prompt, 'cwd': os.getcwd(), 'request': request}),
      file=sys.stderr, flush=True)
answer = {'decision':'initial plan', 'reason':'fixture planning', 'action':'plan',
          'content':'### Route17 Inspect the checkout\n\nPlan the work.\n'}
if request.get('message', '').startswith('new task:'):
    answer = {'decision':'separate wish', 'reason':'fixture new task'}
    if 'new_task' in schema.get('properties', {}).get('action', {}).get('enum', []):
        answer['action'] = 'new_task'
elif request.get('message') == 'phase-before-new-task':
    answer = {'decision':'acknowledge', 'reason':'fixture prior interjection'}
print(json.dumps({'type':'result', 'subtype':'success', 'is_error':False,
    'total_cost_usd':0.25, 'usage':{'input_tokens':12,'output_tokens':7},
    'result':json.dumps(answer)}))
"#);
    let client = &service.client;
    let (handle, id) = start_hosted(client, &mut f, "Use autopilot-stack for the original wish");
    let original = axiom::goal::load(&f.home, &id).unwrap().unwrap();
    client.interject(&handle, "phase-before-new-task").unwrap();
    wait_until(hosted_deadline(), || base::events::read_events(&f.store, 0).unwrap().into_iter()
        .find(|event| event.kind == "decision_resolved" && event.data["id"] == "steer-ij-1"))
        .expect("an earlier completed interjection must still go through the normal decision path");
    let message = "new task: figure it out for the replacement checkout";
    client.interject(&handle, message).unwrap();
    let replaced = wait_until(Instant::now() + Duration::from_secs(10), || {
        let next = axiom::goal::load(&f.home, &id).unwrap()?;
        (next.wish_id != original.wish_id).then_some(next)
    }).unwrap_or_else(|| {
        let events: Vec<_> = base::events::read_events(&f.store, 0).unwrap().into_iter()
            .filter(|event| event.kind == "supervisor_decision" && event.data["id"] == "steer-ij-2")
            .map(|event| event.data).collect();
        panic!("a hosted new_task decision must durably replace the active wish: {events:?}; {}",
            fs::read_to_string(f.store.join("supervise.log")).unwrap_or_default());
    });
    assert_eq!(replaced.wish, message);
    assert_eq!(replaced.other["playbook"], "figure-it-out");
    let parked = axiom::goal::load(&f.home, original.wish_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!(parked.status, "waiting");
    let next = orch::store_for_goal(&f.home, &replaced).unwrap();
    let receipts = axiom::engine::interjections::receipts(&f.store).unwrap();
    let receipt = receipts.iter().find(|receipt| receipt.id == "ij-2").unwrap();
    let states: Vec<_> = receipt.states.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(states, ["interjection_sent", "interjection_received", "interjection_classified", "interjection_applied"]);
    let calls = f.home.join("dispatcher.jsonl");
    let checkout = Path::new(replaced.cwd.as_deref().unwrap());
    assert!(checkout.join(".git").is_file());
    let first = wait_until(hosted_deadline(), || rows(&calls).into_iter().find(|row| {
        row["cwd"].as_str().is_some_and(|cwd| Path::new(cwd).file_name() == checkout.file_name())
    })).unwrap_or_else(|| {
        let seen: Vec<_> = rows(&calls).into_iter().map(|row| row["cwd"].clone()).collect();
        let events: Vec<_> = base::events::read_events(&next, 0).unwrap_or_default().into_iter()
            .filter(|event| event.kind == "supervisor_decision").map(|event| event.data).collect();
        panic!("the replacement wish must dispatch its first turn from {checkout:?}: calls {seen:?}; events {events:?}; {:?}; {}",
            client.snapshot(), fs::read_to_string(next.join("supervise.log")).unwrap_or_default());
    });
    assert_ne!(checkout.canonicalize().unwrap(), f.repo.canonicalize().unwrap());
    assert_eq!(first["request"]["phase"], "plan");
    assert!(first["prompt"].as_str().unwrap().contains("PLAYBOOK: figure-it-out"));
    assert!(first["prompt"].as_str().unwrap().contains(message));
    assert_eq!(orch::supervise::status(&f.store).unwrap()["running"], false);
    let prior_events = base::events::read_events(&f.store, 0).unwrap();
    assert!(prior_events.iter().any(|event| event.kind == "decision_resolved" && event.data["id"] == "steer-ij-2"));
    assert!(prior_events.iter().any(|event| event.kind == "supervisor_decision"
        && event.data["id"] == "steer-ij-2" && event.data["status"] == "RESULT"
        && event.data["detail"]["input_tokens"] == 12 && event.data["detail"]["output_tokens"] == 7));
    wait_until(hosted_deadline(), || {
        let view = client.snapshot().unwrap().wishes.remove(0);
        (view.text == message && Path::new(&view.cwd).canonicalize().ok() == checkout.canonicalize().ok()).then_some(())
    }).expect("the same service handle must report the replacement wish and checkout");
    wait_until(hosted_deadline(), || next.join("astra/plan-final.md").is_file().then_some(()))
        .expect("the first turn must save its plan in the replacement store");
    let next_events = base::events::read_events(&next, 0).unwrap();
    let first_result = next_events.iter().find(|event| event.kind == "supervisor_decision"
        && event.data["status"] == "RESULT").unwrap();
    let dispatched = Path::new(first_result.data["detail"]["row"]["repo"].as_str().unwrap());
    assert_eq!(dispatched.canonicalize().unwrap(), checkout.canonicalize().unwrap());
    let policy: Value = serde_json::from_slice(&fs::read(next.join("merge-policy.json")).unwrap()).unwrap();
    assert_eq!(policy["land"], false);
    stop_hosted(client, &handle, &next);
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
    let python = common::compact_python(&f.home.join("fixture-python"));
    let start = |phase| {
        let mut cli = f.orch();
        cli.env(
            "AXIOM_CLAUDE_CMD",
            json!([python, "-I", script, phase, flag]).to_string(),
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

const PLANNING_DISPATCHER: &str = include_str!("fixtures/planning_dispatcher.py");

struct CliWish {
    store: PathBuf,
}

impl Drop for CliWish {
    fn drop(&mut self) {
        let _ = orch::supervise::stop(&self.store);
        wait_until(hosted_deadline(), || {
            orch::supervise::status(&self.store).ok()
                .filter(|status| status["running"] == false).map(|_| ())
        });
    }
}

fn cli_wish(f: &mut Fixture, wish: &str) -> CliWish {
    let dispatcher = f.home.join("dispatcher.py");
    fs::write(&dispatcher, PLANNING_DISPATCHER).unwrap();
    let flag = format!("--fake-log={}", f.home.join("dispatcher.jsonl").display());
    let python = common::compact_python(&f.home.join("fixture-python"));
    let out = f.cli()
        .env("AXIOM_CLAUDE_CMD", json!([python, "-I", dispatcher, flag]).to_string())
        .env("AXIOM_CODEX_MAX_PARALLEL", "1")
        .stdin(Stdio::null())
        .args(["wish", wish])
        .output().unwrap();
    assert!(out.status.success(), "axiom wish must start the supervised wish: {}", detail(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("running under the supervisor"),
        "the autopilot-stack wish must hand over to the supervisor: {}", detail(&out));
    let session = fs::read_dir(f.home.join("goals")).unwrap().map(Result::unwrap)
        .map(|row| row.path()).find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .expect("axiom wish must persist its goal");
    let id = session.file_stem().unwrap().to_str().unwrap().to_owned();
    let goal = axiom::goal::load(&f.home, &id).unwrap().unwrap();
    f.store = orch::store_for_goal(&f.home, &goal).unwrap();
    f.git(&["update-ref", &format!("refs/heads/integration/{}", goal.wish_id.unwrap()), "HEAD"]);
    CliWish { store: f.store.clone() }
}

fn decision_done(store: &Path, id: &str) -> Option<Value> {
    base::events::read_events(store, 0).unwrap().into_iter().find(|event| {
        event.kind == "supervisor_decision" && event.data["id"] == id
            && matches!(event.data["status"].as_str(), Some("DONE" | "NOT_APPLIED" | "NOT_RUN"))
    }).map(|event| event.data)
}

fn pending_ids(store: &Path) -> Vec<String> {
    base::events::read_events(store, 0).unwrap().into_iter()
        .filter(|event| event.kind == "core_decision_pending")
        .map(|event| event.data["id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn cli_wish_writes_one_planning_ticket_and_plans() {
    let mut f = Fixture::new();
    let _wish = cli_wish(&mut f, "Use autopilot-stack to plan this CLI fixture");
    let planned = pending_ids(&f.store);
    assert_eq!(planned, ["plan/start"],
        "axiom wish must durably enqueue exactly one planning ticket before it returns");
    let done = wait_until(hosted_deadline(), || decision_done(&f.store, "plan/start"));
    assert_eq!(done.as_ref().map(|data| data["status"].clone()), Some(json!("DONE")),
        "the supervisor started by axiom wish must apply the plan: {done:?}");
    let plan = fs::read_to_string(f.store.join("astra/plan-final.md")).unwrap();
    assert!(plan.contains("### Cli17 Change the fixture"), "{plan}");
    let calls = rows(&f.home.join("dispatcher.jsonl"));
    assert!(calls[0]["prompt"].as_str().unwrap().contains("plan this CLI fixture"),
        "the planning packet must carry the wish");
    assert_eq!(pending_ids(&f.store).iter().filter(|id| *id == "plan/start").count(), 1,
        "planning must be requested once");
}

#[test]
fn saved_plan_requests_map_and_dispatch_without_owner_input() {
    let mut f = Fixture::new();
    let _wish = cli_wish(&mut f, "Use autopilot-stack to map this CLI fixture");
    let mapped = wait_until(hosted_deadline(), || decision_done(&f.store, "map/start"));
    assert_eq!(mapped.as_ref().map(|data| data["status"].clone()), Some(json!("DONE")),
        "a saved plan must lead to a module-map request that applies without owner input: {mapped:?}; pending={:?}",
        pending_ids(&f.store));
    let map = orch::parse_map(&fs::read_to_string(f.store.join("modules.md")).unwrap()).unwrap();
    assert_eq!(map.modules[0].id, "fixture-single");
    assert_eq!(map.modules[0].serves, ["Cli17", "Cli29"], "the map request must carry the saved plan items");
    briefs_follow_the_saved_map(&f, &map);
    let calls = rows(&f.home.join("dispatcher.jsonl"));
    let brief = calls.iter().filter_map(|row| row["prompt"].as_str())
        .find(|prompt| prompt.contains("Role: architect"))
        .expect("the architect must receive the module brief request");
    assert!(brief.contains("fixture-single") && brief.contains("Cli17"),
        "the architect packet must carry the saved map and plan items");
    let events = base::events::read_events(&f.store, 0).unwrap();
    let requested: Vec<_> = events.iter().filter(|event| event.kind.ends_with("_pending"))
        .map(|event| event.data["id"].as_str().unwrap_or_default()).collect();
    assert_eq!(requested, ["plan/start", "map/start", "brief/fixture-single"],
        "each planning step must be requested exactly once, in order");
    assert!(!events.iter().any(|event| event.data["interjection"].is_string()),
        "no owner input may drive plan, map or dispatch");
}

fn briefs_follow_the_saved_map(f: &Fixture, map: &orch::Map) {
    for module in &map.modules {
        let id = format!("brief/{}", module.id);
        let briefed = wait_until(hosted_deadline(), || decision_done(&f.store, &id));
        assert_eq!(briefed.as_ref().map(|data| data["status"].clone()), Some(json!("DONE")),
            "a saved map must lead to a module brief without owner input: {id} {briefed:?}");
        let units = orch::read_units(&f.store).unwrap();
        let unit = units.iter().find(|unit| unit.id == module.id && unit.track == module.id)
            .unwrap_or_else(|| panic!("the module brief must register the unit of {}", module.id));
        let text = fs::read_to_string(&unit.brief).unwrap();
        let line = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)).map(str::trim).map(str::to_owned);
        assert_eq!((line("SCOPE "), line("SERVES "), line("CONTRACT ")),
            (Some(module.paths.join(" ")), Some(module.serves.join(" ")), Some(module.contract.clone())),
            "the architect must write the brief from the saved module entry it received: {text}");
        let dispatched = wait_until(hosted_deadline(), || {
            let status = orch::supervise::status(&f.store).ok()?;
            status["steps"].get(&module.id).cloned()
        });
        assert!(dispatched.is_some(), "the supervisor must dispatch {} without owner input: {:?}",
            module.id, orch::supervise::status(&f.store));
    }
}

fn architect_roster(home: &Path, runners: &[&str]) {
    let models = json!({"version":1,"models":{"core":{"planning":"opus"},
        "arena_runners":runners,"architect_runners":runners,"cross_judge_pool":[]}});
    fs::create_dir_all(home.join("settings")).unwrap();
    base::atomic_write(&home.join("settings/models.json"), models.to_string().as_bytes()).unwrap();
}

#[test]
fn cli_wish_maps_through_the_map_arena_and_dispatches_every_module() {
    let mut f = Fixture::new();
    fs::write(f.repo.join("src/extra.rs"), "pub fn extra() {}\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "-qm", "extra"]);
    architect_roster(&f.home, &["claude-fable-5-2", "opus"]);
    let _wish = cli_wish(&mut f, "Use autopilot-stack to map this CLI fixture across modules");
    let mapped = wait_until(hosted_deadline() + Duration::from_secs(30), || decision_done(&f.store, "map/start"));
    assert_eq!(mapped.as_ref().map(|data| data["status"].clone()), Some(json!("DONE")),
        "a multi-module map must pass through the supervisor's closed map arena without owner input: {mapped:?}");
    let map = orch::parse_map(&fs::read_to_string(f.store.join("modules.md")).unwrap()).unwrap();
    let ids: Vec<_> = map.modules.iter().map(|module| module.id.as_str()).collect();
    assert_eq!(ids, ["fixture-core", "fixture-extra"], "the supervisor must map from the arena base, not a one-module answer");
    let closed: Value = serde_json::from_slice(&fs::read(f.store.join("arena/map/closed.json")).unwrap()).unwrap();
    let models: Vec<_> = closed["candidates"].as_array().unwrap().iter()
        .map(|arm| arm["seat"]["model"].as_str().unwrap_or_default()).collect();
    assert_eq!(models, ["claude-fable-5-2", "opus"], "both architect runners must have drafted a map");
    assert_eq!(closed["synthesis"]["base"], "candidate-1");
    assert!(closed["synthesis"]["verify"]["passed"] == true, "the arena close must record the map lint: {closed}");
    briefs_follow_the_saved_map(&f, &map);
    let events = base::events::read_events(&f.store, 0).unwrap();
    let requested: Vec<_> = events.iter().filter(|event| event.kind.ends_with("_pending"))
        .map(|event| event.data["id"].as_str().unwrap_or_default()).collect();
    assert_eq!(requested, ["plan/start", "map/start", "brief/fixture-core", "brief/fixture-extra"],
        "each planning step must be requested exactly once, in order");
    assert!(!events.iter().any(|event| event.data["interjection"].is_string()),
        "no owner input may drive plan, map or dispatch");
}

const SINGLE_MAP: &str = "## fixture-single\nPURPOSE fixture fixture-single\nPATHS src/lib.rs\nDEPENDS none\nCONTRACT USAGE fn fixture-single()\nDOC src/lib.rs\nACCEPT src/lib.rs `echo accepted`\nSERVES Cli17 Cli29\n\n";
const SINGLE_BRIEF: &str = "GOAL Implement module fixture-single.\nRISK trivial\nSCOPE src/lib.rs\nVERIFY cargo test --test lib\nSERVES Cli17 Cli29\nCONTRACT USAGE fn fixture-single()\nTEST_MATRIX\n  core | behaviour | src/lib.rs::fixture | fixture stays callable | cargo test --test lib\nCONTEXT\n  PATHS src/lib.rs\n  FILE_MAP src/lib.rs\n  GRAPH_PACKET unavailable\n";
const BRIEF_TICKET: &str = "brief/fixture-single";

fn saved_plan_and_map(f: &mut Fixture) {
    open_fixture_goal(f);
    fs::create_dir_all(f.store.join("astra")).unwrap();
    fs::write(f.store.join("astra/plan-final.md"),
        "### Cli17 Change the fixture\n\nChange it.\n\n### Cli29 Verify the change\n\nVerify it.\n").unwrap();
    f.map(SINGLE_MAP);
    let append = |kind, module, data| base::events::append_event(&f.store, kind, module, None, data).unwrap();
    append("core_decision_pending", None, json!({"id":"plan/start","phase":"plan"}));
    append("supervisor_decision", None, json!({"id":"plan/start","role":"core","status":"DONE","reason":"applied"}));
    append("core_decision_pending", None, json!({"id":"map/start","phase":"map"}));
    append("supervisor_decision", None, json!({"id":"map/start","role":"core","status":"DONE","reason":"applied"}));
    append("module_brief_pending", Some("fixture-single"),
        json!({"id":BRIEF_TICKET,"role":"architect","module":"fixture-single","message":"Write the unit brief."}));
}

fn supervise_briefs(f: &Fixture, hold: bool) -> FixtureChild {
    let dispatcher = f.home.join("dispatcher.py");
    fs::write(&dispatcher, PLANNING_DISPATCHER).unwrap();
    let python = common::compact_python(&f.home.join(if hold { "fixture-python-hold" } else { "fixture-python" }));
    let mut command = vec![json!(python), json!("-I"), json!(dispatcher),
        json!(format!("--fake-log={}", f.home.join("dispatcher.jsonl").display()))];
    if hold {
        command.push(json!("--hold"));
    }
    let mut cli = f.orch();
    cli.env("AXIOM_CLAUDE_CMD", json!(command).to_string());
    f.start_supervisor(1, cli)
}

fn brief_rows(store: &Path, status: &str) -> usize {
    base::events::read_events(store, 0).unwrap().iter()
        .filter(|event| event.kind == "supervisor_decision" && event.data["id"] == BRIEF_TICKET
            && event.data["status"] == status)
        .count()
}

fn registered_once(f: &Fixture, mut child: FixtureChild, what: &str) -> usize {
    let done = wait_until(Instant::now() + Duration::from_secs(60), || {
        (brief_rows(&f.store, "DONE") > 0 || child.0.try_wait().unwrap().is_some()).then_some(())
    });
    orch::supervise::stop(&f.store).unwrap();
    wait_until(Instant::now() + Duration::from_secs(30), || child.0.try_wait().unwrap());
    assert!(done.is_some() && brief_rows(&f.store, "DONE") == 1,
        "{what}: {:?}; {}", base::events::read_events(&f.store, 0).unwrap().into_iter()
            .filter(|event| event.data["id"] == BRIEF_TICKET).collect::<Vec<_>>(), f.supervisor_diagnostics());
    let units = orch::read_units(&f.store).unwrap();
    assert_eq!(units.iter().filter(|unit| unit.id == "fixture-single").count(), 1,
        "the restarted supervisor must register the module's unit exactly once");
    rows(&f.home.join("dispatcher.jsonl")).iter()
        .filter(|row| row["prompt"].as_str().is_some_and(|prompt| prompt.contains("Role: architect")))
        .count()
}

#[test]
fn an_architect_cut_after_started_registers_its_unit_once_after_restart() {
    let mut f = Fixture::new();
    saved_plan_and_map(&mut f);
    let mut first = supervise_briefs(&f, true);
    let entered = wait_until(Instant::now() + Duration::from_secs(60), || {
        let calls = rows(&f.home.join("dispatcher.jsonl"));
        let observed = calls.iter().any(|row| row["prompt"].as_str().is_some_and(|p| p.contains("Role: architect")));
        (observed || first.0.try_wait().unwrap().is_some()).then_some(observed)
    });
    assert_eq!(entered, Some(true), "the brief request must reach the fake architect: {}", f.supervisor_diagnostics());
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    assert_eq!((brief_rows(&f.store, "STARTED"), brief_rows(&f.store, "DONE")), (1, 0));
    let second = supervise_briefs(&f, false);
    let calls = registered_once(&f, second,
        "a brief cut after STARTED must be dispatched again after restart and register its unit once");
    assert_eq!((calls, brief_rows(&f.store, "STARTED")), (2, 2),
        "the replay must call the architect once more under a fresh claim");
}

#[test]
fn an_architect_result_saved_before_registration_is_applied_once_after_restart() {
    let mut f = Fixture::new();
    saved_plan_and_map(&mut f);
    let append = |data| base::events::append_event(&f.store, "supervisor_decision", None, None, data).unwrap();
    append(json!({"id":BRIEF_TICKET,"role":"architect","status":"STARTED","model":"opus"}));
    append(json!({"id":BRIEF_TICKET,"role":"architect","status":"RESULT","reason":"model_returned",
        "detail":{"row":{"id":BRIEF_TICKET,"role":"architect","unit":null,
            "answer":{"decision":"fixture brief","reason":"fixture briefing","action":"brief","content":SINGLE_BRIEF}}}}));
    let child = supervise_briefs(&f, false);
    let calls = registered_once(&f, child,
        "a saved architect RESULT must be applied after restart and register its unit once");
    assert_eq!(calls, 0, "a saved architect result must be applied without calling the model again");
    assert_eq!(fs::read_to_string(f.store.join("inbox/fixture-single.brief")).unwrap(), SINGLE_BRIEF);
}
