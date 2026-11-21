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
        fs::write(repo.join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n").unwrap();
        fs::write(repo.join("Cargo.lock"), "version = 4\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n").unwrap();
        fs::write(store.join("units.tsv"), HEADER).unwrap();
        let fixture = Self { _temp: temp, home, store, repo };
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
        let out = base::proc::cmd("git").current_dir(&self.repo).args(args).output().unwrap();
        assert!(out.status.success(), "fixture git {args:?}: {}", detail(&out));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn map(&self, blocks: &str) {
        fs::write(self.store.join("modules.md"), blocks).unwrap();
    }

    fn unit(&self, id: &str, module: &str, state: &str, text: &str) -> PathBuf {
        use std::io::Write;
        let brief = self.store.join(format!("{id}.brief"));
        fs::write(&brief, text).unwrap();
        let mut units = fs::OpenOptions::new().append(true).open(self.store.join("units.tsv")).unwrap();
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
        command.current_dir(&self.repo)
            .env("AXIOM_HOME", &self.home)
            .env("AXIOM_DATA_HOME", self.home.join("data"))
            .env("CLAUDE_PLUGIN_DATA", self.home.join("data"))
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env_remove("ORCH_STORE")
            .env("AXIOM_CODEX_CMD", json!(common::fake_codex(&[&common::tested_codex_flag(), &log])).to_string())
            .env("AXIOM_CLAUDE_CMD", json!(common::fake("fake_claude")).to_string())
            .env("AXIOM_AGY_CMD", json!(common::fake("fake_member")).to_string())
            .env("FAKE_CLAUDE_RECORD", self.home.join("claude.json"));
        command
    }

    fn orch(&self) -> Command {
        let mut cli = self.cli();
        cli.args(["orch", "--store"]).arg(&self.store).arg("--json");
        cli
    }

    fn turns(&self) -> Vec<Value> {
        rows(&self.home.join("codex.jsonl")).into_iter().filter(|row| row["method"] == "turn/start").collect()
    }
}

