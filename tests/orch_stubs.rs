use std::{
    path::Path,
    process::{Command, Output, Stdio},
};

fn norm(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .replace(",)", ")")
        .replace(",}", "}")
        .replace(",>", ">")
        .replace(",]", "]")
}

fn source(path: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap_or_default()
}

fn missing(path: &str, needles: &[&str]) -> Vec<String> {
    let text = norm(&source(path));
    needles
        .iter()
        .filter(|needle| !text.contains(&norm(needle)))
        .map(|needle| format!("{path} lacks `{needle}`"))
        .collect()
}

fn require(path: &str, needles: &[&str]) {
    let missing = missing(path, needles);
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

struct Cli {
    root: tempfile::TempDir,
    home: tempfile::TempDir,
    data: tempfile::TempDir,
}

impl Cli {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().expect("temp working directory"),
            home: tempfile::tempdir().expect("temp AXIOM_HOME"),
            data: tempfile::tempdir().expect("temp AXIOM_DATA_HOME"),
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_axiom"))
            .args(args)
            .env("AXIOM_HOME", self.home.path())
            .env("AXIOM_DATA_HOME", self.data.path())
            .env_remove("ORCH_STORE")
            .current_dir(self.root.path())
            .stdin(Stdio::null())
            .output()
            .expect("run axiom binary")
    }

    fn init_store(&self) -> String {
        let store = self
            .root
            .path()
            .join("store")
            .to_string_lossy()
            .into_owned();
        let output = self.run(&["orch", "--store", &store, "init"]);
        assert!(
            output.status.success(),
            "orch init failed: {}",
            combined(&output)
        );
        store
    }
}

fn combined(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_stub(command: &str, output: Output) {
    assert!(!output.status.success(), "{command} exited 0");
    let combined = combined(&output);
    assert!(
        combined.contains("not_implemented"),
        "{command} did not reach its stub: {combined}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("panicked"),
        "{command} panicked"
    );
}

#[test]
fn orch_mod_declares_stubs() {
    require(
        "src/orch/mod.rs",
        &[
            "pub mod hooks;",
            "pub mod dag;",
            "pub mod validation;",
            "pub mod worktrees;",
            "pub mod attempts;",
            "pub mod brief_gate;",
            "pub mod registry;",
            "pub mod watch;",
            "pub mod packet;",
            "pub mod supervise;",
            "pub mod decide;",
            "pub mod premise;",
            "pub mod defect;",
            "pub mod forensics;",
            "pub mod pause;",
            "pub mod ext;",
            "pub mod proof;",
        ],
    );
}

#[test]
fn dag_signatures() {
    require(
        "src/orch/dag.rs",
        &[
            "pub fn ready_units(store:&Path, free:usize)->Res<Vec<String>>",
            "pub fn unit_inputs(store:&Path, unit:&str)->Res<Vec<String>>",
        ],
    );
}

#[test]
fn validation_signatures() {
    require("src/orch/validation.rs", &[
        "pub struct ValidationKey{pub tree:String, pub command:String, pub toolchain:String, pub contract_rev:String, pub platform:String",
        "pub fn lookup(store:&Path, k:&ValidationKey)->Res<Option<Value>>",
        "pub fn lanes()->usize",
        "pub fn lane_target(lane:usize)->PathBuf",
        "pub fn integration_gate(store:&Path, repo:&Path, tree:&str)->Res<()>",
        "pub fn run_once(store:&Path, k:&ValidationKey, run:&mut dyn FnMut()->Res<Value>)->Res<Value>",
        "pub fn fulltest(store:&Path, repo:&Path, platform:Option<&str>)->Res<Value>",
        "pub fn done_gate(store:&Path, repo:&Path)->Res<()>",
        "pub fn key_for(store:&Path, module:&str, repo:&Path)->Res<ValidationKey>",
        "pub struct PortableCommand{pub text:String, pub steps:Vec<Vec<String>>",
        "pub fn parse_portable(text:&str)->Res<PortableCommand>",
        "pub fn run_portable(cmd:&PortableCommand, cwd:&Path, timeout:Duration, env:&[(String, String)])->Res<ShellRun>",
        "pub fn requirements(store:&Path, unit:&UnitId)->Res<Vec<Requirement>>",
    ]);
}

#[test]
fn worktrees_signatures() {
    require("src/orch/worktrees.rs", &[
        "pub struct Writer{pub unit:String, pub module:String, pub path:PathBuf, pub branch:String, pub base:String",
        "pub fn writer_for(store:&Path, repo:&Path, unit:&str)->Res<Writer>",
        "pub fn release_writer(store:&Path, repo:&Path, unit:&str)->Res<()>",
    ]);
}

#[test]
fn attempts_signatures() {
    require("src/orch/attempts.rs", &[
        "pub fn open(store:&Path, a:&AttemptOpen)->Res<()>",
        "pub fn settle(store:&Path, attempt:&str, end:AttemptEnd, u:&Usage)->Res<()>",
        "pub fn reconcile(store:&Path)->Res<Vec<String>>",
        "pub struct AttemptOpen{pub unit:Option<String>, pub attempt_id:String, pub stage:String, pub role:String, pub model:String, pub effort:String, pub reason:String, pub claimed_ms:u64",
        "pub enum AttemptEnd{Completed, Failed, Timeout, Interrupted, Crashed",
        "pub struct Usage{pub input_cached:Option<u64>, pub input_uncached:Option<u64>, pub output:Option<u64>, pub usd:Option<f64>, pub price_version:Option<String>",
    ]);
}

#[test]
fn brief_gate_signatures() {
    require(
        "src/orch/brief_gate.rs",
        &[
            "pub fn check_brief(store:&Path, module:&str, text:&str)->Res<()>",
            "pub fn pre_review_lint(store:&Path, unit:&str, repo:&Path)->Res<Vec<Value>>",
            "pub fn matrix_rows(brief:&Brief)->Vec<TestRow>",
            "pub fn scratch_dir(store:&Path, unit:&UnitId)->Res<PathBuf>",
        ],
    );
}

#[test]
fn parse_depends_field() {
    let text = source("src/orch/parse.rs");
    let body = text.split_once("pub struct Brief {").and_then(|(_, rest)| {
        let mut depth = 1;
        for (i, c) in rest.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&rest[..i]);
                    }
                }
                _ => {}
            }
        }
        None
    });
    assert!(
        body.is_some_and(|body| norm(body).contains(&norm("pub depends: Vec<String>"))),
        "src/orch/parse.rs struct Brief lacks `pub depends: Vec<String>`"
    );
}

