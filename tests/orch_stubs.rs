use axiom::{base, orch};
mod common;
#[path = "fixtures/candidate_review.rs"]
mod candidate_review;
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;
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

#[test]
fn sa_06_cli_composes_and_routes_upper_commands_first() {
    let cli = norm(&source("src/cli/mod.rs"));
    assert!(
        cli.contains("pubmodcompose;")
            && cli.contains("pubfnmain(args:Vec<OsString>)->i32{compose::compose();")
            && cli.contains("\"serve\"=>{compose::compose();")
            && cli.find("orch_upper(&store,").zip(cli.find("orch::run(&store,")).is_some_and(|(upper, lower)| upper < lower)
            && norm(&source("src/cli/compose.rs")).contains("pubfncompose()"),
        "SA-6: CLI and serve compose first; upper routes precede orch dispatch"
    );
}

#[test]
fn sa_08_accept_has_a_checked_entry() {
    let hooks = norm(&source("src/orch/hooks.rs"));
    assert!(
        hooks.contains("pubfnaccept_once_checked(")
            && hooks.contains("validation::key_for(store,module,repo)?==*k")
            && norm(&source("src/orch/validation.rs")).contains("pubfnrun_once_checked("),
        "SA-8: checked ACCEPT routes through the validation key check"
    );
}

