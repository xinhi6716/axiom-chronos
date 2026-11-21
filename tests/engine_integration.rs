mod common;

use axiom::{base, orch};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "fixtures/orch_command_cost.rs"]
mod orch_command_cost;

#[allow(dead_code, unused_imports)]
#[path = "../tools/pstack/guard.rs"]
mod guard;

const WISH: &str = "w-1234567890123-abcdef";
const INTEGRATION: &str = "refs/heads/integration/w-1234567890123-abcdef";
const HEADER: &str = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
const REGISTRY: &str = "engine/registry/gates.json";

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

    fn registry(&self) {
        let path = self.repo.join(REGISTRY);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(common::repo_root().join(REGISTRY), path).unwrap();
        self.git(&["add", REGISTRY]);
        self.git(&["commit", "-qm", "real registry"]);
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

fn refusal(output: &Output, expected: &str) {
    assert!(
        !output.status.success() && detail(output).contains(expected),
        "expected {expected} refusal: {}",
        detail(output)
    );
}

fn block(module: &str, paths: &str, depends: &str, accept: &str) -> String {
    format!("## {module}\nPURPOSE fixture {module}\nPATHS {paths}\nDEPENDS {depends}\nCONTRACT preserve each unit result\nACCEPT check `{accept}`\n")
}

fn brief(path: &str, context: &str) -> String {
    format!("GOAL implement {path}\nRISK trivial\nSCOPE {path}\nVERIFY echo verified\nCONTEXT\n{context}\n")
}

#[test]
fn missing_contract_refuses_unit_registration() {
    let f = Fixture::new();
    f.map(&(block("m", "src/", "none", "echo accepted") + "SERVES A01\n"));
    let path = f.store.join("missing.md");
    fs::write(
        &path,
        "GOAL preserve data\nSCOPE src/lib.rs\nVERIFY echo verified\n",
    )
    .unwrap();
    let output = f
        .orch()
        .args(["unit", "add", "one", "--track", "m", "--brief"])
        .arg(path)
        .output()
        .unwrap();
    refusal(&output, "missing CONTRACT");
    let parsed = orch::brief_gate::check_brief(
        &f.store,
        "m",
        "GOAL preserve data\nSCOPE src/lib.rs\nVERIFY echo verified\n",
    );
    assert!(
        matches!(parsed, Err(error) if error.kind == "brief_incomplete"),
        "brief gate must preserve the typed missing-contract refusal"
    );
    assert!(
        orch::read_units(&f.store).unwrap().is_empty(),
        "invalid brief must leave no registered unit"
    );
}

#[test]
fn registry_conflict_refuses_map_amend_without_mutation() {
    let f = Fixture::new();
    f.registry();
    fs::create_dir_all(f.repo.join("engine/agents")).unwrap();
    fs::write(f.repo.join("engine/agents/dispatcher.md"), "fixture prompt").unwrap();
    let map = block("m", "src/ engine/agents/", "none", "echo accepted");
    f.map(&map);
    let amendment = f.store.join("amendment.md");
    fs::write(
        &amendment,
        "Keep both the engine prompts and product source in this module.",
    )
    .unwrap();
    let output = f
        .orch()
        .args(["map", "amend", "m", "--text"])
        .arg(amendment)
        .arg("--repo")
        .arg(&f.repo)
        .output()
        .unwrap();
    refusal(&output, "separate engine prompts");
    assert_eq!(
        fs::read_to_string(f.store.join("modules.md")).unwrap(),
        map,
        "conflicting amendment must preserve the committed contract"
    );
}

#[test]
fn fulltest_refuses_to_run_without_real_registry_coverage() {
    let f = Fixture::new();
    f.registry();
    f.map("FULL TEST echo sentinel-must-not-execute\n");
    let output = f
        .orch()
        .args(["fulltest", "--platform", "windows", "--repo"])
        .arg(&f.repo)
        .output()
        .unwrap();
    let gates: Value = serde_json::from_slice(&fs::read(f.repo.join(REGISTRY)).unwrap()).unwrap();
    let text = detail(&output);
    let missing = gates["ci_suites"].as_array().unwrap().iter().any(|suite| {
        suite
            .as_str()
            .filter(|s| !s.is_empty())
            .is_some_and(|s| text.contains(s))
            || suite["command"]
                .as_str()
                .filter(|s| !s.is_empty())
                .is_some_and(|s| text.contains(s))
    });
    assert!(
        !output.status.success() && missing,
        "FULL TEST must name a missing registered CI suite: {text}"
    );
}

#[test]
fn prompt_caps_measure_all_registered_installed_prompts() {
    let root = common::repo_root();
    let registry: Value = serde_json::from_slice(&fs::read(root.join(REGISTRY)).unwrap()).unwrap();
    let mut prompts = BTreeSet::new();
    for entry in registry["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "prompt_cap")
    {
        let quantity = entry["asserts"]["quantity"].as_str().unwrap();
        if !matches!(quantity, "prompt_bytes" | "aggregate_prompt_bytes") {
            continue;
        }
        let measured = entry["scope"]
            .as_array()
            .unwrap()
            .iter()
            .try_fold(0_u64, |sum, path| {
                let name = path.as_str().unwrap().strip_prefix("engine/").unwrap();
                let text = axiom::engine::asset(name)
                    .unwrap_or_else(|| panic!("registered prompt must be installed: {name}"));
                if quantity == "prompt_bytes" {
                    assert!(prompts.insert(name), "duplicate prompt cap for {name}");
                }
                sum.checked_add(u64::try_from(text.replace("\r\n", "\n").len()).unwrap())
            })
            .unwrap();
        assert!(
            measured <= entry["value"].as_u64().unwrap(),
            "installed prompt {} exceeds its registered cap: {measured}",
            entry["id"]
        );
    }
    assert!(
        prompts.contains("agents/reviewer.md") && prompts.contains("skills/wish/SKILL.md"),
        "real registry must cover reviewer and wish prompts"
    );
}

#[test]
fn accept_p95_on_150_units() {
    orch_command_cost::p95_on_150_units(true);
}

#[test]
fn base_and_orch_share_the_same_event_log_and_error_boundary() {
    let f = Fixture::new();
    let start = base::events::heartbeat(&f.store).unwrap();
    let finish = orch::events::heartbeat(&f.store).unwrap();
    assert_eq!(
        start.seq.checked_add(1),
        Some(finish.seq),
        "both entry points must allocate the same event sequence"
    );
    assert_eq!(
        base::events::read_events(&f.store, start.seq).unwrap(),
        vec![finish],
        "orch writes must reach the shared base reader"
    );
    fs::rename(
        f.store.join("events.jsonl"),
        f.store.join("events-saved.jsonl"),
    )
    .unwrap();
    fs::create_dir(f.store.join("events.jsonl")).unwrap();
    assert!(
        orch::events::heartbeat(&f.store).is_err(),
        "the shared writer must refuse an unreadable event log"
    );
}

#[test]
fn foreign_events_lock_cannot_block_an_orch_command_past_deadline() {
    let f = Fixture::new();
    let lock = File::create(f.store.join("events.lock")).unwrap();
    lock.lock().unwrap();
    let mut cli = f.orch();
    let mut child = FixtureChild(
        cli.args([
            "activity",
            "start",
            "--module",
            "m",
            "--actor",
            "dispatcher",
            "--phase",
            "brief",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap(),
    );
    let deadline = base::locks::Rank::Events.deadline() + Duration::from_secs(2);
    let exit = wait_until(deadline, || child.0.try_wait().unwrap());
    assert!(
        base::events::read_events(&f.store, 0).unwrap().is_empty(),
        "a contended event write must leave no partial row"
    );
    assert!(
        exit.is_some_and(|status| !status.success()),
        "orch activity start must return a refusal while the foreign events lock remains held"
    );
    drop(lock);
    let output = f
        .orch()
        .args([
            "activity",
            "start",
            "--module",
            "m",
            "--actor",
            "dispatcher",
            "--phase",
            "brief",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "activity start must recover after the lock is released: {}",
        detail(&output)
    );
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
    fn supervisor(&self, slots: u64) -> FixtureChild {
        self.start_supervisor(slots, self.orch())
    }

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

    fn bridge(&self, tool: &str, arguments: Value) -> Value {
        use std::io::Write;
        let mut child = self
            .cli()
            .arg("bridge")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(
            child.stdin.take().unwrap(),
            "{}",
            json!({
                "jsonrpc":"2.0", "id":1, "method":"tools/call",
                "params":{"name":tool,"arguments":arguments},
            })
        )
        .unwrap();
        let output = base::proc::capture(child, Duration::from_secs(60)).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let response = stdout
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|row| row["id"] == 1);
        assert!(
            response.is_some(),
            "composed bridge must return the tool result: {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        response.unwrap()["result"]["structuredContent"].clone()
    }
}

#[test]
fn claim_opens_attempt_and_dead_owner_reconciles_exactly_once() {
    if let Some(store) = std::env::var_os("AXIOM_INTEGRATION_CLAIM_STORE") {
        let repo = std::env::current_dir().unwrap();
        let result = orch::begin_unit(Path::new(&store), "one", "sol", &repo, false);
        assert!(
            matches!(result, Ok(orch::Begin::Run { .. })),
            "real claim must start the first unit"
        );
        loop {
            thread::park();
        }
    }
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit("one", "m", "pending", &brief("src/lib.rs", ""));
    let mut command = base::proc::cmd(std::env::current_exe().unwrap());
    let log = File::create(f.home.join("claim.log")).unwrap();
    let mut child = FixtureChild(
        command
            .args([
                "--exact",
                "claim_opens_attempt_and_dead_owner_reconciles_exactly_once",
                "--nocapture",
            ])
            .current_dir(&f.repo)
            .env("AXIOM_INTEGRATION_CLAIM_STORE", &f.store)
            .env("AXIOM_HOME", &f.home)
            .env_remove("AXIOM_DATA_HOME")
            .env("CLAUDE_PLUGIN_DATA", f.home.join("data"))
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let journal = f.store.join("receipts/attempts.jsonl");
    let open = wait_until(Instant::now() + Duration::from_secs(20), || {
        rows(&journal)
            .into_iter()
            .find(|row| row["kind"] == "open" && row["unit"] == "one")
            .or_else(|| child.0.try_wait().unwrap().map(|_| Value::Null))
    });
    assert!(
        open.as_ref()
            .is_some_and(|row| row["attempt_id"].is_string()),
        "claim must durably open the unit's attempt: {open:?}; {}",
        fs::read_to_string(f.home.join("claim.log")).unwrap()
    );
    let opened = open.unwrap();
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let id = opened["attempt_id"].as_str().unwrap().to_owned();
    assert_eq!(
        orch::attempts::reconcile(&f.store).unwrap(),
        [id.clone()],
        "reconcile must settle the dead process's open attempt"
    );
    assert!(
        orch::attempts::reconcile(&f.store).unwrap().is_empty(),
        "repeated reconcile must publish no duplicate terminal receipt"
    );
    let terminal: Vec<_> = rows(&journal)
        .into_iter()
        .filter(|row| row["kind"] == "settle" && row["attempt_id"] == id)
        .collect();
    assert_eq!(
        terminal.len(),
        1,
        "claim must have exactly one terminal receipt"
    );
    assert_eq!(
        terminal[0]["end"], "crashed",
        "dead owner must settle as crashed"
    );
    assert!(
        terminal[0]["usage"]["output"].is_null(),
        "unknown output usage must remain unknown"
    );
    let retry = orch::begin_unit(&f.store, "one", "sol", &f.repo, false);
    let next = match retry {
        Ok(orch::Begin::Run { attempt_id, .. }) => attempt_id,
        Ok(orch::Begin::Reused) => panic!("a crashed attempt cannot stand in for completed work"),
        Err(error) => panic!("the dead claim must permit one new attempt: {error}"),
    };
    let records = rows(&journal);
    let opened: Vec<_> = records
        .iter()
        .filter(|row| row["kind"] == "open" && row["unit"] == "one")
        .collect();
    assert_eq!(
        opened.len(),
        2,
        "retry must durably open exactly one new receipt"
    );
    assert_eq!(
        opened[0]["attempt_id"], id,
        "retry must preserve the crashed receipt's identity"
    );
    assert!(
        opened[1]["attempt_id"]
            .as_str()
            .is_some_and(|receipt| receipt != id),
        "retry must use a fresh accounting identity even when it resumes a checkpoint"
    );
    assert!(
        orch::abort_unit(&f.store, "one", &next),
        "retry must be able to release its own claim"
    );
}

#[test]
fn first_writer_worktree_registers_the_unit() {
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit("one", "m", "pending", &brief("src/lib.rs", ""));
    let mut supervisor = f.supervisor(1);
    let observed = wait_until(Instant::now() + Duration::from_secs(32), || {
        let status = orch::supervise::status(&f.store).unwrap();
        let writer = &status["steps"]["one"]["writer"];
        (writer["path"].is_string() || supervisor.0.try_wait().unwrap().is_some())
            .then(|| writer.clone())
    });
    assert!(
        observed.as_ref().is_some_and(|writer| writer["path"]
            .as_str()
            .is_some_and(|path| Path::new(path).is_dir() && Path::new(path) != f.repo)),
        "first unit must get an isolated writer without ownership_conflict: {}",
        f.supervisor_diagnostics()
    );
    orch::supervise::stop(&f.store).unwrap();
    assert!(
        wait_until(Instant::now() + Duration::from_secs(30), || supervisor
            .0
            .try_wait()
            .unwrap())
        .is_some_and(|exit| exit.success()),
        "supervisor must stop cleanly after the first writer: {}",
        f.supervisor_diagnostics()
    );
}

#[test]
fn supervisor_starts_eight_distinct_writers_within_targets() {
    let f = Fixture::new();
    let gate = f.home.join("go");
    f.map(&block("m", "src/", "none", "echo accepted"));
    for index in 0..8 {
        let path = format!("src/u{index}.rs");
        f.unit(
            &format!("u{index}"),
            "m",
            "pending",
            &brief(
                &path,
                &format!("FAKE_GATE {}\nFAKE_WRITE {path}", gate.display()),
            ),
        );
    }
    let start = Instant::now();
    let mut supervisor = f.supervisor(8);
    let writers = wait_until(start + Duration::from_secs(30), || {
        let status = orch::supervise::status(&f.store).unwrap();
        let paths: BTreeSet<_> = (0..8)
            .filter_map(|index| {
                status["steps"][format!("u{index}")]["writer"]["path"]
                    .as_str()
                    .map(PathBuf::from)
            })
            .collect();
        (paths.len() == 8 || supervisor.0.try_wait().unwrap().is_some()).then_some(paths)
    });
    assert!(
        writers.as_ref().is_some_and(
            |paths| paths.len() == 8 && paths.iter().all(|p| p.is_dir() && p != &f.repo)
        ),
        "eight ready units must get distinct writer worktrees within 30 seconds: {}",
        f.supervisor_diagnostics()
    );
    let turns = wait_until(start + Duration::from_secs(60), || {
        let turns = f.turns();
        (turns.len() >= 8 || supervisor.0.try_wait().unwrap().is_some()).then_some(turns)
    });
    let skill = axiom::engine::pstack::skill("show-me-your-work").unwrap();
    let starts = rows(&f.home.join("codex.jsonl"))
        .into_iter()
        .filter(|row| row["method"] == "thread/start")
        .collect::<Vec<_>>();
    fs::write(gate, "release fake turns").unwrap();
    orch::supervise::stop(&f.store).unwrap();
    assert_eq!(
        starts.len(),
        8,
        "each active writer must have its own model thread"
    );
    assert!(
        starts
            .iter()
            .all(|row| row["params"]["developerInstructions"]
                .as_str()
                .is_some_and(|value| value.contains(skill.trim()))),
        "the production runner must pass the selected skill through developer instructions"
    );
    assert!(
        turns.is_some_and(|turns| turns.len() == 8),
        "all eight fake Codex turns must start within 60 seconds before any is released: {}",
        f.supervisor_diagnostics()
    );
    assert!(
        wait_until(Instant::now() + Duration::from_secs(30), || supervisor
            .0
            .try_wait()
            .unwrap())
        .is_some_and(|exit| exit.success()),
        "the real lock order must let the supervisor stop cleanly: {}",
        f.supervisor_diagnostics()
    );
}

#[test]
fn oversized_codex_turn_is_refused_before_provider_rpc() {
    use axiom::seams::contracts::CODEX_INPUT_LIMIT;
    let f = Fixture::new();
    let result = f.bridge(
        "codex_run",
        json!({
            "role":"astra", "cwd":f.repo, "sandbox":"read-only",
            "brief":"small fixture", "developer_instructions":"x".repeat(CODEX_INPUT_LIMIT),
        }),
    );
    assert_eq!(
        result["error"]["kind"], "input_too_large",
        "combined turn must fail preflight: {result}"
    );
    assert!(
        result["error"]["message"]
            .as_str()
            .is_some_and(|s| s.contains("developer_instructions")),
        "oversize refusal must identify the offending section: {result}"
    );
    assert!(
        f.turns().is_empty(),
        "oversize refusal must precede every provider turn"
    );
}

#[test]
fn production_wiring_has_no_stub_default() {
    let f = Fixture::new();
    let output = f
        .orch()
        .args(["defect", "add", "fixture", "--evidence", "fixture"])
        .output()
        .unwrap();
    refusal(&output, "planned (3.1)");
    assert!(
        detail(&output).contains("evolve-loop"),
        "the planned defect refusal must name its owner: {}",
        detail(&output)
    );
}

#[test]
fn deferred_race_has_a_named_refusal_and_cannot_register() {
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    let path = f.store.join("race.md");
    fs::write(&path, "GOAL race\nSCOPE src/lib.rs\nVERIFY echo verified\nRACE first_pass 2\nRACE_ARM gpt-6.2-sol high\nRACE_ARM gpt-6.2-astra high\n").unwrap();
    let output = f
        .orch()
        .args(["unit", "add", "race", "--track", "m", "--brief"])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        !output.status.success()
            && detail(&output).contains("race-dispatch")
            && detail(&output).contains("planned (3.1)"),
        "RACE must give the ruled named refusal rather than silently dispatch one worker: {}",
        detail(&output)
    );
    assert!(
        orch::read_units(&f.store).unwrap().is_empty(),
        "a deferred RACE brief must publish no unit"
    );
}

#[test]
fn command_routes_reach_real_help_lints_and_steering() {
    let f = Fixture::new();
    let help = f.cli().args(["help", "prove it works"]).output().unwrap();
    assert!(
        help.status.success() && detail(&help).contains("pstack/principles/prove-it-works.md"),
        "help must resolve an installed Pstack principle: {}",
        detail(&help)
    );
    let prose = f
        .cli()
        .args(["lint", "--prose", "missing-prose.md"])
        .output()
        .unwrap();
    refusal(&prose, "missing-prose.md");
    let code = f
        .cli()
        .args(["lint", "--code", "--repo"])
        .arg(f.repo.join("missing-repo"))
        .output()
        .unwrap();
    assert!(
        !code.status.success() && !detail(&code).contains("not_implemented"),
        "code lint must reach repository validation: {}",
        detail(&code)
    );
    for args in [
        &["attach", "--wish", WISH][..],
        &["steer", "--wish", WISH, "--text", "Check the fixture"],
        &["release", "--wish", WISH],
    ] {
        let output = f.cli().args(args).output().unwrap();
        refusal(&output, "service_unavailable");
    }
}

#[test]
fn two_accepts_run_the_real_portable_command_once() {
    use orch::{hooks, validation};
    use std::sync::Barrier;
    let f = Fixture::new();
    fs::write(
        f.repo.join("accept.py"),
        "with open('accept-starts', 'a') as log:\n    log.write('started\\n')\n",
    )
    .unwrap();
    let command = format!("\"{}\" accept.py", common::python().replace('\\', "/"));
    f.map(&block("m", "src/", "none", &command));
    let key = validation::key_for(&f.store, "m", &f.repo).unwrap();
    let portable = validation::parse_portable(&key.command).unwrap();
    let enter = Barrier::new(2);
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                enter.wait();
                let result = hooks::accept_once(&f.store, &key, &mut || {
                    let run = validation::run_portable(&portable, &f.repo, Duration::from_secs(30), &[])?;
                    Ok(json!({"exit_code":run.exit_code,"output":run.output,"timed_out":run.timed_out}))
                });
                assert!(matches!(result, Ok(ref row) if row["exit_code"] == 0 && row["timed_out"] == false),
                    "both callers must receive the real ACCEPT pass: {result:?}");
            });
        }
    });
    assert_eq!(
        fs::read_to_string(f.repo.join("accept-starts"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["started"],
        "concurrent requests for the same validation key must start just one command"
    );
}

#[test]
fn red_gate_and_failed_build_leave_the_integration_ref_unmoved() {
    for (broken_build, expected) in [(false, "full"), (true, "build_red")] {
        let f = Fixture::new();
        f.map(&block("m", "src/", "none", "echo accepted"));
        let before = f.git(&["rev-parse", INTEGRATION]);
        f.git(&["switch", "-qc", "candidate"]);
        let source = if broken_build {
            "this is not rust\n"
        } else {
            "pub fn fixture() -> u32 { 7 }\n"
        };
        fs::write(f.repo.join("src/lib.rs"), source).unwrap();
        f.git(&["commit", "-qam", "candidate"]);
        let commit = f.git(&["rev-parse", "HEAD"]);
        f.git(&["switch", "-q", "main"]);
        let brief = f.unit("one", "m", "verified", &brief("src/lib.rs", ""));
        fs::write(
            f.store.join("units.tsv"),
            format!(
                "{HEADER}one\tm\tverified\tcandidate\t\t{commit}\t{}\n",
                brief.display()
            ),
        )
        .unwrap();
        let queued = orch::worktrees::enqueue(&f.store, &f.repo, "m", "candidate", &[commit]);
        assert!(
            queued.is_ok(),
            "the verified branch must enter the real merge queue: {queued:?}"
        );
        let landed = orch::worktrees::merge_next(&f.store, &f.repo);
        assert_eq!(
            f.git(&["rev-parse", INTEGRATION]),
            before,
            "a red candidate must leave integration untouched: {landed:?}"
        );
        let refused = match &landed {
            Ok(Some(row)) => {
                row["state"] == "red"
                    && row["reason"].as_str().is_some_and(|s| s.contains(expected))
            }
            Err(error) => {
                !broken_build
                    && error.kind == "integration_gate"
                    && error.message.contains(expected)
            }
            _ => false,
        };
        assert!(
            refused,
            "real merge must publish the candidate rejection ({expected}): {landed:?}"
        );
    }
}

#[test]
fn proof_refusal_precedes_reviewer_dispatch() {
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit("one", "m", "built", &brief("src/lib.rs", ""));
    fs::create_dir(f.store.join("reports")).unwrap();
    fs::write(f.store.join("reports/one.selfcheck.json"), json!({
        "findings":[{"kind":"vacuous_check","reference":"t1","detail":"no assertion","fixed":false}]
    }).to_string()).unwrap();
    let result = f
        .orch()
        .args(["review-pack", "one", "--repo"])
        .arg(&f.repo)
        .output()
        .unwrap();
    refusal(&result, "vacuous_check");
    assert!(
        !f.home.join("claude.json").exists() && f.turns().is_empty(),
        "proof refusal must occur before any external reviewer turn"
    );
    assert!(
        !orch::pack_path(&f.store, "one").exists(),
        "refused proof must not publish a pack"
    );
}

#[test]
fn desktop_unit_without_capture_is_blocked_by_the_real_proof_gate() {
    let f = Fixture::new();
    f.unit("one", "m", "built", &brief("src/desktop/", ""));
    let evidence = f.store.join("evidence");
    fs::create_dir(&evidence).unwrap();
    let proof = json!({"v":1,"unit":"one","attempt_id":"a1","tree":"tree:123",
        "e01_revision":{"status":"PASS","commit":"abc123"},
        "e02_repro":{"status":"PASS","command":"cargo test --test red","red_output_sha256":"a".repeat(64)},
        "e03_run":[
            {"status":"PASS","kind":"types","command":"cargo check","exit":0},
            {"status":"PASS","kind":"lint","command":"axiom lint --code","exit":0},
            {"status":"PASS","kind":"matrix","command":"cargo test","exit":0}
        ],
        "e05_limits":{"status":"PASS","not_run":[]}
    });
    fs::write(evidence.join("proof.jsonl"), format!("{proof}\n")).unwrap();
    let result = orch::proof::gate(&f.store, "one");
    assert_eq!(
        result.err().map(|error| error.kind).as_deref(),
        Some("blocked_missing_check"),
        "missing capture must return a named proof refusal"
    );
    assert_eq!(
        orch::read_units(&f.store).unwrap()[0].state,
        "blocked_missing_check",
        "missing desktop evidence must persist the blocked state"
    );
}

#[test]
fn installed_pstack_drift_guard_checks_the_real_tree() {
    let repo = common::repo_root();
    let root = repo.join("third_party/pstack");
    let findings = guard::check_tree(&root, &repo.join("engine/pstack-map"), &repo);
    assert!(
        findings.is_empty(),
        "vendored Pstack 0.15.42 must pass the real drift checker: {findings:#?}"
    );
}

#[test]
fn production_arena_rejects_a_nonexistent_record() {
    let f = Fixture::new();
    let output = f
        .orch()
        .args(["arena", "close", "missing-arena", "--synthesis"])
        .arg(f.repo.join("missing-synthesis.md"))
        .output()
        .unwrap();
    let message = detail(&output);
    assert!(
        !output.status.success()
            && !message.contains("not_implemented")
            && message.contains("missing"),
        "the arena close route must reach record or synthesis validation: {message}"
    );
}

fn write_evidence(f: &Fixture, unit: &str, kind: &str, command: &str) {
    orch::append_evidence(
        &f.store,
        unit,
        &orch::Evidence {
            kind: kind.into(),
            command: command.into(),
            exit_code: 0,
            commit: "tree:fixture".into(),
            ts: base::now_iso(),
        },
    )
    .unwrap();
}

#[test]
fn supervisor_starts_dependent_after_only_its_input_is_verified() {
    let f = Fixture::new();
    f.map(&(block("a", "a/", "none", "echo accepted") + &block("b", "b/", "a", "echo accepted")));
    let input = f.unit("a1", "a", "verified", &brief("a/first.rs", ""));
    let input_branch = format!("w/{WISH}/a1");
    let head = f.git(&["rev-parse", "HEAD"]);
    f.git(&["branch", &input_branch, &head]);
    fs::write(
        f.store.join("units.tsv"),
        format!(
            "{HEADER}a1\ta\tverified\t{input_branch}\t\t{head}\t{}\n",
            input.display()
        ),
    )
    .unwrap();
    f.unit("a2", "a", "pending", &brief("a/second.rs", ""));
    f.unit(
        "b1",
        "b",
        "pending",
        &brief("b/first.rs", "").replace("VERIFY", "DEPENDS a1\nVERIFY"),
    );
    f.unit("b2", "b", "pending", &brief("b/second.rs", ""));
    for (kind, command) in [
        ("run", "sol"),
        ("verify", "echo verified"),
        ("review", "chronos:reviewer"),
    ] {
        write_evidence(&f, "a1", kind, command);
    }
    assert!(
        matches!(
            orch::begin_unit(&f.store, "a2", "sol", &f.repo, false),
            Ok(orch::Begin::Run { .. })
        ),
        "the second unit in the prerequisite module must still be in flight"
    );
    let mut supervisor = f.supervisor(1);
    let started = wait_until(Instant::now() + Duration::from_secs(30), || {
        let status = orch::supervise::status(&f.store).unwrap();
        (status["steps"]["b1"]["writer"]["path"].is_string()
            || supervisor.0.try_wait().unwrap().is_some())
        .then_some(status)
    });
    orch::supervise::stop(&f.store).unwrap();
    let finished = wait_until(Instant::now() + Duration::from_secs(30), || {
        supervisor.0.try_wait().unwrap()
    });
    assert!(started.as_ref().is_some_and(|row| row["steps"]["b1"]["writer"]["path"].is_string() && row["steps"]["b2"].is_null()),
        "only the unit whose explicit input is verified may start while its sibling waits: {started:?}; {}", f.supervisor_diagnostics());
    assert!(
        finished.is_some_and(|exit| exit.success()),
        "the real lock order must permit dependency dispatch and shutdown: {}",
        f.supervisor_diagnostics()
    );
}

#[test]
fn real_watch_reclaims_a_hung_fake_turn_within_two_minutes() {
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    let gate = f.home.join("go");
    f.unit(
        "one",
        "m",
        "pending",
        &brief("src/lib.rs", &format!("FAKE_GATE {}", gate.display())),
    );
    let mut supervisor = f.supervisor(1);
    let journal = f.store.join("receipts/attempts.jsonl");
    let observed = wait_until(Instant::now() + Duration::from_secs(60), || {
        if supervisor.0.try_wait().unwrap().is_some() {
            return Some(None);
        }
        if f.turns().is_empty() {
            return None;
        }
        rows(&journal)
            .into_iter()
            .find(|row| row["kind"] == "open" && row["stage"] == "codex")
            .map(Some)
    })
    .flatten();
    let verdict = observed.as_ref().map(|opened| {
        let two_minutes = opened["claimed_ms"]
            .as_u64()
            .unwrap()
            .checked_add(120_000)
            .unwrap();
        orch::watch::tick_at(&f.store, two_minutes, |_| Some(true)).unwrap()
    });
    let status = fs::read(f.store.join("status.json")).unwrap();
    fs::write(gate, "release fake turn").unwrap();
    orch::supervise::stop(&f.store).unwrap();
    let finished = wait_until(Instant::now() + Duration::from_secs(30), || {
        supervisor.0.try_wait().unwrap()
    });
    assert!(
        observed.is_some(),
        "Watch must observe a real supervisor attempt and a live fake Codex turn: {}",
        f.supervisor_diagnostics()
    );
    assert!(
        verdict.as_ref().is_some_and(|rows| rows
            .iter()
            .any(|row| row["why"] == "no_progress" && row["action"] == "reclaim")),
        "Watch must publish reclaim within two minutes of the hung turn: {verdict:?}"
    );
    let status: Value = serde_json::from_slice(&status).unwrap();
    assert_eq!(
        status["wish"], WISH,
        "Watch status must name the active wish"
    );
    assert!(
        status["generated_ms"].is_u64()
            && status["seq"].is_u64()
            && status["running"].is_array()
            && status["stuck"].is_array()
            && status["remaining"]["units"].is_u64()
            && status["waiting_on_owner"].is_array()
            && status["inconclusive_checks"].is_array(),
        "Watch must publish typed status fields: {status}"
    );
    assert!(
        finished.is_some_and(|exit| exit.success()),
        "the real lock order must permit Watch and supervisor shutdown: {}",
        f.supervisor_diagnostics()
    );
}

#[test]
fn bug_fix_wish_cannot_close_without_a_red_repro() {
    let f = Fixture::new();
    let goal = axiom::goal::open(
        &f.home,
        "fixture",
        "Fix a bug: the saved result disappears",
        f.repo.to_str(),
    )
    .unwrap();
    axiom::goal::set_mode(&f.home, "fixture", "change").unwrap();
    let store = orch::store_for_goal(&f.home, &goal).unwrap();
    fs::create_dir_all(&store).unwrap();
    let result = axiom::playbook::done_gate(&store);
    assert!(
        result
            .as_ref()
            .is_err_and(|e| e.to_string().to_ascii_lowercase().contains("red")
                || e.to_string().to_ascii_lowercase().contains("repro")),
        "bug-fix done gate must require fail-first repro evidence: {result:?}"
    );
}

#[test]
fn self_check_sees_unit_delta_and_cannot_write_outside_its_scope() {
    let f = Fixture::new();
    axiom::cli::compose::compose();
    let peer = f.repo.join("peer.txt");
    let untouched = f.home.join("self-check-must-not-write.txt");
    fs::write(&untouched, "untouched").unwrap();
    f.unit("one", "m", "built", &brief("src/lib.rs", &format!(
        "FAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\nFAKE_SELFCHECK_EXPECT_DENIED yes\nFAKE_SELFCHECK_READ src/lib.rs\nFAKE_SELFCHECK_WRITE {}", untouched.display()
    )));
    let baseline = orch::snapshot(&f.repo, &["src/lib.rs".into()]);
    fs::create_dir(f.store.join("checkpoints")).unwrap();
    fs::write(
        f.store.join("checkpoints/one.json"),
        json!({"attempt_id":"a1","base_tree":baseline}).to_string(),
    )
    .unwrap();
    fs::write(f.repo.join("src/lib.rs"), "fake-written\n").unwrap();
    fs::write(peer, "peer-only-delta").unwrap();
    let trace = f.home.join("selfcheck.jsonl");
    let flag = format!("--fake-log={}", trace.display());
    let codex =
        axiom::codex::AppServer::new(common::fake_codex(&[&common::tested_codex_flag(), &flag]))
            .with_slots_home(f.home.clone());
    let result =
        axiom::engine::self_check::run(&codex, Some(&f.home), &f.store, "one", "a1", &f.repo);
    assert!(
        matches!(&result, Ok(check) if check.status == "pass"),
        "the strict self-check must run and pass after the outside write is denied: {result:?}"
    );
    let trace = fs::read_to_string(trace).unwrap();
    assert!(
        trace.contains("+fake-written") && !trace.contains("peer-only-delta"),
        "self-check must get the unit's diff without its peer's change"
    );
    assert_eq!(
        fs::read_to_string(untouched).unwrap(),
        "untouched",
        "readonly judge must leave the outside sentinel unchanged"
    );
}

#[test]
fn research_gate_runs_through_the_installed_domain() {
    let f = Fixture::new();
    axiom::cli::compose::compose();
    orch::record_stage(&f.store, "astra", "gpt-6.2-astra", true).unwrap();
    fs::create_dir(f.store.join("astra")).unwrap();
    for name in ["plan.json", "review.json", "ruling.md", "plan-final.md"] {
        fs::write(f.store.join("astra").join(name), "fixture stage evidence").unwrap();
    }
    assert!(
        orch::astra_gate(&f.store).is_ok(),
        "a wish without an advanced research program may use the regular stage"
    );
    let program = f.store.join("research/program");
    fs::create_dir_all(&program).unwrap();
    fs::write(program.join("state.json"), r#"{"run_id":"case","question":"fixture","brief_sha256":"fixture","stages":[],"complete":false}"#).unwrap();
    let result = orch::astra_gate(&f.store);
    assert!(
        matches!(&result, Err(error) if error.kind == "astra_gate" && error.message.contains("missing done stage")),
        "installed research domain must block incomplete advanced research: {result:?}"
    );
}

#[test]
fn red_witness_is_produced_by_the_tests_first_turn() {
    let f = Fixture::new();
    let gate = f.home.join("implement");
    f.map(&block("m", "src/ tests/", "none", "echo accepted"));
    let python = common::python().replace('\\', "/");
    f.unit("one", "m", "pending", &format!(
        "GOAL preserve the saved result\nRISK trivial\nSCOPE src/lib.rs tests/\nVERIFY echo verified\nCONTRACT fn fixture preserves the saved result\n  FAKE_MATRIX_STUB tests/matrix.py src/lib.rs\nTEST_MATRIX\nred | failure | tests/matrix.py::test_seed_result | requires the implementation | \"{python}\" tests/matrix.py\nCONTEXT\nFAKE_GATE {}\nFAKE_WRITE src/lib.rs\n",
        gate.display(),
    ));
    let mut supervisor = f.supervisor(1);
    let observed = wait_until(Instant::now() + Duration::from_secs(60), || {
        let evidence = orch::evidence(&f.store, "one").unwrap();
        (evidence.iter().any(|row| row.kind == "red") || supervisor.0.try_wait().unwrap().is_some())
            .then_some(evidence)
    });
    let journal = base::events::read_events(&f.store, 0).unwrap();
    let turns = f.turns();
    fs::write(gate, "release implementation").unwrap();
    orch::supervise::stop(&f.store).unwrap();
    let exit = wait_until(Instant::now() + Duration::from_secs(30), || {
        supervisor.0.try_wait().unwrap()
    });
    assert!(
        observed.as_ref().is_some_and(|rows| rows
            .iter()
            .any(|row| row.kind == "red" && row.exit_code != 0)),
        "supervisor must record an actual failing test as RED: {}",
        f.supervisor_diagnostics()
    );
    assert!(
        turns
            .first()
            .and_then(|turn| turn["params"]["input"][0]["text"].as_str())
            .is_some_and(|input| input.starts_with("TESTS-FIRST\n")),
        "the fake provider must observe the tests-first turn before implementation: {turns:?}"
    );
    let writing = journal
        .iter()
        .find(|row| row.kind == "tests_first_usage" && row.unit.as_deref() == Some("one"));
    let run = journal
        .iter()
        .find(|row| row.kind == "matrix_start" && row.unit.as_deref() == Some("one"));
    assert!(
        writing
            .zip(run)
            .is_some_and(|(write, red)| write.seq < red.seq),
        "the persisted tests-first result must precede the RED command"
    );
    assert!(
        exit.is_some_and(|exit| exit.success()),
        "the real lock order must permit tests-first and shutdown: {}",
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
fn selected_pstack_skill_reaches_the_production_review_pack() {
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit("one", "m", "built", &brief("src/lib.rs", ""));
    let baseline = orch::snapshot(&f.repo, &["src/lib.rs".into()]);
    orch::append_evidence(
        &f.store,
        "one",
        &orch::Evidence {
            kind: "run".into(),
            command: "gpt-6.2-sol".into(),
            exit_code: 0,
            commit: baseline,
            ts: base::now_iso(),
        },
    )
    .unwrap();
    fs::write(f.repo.join("src/lib.rs"), "pub fn fixture() -> u32 { 8 }\n").unwrap();
    let verify = orch::record_verify(&f.store, "one", &f.repo);
    assert!(
        matches!(&verify, Ok(run) if run.exit_code == 0),
        "the real VERIFY command must pass before packing: {}",
        verify
            .as_ref()
            .map(|run| run.output.clone())
            .unwrap_or_else(|error| error.to_string())
    );
    let pack = orch::report::review_pack(&f.store, "one", &f.repo);
    assert!(
        pack.is_ok(),
        "passing VERIFY must produce its review pack: {pack:?}"
    );
    let text = fs::read_to_string(pack.unwrap().path)
        .unwrap()
        .replace("\r\n", "\n");
    let selected = axiom::engine::pstack::skill("show-me-your-work")
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        text.contains(selected.trim()),
        "review pack must carry the selected skill's actual text"
    );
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
fn planned_reflect_keys_are_hidden_in_effective_models() {
    let f = Fixture::new();
    let model = axiom::engine::policy::effective_models(Some(&f.home), &f.store).unwrap();
    let value = serde_json::to_value(model.models).unwrap();
    let settings = value.as_object().unwrap();
    assert!(
        settings.contains_key("core") && settings.contains_key("self_check"),
        "real model settings must retain live role controls"
    );
    for key in ["reflect_tooling", "reflect_judgment"] {
        assert!(
            !settings.contains_key(key),
            "planned model setting {key} must not be exposed as an active control"
        );
    }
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
sys.stdin.read()
phase = sys.argv[1]
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'phase': phase}), file=sys.stderr, flush=True)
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
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    let mut second = start("resume");
    let recovered = wait_until(Instant::now() + Duration::from_secs(60), || {
        let events = base::events::read_events(&f.store, 0).unwrap();
        let terminal = events
            .iter()
            .filter(|event| {
                event.kind == "supervisor_decision"
                    && event.data["id"] == "restart-decision"
                    && event.data["status"] == "DONE"
            })
            .count();
        (terminal > 0 || second.0.try_wait().unwrap().is_some())
            .then_some((rows(&entered).len(), terminal))
    });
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
}

#[test]
fn fresh_checkout_claims_its_first_unit_after_system_registration() {
    use axiom::storage::{ledger::Ledger, worktree, Owner};
    let f = Fixture::new();
    let checkout = f.home.join("first-checkout");
    f.git(&[
        "worktree",
        "add",
        "-qb",
        "new-checkout",
        checkout.to_str().unwrap(),
    ]);
    let system = Owner {
        project: "_chronos".into(),
        wish: None,
    };
    let initial = worktree::register(&f.home, &checkout, &system)
        .unwrap()
        .unwrap();
    let project = Owner {
        project: "demo".into(),
        wish: Some(WISH.into()),
    };
    let assigned = worktree::register(&f.home, &checkout, &project);
    assert!(matches!(&assigned, Ok(Some(entry)) if entry.id == initial.id && entry.owner == project),
        "the first goal registration must take over its fresh checkout without ownership_conflict: {assigned:?}");
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit("one", "m", "pending", &brief("src/lib.rs", ""));
    let claim = orch::begin_unit(&f.store, "one", "sol", &checkout, false);
    let attempt = match claim {
        Ok(orch::Begin::Run { attempt_id, .. }) => attempt_id,
        Ok(orch::Begin::Reused) => panic!("first checkout cannot reuse a previous claim"),
        Err(error) => panic!("first checkout must claim its unit: {error}"),
    };
    let stored = Ledger::open(&f.home)
        .unwrap()
        .get(&checkout)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.owner, project,
        "the actual first claim must keep the goal's ledger ownership"
    );
    assert!(
        orch::abort_unit(&f.store, "one", &attempt),
        "the first claim must release its own attempt"
    );
}

#[test]
fn real_slop_finding_reaches_the_worker_before_verify() {
    let f = Fixture::new();
    let gate = f.home.join("slop");
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit(
        "one",
        "m",
        "pending",
        &brief("src/", &format!("FAKE_GATE {}", gate.display())),
    );
    let mut supervisor = f.supervisor(1);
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
            "pub fn fixture() {} // added narrative\n",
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
    assert!(
        observed
            .as_ref()
            .is_some_and(|turns| turns.iter().skip(1).any(|row| {
                row["params"]["input"][0]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("[RULE S01] at src/lib.rs"))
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
    assert!(
        exit.is_some_and(|status| status.success()),
        "the supervisor must stop after the lint check: {}",
        f.supervisor_diagnostics()
    );
}

#[test]
fn substantial_feature_map_refuses_legacy_arms_without_an_active_record() {
    let f = Fixture::new();
    fs::write(f.store.join("goal.json"), r#"{"playbook":"feature","wish":"Build the independent feature modules","status":"active","mode":"change"}"#).unwrap();
    fs::write(
        f.store.join("plan.json"),
        r#"{"modules":["a","b"],"locations":["src/lib.rs"]}"#,
    )
    .unwrap();
    fs::create_dir(f.store.join("grounding")).unwrap();
    fs::write(
        f.store.join("grounding/how.md"),
        "The existing boundary is in src/lib.rs",
    )
    .unwrap();
    assert!(
        axiom::playbook::check_step(&f.store, "architect").is_ok(),
        "valid grounding must reach the feature map gate"
    );
    let missing = axiom::playbook::check_step(&f.store, "map");
    assert!(
        matches!(&missing, Err(error) if error.kind.contains("arms") || error.kind.contains("arena")),
        "a multi-module feature must refuse an absent engine arena record: {missing:?}"
    );
    for name in ["a.md", "b.md", "synthesis.md"] {
        fs::write(f.store.join(name), "independent design artifact").unwrap();
    }
    fs::write(f.store.join("arms.json"), json!({
        "candidates":[{"model":"claude-a","artifact":"a.md"},{"model":"gpt-b","artifact":"b.md"}],
        "synthesis":"synthesis.md"
    }).to_string()).unwrap();
    let forged = axiom::playbook::check_step(&f.store, "map");
    assert!(
        matches!(&forged, Err(error) if error.kind.contains("arms") || error.kind.contains("arena")),
        "a standalone arms.json cannot substitute for the active engine arena record: {forged:?}"
    );
}