#[test]
fn registry_signatures() {
    require(
        "src/orch/registry.rs",
        &["pub fn check_change(repo:&Path, change:&Value)->Res<()>"],
    );
}

#[test]
fn watch_signatures() {
    require(
        "src/orch/watch.rs",
        &[
            "pub fn tick(store:&Path)->Res<Vec<Value>>",
            "pub fn write_status(store:&Path)->Res<PathBuf>",
        ],
    );
}

#[test]
fn packet_signatures() {
    require(
        "src/orch/packet.rs",
        &["pub fn packet(store:&Path)->Res<String>"],
    );
}

#[test]
fn supervise_signatures() {
    require("src/orch/supervise/mod.rs", &[
        "pub fn start(store:&Path, repo:&Path)->Res<u32>",
        "pub fn run(store:&Path, repo:&Path)->Res<()>",
        "pub fn run_with(store:&Path, repo:&Path, n:&dyn crate::orch::hooks::Neighbours)->Res<()>",
        "pub fn status(store:&Path)->Res<Value>",
        "pub fn stop(store:&Path)->Res<()>",
        "pub fn preflight(sections:&[(&str, &str)])->Result<(), InputTooLarge>",
    ]);
}

#[test]
fn cli_status_signatures() {
    require(
        "src/cli/status.rs",
        &["pub fn command(args:&[String])->i32"],
    );
}

#[test]
fn cli_mod_dispatch_lines() {
    require(
        "src/cli/mod.rs",
        &[
            "mod status;",
            "if let Some(code) = crate::orch::ext::axiom(\"lint\", args) { return code; }",
        ],
    );
}