#[test]
fn sa_09_fix_preflight_and_registration_take_typed_unit_ids() {
    let hooks = norm(&source("src/orch/hooks.rs"));
    assert!(
        hooks.contains("pubfnbefore_fix_route(store:&Path,unit:&UnitId,")
            && hooks.contains("pubfnon_unit_add_for(store:&Path,module:&str,unit:&UnitId,")
            && hooks.contains("&UnitId::new(&row.id)")
            && norm(&source("src/orch/brief_gate.rs")).contains("pubfnfix_route("),
        "SA-9: typed fix preflight and registration preserve the row ID"
    );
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
            .env("CLAUDE_PLUGIN_DATA", self.data.path()).env_remove("AXIOM_DATA_HOME")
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
    use axiom::{
        base::Res,
        orch::validation::{done_gate, fulltest, integration_gate, requirements},
        seams::contracts::{Requirement, UnitId},
    };
    use serde_json::Value;
    let _: fn(&Path, &Path, &str) -> Res<()> = integration_gate;
    let _: fn(&Path, &Path, Option<&str>) -> Res<Value> = fulltest;
    let _: fn(&Path, &Path) -> Res<()> = done_gate;
    let _: fn(&Path, &UnitId) -> Res<Vec<Requirement>> = requirements;
    require("src/orch/validation.rs", &[
        "pub struct ValidationKey{pub tree:String, pub command:String, pub toolchain:String, pub contract_rev:String, pub platform:String",
        "pub fn lookup(store:&Path, k:&ValidationKey)->Res<Option<Value>>",
        "pub fn lanes()->usize",
        "pub fn run_once(store:&Path, k:&ValidationKey, run:&mut dyn FnMut()->Res<Value>)->Res<Value>",
        "pub fn key_for(store:&Path, module:&str, repo:&Path)->Res<ValidationKey>",
        "pub struct PortableCommand{pub text:String, pub steps:Vec<Vec<String>>",
        "pub fn parse_portable(text:&str)->Res<PortableCommand>",
        "pub fn run_portable(cmd:&PortableCommand, cwd:&Path, timeout:Duration, env:&[(String, String)])->Res<ShellRun>",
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
            "pub fn orch(store:&Path, cmd:&str, args:&[String])->Option<i32>",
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
fn orch_supervise_start_requires_repo() {
    let cli = Cli::new();
    let store = cli.init_store();
    let out = cli.run(&["orch", "--store", &store, "supervise", "start"]);
    assert_refused(out, "missing --repo");
}

#[test]
fn orch_supervise_status_reports_an_idle_store() {
    let cli = Cli::new();
    let store = cli.init_store();
    let status = supervise_status(&cli, &store);
    assert_eq!(status["running"], false);
    assert_eq!(status["pid"], serde_json::Value::Null);
    assert_eq!(status["stopped"], false);
}

#[test]
fn orch_supervise_stop_persists_the_stop_request() {
    let cli = Cli::new();
    let store = cli.init_store();
    let out = cli.run(&["orch", "--store", &store, "supervise", "stop"]);
    assert!(out.status.success(), "{}", combined(&out));
    assert_eq!(supervise_status(&cli, &store)["stopped"], true);
}

fn supervise_status(cli: &Cli, store: &str) -> serde_json::Value {
    let out = cli.run(&["orch", "--store", store, "supervise", "status"]);
    assert!(out.status.success(), "{}", combined(&out));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn assert_refused(out: Output, message: &str) {
    assert!(!out.status.success(), "{}", combined(&out));
    let output = combined(&out);
    assert!(output.contains(message), "{output}");
    assert!(!output.contains("panicked"), "{output}");
}
#[test]
fn orch_packet_requires_a_wish_goal() {
    let cli = Cli::new();
    let store = cli.init_store();
    let out = cli.run(&["orch", "--store", &store, "packet"]);
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    assert_refused(out, "no goal belongs to");
}

#[test]
fn orch_fulltest_linux_reaches_validation() {
    assert_fulltest_platform("linux");
}

#[test]
fn orch_fulltest_windows_reaches_validation() {
    assert_fulltest_platform("windows");
}

fn assert_fulltest_platform(platform: &str) {
    let cli = Cli::new();
    let store = cli.init_store();
    let repo = cli.root.path().join("repo");
    proof_fixture::init_repo(&repo);
    proof_fixture::baseline(&repo);
    let output = cli.run(&[
            "orch",
            "--store",
            &store,
            "fulltest",
            "--repo",
            repo.to_str().unwrap(),
            "--platform",
            platform,
        ]);
    assert!(!output.status.success(), "{}", combined(&output));
    let journal = std::fs::read_to_string(Path::new(&store).join("evidence/full.jsonl")).unwrap();
    let record: serde_json::Value = serde_json::from_str(journal.lines().last().unwrap()).unwrap();
    assert_eq!(record["platform"], platform);
    assert_eq!(record["tree"], orch::snapshot(&repo, &[".".into()]));
    assert_ne!(record["status"], "pass");
}

#[test]
fn orch_decide_rejects_invalid_and_records_valid_row() {
    let cli = Cli::new();
    let store = cli.init_store();
    let out = cli.run(&["orch", "--store", &store, "decide", "{}"]);
    assert!(!out.status.success());
    assert!(combined(&out).contains("invalid decision row"));
    let out = cli.run(&["orch", "--store", &store, "decide",
        r#"{"phase":"test","decision":"keep","why":"reason","evidence":"fixture","result":"pass"}"#]);
    assert!(out.status.success(), "{}", combined(&out));
    let decisions = std::fs::read_to_string(Path::new(&store).join("decisions.tsv")).unwrap();
    assert!(decisions.lines().any(|row| row.ends_with("\ttest\tkeep\treason\tfixture\tpass")));
}

#[test]
fn orch_premise_records_unrun_check() {
    let cli = Cli::new();
    let store = cli.init_store();
    let output = cli.run(&["orch", "--store", &store, "--json", "premise", "u1",
        "--premise", "The fixture is reproducible.", "--check", "echo check"]);
    assert!(output.status.success(), "{output:?}");
    let report = std::fs::read(Path::new(&store).join("reports/u1.premise.json")).unwrap();
    let receipt: serde_json::Value = serde_json::from_slice(&report).unwrap();
    assert_eq!(receipt["engine_run"], false);
    assert_eq!(receipt["check"], "echo check");
    assert!(orch::evidence(Path::new(&store), "u1").unwrap().is_empty());
}

#[test]
fn orch_defect_add_reports_planned_feature() {
    let cli = Cli::new();
    let store = cli.init_store();
    let output = cli.run(&[
        "orch",
        "--store",
        &store,
        "defect",
        "add",
        "D01",
        "--evidence",
        "e",
    ]);
    assert!(!output.status.success());
    let text = combined(&output);
    assert!(text.contains("planned (3.1)") && text.contains("evolve-loop"), "{text}");
    assert!(!text.contains("panicked"), "{text}");
}

#[test]
fn orch_defect_add_refuses_planned_evolve_loop() {
    let cli = Cli::new();
    let store = cli.init_store();
    let result = cli.run(&[
        "orch", "--store", &store, "defect", "add", "D01", "--evidence", "e",
    ]);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && error.contains("orch defect add is planned (3.1) by evolve-loop"),
        "defect add must report the planned feature: {result:?}"
    );
    assert!(!combined(&result).contains("panicked"), "{result:?}");
}

#[test]
fn axiom_status_plain_requires_store() {
    assert_status_requires_store("--plain");
}

#[test]
fn axiom_status_follow_requires_store() {
    assert_status_requires_store("--follow");
}

fn assert_status_requires_store(flag: &str) {
    let output = Cli::new().run(&["status", flag]);
    assert_eq!(output.status.code(), Some(2), "{}", combined(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--store or ORCH_STORE is required"),
        "status {flag} must report the missing store: {}",
        combined(&output)
    );
}

#[test]
fn axiom_supervise_requires_repo() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_refused(cli.run(&["supervise", "--store", &store]), "--repo is required");
}

#[test]
fn axiom_forensics_capture_writes_store_snapshot() {
    let cli = Cli::new();
    let store = cli.init_store();
    let output = cli.run(&["forensics", "capture", "--store", &store]);
    assert!(output.status.success(), "{}", combined(&output));
    let dir: std::path::PathBuf =
        serde_json::from_slice(&output.stdout).expect("capture must print its artifact path");
    let store = Path::new(&store);
    assert!(dir.starts_with(store.join("forensics")), "{dir:?}");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("capture.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], 1);
    assert!(
        manifest["files"]
            .as_array()
            .is_some_and(|files| files.iter().any(|name| name == "units.tsv")),
        "capture manifest must list the unit snapshot: {manifest}"
    );
    assert_eq!(
        std::fs::read(dir.join("units.tsv")).unwrap(),
        std::fs::read(store.join("units.tsv")).unwrap()
    );
}

#[test]
fn axiom_pause_holds_supervisor_dispatch() {
    let cli = Cli::new();
    let store = cli.init_store();
    set_dispatch_hold(&cli, &store, "pause", true, "resume");
}

#[test]
fn axiom_resume_releases_supervisor_dispatch() {
    let cli = Cli::new();
    let store = cli.init_store();
    set_dispatch_hold(&cli, &store, "pause", true, "resume");
    set_dispatch_hold(&cli, &store, "resume", false, "dispatch_ready");
}

fn set_dispatch_hold(cli: &Cli, store: &str, command: &str, held: bool, next: &str) {
    let out = cli.run(&[command, "--store", store]);
    assert!(out.status.success(), "{}", combined(&out));
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["held"], held);
    assert_eq!(reply["next"], next);
    assert_eq!(supervise_status(cli, store)["held"], held);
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

#[test]
fn keeps_unit_claim_finish_review_accept() {
    if std::env::var_os("AXIOM_STUB_WORKFLOW").is_none() {
        let cli = Cli::new();
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "keeps_unit_claim_finish_review_accept",
                "--nocapture",
            ])
            .env("AXIOM_STUB_WORKFLOW", "1")
            .env("AXIOM_HOME", cli.home.path())
            .env("CLAUDE_PLUGIN_DATA", cli.data.path()).env_remove("AXIOM_DATA_HOME")
            .current_dir(cli.root.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", combined(&out));
        eprintln!("{}", combined(&out));
        return;
    }
    use axiom::orch::{self, Begin};
    use serde_json::json;
    let cli = Cli::new();
    let store = cli.init_store();
    let store = Path::new(&store);
    let repo = cli.root.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    std::fs::write(
        store.join("modules.md"),
        "## m\nPURPOSE test\nPATHS a.txt\nDEPENDS none\nCONTRACT test\nACCEPT test `echo ok`\n",
    )
    .unwrap();
    let brief = store.join("a.brief");
    proof_fixture::baseline(&repo);
    proof_fixture::compose();
    std::fs::write(&brief, "GOAL test\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    let run = |args: &[&str]| {
        let out = cli.run(&[&["orch", "--store", store.to_str().unwrap()][..], args].concat());
        assert!(out.status.success(), "{}", combined(&out));
        out
    };
    run(&[
        "unit",
        "add",
        "a",
        "--track",
        "m",
        "--brief",
        brief.to_str().unwrap(),
    ]);
    assert_eq!(orch::read_units(store).unwrap()[0].state, "pending");
    assert!(orch::events::read_events(store, 0).unwrap().is_empty());
    let Begin::Run { attempt_id, .. } =
        orch::begin_unit(store, "a", "worker", &repo, false).unwrap()
    else {
        unreachable!()
    };
    assert_eq!(orch::read_units(store).unwrap()[0].state, "pending");
    assert!(orch::events::read_events(store, 0).unwrap().is_empty());
    let finished = orch::finish_unit(
        store,
        "a",
        &attempt_id,
        &repo,
        "worker",
        "unknown",
        &json!({"status":"completed","file_changes":[]}),
    )
    .unwrap();
    assert_eq!(finished.state, "built");
    assert_eq!(orch::read_units(store).unwrap()[0].state, "built");
    let evidence = orch::evidence(store, "a").unwrap();
    let kinds: Vec<_> = evidence.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["run", "scope", "verify", "lint"]);
    proof_fixture::proof_for_verify(store, "a", &proof_fixture::git_head(&repo));
    run(&["accept", "m", "--repo", repo.to_str().unwrap()]);
    assert_eq!(orch::read_units(store).unwrap()[0].state, "built");
    run(&["review-pack", "a", "--repo", repo.to_str().unwrap()]);
    let tree = orch::snapshot(&repo, &["a.txt".into()]);
    let verdict = store.join("verdict.json");
    std::fs::write(
        &verdict,
        json!({"unit":"a","tree":tree,"verdict":"pass","findings":[]}).to_string(),
    )
    .unwrap();
    run(&[
        "review",
        "a",
        "--repo",
        repo.to_str().unwrap(),
        "--reviewer",
        "chronos:reviewer",
        "--verdict-file",
        verdict.to_str().unwrap(),
    ]);
    assert_eq!(orch::read_units(store).unwrap()[0].state, "verified");
    let kinds: Vec<_> = orch::events::read_events(store, 0)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            "unit_state",
            "review_recorded",
            "unit_state",
            "module_verified"
        ]
    );
    assert_eq!(
        orch::evidence(store, "a")
            .unwrap()
            .iter()
            .map(|e| e.kind.as_str())
            .collect::<Vec<_>>(),
        ["run", "scope", "verify", "lint", "accept", "review"]
    );
}

#[path = "../src/cli/status.rs"]
mod status_contract;

#[test]
fn compile_time_table() {
    use axiom::orch::hooks::{Neighbours, RealNeighbours, RealSupervisor, SupervisorCtl};
    use axiom::{
        base::{proc::ShellRun, Res},
        orch::{attempts::*, validation::*, worktrees::*},
        storage::{Class, Entry, Ledger, Owner},
    };
    use serde_json::Value;
    use std::{path::PathBuf, time::Duration};
    let _: fn(&Path, usize) -> Res<Vec<String>> = axiom::orch::dag::ready_units;
    let _: fn(&Path, &str) -> Res<Vec<String>> = axiom::orch::dag::unit_inputs;
    let _: fn(&Path, &ValidationKey) -> Res<Option<Value>> = axiom::orch::validation::lookup;
    let _: fn() -> usize = axiom::orch::validation::lanes;
    let _: fn(usize) -> Res<PathBuf> = axiom::orch::validation::lane_target;
    let _: fn(&Path, &Path, &str) -> Res<()> = axiom::orch::validation::integration_gate;
    let _: fn(&Path, &ValidationKey, &mut dyn FnMut() -> Res<Value>) -> Res<Value> =
        axiom::orch::validation::run_once;
    let _: fn(&Path, &Path, Option<&str>) -> Res<Value> = axiom::orch::validation::fulltest;
    let _: fn(&Path, &Path) -> Res<()> = axiom::orch::validation::done_gate;
    let _: fn(&Path, &str, &Path) -> Res<ValidationKey> = axiom::orch::validation::key_for;
    let _: fn(&str) -> Res<PortableCommand> = axiom::orch::validation::parse_portable;
    let _: fn(&PortableCommand, &Path, Duration, &[(String, String)]) -> Res<ShellRun> =
        axiom::orch::validation::run_portable;
    let _: fn(&Path, &Path, &str) -> Res<Writer> = axiom::orch::worktrees::writer_for;
    let _: fn(&Path, &Path, &str) -> Res<()> = axiom::orch::worktrees::release_writer;
    let _: fn(&Path, &AttemptOpen) -> Res<()> = axiom::orch::attempts::open;
    let _: fn(&Path, &str, AttemptEnd, &Usage) -> Res<()> = axiom::orch::attempts::settle;
    let _: fn(&Path) -> Res<Vec<String>> = axiom::orch::attempts::reconcile;
    let _: fn(&Path, &str, &str) -> Res<()> = axiom::orch::brief_gate::check_brief;
    let _: fn(&Path, &str, &Path) -> Res<Vec<Value>> = axiom::orch::brief_gate::pre_review_lint;
    let _: fn(&Path, &Value) -> Res<()> = axiom::orch::registry::check_change;
    let _: fn(&Path) -> Res<Vec<Value>> = axiom::orch::watch::tick;
    let _: fn(&Path) -> Res<PathBuf> = axiom::orch::watch::write_status;
    let _: fn(&Path) -> Res<String> = axiom::orch::packet::packet;
    let _: fn(&Path, &Path) -> Res<u32> = axiom::orch::supervise::start;
    let _: fn(&Path, &Path) -> Res<()> = axiom::orch::supervise::run;
    let _: fn(&Path, &Path, &dyn axiom::orch::hooks::Neighbours) -> Res<()> =
        axiom::orch::supervise::run_with;
    let _: fn(&Path) -> Res<Value> = axiom::orch::supervise::status;
    let _: fn(&Path) -> Res<()> = axiom::orch::supervise::stop;
    let _: fn(&Path, &Value) -> Res<()> = axiom::orch::decide::decide;
    let _: fn(&Path, &str, &str, &str) -> Res<Value> = axiom::orch::premise::record;
    let _: fn(&Path, &str, &str) -> Res<()> = axiom::orch::defect::add;
    let _: fn(&Path) -> Res<PathBuf> = axiom::orch::forensics::capture;
    let _: fn(&Path) -> Res<Value> = axiom::orch::pause::pause;
    let _: fn(&Path) -> Res<Value> = axiom::orch::pause::resume;
    let _: fn(&Path, &str, &[String]) -> Option<i32> = axiom::orch::ext::orch;
    let _: fn(&str, &[String]) -> Option<i32> = axiom::orch::ext::axiom;
    let _: fn(&Path, &str, &Value) -> Res<()> = axiom::orch::proof::record;
    let _: fn(&Path, &str) -> Res<()> = axiom::orch::proof::gate;
    let _: fn(&Path, &str, &str) -> Res<()> = axiom::orch::hooks::on_unit_add;
    let _: fn(&Path, &AttemptOpen) -> Res<()> = axiom::orch::hooks::on_claim;
    let _: fn(&Path, &str, AttemptEnd, &Usage) -> Res<()> = axiom::orch::hooks::on_settle;
    let _: fn(&Path, &str, &Path) -> Res<Vec<Value>> = axiom::orch::hooks::before_review;
    let _: fn(&Path, &Value) -> Res<()> = axiom::orch::hooks::on_registry_change;
    let _: fn(&Path, &ValidationKey, &mut dyn FnMut() -> Res<Value>) -> Res<Value> =
        axiom::orch::hooks::accept_once;
    let _: fn(&Ledger, &Path, Class, &Owner, Value) -> Res<Entry> = Ledger::take_over;
    let _: fn(&[String]) -> i32 = status_contract::command;
    let _ = ValidationKey {
        tree: String::new(),
        command: String::new(),
        toolchain: String::new(),
        contract_rev: String::new(),
        platform: String::new(),
    };
    let _ = PortableCommand {
        text: String::new(),
        steps: Vec::<Vec<String>>::new(),
    };
    let _ = Writer {
        unit: String::new(),
        module: String::new(),
        path: PathBuf::new(),
        branch: String::new(),
        base: String::new(),
    };
    let _ = AttemptOpen {
        unit: None::<String>,
        attempt_id: String::new(),
        stage: String::new(),
        role: String::new(),
        model: String::new(),
        effort: String::new(),
        reason: String::new(),
        claimed_ms: 1u64,
    };
    let _ = Usage {
        input_cached: None::<u64>,
        input_uncached: None::<u64>,
        output: None::<u64>,
        usd: None::<f64>,
        price_version: None::<String>,
    };
    let _ = [
        AttemptEnd::Completed,
        AttemptEnd::Failed,
        AttemptEnd::Timeout,
        AttemptEnd::Interrupted,
        AttemptEnd::Crashed,
    ];
    fn serde_eq<
        T: std::fmt::Debug
            + Clone
            + PartialEq
            + Eq
            + serde::Serialize
            + for<'de> serde::Deserialize<'de>,
    >() {
    }
    serde_eq::<ValidationKey>();
    serde_eq::<Writer>();
    serde_eq::<AttemptEnd>();
    struct Local;
    impl Neighbours for Local {
        fn ready_units(&self, store: &Path, free: usize) -> Res<Vec<String>> {
            RealNeighbours.ready_units(store, free)
        }
        fn brief(&self, store: &Path, unit: &str) -> Res<String> {
            RealNeighbours.brief(store, unit)
        }
        fn check_brief(&self, store: &Path, module: &str, text: &str) -> Res<()> {
            RealNeighbours.check_brief(store, module, text)
        }
        fn writer_for(&self, store: &Path, repo: &Path, unit: &str) -> Res<Writer> {
            RealNeighbours.writer_for(store, repo, unit)
        }
        fn release_writer(&self, store: &Path, repo: &Path, unit: &str) -> Res<()> {
            RealNeighbours.release_writer(store, repo, unit)
        }
        fn accept(&self, store: &Path, repo: &Path, unit: &str) -> Res<Value> {
            RealNeighbours.accept(store, repo, unit)
        }
        fn open(&self, store: &Path, a: &AttemptOpen) -> Res<()> {
            RealNeighbours.open(store, a)
        }
        fn settle(&self, store: &Path, attempt: &str, end: AttemptEnd, u: &Usage) -> Res<()> {
            RealNeighbours.settle(store, attempt, end, u)
        }
        fn tick(&self, store: &Path) -> Res<Vec<Value>> {
            RealNeighbours.tick(store)
        }
    }
    impl SupervisorCtl for Local {
        fn start(&self, store: &Path, repo: &Path) -> Res<u32> {
            RealSupervisor.start(store, repo)
        }
        fn status(&self, store: &Path) -> Res<Value> {
            RealSupervisor.status(store)
        }
        fn stop(&self, store: &Path) -> Res<()> {
            RealSupervisor.stop(store)
        }
    }
    let _: &dyn Neighbours = &Local;
    let _: &dyn SupervisorCtl = &Local;
    let _: &dyn Neighbours = &RealNeighbours;
    let _: &dyn SupervisorCtl = &RealSupervisor;
}

#[test]
fn brief_depends_line_parses() {
    use axiom::orch::parse_brief;
    let plain = "GOAL test\nSCOPE a.txt\nVERIFY echo ok\nCONTEXT notes\n";
    let expected = parse_brief(plain).unwrap();
    assert!(expected.depends.is_empty());
    for ids in ["a1 b2", "a1,b2", "a1, b2"] {
        let text = plain.replace("GOAL test\n", &format!("GOAL test\nDEPENDS {ids}\n"));
        let brief = parse_brief(&text).unwrap();
        assert_eq!(brief.depends, ["a1", "b2"]);
        let mut value = serde_json::to_value(brief).unwrap();
        value["depends"] = serde_json::json!([]);
        assert_eq!(value, serde_json::to_value(&expected).unwrap());
    }
    let bad = plain.replace("GOAL test\n", "GOAL test\nDEPENDS bad/id\n");
    assert!(parse_brief(&bad).unwrap_err().contains("bad/id"));
    assert!(
        parse_brief(&plain.replace("GOAL test\n", "GOAL test\nDEPENDS a1\nDEPENDS b2\n")).is_err()
    );
    let context = parse_brief(&format!("{plain}DEPENDS bad/id\n")).unwrap();
    assert!(context.depends.is_empty());
    assert!(context.text.ends_with("DEPENDS bad/id\n"));
}

#[test]
fn keeps_take_over_ownership_conflict() {
    use axiom::storage::{Class, Ledger, Owner};
    let home = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(home.path()).unwrap();
    let path = home.path().join("writer");
    let first = Owner {
        project: "first".into(),
        wish: None,
    };
    let second = Owner {
        project: "second".into(),
        wish: None,
    };
    ledger
        .register(&path, Class::Worktree, &first, serde_json::json!({}))
        .unwrap();
    assert_eq!(
        ledger
            .take_over(&path, Class::Worktree, &second, serde_json::json!({}))
            .unwrap_err()
            .kind,
        "ownership_conflict"
    );
    assert_eq!(ledger.get(&path).unwrap().unwrap().owner, first);
}

#[test]
fn keeps_run_portable_shell() {
    use axiom::orch::validation::{parse_portable, run_portable};
    let cli = Cli::new();
    let env = vec![
        ("AXIOM_HOME".into(), cli.home.path().display().to_string()),
        (
            "CLAUDE_PLUGIN_DATA".into(),
            cli.data.path().display().to_string(),
        ),
    ];
    let command = parse_portable("echo hi").unwrap();
    assert_eq!(command.text, "echo hi");
    assert_eq!(command.steps, vec![vec!["echo", "hi"]]);
    let result = run_portable(
        &command,
        cli.root.path(),
        std::time::Duration::from_secs(10),
        &env,
    )
    .unwrap();
    assert_eq!(result.exit_code, 0);
    assert!(result.output.contains("hi"));
    assert!(!result.timed_out);
}

#[test]
fn stubs_behave() {
    use axiom::orch::{self, attempts::*, validation::*};
    use serde_json::{json, Value};
    if std::env::var_os("AXIOM_STUB_BEHAVIOUR").is_none() {
        let cli = Cli::new();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "stubs_behave", "--nocapture"])
            .env("AXIOM_STUB_BEHAVIOUR", "1")
            .env("AXIOM_HOME", cli.home.path())
            .env("CLAUDE_PLUGIN_DATA", cli.data.path()).env_remove("AXIOM_DATA_HOME")
            .current_dir(cli.root.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", combined(&output));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let wish = "w-1234567890123-abcdef";
    let path = home.join("orchestrate/stubs").join(wish);
    let path = path.as_path();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(path).unwrap();
    std::fs::create_dir(home.join("goals")).unwrap();
    proof_fixture::init_completion_repo(&repo);
    candidate_review::registry(&repo);
    let registry = repo.join("engine/registry/gates.json");
    let mut gates: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    gates["entries"] = json!([{
        "id":"fixture-release","kind":"gate","scope":["lib.rs"],"asserts":"fixture release proof",
        "value":{"release":true,"platform":"windows"},"why":"exercise release coverage",
        "source":{"file":"lib.rs","line":1}
    }]);
    std::fs::write(registry, gates.to_string()).unwrap();
    std::fs::write(repo.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n").unwrap();
    std::fs::write(repo.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = 'fixture'\nversion = '0.1.0'\n").unwrap();
    std::fs::write(repo.join("lib.rs"), "").unwrap();
    let revision = proof_fixture::baseline(&repo);
    std::fs::write(path.join("modules.md"), "## m\nPURPOSE test\nPATHS .\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
    assert_eq!(key_for(path, "missing", &repo).unwrap_err().kind, "not_found");
    let key = key_for(path, "m", &repo).unwrap();
    assert_eq!(key.tree, orch::snapshot(&repo, &[".".into()]));
    assert_eq!(key.command, "echo ok");
    assert!(!key.toolchain.is_empty());
    assert_eq!(key.contract_rev, axiom::seams::sha256_hex(b"x"));
    assert_eq!(key.platform, std::env::consts::OS);
    assert_eq!(lanes(), 2);
    assert_eq!(
        lane_target(3).unwrap(),
        axiom::base::data_home().unwrap().join("build-lanes/3")
    );
    assert!(lookup(path, &key).unwrap().is_none());
    let mut calls = 0;
    let reply = json!({"exit_code":0,"output":"ran","timed_out":false});
    assert_eq!(
        run_once(path, &key, &mut || {
            calls += 1;
            Ok(reply.clone())
        })
        .unwrap(),
        reply
    );
    assert_eq!(calls, 1);
    assert!(integration_gate(path, &repo, &key.tree).is_err());
    assert!(done_gate(path, &repo).is_err());
    proof_fixture::write_full(path, &repo, base::now_iso);
    let record_release_coverage = || {
        let journal = path.join("evidence/full.jsonl");
        let rows: String = std::fs::read_to_string(&journal).unwrap().lines().map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row["platform"] == "windows" {
                row["release_gates"] = json!(["fixture-release"]);
            }
            format!("{row}\n")
        }).collect();
        std::fs::write(journal, rows).unwrap();
    };
    assert!(done_gate(path, &repo).is_err_and(|error| error.message.contains("fixture-release")));
    record_release_coverage();
    assert!(integration_gate(path, &repo, &key.tree)
        .is_err_and(|error| error.message.contains("missing candidate verdict")));
    assert!(done_gate(path, &repo).is_ok());
    let git = |args: &[&str]| {
        let output = base::proc::cmd("git").args(args).current_dir(&repo).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", combined(&output));
    };
    git(&["update-ref", &format!("refs/heads/integration/{wish}"), &revision]);
    git(&["switch", "-c", "fixture-writer"]);
    std::fs::write(repo.join("note.txt"), "note\n").unwrap();
    let tip = proof_fixture::baseline(&repo);
    std::fs::write(path.join("modules.md"), "## m\nPURPOSE test\nPATHS note.txt\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
    candidate_review::full_passes(path, &repo, "fixture-writer", &tip);
    record_release_coverage();
    let tree = orch::snapshot(&repo, &[".".into()]);
    assert!(done_gate(path, &repo).is_ok());
    assert!(integration_gate(path, &repo, &tree)
        .is_err_and(|error| error.message.contains("missing candidate verdict")));
    std::env::set_var("AXIOM_CLAUDE_CMD", candidate_review::reviewer(&home, "pass"));
    axiom::cli::compose::compose();
    orch::worktrees::enqueue(path, &repo, "m", "fixture-writer", &[tip]).unwrap();
    let landed = orch::worktrees::merge_next(path, &repo).unwrap().unwrap();
    assert_eq!(landed["state"], "merged");
    assert!(integration_gate(path, &repo, &tree).is_ok());
    assert!(orch::brief_gate::check_brief(path, "m", "text").is_ok());
    std::fs::write(path.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t\n").unwrap();
    assert!(orch::brief_gate::pre_review_lint(path, "u", path)
        .unwrap()
        .is_empty());
    let status_store = path.join("status-store");
    std::fs::create_dir(&status_store).unwrap();
    let brief = status_store.join("u.brief");
    std::fs::write(&brief, "GOAL test\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    std::fs::write(
        status_store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n",
            brief.display()
        ),
    )
    .unwrap();
    let err = orch::proof::gate(&status_store, "u").expect_err("gate must require proof");
    assert_eq!(err.kind, "proof_incomplete");
    let err = orch::proof::record(&status_store, "u", &Value::Null)
        .expect_err("proof record must reject an unversioned receipt");
    assert_eq!(err.kind, "proof_incomplete");
    assert!(err.message.contains("receipt version"), "{err:?}");
    let tree = orch::snapshot(&repo, &["a.txt".into()]);
    proof_fixture::quality_receipt(&status_store, "u", "1", &revision, &tree);
    orch::proof::gate(&status_store, "u").expect("passing receipt must open the gate");
    let err = orch::registry::check_change(path, &json!({"op": "diff"}))
        .expect_err("registry diff must require a trusted attempt base");
    assert_eq!(err.kind, "registry_base");
    assert!(err.message.contains("trusted attempt base"), "{err:?}");
    assert!(orch::watch::tick(path).unwrap().is_empty());
    assert!(orch::worktrees::release_writer(path, path, "u").is_ok());
    assert!(orch::attempts::reconcile(path).unwrap().is_empty());
    let usage = Usage::default();
    assert_eq!(
        (
            usage.input_cached,
            usage.input_uncached,
            usage.output,
            usage.usd,
            usage.price_version.as_ref()
        ),
        (None, None, None, None, None)
    );
    let open = AttemptOpen {
        unit: None,
        attempt_id: "a".into(),
        stage: "core".into(),
        role: "unknown".into(),
        model: "unknown".into(),
        effort: "unknown".into(),
        reason: "unknown".into(),
        claimed_ms: 1,
    };
    assert!(orch::attempts::open(path, &open).is_ok());
    for end in [
        AttemptEnd::Completed,
        AttemptEnd::Failed,
        AttemptEnd::Timeout,
        AttemptEnd::Interrupted,
        AttemptEnd::Crashed,
    ] {
        assert!(orch::attempts::settle(path, "a", end, &usage).is_ok());
    }
    assert_eq!(
        serde_json::to_value(AttemptEnd::Interrupted).unwrap(),
        "interrupted"
    );
    for cmd in ["", "status", "unknown", "lint", "supervise"] {
        for args in [vec![], vec!["anything".into()]] {
            assert_eq!(orch::ext::orch(Path::new("."), cmd, &args), None);
            assert_eq!(orch::ext::axiom(cmd, &args), None);
        }
    }
    assert!(fulltest(path, &repo, Some("invalid")).is_err());
    assert!(fulltest(path, &repo, None).is_err());
    let status_path = orch::watch::write_status(&status_store).expect("watch must write status");
    assert_eq!(status_path, status_store.join("status.json"));
    let status: Value = serde_json::from_slice(&std::fs::read(status_path).unwrap()).unwrap();
    assert_eq!(status["version"], 1);
    assert!(status["summary"].is_string(), "{status}");
    let refusal = orch::packet::packet(path).unwrap_err();
    assert_eq!(refusal.kind, "not_found");
    assert!(refusal.message.contains("no goal belongs to"));
    let missing_repo = path.join("missing-repo");
    assert_eq!(orch::supervise::start(path, &missing_repo).unwrap_err().kind, "io");
    let refusal = orch::supervise::run(path, &missing_repo).unwrap_err();
    assert_eq!(refusal.kind, "invalid_argument");
    assert!(refusal.message.contains("store and repo must be directories"));
    assert_eq!(
        orch::supervise::run_with(path, &missing_repo, &orch::hooks::RealNeighbours).unwrap_err(),
        refusal
    );
    assert_eq!(orch::supervise::status(path).unwrap()["running"], false);
    orch::supervise::stop(path).unwrap();
    assert_eq!(orch::supervise::status(path).unwrap()["stopped"], true);
    assert_eq!(orch::decide::decide(path, &Value::Null).unwrap_err().kind, "invalid_argument");
    let premise = orch::premise::record(path, "u", "The fixture is reproducible.", "echo check").unwrap();
    assert_eq!(premise["engine_run"], false);
    let refusal = orch::defect::add(path, "d", "e").unwrap_err();
    assert_eq!(refusal.kind, "planned_feature");
    assert!(refusal.message.contains("orch defect add is planned (3.1) by evolve-loop"));
    let capture = orch::forensics::capture(path).expect("forensics must capture the store");
    assert!(
        capture.starts_with(path.join("forensics")) && capture.join("capture.json").is_file(),
        "forensics must write a manifest in the store: {capture:?}"
    );
    assert_eq!(orch::pause::pause(path).unwrap()["held"], true);
    assert_eq!(orch::pause::resume(path).unwrap()["held"], false);
}

#[test]
fn fulltest_rejects_unknown_platform() {
    let cli = Cli::new();
    let store = cli.init_store();
    let out = cli.run(&[
        "orch",
        "--store",
        &store,
        "fulltest",
        "--repo",
        cli.root.path().to_str().unwrap(),
        "--platform",
        "other",
    ]);
    assert!(!out.status.success());
    assert!(combined(&out).contains("--platform must be windows or linux"));
    assert!(!combined(&out).contains("not_implemented"));
}

#[test]
fn planb_compile_time_table() {
    use axiom::{
        base::{events::*, proc::ShellRun, Failure, Res},
        orch::{brief_gate, hooks, parse::Brief, report::PackInfo, supervise, validation::{self, PortableCommand}},
        seams::contracts::*,
        storage::{Class, Entry, Ledger, Owner},
    };
    use serde_json::Value;
    use std::{path::PathBuf, time::Duration};
    let _: [ProgressKind; 6] = ProgressKind::ALL;
    let _: fn(ProgressKind) -> &'static str = ProgressKind::as_str;
    let _: fn(&str) -> Option<ProgressKind> = ProgressKind::parse;
    let Progress { kind, unit, attempt, detail } = Progress { kind: ProgressKind::WorkerStarted, unit: String::new(), attempt: None, detail: Value::Null };
    let _: (ProgressKind, String, Option<String>, Value) = (kind, unit, attempt, detail);
    let _: fn(&Path, &Progress) -> Res<Option<Event>> = append_progress;
    let _: [&str; 6] = [WORKER_STARTED, CODEX_TURN, VERIFY_START, VERIFY_END, MATRIX_START, MATRIX_END];
    let _: [RowKind; 6] = RowKind::ALL;
    let _: fn(RowKind) -> &'static str = RowKind::as_str;
    let _: fn(&str) -> Option<RowKind> = RowKind::parse;
    let _: fn(RowKind) -> bool = RowKind::needs_red;
    let TestRow { id, kind, class, file, case, assertion, command } = TestRow { id: String::new(), kind: RowKind::New, class: String::new(), file: String::new(), case: String::new(), assertion: String::new(), command: String::new() };
    let _: (String, RowKind, String, String, String, String, String) = (id, kind, class, file, case, assertion, command);
    let _: fn(&Brief) -> Vec<TestRow> = brief_gate::matrix_rows;
    let _: fn(&Path, &UnitId, &Path) -> Res<PackInfo> = hooks::reviewer_start;
    let _: usize = CODEX_INPUT_LIMIT;
    let _: &str = INPUT_TOO_LARGE;
    let InputTooLarge { section, chars, limit } = InputTooLarge { section: String::new(), chars: 0, limit: 1 };
    let _: (String, usize, usize) = (section, chars, limit);
    let _: fn(&[(&str, &str)]) -> Result<(), InputTooLarge> = supervise::preflight;
    let _: fn(InputTooLarge) -> Failure = Failure::from;
    let _: fn(&Ledger, &Path, Class, &Owner, Value) -> Res<Entry> = Ledger::take_over;
    let _: fn(&Path, &UnitId) -> Res<PathBuf> = brief_gate::scratch_dir;
    let Requirement { unit, id, text, call } = Requirement { unit: UnitId::new("u"), id: String::new(), text: String::new(), call: BridgeCall { tool: String::new(), args: vec![] } };
    let _: (UnitId, String, String, BridgeCall) = (unit, id, text, call.clone());
    let BridgeCall { tool, args } = call;
    let _: (String, Vec<String>) = (tool, args);
    let _: fn(&Path, &UnitId) -> Res<Vec<Requirement>> = validation::requirements;
    let PortableCommand { text, steps } = PortableCommand { text: String::new(), steps: vec![] };
    let _: (String, Vec<Vec<String>>) = (text, steps);
    let _: fn(&str) -> Res<PortableCommand> = validation::parse_portable;
    let _: fn(&PortableCommand, &Path, Duration, &[(String, String)]) -> Res<ShellRun> = validation::run_portable;

    let _: fn() = axiom::cli::compose::compose;
    use validation::ValidationKey;
    type CheckedAccept = fn(
        &Path,
        &ValidationKey,
        &dyn Fn(&ValidationKey) -> Res<bool>,
        &mut dyn FnMut() -> Res<Value>,
    ) -> Res<Value>;
    let _: CheckedAccept = hooks::accept_once_checked;
    let _: CheckedAccept = validation::run_once_checked;
    let _: fn(&Path, &UnitId, u32, &[Value]) -> Res<FixRoute> = hooks::before_fix_route;
    let _: fn(&Path, &UnitId, u32, &[Value]) -> Res<FixRoute> = brief_gate::fix_route;
    let _: fn(&Path, &str, &UnitId, &str) -> Res<()> = hooks::on_unit_add_for;
    let _ = [
        FixRoute::Fix,
        FixRoute::Rebrief { reason: String::new() },
        FixRoute::PremiseCheck { tree: TreeSha::new("tree") },
    ];
}

#[test]
fn cli_upper_commands_keep_beta_reply_formats() {
    use serde_json::Value;
    let cli = Cli::new();
    let store = cli.init_store();
    let run = |args: &[&str]| {
        let mut prefix = vec!["orch", "--store", &store];
        prefix.extend_from_slice(args);
        cli.run(&prefix)
    };
    let output = run(&["--json", "policy", "set", "reviewer", "both"]);
    assert_eq!(output.status.code(), Some(0), "{}", combined(&output));
    assert!(output.stderr.is_empty());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["reviewer"], "both");
    assert_eq!(output.stdout, format!("{result}\n").as_bytes());
    let output = run(&["policy", "show"]);
    assert_eq!(output.status.code(), Some(0), "{}", combined(&output));
    assert_eq!(output.stdout, format!("{result:#}\n").as_bytes());
    assert!(output.stderr.is_empty());
    for args in [["status"].as_slice(), &["keep", "index"], &["cancel"], &["cancel", "index"]] {
        let mut command = vec!["setup"];
        command.extend_from_slice(args);
        let output = run(&command);
        assert_eq!(output.status.code(), Some(0), "{}", combined(&output));
        assert_eq!(output.stdout, b"[]\n");
        assert!(output.stderr.is_empty());
    }
    for (args, error) in [
        (["setup", "start"], "missing --repo"),
        (["setup", "keep"], "expected setup start, status, keep or cancel"),
        (["policy", "unknown"], "expected policy show or policy set <key> <value>"),
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, format!("error: {error}\n").as_bytes());
    }

    let repo = cli.root.path().join("repo");
    std::fs::create_dir_all(repo.join(".axiom")).unwrap();
    std::fs::write(
        repo.join(".axiom/setup.json"),
        r#"{"version":1,"steps":[{"id":"index","argv":["not-run"],"plan_independent":false}]}"#,
    ).unwrap();
    let output = run(&["--json", "setup", "start", "--repo", repo.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", combined(&output));
    assert!(output.stderr.is_empty());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result[0]["id"], "index");
    assert_eq!(result[0]["state"], "skipped");
    assert_eq!(run(&["setup", "status"]).stdout, output.stdout);
}

#[test]
fn checked_accept_refuses_stale_or_unverifiable_keys_without_running() {
    use axiom::{base::Failure, orch::{hooks, validation}};
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let store = root.path();
    proof_fixture::init_repo(store);
    std::fs::write(store.join("modules.md"), "## module\nPURPOSE test\nPATHS a.txt\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n").unwrap();
    proof_fixture::baseline(store);
    let key = validation::key_for(store, "module", store).unwrap();
    let mut runs = 0;
    let mut run = || {
        runs += 1;
        Ok(json!({"exit_code":0,"output":"ran","timed_out":false}))
    };
    let result = hooks::accept_once_checked(store, &key, &|candidate| {
        assert_eq!(candidate, &key);
        Ok(false)
    }, &mut run);
    assert_eq!(result.unwrap_err().kind, "validation_key_stale");
    let check_error = Failure::new("test_key_error", "cannot recheck key");
    let result = hooks::accept_once_checked(store, &key, &|_| Err(check_error.clone()), &mut run);
    assert_eq!(result.unwrap_err(), check_error);
    assert_eq!(hooks::accept_once(store, &key, &mut run).unwrap()["output"], "ran");
    assert_eq!(runs, 1, "only the legacy pass-through may run");
}

#[test]
fn fix_preflight_requires_verify_and_legacy_registration_stays_pass_through() {
    use axiom::orch::hooks::{self, FixRoute, UnitId};
    let root = tempfile::tempdir().unwrap();
    let unit = UnitId::new("fixture");
    let findings = [serde_json::json!({"severity": "blocker"})];
    assert_eq!(
        hooks::before_fix_route(root.path(), &unit, 2, &findings).unwrap_err().kind,
        "missing_premise_tree"
    );
    assert_eq!(hooks::before_fix_route(root.path(), &unit, 1, &[
        serde_json::json!({"class": "real_defect"})
    ]), Ok(FixRoute::Fix));
    assert_eq!(hooks::on_unit_add_for(root.path(), "m", &unit, "brief"), Ok(()));
    assert_eq!(hooks::on_unit_add(root.path(), "m", "brief"), Ok(()));
}

#[test]
fn lane_target_reports_config_home_fallback() {
    if std::env::var_os("AXIOM_TEST_LANE_FALLBACK").is_some() {
        assert_eq!(
            axiom::orch::validation::lane_target(3).unwrap(),
            axiom::base::axiom_home().unwrap().join("build-lanes/3")
        );
        return;
    }
    let cli = Cli::new();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "lane_target_reports_config_home_fallback", "--nocapture"])
        .env("AXIOM_TEST_LANE_FALLBACK", "1")
        .env("AXIOM_HOME", cli.home.path())
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA")
        .current_dir(cli.root.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", combined(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("AXIOM_DATA_HOME") && stderr.contains("using config home"),
        "lane_target must report the config-home fallback: {stderr}");
}

#[test]
fn unit_and_module_ids_are_distinct_types() {
    use axiom::{orch::hooks, seams::contracts::{ModuleId, TreeSha, UnitId}};
    use std::any::TypeId;
    assert_ne!(TypeId::of::<UnitId>(), TypeId::of::<ModuleId>());
    assert_ne!(TypeId::of::<UnitId>(), TypeId::of::<TreeSha>());
    assert_ne!(TypeId::of::<ModuleId>(), TypeId::of::<TreeSha>());
    assert_eq!(TypeId::of::<hooks::UnitId>(), TypeId::of::<UnitId>());
    assert_eq!(TypeId::of::<hooks::ModuleId>(), TypeId::of::<ModuleId>());
    assert_eq!(TypeId::of::<hooks::TreeSha>(), TypeId::of::<TreeSha>());
    assert_eq!(UnitId::new("u").as_str(), "u");
    assert_eq!(ModuleId::new("m").to_string(), "m");
    assert_eq!(TreeSha::new("tree").to_string(), "tree");
    assert_eq!(serde_json::to_string(&UnitId::new("u")).unwrap(), "\"u\"");
    assert_eq!(serde_json::from_str::<ModuleId>("\"m\"").unwrap(), ModuleId::new("m"));
    assert_eq!(serde_json::to_value(TreeSha::new("tree")).unwrap(), "tree");
}

#[test]
fn matrix_rows_marks_every_row_new() {
    use axiom::{orch::{brief_gate, parse::{Brief, MatrixRow}}, seams::contracts::RowKind};
    let mut brief = Brief { depends: vec![], goal: String::new(), scope: vec![], verify: String::new(), context: None, decision: None, surface: None, verify_feature: None, effort: None, tier: None, risk: None, text: String::new(), contract: vec![], test_matrix: vec![] };
    assert!(brief_gate::matrix_rows(&brief).is_empty());
    for (index, class) in ["behaviour", "edge", "failure"].into_iter().enumerate() {
        brief.test_matrix.push(MatrixRow { id: format!("r{index}"), kind: class.parse().unwrap(), file: format!("tests/{index}.rs"), case: format!("case_{index}"), assertion: format!("assertion {index}"), command: format!("echo {index}") });
    }
    let rows = brief_gate::matrix_rows(&brief);
    assert_eq!(rows.len(), brief.test_matrix.len());
    for (row, original) in rows.iter().zip(&brief.test_matrix) {
        assert_eq!(row.kind, RowKind::New);
        assert_eq!(row.class, original.kind.as_str());
        assert_eq!(row.id, original.id);
        assert_eq!(row.file, original.file);
        assert_eq!(row.case, original.case);
        assert_eq!(row.assertion, original.assertion);
        assert_eq!(row.command, original.command);
    }
}

#[test]
fn needs_red_only_for_new_repro_command() {
    use axiom::seams::contracts::RowKind::*;
    for kind in [New, Repro, Command] { assert!(kind.needs_red()); }
    for kind in [Existing, Check, Pin] { assert!(!kind.needs_red()); }
}

#[test]
fn row_kind_round_trip() {
    use axiom::seams::contracts::RowKind;
    assert_eq!(RowKind::ALL.len(), 6);
    for (kind, name) in RowKind::ALL.into_iter().zip(["new", "existing", "check", "pin", "repro", "command"]) {
        assert_eq!(kind.as_str(), name);
        assert_eq!(RowKind::parse(name), Some(kind));
        assert_eq!(serde_json::to_value(kind).unwrap(), name);
        assert_eq!(serde_json::from_value::<RowKind>(serde_json::json!(name)).unwrap(), kind);
    }
    assert_eq!(RowKind::parse("unknown"), None);
}

#[test]
fn input_too_large_failure_names_section() {
    use axiom::{base::Failure, seams::contracts::{InputTooLarge, CODEX_INPUT_LIMIT, INPUT_TOO_LARGE}};
    assert_eq!(CODEX_INPUT_LIMIT, 1_048_576);
    assert_eq!(INPUT_TOO_LARGE, "input_too_large");
    let error = InputTooLarge { section: "brief".into(), chars: CODEX_INPUT_LIMIT + 1, limit: CODEX_INPUT_LIMIT };
    let expected = "input_too_large: section brief has 1048577 characters, over the limit of 1048576";
    assert_eq!(error.to_string(), expected);
    let failure = Failure::from(error);
    assert_eq!(failure.kind, "input_too_large");
    assert_eq!(failure.message, expected);
}

#[test]
fn preflight_enforces_the_character_limit() {
    use axiom::{orch::supervise::preflight, seams::contracts::{InputTooLarge, CODEX_INPUT_LIMIT}};
    assert!(preflight(&[]).is_ok());
    assert!(preflight(&[("brief", "small"), ("context", "")]).is_ok());
    let text = "字".repeat(CODEX_INPUT_LIMIT);
    assert!(preflight(&[("brief", &text)]).is_ok());
    let InputTooLarge { section, chars, limit } =
        preflight(&[("brief", &text), ("context", "字")]).unwrap_err();
    assert_eq!((section.as_str(), chars, limit), ("context", CODEX_INPUT_LIMIT + 1, CODEX_INPUT_LIMIT));
}

#[test]
fn scratch_dir_is_under_store() {
    use axiom::{orch::brief_gate::scratch_dir, seams::contracts::UnitId};
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let repo = root.path().join("repo");
    let path = scratch_dir(&store, &UnitId::new("u")).unwrap();
    assert_eq!(path, store.join("scratch").join("u"));
    assert!(path.starts_with(&store));
    assert!(!path.starts_with(&repo));
    assert!(!store.exists());
}

#[test]
fn requirements_stub_is_empty() {
    use axiom::{orch::validation::requirements, seams::contracts::UnitId};
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("missing");
    assert!(requirements(&store, &UnitId::new("u")).unwrap().is_empty());
    assert!(!store.exists());
}

#[test]
fn keeps_review_pack_output() {
    use axiom::{orch::{hooks, report, run_extra}, seams::contracts::UnitId};
    let cli = Cli::new();
    let store_text = cli.init_store();
    let store = Path::new(&store_text);
    let repo = cli.root.path();
    let before = report::review_pack(store, "missing", repo).unwrap_err();
    let after = hooks::reviewer_start(store, &UnitId::new("missing"), repo).unwrap_err();
    assert_eq!(before, after);
    assert_eq!(before.kind, "not_found");
    assert_eq!(before.message, "unit missing not found");
    let args = ["review-pack", "missing", "--repo", repo.to_str().unwrap()].map(String::from);
    for json in [false, true] {
        let output = run_extra(store, &args, json).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, format!("error: {}\n", before.message));
    }
    let output = cli.run(&["orch", "--store", &store_text, "review-pack", "missing", "--repo", repo.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), format!("error: {}", before.message));
}