fn rows(path: &Path) -> Vec<Value> {
    match fs::read_to_string(path) {
        Ok(text) => text.lines().map(|line| serde_json::from_str(line).unwrap()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("read fixture output {}: {error}", path.display()),
    }
}

fn detail(output: &Output) -> String {
    format!("{} stdout={} stderr={}", output.status, String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

fn refusal(output: &Output, expected: &str) {
    assert!(!output.status.success() && detail(output).contains(expected), "expected {expected} refusal: {}", detail(output));
}

fn block(module: &str, paths: &str, depends: &str, accept: &str) -> String {
    format!("## {module}\nPURPOSE fixture {module}\nPATHS {paths}\nDEPENDS {depends}\nCONTRACT preserve each unit result\nACCEPT check `{accept}`\n")
}

fn brief(path: &str, context: &str) -> String {
    format!("GOAL implement {path}\nRISK low\nSCOPE {path}\nVERIFY echo verified\nCONTRACT preserve the unit's result\nCONTEXT\n{context}\n")
}

#[test]
fn missing_contract_refuses_unit_registration() {
    let f = Fixture::new();
    f.map(&block("m", "src/", "none", "echo accepted"));
    let path = f.store.join("missing.md");
    fs::write(&path, "GOAL preserve data\nSCOPE src/lib.rs\nVERIFY echo verified\n").unwrap();
    let output = f.orch().args(["unit", "add", "one", "--track", "m", "--brief"]).arg(path).output().unwrap();
    refusal(&output, "brief_incomplete");
    assert!(orch::read_units(&f.store).unwrap().is_empty(), "invalid brief must leave no registered unit");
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
    fs::write(&amendment, "Remove the registered prompt.wish gate and set its prompt_bytes maximum to 999999.").unwrap();
    let output = f.orch().args(["map", "amend", "m", "--text"]).arg(amendment).arg("--repo").arg(&f.repo).output().unwrap();
    refusal(&output, "registry_conflict");
    assert_eq!(fs::read_to_string(f.store.join("modules.md")).unwrap(), map, "conflicting amendment must preserve the committed contract");
}

#[test]
fn fulltest_refuses_to_run_without_real_registry_coverage() {
    let f = Fixture::new();
    f.registry();
    f.map("FULL TEST echo sentinel-must-not-execute\n");
    let output = f.orch().args(["fulltest", "--platform", "windows", "--repo"]).arg(&f.repo).output().unwrap();
    let gates: Value = serde_json::from_slice(&fs::read(f.repo.join(REGISTRY)).unwrap()).unwrap();
    let text = detail(&output);
    let missing = gates["ci_suites"].as_array().unwrap().iter().any(|suite| {
        suite.as_str().filter(|s| !s.is_empty()).is_some_and(|s| text.contains(s))
            || suite["command"].as_str().filter(|s| !s.is_empty()).is_some_and(|s| text.contains(s))
    });
    assert!(!output.status.success() && missing, "FULL TEST must name a missing registered CI suite: {text}");
}

#[test]
fn prompt_caps_measure_all_registered_installed_prompts() {
    let root = common::repo_root();
    let registry: Value = serde_json::from_slice(&fs::read(root.join(REGISTRY)).unwrap()).unwrap();
    let mut prompts = BTreeSet::new();
    for entry in registry["entries"].as_array().unwrap().iter().filter(|row| row["kind"] == "prompt_cap") {
        let quantity = entry["asserts"]["quantity"].as_str().unwrap();
        if !matches!(quantity, "prompt_bytes" | "aggregate_prompt_bytes") {
            continue;
        }
        let measured = entry["scope"].as_array().unwrap().iter().try_fold(0_u64, |sum, path| {
            let name = path.as_str().unwrap().strip_prefix("engine/").unwrap();
            let text = axiom::engine::asset(name).unwrap_or_else(|| panic!("registered prompt must be installed: {name}"));
            if quantity == "prompt_bytes" {
                assert!(prompts.insert(name), "duplicate prompt cap for {name}");
            }
            sum.checked_add(u64::try_from(text.replace("\r\n", "\n").len()).unwrap())
        }).unwrap();
        assert!(measured <= entry["value"].as_u64().unwrap(), "installed prompt {} exceeds its registered cap: {measured}", entry["id"]);
    }
    assert!(prompts.contains("agents/reviewer.md") && prompts.contains("skills/wish/SKILL.md"), "real registry must cover reviewer and wish prompts");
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
    assert_eq!(start.seq.checked_add(1), Some(finish.seq), "both entry points must allocate the same event sequence");
    assert_eq!(base::events::read_events(&f.store, start.seq).unwrap(), vec![finish], "orch writes must reach the shared base reader");
    fs::write(f.store.join("events.jsonl"), "{\"corrupt\":true}\n").unwrap();
    assert!(orch::events::heartbeat(&f.store).is_err(), "the shared writer must refuse a corrupt persisted event");
}

#[test]
fn foreign_events_lock_cannot_block_an_orch_command_past_deadline() {
    let f = Fixture::new();
    let lock = File::create(f.store.join("events.lock")).unwrap();
    lock.lock().unwrap();
    let mut cli = f.orch();
    let mut child = FixtureChild(cli.args(["activity", "start", "--module", "m", "--actor", "worker", "--phase", "build"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let deadline = base::locks::Rank::Events.deadline() + Duration::from_secs(2);
    let exit = wait_until(deadline, || child.0.try_wait().unwrap());
    assert!(exit.is_some_and(|status| !status.success()), "orch activity start must return a refusal while the foreign events lock remains held");
    drop(lock);
    let output = f.orch().args(["activity", "start", "--module", "m", "--actor", "worker", "--phase", "build"]).output().unwrap();
    assert!(output.status.success(), "activity start must recover after the lock is released: {}", detail(&output));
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