#[test]
fn hooks_signatures() {
    require("src/orch/hooks.rs", &[
        "pub fn on_unit_add(store:&Path, module:&str, text:&str)->Res<()>",
        "pub fn on_claim(store:&Path, a:&AttemptOpen)->Res<()>",
        "pub fn on_settle(store:&Path, attempt:&str, end:AttemptEnd, u:&Usage)->Res<()>",
        "pub fn before_review(store:&Path, unit:&str, repo:&Path)->Res<Vec<Value>>",
        "pub fn on_registry_change(repo:&Path, change:&Value)->Res<()>",
        "pub fn accept_once(store:&Path, k:&ValidationKey, run:&mut dyn FnMut()->Res<Value>)->Res<Value>",
        "pub fn reviewer_start(store:&Path, unit:&UnitId, repo:&Path)->Res<PackInfo>",
        "pub use crate::seams::contracts::{ModuleId, TreeSha, UnitId};",
        "pub trait Neighbours: Send + Sync {",
        "fn ready_units(&self, store:&Path, free:usize)->Res<Vec<String>>",
        "fn brief(&self, store:&Path, unit:&str)->Res<String>",
        "fn check_brief(&self, store:&Path, module:&str, text:&str)->Res<()>",
        "fn writer_for(&self, store:&Path, repo:&Path, unit:&str)->Res<Writer>",
        "fn release_writer(&self, store:&Path, repo:&Path, unit:&str)->Res<()>",
        "fn accept(&self, store:&Path, repo:&Path, unit:&str)->Res<Value>",
        "fn open(&self, store:&Path, a:&AttemptOpen)->Res<()>",
        "fn settle(&self, store:&Path, attempt:&str, end:AttemptEnd, u:&Usage)->Res<()>",
        "fn tick(&self, store:&Path)->Res<Vec<Value>>",
        "pub struct RealNeighbours;",
        "impl Neighbours for RealNeighbours",
        "pub trait SupervisorCtl: Send + Sync {",
        "fn start(&self, store:&Path, repo:&Path)->Res<u32>",
        "fn status(&self, store:&Path)->Res<Value>",
        "fn stop(&self, store:&Path)->Res<()>",
        "pub struct RealSupervisor;",
        "impl SupervisorCtl for RealSupervisor",
    ]);
}

#[test]
fn decide_signatures() {
    require(
        "src/orch/decide.rs",
        &["pub fn decide(store:&Path, row:&Value)->Res<()>"],
    );
}

#[test]
fn premise_signatures() {
    require(
        "src/orch/premise.rs",
        &["pub fn record(store:&Path, unit:&str, premise:&str, check:&str)->Res<Value>"],
    );
}

#[test]
fn defect_signatures() {
    require(
        "src/orch/defect.rs",
        &["pub fn add(store:&Path, code:&str, evidence:&str)->Res<()>"],
    );
}

#[test]
fn forensics_signatures() {
    require(
        "src/orch/forensics.rs",
        &["pub fn capture(store:&Path)->Res<PathBuf>"],
    );
}

#[test]
fn pause_signatures() {
    require(
        "src/orch/pause.rs",
        &[
            "pub fn pause(store:&Path)->Res<Value>",
            "pub fn resume(store:&Path)->Res<Value>",
        ],
    );
}

#[test]
fn ext_signatures() {
    require(
        "src/orch/ext.rs",
        &[
            "pub fn orch(cmd:&str, args:&[String])->Option<i32>",
            "pub fn axiom(cmd:&str, args:&[String])->Option<i32>",
        ],
    );
}

#[test]
fn proof_signatures() {
    require(
        "src/orch/proof.rs",
        &[
            "pub fn record(store:&Path, unit:&str, receipt:&Value)->Res<()>",
            "pub fn gate(store:&Path, unit:&str)->Res<()>",
        ],
    );
}

#[test]
fn ledger_take_over_signature() {
    require("src/storage/ledger.rs", &[
        "pub fn take_over(&self, path:&Path, class:Class, owner:&Owner, meta:Value)->Res<Entry>",
    ]);
}

#[test]
fn planb_contract_types() {
    require("src/seams/contracts.rs", &[
        "pub struct UnitId(String)",
        "pub struct ModuleId(String)",
        "pub struct TreeSha(String)",
        "pub enum RowKind{New, Existing, Check, Pin, Repro, Command",
        "pub const fn needs_red(self)->bool",
        "pub struct TestRow{pub id:String, pub kind:RowKind, pub class:String, pub file:String, pub case:String, pub assertion:String, pub command:String",
        "pub const CODEX_INPUT_LIMIT:usize = 1_048_576;",
        "pub struct InputTooLarge{pub section:String, pub chars:usize, pub limit:usize",
        "pub struct BridgeCall{pub tool:String, pub args:Vec<String>",
        "pub struct Requirement{pub unit:UnitId, pub id:String, pub text:String, pub call:BridgeCall",
    ]);
}

