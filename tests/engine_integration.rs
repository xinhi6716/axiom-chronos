#[allow(dead_code)]
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;
mod common;

use axiom::{
    base, orch,
    service::{client::Client, protocol::StartRequest},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
#[path = "fixtures/production_sandbox.rs"]
mod production_sandbox;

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
        self.cli_with_python(&common::python())
    }

    fn cli_with_python(&self, python: &str) -> Command {
        let mut command = base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
        let log = format!("--fake-log={}", self.home.join("codex.jsonl").display());
        let mut codex = common::fake_with_python("fake_codex", python);
        codex.extend([common::tested_codex_flag(), log]);
        command
            .current_dir(&self.repo)
            .env("AXIOM_HOME", &self.home)
            .env_remove("AXIOM_DATA_HOME")
            .env("CLAUDE_PLUGIN_DATA", self.home.join("data"))
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env_remove("ORCH_STORE")
            .env(
                "AXIOM_CODEX_CMD",
                json!(codex).to_string(),
            )
            .env(
                "AXIOM_CLAUDE_CMD",
                json!(common::fake_with_python("fake_claude", python)).to_string(),
            )
            .env(
                "AXIOM_AGY_CMD",
                json!(common::fake_with_python("fake_member", python)).to_string(),
            )
            .env("FAKE_CLAUDE_RECORD", self.home.join("claude.json"));
        command
    }

    fn orch(&self) -> Command {
        self.orch_with_python(&common::python())
    }

    fn orch_with_python(&self, python: &str) -> Command {
        let mut cli = self.cli_with_python(python);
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

#[cfg(windows)]
#[path = "../src/orch/lifecycle/core/command_cost_fixture.rs"]
mod command_cost_fixture;

#[cfg(windows)]
#[test]
fn commands_read_events_and_map_at_most_once_on_150_units() {
    use std::collections::BTreeMap;

    const ROOT: &str = "AXIOM_INTEGRATION_READ_ROOT";
    const FILE: &str = "AXIOM_INTEGRATION_READ_FILE";
    const TEST: &str = "commands_read_events_and_map_at_most_once_on_150_units";
    const PADDING: i128 = 128 * 1024;
    const TOLERANCE: i128 = 4096;
    if let Some(root) = std::env::var_os(ROOT) {
        run_read_budget_variant(
            Path::new(&root),
            &std::env::var(FILE).unwrap(),
            usize::try_from(PADDING).unwrap(),
        );
        return;
    }
    let mut reads = BTreeMap::<String, [u64; 3]>::new();
    let mut failures = Vec::new();
    for (variant, padded_file) in ["", "modules.md", "events.jsonl"].into_iter().enumerate() {
        let temp = common::temp();
        let home = temp.path().join("home");
        let mut child = base::proc::cmd(std::env::current_exe().unwrap());
        let output = common::set_home(&mut child, &home)
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env(ROOT, temp.path())
            .env(FILE, padded_file)
            .env_remove("ORCH_STORE")
            .env(
                "AXIOM_CODEX_CMD",
                json!(common::fake("fake_codex")).to_string(),
            )
            .env(
                "AXIOM_CLAUDE_CMD",
                json!(common::fake("fake_claude")).to_string(),
            )
            .env(
                "AXIOM_AGY_CMD",
                json!(common::fake("fake_member")).to_string(),
            )
            .args(["--exact", TEST, "--nocapture"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "read budget fixture ({padded_file:?}): {}",
            detail(&output)
        );
        let records = String::from_utf8(output.stdout).unwrap();
        let mut names = BTreeSet::new();
        for record in records
            .lines()
            .filter_map(|line| line.strip_prefix("A11_READ "))
        {
            let (name, bytes, exit, error): (String, u64, i32, String) =
                serde_json::from_str(record).unwrap();
            assert!(
                names.insert(name.clone()),
                "repeated read result for {name}"
            );
            if exit != 0 {
                failures.push(format!("{name} ({padded_file:?}): exit {exit} {error}"));
            }
            reads.entry(name).or_default()[variant] = bytes;
        }
        assert_eq!(
            names.len(),
            43,
            "each read fixture must run the full command workload"
        );
    }
    assert_eq!(reads.len(), 43);
    for (name, [baseline, with_map, with_events]) in reads {
        let map = i128::from(with_map) - i128::from(baseline);
        let events = i128::from(with_events) - i128::from(baseline);
        let needs_map = matches!(
            name.as_str(),
            "ready" | "map" | "module-context" | "bridge selfcheck"
        );
        let needs_events = matches!(
            name.as_str(),
            "activity start" | "activity finish" | "schedule next" | "bridge review astra"
        );
        writeln_read_counts(&name, map, events);
        for (file, delta, required) in [
            ("modules.md", map, needs_map),
            ("events.jsonl", events, needs_events),
        ] {
            if delta > PADDING + TOLERANCE || (required && delta < PADDING - TOLERANCE) {
                failures.push(format!(
                    "{name}: {file} transferred {delta} extra bytes (one read adds {PADDING})"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "each 150-unit command must read modules.md and events.jsonl at most once:\n{}",
        failures.join("\n")
    );
}

#[cfg(windows)]
fn run_read_budget_variant(root: &Path, file: &str, padding_len: usize) {
    use command_cost_fixture::{accept_receipts, commands, generate, label, UNITS};
    let fixture = generate(root);
    assert_eq!(orch::read_units(&fixture.store).unwrap().len(), UNITS);
    accept_receipts(&fixture);
    std::env::set_current_dir(&fixture.repo).unwrap();
    axiom::cli::compose::compose();
    let padding = " ".repeat(padding_len);
    for args in commands(&fixture) {
        pad_store_file(&fixture.store, file, &padding);
        let label = label(&args);
        let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let before = process_read_bytes();
        let result = orch::run(&fixture.store, &args, true, false);
        let bytes = process_read_bytes().checked_sub(before).unwrap();
        println!(
            "A11_READ {}",
            json!([label, bytes, result.exit_code, result.stderr.trim()])
        );
    }
    bridge_read_budget(&fixture.store, &fixture.repo, file, &padding);
}

#[cfg(windows)]
fn pad_store_file(store: &Path, file: &str, padding: &str) {
    if file.is_empty() {
        return;
    }
    let path = store.join(file);
    let mut contents = fs::read_to_string(&path).unwrap().replace(padding, "");
    let offset = if file == "modules.md" {
        contents.len()
    } else {
        contents.find('\n').unwrap()
    };
    contents.insert_str(offset, padding);
    fs::write(path, contents).unwrap();
}

/// Builds u002 to a verified unit with one TEST_MATRIX row and no self-check, then measures
/// the two Bridge `orch` calls that run outside `orch::run`: the self-check re-run and the
/// Astra review.
#[cfg(windows)]
fn bridge_read_budget(store: &Path, repo: &Path, file: &str, padding: &str) {
    use axiom::bridge::{call, Bridge, Config};
    let dir = repo.join("src/m0/u002");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("state"), "base").unwrap();
    fs::write(
        dir.join("probe.py"),
        "import pathlib, unittest\nclass Probe(unittest.TestCase):\n    def test_value(self):\n        self.assertEqual(pathlib.Path(__file__).with_name('state').read_text(), 'fixed')\nunittest.main(verbosity=2)\n",
    )
    .unwrap();
    for args in [
        vec!["add", "src/m0/u002"],
        vec!["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "u002 probe"],
    ] {
        assert!(base::proc::cmd("git").args(args).current_dir(repo).status().unwrap().success());
    }
    let command = format!("\"{}\" src/m0/u002/probe.py", common::python());
    fs::write(
        store.join("briefs/u002.md"),
        format!(
            "GOAL update u002\nSCOPE src/m0/u002/\nVERIFY echo ok\nCONTRACT check state\nTEST_MATRIX\na | behaviour | src/m0/u002/probe.py::test_value | observe state | {command}\nCONTEXT\nFAKE_SELFCHECK {}\nFAKE_REVIEW {}\n",
            json!({"status":"pass","changed":false,"fixed":0,"findings":[]}),
            json!({"verdict":"pass","findings":[]}),
        ),
    )
    .unwrap();
    for args in [&["schedule", "claim", "m0"][..], &["unit", "supersede", "u150", "--by", "u029"]] {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let out = orch::run(store, &args, true, false);
        assert_eq!(out.exit_code, 0, "{args:?}: {}", out.stderr);
    }
    let attempt = match orch::begin_unit(store, "u002", "sol", repo, false).unwrap() {
        orch::Begin::Run { attempt_id, .. } => attempt_id,
        orch::Begin::Reused => panic!("u002 must start a fresh attempt"),
    };
    {
        use axiom::codex::routing::{write_snapshot, Effort, Risk, RoutingSnapshot, Rule, Tier};
        write_snapshot(
            store,
            &RoutingSnapshot {
                unit: "u002".into(),
                attempt_id: attempt.clone(),
                role: "worker".into(),
                tier: Some(Tier::Sol),
                effort: Some(Effort::High),
                risk: Some(Risk::Standard),
                model: "gpt-6.2-sol".into(),
                rule: Rule::Brief,
                reason: "read budget fixture".into(),
                settings_version: None,
            },
        )
        .unwrap();
    }
    orch::record_red(store, "u002", &attempt, repo).unwrap();
    let base_tree = orch::snapshot(repo, &["src/m0/u002/".into()]);
    fs::write(dir.join("state"), "fixed").unwrap();
    orch::append_evidence(
        store,
        "u002",
        &orch::Evidence {
            kind: "run".into(),
            command: "gpt-6.2-sol".into(),
            exit_code: 0,
            commit: base_tree,
            ts: base::now_iso(),
        },
    )
    .unwrap();
    orch::release_claim(store, "u002", &attempt).unwrap();
    let verified = orch::record_verify(store, "u002", repo).unwrap();
    assert_eq!(verified.exit_code, 0);
    let tree = orch::snapshot(repo, &["src/m0/u002/".into()]);
    let revision = String::from_utf8(
        base::proc::cmd("git").args(["rev-parse", "HEAD"]).current_dir(repo).output().unwrap().stdout,
    )
    .unwrap();
    orch::proof::record(
        store,
        "u002",
        &json!({
            "v":1, "unit":"u002", "attempt_id":attempt, "tree":tree,
            "e01_revision":{"status":"PASS","commit":revision.trim()},
            "e02_repro":{"status":"NOT_RUN"},
            "e03_run":[
                {"kind":"types","status":"PASS","command":"echo types","exit":0},
                {"kind":"lint","status":"PASS","command":"axiom lint --code","exit":0},
                {"kind":"matrix","status":"PASS","command":command,"exit":0}
            ],
            "e04_proof":{"kind":"log","status":"PASS","artifact":"reports/u002.verify.txt"},
            "e05_limits":{"status":"PASS","not_run":[]}
        }),
    )
    .unwrap();
    orch::proof::gate(store, "u002").unwrap();
    assert_eq!(
        orch::selfcheck_state(store, "u002").unwrap(),
        orch::SelfCheckState::Missing
    );
    let mut codex = common::fake("fake_codex");
    codex.push("--fake-models=gpt-6.2-sol,gpt-6.2-astra".into());
    let home = store.parent().unwrap().parent().unwrap();
    let bridge = Bridge::new(Config {
        data_home: Some(home.into()),
        codex: Ok(codex),
        wsl: None,
        on_windows: false,
    });
    let repo_arg = repo.to_str().unwrap();
    let measure = |label: &str, args: Value| {
        pad_store_file(store, file, padding);
        let before = process_read_bytes();
        let reply = call(&bridge, "orch", &json!({"project":"cost","args":args}))["structuredContent"].clone();
        let bytes = process_read_bytes().checked_sub(before).unwrap();
        let exit = i32::from(reply["status"] != "completed");
        let error = if exit == 0 { String::new() } else { reply.to_string() };
        println!("A11_READ {}", json!([label, bytes, exit, error]));
    };
    measure("bridge selfcheck", json!(["selfcheck", "u002", "--repo", repo_arg]));
    axiom::engine::policy::set(store, "reviewer", "astra-max").unwrap();
    orch::review_pack(store, "u002", repo).unwrap();
    measure(
        "bridge review astra",
        json!(["review", "u002", "--repo", repo_arg, "--reviewer", "engine-astra:"]),
    );
}

#[cfg(windows)]
fn process_read_bytes() -> u64 {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessIoCounters, IO_COUNTERS,
    };
    let mut counters = std::mem::MaybeUninit::<IO_COUNTERS>::uninit();
    let result = unsafe { GetProcessIoCounters(GetCurrentProcess(), counters.as_mut_ptr()) };
    assert_ne!(
        result,
        0,
        "read process I/O counters: {}",
        std::io::Error::last_os_error()
    );
    unsafe { counters.assume_init() }.ReadTransferCount
}

#[cfg(windows)]
fn writeln_read_counts(name: &str, map: i128, events: i128) {
    use std::io::Write;
    writeln!(
        std::io::stderr().lock(),
        "A11 {name} modules.md={map} events.jsonl={events} extra read bytes"
    )
    .unwrap();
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
        self.bridge_with(self.cli(), tool, arguments)
    }

    fn bridge_with(&self, mut cli: Command, tool: &str, arguments: Value) -> Value {
        use std::io::Write;
        let mut child = cli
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
    refusal(&output, "orch defect add is planned (3.1) by evolve-loop");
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
            && detail(&output).contains("RACE dispatch is planned (3.1) by race-dispatch"),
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
        "vendored Pstack 0.15.48 must pass the real drift checker: {findings:#?}"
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
        wait_until(hosted_deadline(), || {
            match orch::watch::tick_at(&f.store, two_minutes, |_| Some(true)) {
                Ok(verdicts) => Some(verdicts),
                Err(error) if error.kind == "watch_busy" => None,
                Err(error) => panic!("Watch tick failed: {error}"),
            }
        })
        .expect("Watch must release its lock so the fixed two-minute tick can run")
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
    let completed = |text: &String| {
        text.lines().any(|line| {
            serde_json::from_str::<Value>(line).is_ok_and(|record| record["method"] == "fake/complete")
        })
    };
    let recorded = wait_until(Instant::now() + Duration::from_secs(10), || {
        fs::read_to_string(&trace).ok().filter(|text| completed(text))
    });
    let Some(trace) = recorded else {
        panic!(
            "the confined fake's transcript must reach the fixture log, which the engine attaches only under AXIOM_TEST_FORBID_DEFAULT_HOME=1: {}",
            trace.display()
        );
    };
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

#[test]
fn supervised_tests_first_and_implementation_threads_carry_the_worker_rules() {
    let f = Fixture::new();
    let gate = f.home.join("implement");
    f.map(&block("m", "src/ tests/", "none", "echo accepted"));
    let python = common::python().replace('\\', "/");
    f.unit("one", "m", "pending", &format!(
        "GOAL preserve the saved result\nRISK trivial\nSCOPE src/lib.rs tests/\nVERIFY echo verified\nCONTRACT fn fixture preserves the saved result\n  FAKE_MATRIX_STUB tests/matrix.py src/lib.rs\nTEST_MATRIX\nred | failure | tests/matrix.py::test_seed_result | requires the implementation | \"{python}\" tests/matrix.py\nCONTEXT\nFAKE_GATE {}\nFAKE_WRITE src/lib.rs\n",
        gate.display(),
    ));
    let mut supervisor = f.supervisor(1);
    let turns = wait_until(Instant::now() + Duration::from_secs(60), || {
        let turns = f.turns();
        (turns.len() >= 2 || supervisor.0.try_wait().unwrap().is_some()).then_some(turns)
    });
    let starts = rows(&f.home.join("codex.jsonl"))
        .into_iter()
        .filter(|row| row["method"] == "thread/start")
        .collect::<Vec<_>>();
    fs::write(gate, "release implementation").unwrap();
    orch::supervise::stop(&f.store).unwrap();
    let exit = wait_until(Instant::now() + Duration::from_secs(30), || {
        supervisor.0.try_wait().unwrap()
    });
    assert!(
        turns.as_ref().is_some_and(|turns| turns.len() >= 2
            && turns[0]["params"]["input"][0]["text"]
                .as_str()
                .is_some_and(|input| input.starts_with("TESTS-FIRST\n"))),
        "the tests-first turn and the implementation turn must both start: {}",
        f.supervisor_diagnostics()
    );
    let bar = "- The bar in your kickoff is the whole bar. Add no check, gate, sign-off or review round above it.";
    let rules = axiom::engine::pstack::worker_rules().unwrap();
    assert!(rules.contains(bar), "worker.md carries the kickoff-bar rule");
    assert!(starts.len() >= 2, "each turn opens its own thread: {starts:?}");
    for start in &starts {
        let developer = start["params"]["developerInstructions"].as_str().unwrap_or_default();
        assert!(
            developer.contains("<worker-rules>") && developer.contains(bar),
            "every supervised thread carries the worker.md rules in developer instructions: {developer}"
        );
        assert_eq!(
            developer.matches("<worker-rules>").count(),
            1,
            "the worker rules appear exactly once"
        );
    }
    assert!(
        exit.is_some_and(|exit| exit.success()),
        "the supervisor must stop cleanly: {}",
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
    // Stage one compact runtime for the dispatcher and the map-arena providers.
    let python = common::compact_python(&f.home.join("fixture-python"));
    let mut command = f.cli_with_python(&python);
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

#[test]
fn a_dead_supervisor_claim_reopens_with_one_new_fenced_attempt() {
    let mut f = Fixture::new();
    open_fixture_goal(&mut f);
    f.map(&block("m", "src/", "none", "echo accepted"));
    f.unit(
        "one",
        "m",
        "pending",
        &brief("src/restart.txt", "FAKE_WRITE src/restart.txt"),
    );
    let journal = f.store.join("receipts/attempts.jsonl");
    let attempts = || {
        rows(&journal)
            .into_iter()
            .filter(|row| row["unit"] == "one" && row["stage"] == "codex" && row["kind"] == "open")
            .collect::<Vec<_>>()
    };
    let fake_log = format!("--fake-log={}", f.home.join("codex.jsonl").display());
    let mut command = f.orch();
    command.env(
        "AXIOM_CODEX_CMD",
        json!(common::fake_codex(&[
            &common::tested_codex_flag(),
            &fake_log,
            "--fake-break=thread/start:silent"
        ]))
        .to_string(),
    );
    let mut first = f.start_supervisor(1, command);
    let initial = wait_until(Instant::now() + Duration::from_secs(180), || {
        let status = orch::supervise::status(&f.store).unwrap();
        let lease = &status["steps"]["one"]["lease"];
        let opened = attempts();
        let thread_requested = rows(&f.home.join("codex.jsonl"))
            .iter()
            .any(|row| row["method"] == "thread/start");
        (opened.len() == 1 && lease["attempt_id"] == opened[0]["attempt_id"] && thread_requested)
            .then(|| lease.clone())
    })
    .unwrap_or_else(|| {
        panic!(
            "the real supervisor must durably claim the unit before the worker can complete: {}",
            f.supervisor_diagnostics()
        )
    });
    let cut = Instant::now();
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    assert!(
        f.turns().is_empty(),
        "the cut must precede the first worker turn"
    );
    let mut replacement = f.supervisor(1);
    let snapshot = wait_until(cut + Duration::from_secs(60), || {
        let status = orch::supervise::status(&f.store).unwrap();
        let lease = &status["steps"]["one"]["lease"];
        let opened = attempts();
        (opened.len() > 1 && lease["attempt_id"] != initial["attempt_id"]).then(|| lease.clone())
    });
    let elapsed = cut.elapsed();
    orch::supervise::stop(&f.store).unwrap();
    let _ = wait_until(hosted_deadline(), || replacement.0.try_wait().unwrap());
    let records = rows(&journal);
    let terminal = records
        .iter()
        .filter(|row| row["kind"] == "settle" && row["attempt_id"] == initial["attempt_id"])
        .collect::<Vec<_>>();
    assert_eq!(
        terminal.len(),
        1,
        "the dead claimed worker must have exactly one terminal receipt"
    );
    assert_eq!(terminal[0]["end"], "crashed");
    let next = snapshot.unwrap_or_else(|| panic!(
        "the supervisor must reclaim the dead worker within 60 seconds and open a new fenced attempt: {}",
        f.supervisor_diagnostics()
    ));
    assert_eq!(
        attempts().len(),
        2,
        "restart must claim exactly one replacement"
    );
    assert!(next["fence"].as_u64().unwrap() > initial["fence"].as_u64().unwrap());
    assert!(
        elapsed <= Duration::from_secs(60),
        "post-claim recovery took {elapsed:?}"
    );
    eprintln!("post-claim recovery {:.3}s", elapsed.as_secs_f64());
}

#[cfg(windows)]
#[test]
fn a_supervisor_restart_preserves_completed_accept_without_rerunning_it() {
    const VERIFY_STORE: &str = "AXIOM_INTEGRATION_VERIFY_STORE";
    if let Some(store) = std::env::var_os(VERIFY_STORE) {
        let store = Path::new(&store);
        let repo = std::env::current_dir().unwrap();
        let scope = orch::unit_brief(store, "one").unwrap().scope;
        let tree = orch::snapshot(&repo, &scope);
        let checks = [
            ("types", "cargo", &["check", "--locked", "--offline"][..]),
            ("lint", env!("CARGO_BIN_EXE_axiom"), &["lint", "--code"][..]),
        ];
        for (kind, program, args) in checks {
            let output = base::proc::cmd(program).args(args).output().unwrap();
            assert!(
                output.status.success(),
                "fixture {kind}: {}",
                detail(&output)
            );
            orch::append_evidence(
                store,
                "one",
                &orch::Evidence {
                    kind: kind.into(),
                    command: if kind == "lint" {
                        "axiom lint --code"
                    } else {
                        "cargo check --locked --offline"
                    }
                    .into(),
                    exit_code: 0,
                    commit: tree.clone(),
                    ts: base::now_iso(),
                },
            )
            .unwrap();
        }
        return;
    }
    let mut f = Fixture::new();
    let wish = open_fixture_goal(&mut f);
    let integration = format!("refs/heads/integration/{wish}");
    let calls = f.home.join("accept-starts");
    let target = serde_json::to_string(&calls).unwrap();
    fs::write(
        f.repo.join("accept.py"),
        format!(
            "with open({target}, 'a', encoding='utf-8') as log:\n    log.write('started\\n')\n"
        ),
    )
    .unwrap();
    fs::write(f.repo.join("src/restart.txt"), "before ACCEPT\n").unwrap();
    f.git(&["add", "accept.py", "src/restart.txt"]);
    f.git(&["commit", "-qm", "install fixture ACCEPT command"]);
    f.git(&["update-ref", &integration, "HEAD"]);
    let python = common::python().replace('\\', "/");
    let accept = format!("\"{python}\" accept.py");
    f.map(&block("m", "src/ tests/", "none", &accept));
    let verify = format!(
        "set \"{VERIFY_STORE}={}\" && \"{}\" --exact a_supervisor_restart_preserves_completed_accept_without_rerunning_it --quiet",
        f.store.display(), std::env::current_exe().unwrap().display()
    );
    f.unit(
        "one",
        "m",
        "pending",
        &format!(
            "GOAL preserve accepted work\n\
             RISK trivial\n\
             SCOPE src/restart.txt tests/seed.py\n\
             VERIFY {verify}\n\
             CONTRACT preserve the saved result\n  FAKE_MATRIX_STUB tests/seed.py src/restart.txt\n\
             TEST_MATRIX seed | failure | tests/seed.py::test_seed_result | requires implementation | \"{python}\" tests/seed.py\n\
             CONTEXT\n\
             FAKE_WRITE src/restart.txt\n\
             FAKE_SELFCHECK {{\"status\":\"pass\",\"changed\":false,\"fixed\":0,\"findings\":[]}}\n"
        ),
    );
    let accept_rows = || {
        orch::evidence(&f.store, "one")
            .unwrap()
            .into_iter()
            .filter(|row| row.kind == "accept" && row.exit_code == 0)
            .collect::<Vec<_>>()
    };
    let mut first = f.supervisor(1);
    let accepted = wait_until(Instant::now() + Duration::from_secs(180), || {
        let status = orch::supervise::status(&f.store).unwrap();
        if status["steps"]["one"]["stage"] == "failed" {
            let verify = fs::read_to_string(f.store.join("reports/one.verify.txt"))
                .unwrap_or_default();
            panic!(
                "fixture must reach ACCEPT through VERIFY: {}; {verify}",
                f.supervisor_diagnostics()
            );
        }
        calls
            .is_file()
            .then(accept_rows)
            .and_then(|rows| rows.into_iter().next())
    })
    .unwrap_or_else(|| {
        panic!(
            "the real supervisor must persist a successful ACCEPT before the cut: {}",
            f.supervisor_diagnostics()
        )
    });
    let cut = Instant::now();
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    let before = orch::read_units(&f.store)
        .unwrap()
        .into_iter()
        .find(|row| row.id == "one")
        .unwrap();
    let implementation_turns = || {
        f.turns()
            .into_iter()
            .filter(|turn| turn["params"]["outputSchema"].is_null())
            .collect::<Vec<_>>()
    };
    let turns = implementation_turns();
    assert!(!turns.is_empty(), "the original worker must have run");
    let attempt = orch::current_attempt(&f.store, "one").unwrap().unwrap();
    let tree = f.git(&["rev-parse", &format!("{integration}^{{tree}}")]);
    let mut restarted = f.supervisor(1);
    let recovered = wait_until(cut + Duration::from_secs(60), || {
        let status = orch::supervise::status(&f.store).unwrap();
        (status["running"] == true && status["steps"]["one"]["stage"] == "done").then_some(())
    });
    let elapsed = cut.elapsed();
    orch::supervise::stop(&f.store).unwrap();
    let _ = wait_until(hosted_deadline(), || restarted.0.try_wait().unwrap());
    assert!(
        recovered.is_some(),
        "the real supervisor must recover the completed ACCEPT within 60 seconds: {}",
        f.supervisor_diagnostics()
    );
    assert!(
        elapsed <= Duration::from_secs(60),
        "post-ACCEPT recovery took {elapsed:?}"
    );
    let after = orch::read_units(&f.store)
        .unwrap()
        .into_iter()
        .find(|row| row.id == "one")
        .unwrap();
    assert_eq!(
        after.state, before.state,
        "restart must preserve the accepted unit state"
    );
    assert_eq!(
        after.sha, before.sha,
        "restart must preserve the accepted revision"
    );
    assert_eq!(
        f.git(&["rev-parse", &format!("{integration}^{{tree}}")]),
        tree,
        "restart must preserve the accepted integration tree"
    );
    assert_eq!(
        orch::current_attempt(&f.store, "one").unwrap().as_deref(),
        Some(attempt.as_str())
    );
    assert_eq!(
        implementation_turns(),
        turns,
        "restart must not issue another worker turn for completed work"
    );
    let outcomes = accept_rows();
    assert_eq!(
        outcomes.len(),
        1,
        "restart must preserve one successful ACCEPT result"
    );
    assert_eq!(
        outcomes[0].commit, accepted.commit,
        "restart must preserve the accepted scope tree"
    );
    assert_eq!(
        fs::read_to_string(calls)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["started"],
        "restart must not rerun the real ACCEPT command"
    );
    let terminal = rows(&f.store.join("receipts/attempts.jsonl"))
        .into_iter()
        .filter(|row| row["kind"] == "settle" && row["attempt_id"] == attempt)
        .count();
    assert_eq!(terminal, 1, "the accepted attempt must settle exactly once");
    eprintln!("post-ACCEPT recovery {:.3}s", elapsed.as_secs_f64());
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
    cli_wish_with(f, wish, PLANNING_DISPATCHER, &[], 1)
}

fn cli_wish_with(f: &mut Fixture, wish: &str, script: &str, options: &[&str], slots: usize) -> CliWish {
    let dispatcher = f.home.join("dispatcher.py");
    fs::write(&dispatcher, script).unwrap();
    let flag = format!("--fake-log={}", f.home.join("dispatcher.jsonl").display());
    let python = common::compact_python(&f.home.join("fixture-python"));
    let out = f.cli_with_python(&python)
        .env("AXIOM_CLAUDE_CMD", json!([python, "-I", dispatcher, flag]).to_string())
        .env("AXIOM_CODEX_MAX_PARALLEL", slots.to_string())
        .stdin(Stdio::null())
        .arg("wish").args(options).arg(wish)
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
    let first = pending_ids(&f.store).first().cloned();
    assert_eq!(first.as_deref(), Some("plan/start"),
        "axiom wish must durably enqueue its planning ticket before it returns");
    let done = wait_until(hosted_deadline(), || decision_done(&f.store, "plan/start"));
    assert_eq!(done.as_ref().map(|data| data["status"].clone()), Some(json!("DONE")),
        "the supervisor started by axiom wish must apply the plan: {done:?}");
    let events = base::events::read_events(&f.store, 0).unwrap();
    let applied = events.iter().find(|event| event.kind == "supervisor_decision"
        && event.data["id"] == "plan/start" && event.data["status"] == "DONE")
        .map(|event| event.seq).expect("the plan/start DONE decision must be in the log");
    let planned: Vec<_> = events.iter().filter(|event| event.seq < applied && event.kind.ends_with("_pending"))
        .map(|event| event.data["id"].as_str().unwrap_or_default()).collect();
    assert_eq!(planned, ["plan/start"],
        "axiom wish must durably enqueue exactly one planning ticket before it returns");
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
    let _wish = cli_wish_with(
        &mut f, "Use autopilot-stack to map this CLI fixture across modules", PLANNING_DISPATCHER, &[], 2,
    );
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

#[test]
fn cli_wish_verified_writer_lands_without_unit_set() {
    axiom::cli::compose::compose();
    let mut f = Fixture::new();
    let registry = f.repo.join(REGISTRY);
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::write(registry,
        r#"{"version":1,"includes":["tests/desktop-smoke/release-gates.json"],"entries":[],"ci_suites":["git diff --check"]}"#
    ).unwrap();
    let builds = f.home.join("landing-builds");
    fs::write(f.repo.join("build.rs"), format!(
        "use std::io::Write;\nfn main() {{\n    let mut log = std::fs::OpenOptions::new().create(true).append(true).open({builds:?}).unwrap();\n    writeln!(log, \"build\").unwrap();\n}}\n"
    )).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "-qm", "fixture gates"]);
    let baseline = f.git(&["rev-parse", "HEAD"]);
    let reviewer = r#"
if 'Candidate tree: ' in prompt:
    tree = re.search(r'^Candidate tree: ([a-f0-9]+)$', prompt, re.M)[1]
    print(json.dumps({'type':'result','subtype':'success','is_error':False,
        'structured_output':{'tree':tree,'verdict':'pass','findings':[]}}))
    sys.exit()
"#;
    let dispatcher = PLANNING_DISPATCHER.replace("def reply(answer):", &format!("{reviewer}\ndef reply(answer):"));
    let _wish = cli_wish_with(
        &mut f, "Use autopilot-stack to land this CLI fixture", &dispatcher, &["--land=true"], 1,
    );
    orch::supervise::stop(&f.store).unwrap();
    wait_until(hosted_deadline(), || {
        (orch::supervise::status(&f.store).unwrap()["running"] == false).then_some(())
    }).expect("initial supervisor must stop before the fixture registers its unit");

    let module = "fixture-single";
    f.map(&block(module, "src/lib.rs", "none", "echo accepted"));
    f.unit("one", module, "pending", "GOAL change the fixture\nSCOPE src/lib.rs\nVERIFY echo verified\n");
    let writer = orch::worktrees::writer_for_with(&f.store, &f.repo, "one", &|_, _| Ok(())).unwrap();
    fs::write(writer.path.join("src/lib.rs"), "pub fn fixture() -> u32 { 42 }\n").unwrap();
    let writer_path = writer.path.to_str().unwrap();
    let before_verify = f.git(&["-C", writer_path, "rev-parse", "HEAD"]);
    orch::append_evidence(&f.store, "one", &orch::Evidence {
        kind: "run".into(), command: "gpt-6.2-sol".into(), exit_code: 0,
        commit: String::new(), ts: base::now_iso(),
    }).unwrap();
    let verify = || f.orch().args(["verify", "one", "--repo"]).arg(&writer.path).output().unwrap();
    f.git(&["-C", writer_path, "switch", "-qc", "fixture-foreign"]);
    let wrong_branch = orch::record_verify(&f.store, "one", &writer.path).err();
    assert!(matches!(&wrong_branch, Some(error) if error.kind == "ownership_conflict"),
        "VERIFY must report the registered ownership failure: {wrong_branch:?}");
    assert!(orch::evidence(&f.store, "one").unwrap().iter().all(|row| row.kind != "verify"),
        "VERIFY must publish no evidence from a checkout on the wrong branch");
    f.git(&["-C", writer_path, "switch", "-q", &writer.branch]);
    let verify = verify();
    assert!(verify.status.success(), "the real CLI must verify the engine writer: {}", detail(&verify));
    let tip = f.git(&["-C", writer_path, "rev-parse", "HEAD"]);
    let unit = orch::read_units(&f.store).unwrap().into_iter().find(|u| u.id == "one").unwrap();
    assert_eq!((unit.branch.as_str(), unit.sha.as_str()), (writer.branch.as_str(), tip.as_str()),
        "the verification transaction must record the engine-owned branch and exact verified commit");
    assert_ne!(tip, before_verify, "VERIFY must commit the checked writer changes");
    proof_fixture::proof_for_verify(&f.store, "one", &tip);
    assert_eq!(orch::record_accept(&f.store, module, &writer.path).unwrap().exit_code, 0);
    orch::record_review(&f.store, &["one".into()], "claude-review", true, &writer.path).unwrap();
    let log_flag = format!("--fake-log={}", f.home.join("dispatcher.jsonl").display());
    let python = common::compact_python(&f.home.join("fixture-python-landing"));
    let start = || {
        let output = f.orch_with_python(&python)
            .env("AXIOM_CLAUDE_CMD", json!([python, "-I", f.home.join("dispatcher.py"), log_flag]).to_string())
            .args(["supervise", "start", "--repo"]).arg(&f.repo).output().unwrap();
        assert!(output.status.success(), "the CLI wish supervisor must restart: {}", detail(&output));
    };
    // The build script logs every Cargo build of the fixture. Before landing, the engine's
    // VERIFY runner type-checks this Quality unit's project after each passing VERIFY
    // (AM-2026-12-01-247); landing must add exactly one build to those.
    let verify_builds = fs::read_to_string(&builds).map_or(0, |log| log.lines().count());
    start();
    let supervisor_log = || fs::read_to_string(f.store.join("supervise.log")).unwrap_or_default();
    let integration = format!("refs/heads/integration/{}", f.store.file_name().unwrap().to_string_lossy());
    let events = || base::events::read_events(&f.store, 0).unwrap();
    let is_wait = |event: &base::events::Event| {
        event.kind == "wait_started" && event.data["site"] == "merge_queue" && event.data["tip"] == tip
    };
    wait_until(hosted_deadline(), || events().into_iter().find(|event| {
        event.kind == "land_blocked" && event.data["kind"] == "integration_gate" && event.data["tip"] == tip
    })).unwrap_or_else(|| panic!("the supervisor must report missing FULL TEST evidence: {}", supervisor_log()));
    let queue = || rows(&f.store.join("merge-queue.jsonl"));
    let build_count = || fs::read_to_string(&builds).unwrap().lines().count();
    let activity = || (queue().len(), events().iter().filter(|event| is_wait(event)).count(), build_count());
    let initial_activity = activity();
    assert_eq!(
        (initial_activity.1, initial_activity.2),
        (1, verify_builds + 1),
        "landing waits once and builds once ({verify_builds} type-check builds came before it)"
    );
    let repeated = wait_until(Instant::now() + Duration::from_secs(5), || {
        let current = activity();
        (current != initial_activity).then_some(current)
    });
    assert!(repeated.is_none(),
        "unchanged landing inputs must create no new queue rows, waits or builds: {initial_activity:?} -> {repeated:?}");
    orch::supervise::stop(&f.store).unwrap();
    wait_until(hosted_deadline(), || {
        (orch::supervise::status(&f.store).unwrap()["running"] == false).then_some(())
    }).expect("stop the supervisor before exercising the watch clock");
    let wait_started = events().iter().find(|event| is_wait(event)).unwrap().ts_ms;
    let alerts = orch::watch::tick_at(&f.store, u64::try_from(wait_started).unwrap() + 91_000, |_| Some(true)).unwrap();
    assert!(alerts.iter().any(|alert| alert["kind"] == "alert" && alert["what"] == "merge_queue"),
        "the candidate awaiting evidence must still alert after the merge_queue deadline: {alerts:?}");
    assert_eq!(f.git(&["rev-parse", &integration]), baseline);
    proof_fixture::full_passes(&f.store, &writer.path, base::now_iso);
    start();
    let merged = wait_until(hosted_deadline(), || {
        rows(&f.store.join("merge-queue.jsonl")).into_iter()
            .find(|row| row["state"] == "merged" && row["tip"] == tip)
    });
    assert!(merged.is_some(), "the production supervisor must land the verified CLI wish through its queue: {}; {:?}",
        supervisor_log(), rows(&f.store.join("merge-queue.jsonl")));
    let landed = f.git(&["rev-parse", &integration]);
    assert_ne!(landed, baseline);
    assert_eq!(f.git(&["merge-base", &landed, &tip]), tip);
    assert_eq!(f.git(&["show", &format!("{landed}:src/lib.rs")]), "pub fn fixture() -> u32 { 42 }");
    assert_eq!(queue().iter().filter(|row| row["state"] == "merged" && row["tip"] == tip).count(), 1);
    assert_eq!(build_count(), verify_builds + 2, "the evidence change must trigger exactly one retry");
}