#[test]
fn orch_supervise_start_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    let repo = tempfile::tempdir().expect("temp repo");
    let repo = repo.path().to_string_lossy().into_owned();
    assert_stub(
        "axiom orch --store <store> supervise start --repo <tmpdir>",
        cli.run(&[
            "orch",
            "--store",
            &store,
            "supervise",
            "start",
            "--repo",
            &repo,
        ]),
    );
}

#[test]
fn orch_supervise_status_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> supervise status",
        cli.run(&["orch", "--store", &store, "supervise", "status"]),
    );
}

#[test]
fn orch_supervise_stop_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> supervise stop",
        cli.run(&["orch", "--store", &store, "supervise", "stop"]),
    );
}

#[test]
fn orch_packet_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> packet",
        cli.run(&["orch", "--store", &store, "packet"]),
    );
}

#[test]
fn orch_fulltest_linux_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    let repo = tempfile::tempdir().expect("temp repo");
    let repo = repo.path().to_string_lossy().into_owned();
    assert_stub(
        "axiom orch --store <store> fulltest --repo <tmpdir> --platform linux",
        cli.run(&[
            "orch",
            "--store",
            &store,
            "fulltest",
            "--repo",
            &repo,
            "--platform",
            "linux",
        ]),
    );
}

#[test]
fn orch_fulltest_windows_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    let repo = tempfile::tempdir().expect("temp repo");
    let repo = repo.path().to_string_lossy().into_owned();
    assert_stub(
        "axiom orch --store <store> fulltest --repo <tmpdir> --platform windows",
        cli.run(&[
            "orch",
            "--store",
            &store,
            "fulltest",
            "--repo",
            &repo,
            "--platform",
            "windows",
        ]),
    );
}

#[test]
fn orch_decide_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> decide {}",
        cli.run(&["orch", "--store", &store, "decide", "{}"]),
    );
}

#[test]
fn orch_premise_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> premise u1 --premise p --check c",
        cli.run(&[
            "orch",
            "--store",
            &store,
            "premise",
            "u1",
            "--premise",
            "p",
            "--check",
            "c",
        ]),
    );
}

#[test]
fn orch_defect_add_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> defect add D01 --evidence e",
        cli.run(&[
            "orch",
            "--store",
            &store,
            "defect",
            "add",
            "D01",
            "--evidence",
            "e",
        ]),
    );
}

#[test]
fn axiom_status_plain_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom status --plain", cli.run(&["status", "--plain"]));
}

#[test]
fn axiom_status_follow_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom status --follow", cli.run(&["status", "--follow"]));
}

#[test]
fn axiom_supervise_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    let repo = tempfile::tempdir().expect("temp repo");
    let repo = repo.path().to_string_lossy().into_owned();
    assert_stub(
        "axiom supervise --store <store> --repo <tmpdir>",
        cli.run(&["supervise", "--store", &store, "--repo", &repo]),
    );
}

#[test]
fn axiom_forensics_capture_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom forensics capture --store <store>",
        cli.run(&["forensics", "capture", "--store", &store]),
    );
}

#[test]
fn axiom_pause_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom pause --store <store>",
        cli.run(&["pause", "--store", &store]),
    );
}

#[test]
fn axiom_resume_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom resume --store <store>",
        cli.run(&["resume", "--store", &store]),
    );
}

fn assert_cap_refused(flag: &str) {
    let cli = Cli::new();
    let output = cli.run(&["wish", flag, "3", "hello"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "wish {flag} did not exit 2: {}",
        combined(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("unrecognized option: {flag}")),
        "wish {flag} did not refuse the cap flag: {stderr}"
    );
}

#[test]
fn cap_flag_fable_cap_is_refused() {
    assert_cap_refused("--fable-cap");
}

#[test]
fn cap_flag_astra_cap_is_refused() {
    assert_cap_refused("--astra-cap");
}

#[test]
fn keeps_council_rounds_flag() {
    let cli = Cli::new();
    let output = cli.run(&["wish", "--council-rounds", "2", "hello"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "wish --council-rounds: {}",
        combined(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("budget options require --advanced-research"),
        "wish --council-rounds: {stderr}"
    );
}

#[test]
fn keeps_orch_fulltest_without_platform() {
    let cli = Cli::new();
    let store = cli.init_store();
    let repo = tempfile::tempdir().expect("temp repo");
    let repo = repo.path().to_string_lossy().into_owned();
    let output = cli.run(&["orch", "--store", &store, "fulltest", "--repo", &repo]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("not_implemented"),
        "legacy fulltest reached a stub: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "legacy fulltest panicked: {stderr}"
    );
}
