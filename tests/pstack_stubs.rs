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
fn sa_01_verdict_observer_is_installable() {
    let seams = norm(&source("src/seams.rs"));
    assert!(
        seams.contains("pubtraitVerdictObserver:")
            && seams.contains("pubfninstall_verdict_observer(")
            && seams.contains("pubfnobserve_verdict("),
        "SA-1: verdict observer has an install and notification entry"
    );
}

#[test]
fn sa_02_conflict_oracle_is_optional() {
    let seams = norm(&source("src/seams.rs"));
    assert!(
        seams.contains("pubenumConflictVerdict{")
            && seams.contains("pubfninstall_conflict_oracle(")
            && seams.contains("pubfnconflict_oracle()->Option<&'staticdynConflictOracle>"),
        "SA-2: conflict oracle exposes an optional lookup"
    );
}

#[test]
fn sa_03_claude_call_has_a_local_usage_contract() {
    let seams = norm(&source("src/seams.rs"));
    assert!(
        seams.contains("pubstructClaudeRequest{")
            && seams.contains("pubstructCallUsage{")
            && seams.contains("pubfninstall_claude_call(")
            && seams.contains("pubfnclaude_call()->Res<&'staticdynClaudeCall>"),
        "SA-3: Claude request and usage belong to the seam, not council"
    );
}

#[test]
fn sa_04_repo_ops_has_a_local_repo_contract() {
    let seams = norm(&source("src/seams.rs"));
    assert!(
        seams.contains("pubstructRepoCheck{")
            && seams.contains("pubfninstall_repo_ops(")
            && seams.contains("pubfnrepo_ops()->Res<&'staticdynRepoOps>"),
        "SA-4: repo checks and operations are exposed through the seam"
    );
}

#[test]
fn sa_05_graph_tx_accepts_the_callers_transaction() {
    let seams = norm(&source("src/seams.rs"));
    assert!(
        seams.contains("pubtraitGraphTx:")
            && seams.contains(&norm("fn apply_typed(&self, tx: &Transaction<'_>, project_dir: &Path, entry_id: i64, typed: &Value) -> Res<Value>;"))
            && seams.contains("pubfninstall_graph_tx(")
            && seams.contains("pubfngraph_tx()->Res<&'staticdynGraphTx>"),
        "SA-5: graph seam applies typed writes inside the caller's transaction"
    );
}

#[test]
fn sa_07_service_exports_diagnostics() {
    assert!(
        norm(&source("src/service/mod.rs")).contains("pubmoddiagnostics;")
            && Path::new(env!("CARGO_MANIFEST_DIR")).join("src/service/diagnostics.rs").is_file(),
        "SA-7: service exposes the diagnostics module"
    );
}

#[test]
fn sa_10_manifest_leaves_are_keyed_by_path() {
    let contracts = norm(&source("src/seams/contracts.rs"));
    assert!(
        contracts.contains("pubstructPacketLeaf{pubpath:String,pubsha256:String}")
            && contracts.contains("pubstructPacketManifest{pubversion:u32,pubsession:String,publeaves:Vec<PacketLeaf>}"),
        "SA-10: packet manifest has version, session and path-keyed SHA leaves"
    );
}

#[test]
fn uninstalled_seams_keep_the_ruled_defaults() {
    use axiom::{cli::compose::compose, orch::ext, seams};
    use serde_json::Value;
    use std::{path::PathBuf, sync::{Arc, Mutex}};

    for mode in ["--prose", "--code"] {
        assert_eq!(
            ext::axiom("lint", &[mode.into()]),
            None,
            "uncomposed lint extension must not dispatch {mode}"
        );
    }
    let root = tempfile::tempdir().unwrap();
    seams::observe_verdict(root.path(), &Value::Null);
    assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
    assert!(seams::conflict_oracle().is_none(), "scheduler decides the fallback");
    assert!(
        seams::graph_tx().err().is_some_and(|e| e.kind == "seam_not_installed"),
        "an uncomposed graph transaction must report seam_not_installed"
    );
    for error in [seams::claude_call().err(), seams::repo_ops().err()] {
        assert_eq!(error.unwrap().kind, "seam_not_installed");
    }
    let uncomposed = axiom::memory::Memory::open(root.path());
    assert!(
        uncomposed.err().is_some_and(|error| error.kind == "seam_not_installed")
            && !root.path().join("memory").exists(),
        "uncomposed memory must report the missing graph adapter before writing"
    );
    assert_eq!(axiom::cli::main(vec!["axiom".into(), "--version".into()]), 0);
    assert!(seams::graph_tx().is_ok(), "the CLI entry must install graph transactions");
    compose();
    assert!(seams::claude_call().is_ok(), "compose installs ClaudeCall");
    assert!(seams::repo_ops().is_ok(), "compose installs RepoOps");

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<(PathBuf, Value)>>>);
    impl seams::VerdictObserver for Recorder {
        fn observe(&self, store: &Path, verdict: &Value) {
            self.0.lock().unwrap().push((store.into(), verdict.clone()));
        }
    }
    let recorder = Recorder::default();
    seams::install_verdict_observer(Box::new(recorder.clone())).unwrap();
    let rejected = Recorder::default();
    assert_eq!(
        seams::install_verdict_observer(Box::new(rejected.clone())).unwrap_err().kind,
        "seam_already_installed"
    );
    let verdict = serde_json::json!({"verdict": "pass"});
    seams::observe_verdict(root.path(), &verdict);
    assert_eq!(*recorder.0.lock().unwrap(), [(root.path().to_owned(), verdict)]);
    assert!(rejected.0.lock().unwrap().is_empty());
}

#[test]
fn packet_manifest_v1_keeps_the_path_and_digest_for_each_leaf() {
    use axiom::seams::contracts::{PacketLeaf, PacketManifest};
    use serde_json::json;
    let manifest = PacketManifest {
        version: 1,
        session: "review".into(),
        leaves: vec![PacketLeaf { path: "principles/example/SKILL.md".into(), sha256: "ab".repeat(32) }],
    };
    let encoded = serde_json::to_value(manifest.clone()).unwrap();
    assert_eq!(encoded, json!({
        "version": 1, "session": "review",
        "leaves": [{"path": "principles/example/SKILL.md", "sha256": "ab".repeat(32)}]
    }));
    assert_eq!(serde_json::from_value::<PacketManifest>(encoded).unwrap(), manifest);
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
fn lib_declares_pstack_modules() {
    require(
        "src/lib.rs",
        &[
            "pub mod playbook;",
            "pub mod prose;",
            "pub mod verify_harness;",
            "pub mod slop;",
            "pub mod sandbox;",
        ],
    );
}

#[test]
fn engine_mod_declares_pstack_modules() {
    require(
        "src/engine/mod.rs",
        &[
            "pub mod pstack;",
            "pub mod pstack_files;",
            "pub mod lanes;",
            "pub mod arena;",
            "pstack_files::FILES",
        ],
    );
}

#[test]
fn seams_declares_domain_and_contracts() {
    require("src/seams.rs", &["pub mod domain;", "pub mod contracts;"]);
}

#[test]
fn service_declares_steer() {
    require("src/service/mod.rs", &["pub mod steer;"]);
}

#[test]
fn pstack_signatures() {
    require("src/engine/pstack.rs", &[
        "pub struct UnitAttrs{pub risk:Vec<String>, pub area:Option<String>, pub scope:Vec<String>, pub mode:String, pub role:String, pub unattended:bool",
        "pub struct Selected{pub skill:String, pub lanes:Vec<String>, pub text:String",
        "pub fn skill(name:&str)->Res<String>",
        "pub fn role(name:&str)->Res<String>",
        "pub fn select(a:&UnitAttrs)->Vec<Selected>",
        "pub fn principle_ids()->Vec<String>",
        "pub fn resolve_principles(text:&str)->Vec<String>",
        "pub fn help_command(args:&[String])->i32",
        "pub fn sharpen_command(args:&[String])->i32",
    ]);
}

#[test]
fn pstack_files_signatures() {
    require(
        "src/engine/pstack_files.rs",
        &["pub const FILES:&[(&str,&str)]"],
    );
}

#[test]
fn lanes_signatures() {
    require("src/engine/lanes.rs", &[
        "pub enum Lane{Adversary, CommentSicko, Why, Judge, TrailAudit, BlastRadius",
        "pub enum Confidence{Direct, Inferred, Unknown",
        "pub struct LaneFinding{pub lane:Lane, pub severity:String, pub location:Option<String>, pub command:Option<String>, pub output:Option<String>, pub expected:Option<String>, pub confidence:Confidence, pub text:String",
        "pub fn run(input:&ReviewInput<'_>, lanes:&[Lane])->Res<Vec<LaneFinding>>",
        "pub fn rerun_proof(store:&Path, repo:&Path, f:&LaneFinding)->Res<bool>",
        "pub fn close_audit(home:&Path, store:&Path)->Res<Value>",
    ]);
}

#[test]
fn arena_signatures() {
    require("src/engine/arena.rs", &[
        "pub struct ArenaSpec{pub id:String, pub kind:String, pub task:PathBuf, pub rubric:PathBuf, pub runners:Vec<String>, pub incumbent:Option<PathBuf>, pub references:Option<PathBuf>",
        "pub fn start(store:&Path, spec:&ArenaSpec)->Res<String>",
        "pub fn close(store:&Path, id:&str, synthesis:&Path)->Res<()>",
        "pub fn record(store:&Path, scope:&str)->Res<Option<Value>>",
        "pub fn command(store:&Path,args:&[String])->i32",
    ]);
}

#[test]
fn playbook_signatures() {
    require("src/playbook/mod.rs", &[
        "pub enum Playbook",
        "AuthoringASkill",
        "AutonomousRun",
        "AutopilotFull",
        "AutopilotStack",
        "Babysit",
        "BugFix",
        "Eval",
        "Feature",
        "Hillclimb",
        "Investigation",
        "MultiPhasePlan",
        "OpeningAPr",
        "PauseSafely",
        "PerfIssue",
        "Prototype",
        "Refactoring",
        "RuntimeForensics",
        "SessionPickup",
        "Shipping",
        "TraceForensics",
        "VisualParity",
        "WorktreeCleanup",
        "FigureItOut",
        "pub fn id(p:Playbook)->&'static str",
        "pub fn parse(s:&str)->Option<Playbook>",
        "pub struct Intake{pub done:Option<String>, pub proof:Option<String>, pub known:Vec<String>, pub constraints:Vec<String>, pub unattended:bool",
        "pub fn intake(wish:&str)->Intake",
        "pub fn classify(wish:&str, mode:&str)->Option<Playbook>",
        "pub fn reply_fields(p:Playbook)->Vec<&'static str>",
        "pub fn check_step(store:&Path, step:&str)->Res<()>",
        "pub fn check_reply(store:&Path)->Res<()>",
        "pub fn done_gate(store:&Path)->Res<()>",
    ]);
}

#[test]
fn prose_signatures() {
    require(
        "src/prose/mod.rs",
        &[
            "pub enum Profile{En, ZhTw, Owner, Docs, PrBody, Epistemics",
            "pub struct Hit{pub rule:String, pub line:usize, pub excerpt:String",
            "pub fn lint(text:&str, p:Profile)->Vec<Hit>",
            "pub fn against_digest(text:&str, digest:&str)->Vec<Hit>",
            "pub fn command(args:&[String])->i32",
        ],
    );
}

#[test]
fn verify_harness_signatures() {
    require(
        "src/verify_harness/mod.rs",
        &[
            "pub struct Harness{pub dir:PathBuf, pub features:Vec<String>",
            "pub fn detect(project:&Path)->Option<Harness>",
            "pub fn proof(store:&Path)->Res<Option<Value>>",
            "pub fn smoke_ok(store:&Path, unit:&str)->Res<()>",
            "pub mod feature_map;",
        ],
    );
}

#[test]
fn feature_map_signatures() {
    require(
        "src/verify_harness/feature_map.rs",
        &[
            "pub enum MapProfile{Verify, Repro",
            "pub struct MapIssue{pub file:String, pub rule:String",
            "pub fn lint(dir:&Path, profile:MapProfile)->Vec<MapIssue>",
        ],
    );
}

#[test]
fn domain_signatures() {
    require(
        "src/base/domain.rs",
        &[
            "pub trait DomainProgram: Send + Sync {",
            "fn id(&self)->&'static str",
            "fn gate(&self, store:&Path)->Res<()>",
            "fn tools(&self)->Vec<String>",
            "fn call(&self, tool:&str, args:&Value, host:&dyn DomainHost)->Res<Value>",
            "pub fn install(p:std::sync::Arc<dyn DomainProgram>)",
            "pub fn installed()->Vec<std::sync::Arc<dyn DomainProgram>>",
        ],
    );
}

#[test]
fn slop_signatures() {
    require("src/slop/mod.rs", &[
        "pub struct Violation{pub file:String, pub line:usize, pub rule_id:String, pub why:String, pub how:String",
        "pub fn for_worker(&self)->String",
        "pub fn lint_diff(repo:&Path, base:&str, head:&str, layers:Option<&Value>)->Res<Vec<Violation>>",
        "pub fn command(args:&[String])->i32",
    ]);
}

#[test]
fn sandbox_signatures() {
    use axiom::{base::Res, sandbox::{self, Guard, Policy, SandboxChild}};
    let _: fn(Command, &Policy) -> Res<(SandboxChild, Guard)> = sandbox::spawn;
    let _: fn(Command, &Policy, &Path) -> Res<(SandboxChild, Guard)> = sandbox::spawn_in;
    let _: fn() -> Result<String, String> = sandbox::available;
    let Policy { read: _, write: _, network: _ } =
        Policy { read: Vec::new(), write: Vec::new(), network: false };
}

#[test]
fn steer_signatures() {
    require(
        "src/service/steer.rs",
        &["pub fn command(cmd:&str, args:&[String])->i32"],
    );
}

#[test]
fn orch_arena_reaches_argument_validation_without_providers() {
    let cli = Cli::new();
    let store = cli.init_store();
    for (action, expected) in [("start", "missing --task"), ("close", "missing --id")] {
        let out = cli.run(&["orch", "--store", &store, "arena", action]);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && error.contains(expected), "{action}: {out:?}");
    }
}

#[test]
fn axiom_help_requires_a_question() {
    let cli = Cli::new();
    let output = cli.run(&["help"]);
    assert_eq!(output.status.code(), Some(2), "{}", combined(&output));
    assert!(output.stdout.is_empty());
    assert_eq!(combined(&output).trim(), "usage: axiom help <question>");
}

#[test]
fn axiom_sharpen_requires_a_wish() {
    let cli = Cli::new();
    let output = cli.run(&["sharpen"]);
    assert_eq!(output.status.code(), Some(2), "{}", combined(&output));
    assert!(output.stdout.is_empty());
    assert_eq!(combined(&output).trim(), "usage: axiom sharpen <wish>");
}

fn assert_missing_wish(command: &str) {
    let output = Cli::new().run(&[command]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "axiom {command}: {stderr}");
    assert!(stderr.contains("invalid_argument"), "axiom {command}: {stderr}");
    assert!(stderr.contains("expected --wish <id>"), "axiom {command}: {stderr}");
}

#[test]
fn axiom_attach_reaches_stub() {
    assert_missing_wish("attach");
}

#[test]
fn axiom_steer_reaches_stub() {
    assert_missing_wish("steer");
}

#[test]
fn axiom_release_reaches_stub() {
    assert_missing_wish("release");
}

fn assert_prose_diagnostic(profile: Option<&str>, text: &str, diagnostic: &str) {
    let cli = Cli::new();
    std::fs::write(cli.root.path().join("text.md"), text).unwrap();
    let mut args = vec!["lint", "--prose", "text.md"];
    if let Some(profile) = profile {
        args.extend(["--profile", profile]);
    }
    let output = cli.run(&args);
    assert_eq!(output.status.code(), Some(1), "{}", combined(&output));
    assert!(output.stderr.is_empty(), "{}", combined(&output));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains(diagnostic), "expected {diagnostic}: {stdout}");
}

#[test]
fn axiom_lint_prose_reports_a_style_violation() {
    assert_prose_diagnostic(None, "The check passed.\nIt works — now.", "2: 13");
}

#[test]
fn axiom_lint_prose_docs_requires_a_mode() {
    assert_prose_diagnostic(Some("docs"), "The check passed.", "1: docs-mode:");
}

#[test]
fn axiom_lint_prose_pr_body_reports_a_sha_list() {
    assert_prose_diagnostic(
        Some("pr-body"),
        "Commits: 8f913d2 cfd921b 4c7fcd30",
        "1: pr-sha-list:",
    );
}

#[test]
fn axiom_lint_prose_epistemics_reports_an_unsupported_claim() {
    assert_prose_diagnostic(
        Some("epistemics"),
        "The check passed because the file changed.",
        "1: epistemics-citation:",
    );
}

#[test]
fn axiom_lint_code_reaches_the_linter() {
    let cli = Cli::new();
    let out = cli.run(&["lint", "--code"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(combined(&out).contains("slop_git: git rev-parse"), "{}", combined(&out));
}

#[test]
fn keeps_lint_project_behaviour() {
    let cli = Cli::new();
    let project = tempfile::tempdir().expect("empty temp project");
    let project = project.path().to_string_lossy().into_owned();
    let output = cli.run(&["lint", "--project", &project]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "lint --project failed: {}",
        combined(&output)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("axiom lint: no problems"),
        "lint --project: {stdout}"
    );
}

#[test]
fn compile_time_table() {
    use axiom::{
        base::Res,
        engine::{arena, lanes, pstack, pstack_files},
        playbook, prose, sandbox,
        seams::{self, contracts::*, domain},
        service::steer,
        slop, verify_harness::{self, feature_map},
    };
    use serde_json::Value;
    use std::{path::PathBuf, sync::Arc, time::Duration};

    #[allow(unused_imports)]
    use axiom::service::diagnostics as _;
    use seams::{CallUsage, ClaudeCall, ClaudeRequest, ConflictOracle, ConflictVerdict, GraphTx, RepoCheck, RepoOps, VerdictObserver};
    use rusqlite::Transaction;
    let _: fn(Box<dyn VerdictObserver>) -> Res<()> = seams::install_verdict_observer;
    let _: fn(&Path, &Value) = seams::observe_verdict;
    let _: fn(&dyn VerdictObserver, &Path, &Value) = |o, store, verdict| o.observe(store, verdict);
    let _: fn(Box<dyn ConflictOracle>) -> Res<()> = seams::install_conflict_oracle;
    let _: fn() -> Option<&'static dyn ConflictOracle> = seams::conflict_oracle;
    let _: fn(&dyn ConflictOracle, &Path, &[String], &[String]) -> ConflictVerdict = |o, repo, a, b| o.check(repo, a, b);
    let _ = [ConflictVerdict::Disjoint, ConflictVerdict::Overlap { paths: vec![] }, ConflictVerdict::Unknown { reason: String::new() }];
    let _: fn(Box<dyn ClaudeCall>) -> Res<()> = seams::install_claude_call;
    let _: fn() -> Res<&'static dyn ClaudeCall> = seams::claude_call;
    let _: fn(&dyn ClaudeCall, &ClaudeRequest) -> Res<(Value, CallUsage)> = |c, r| c.call(r);
    let _ = ClaudeRequest { command: vec![], model: String::new(), prompt: String::new(), cwd: PathBuf::new(), config_home: PathBuf::new(), data_home: PathBuf::new(), schema: Value::Null, timeout: Duration::ZERO };
    let _ = CallUsage { model: String::new(), usd: None::<f64>, input_tokens: None::<u64>, output_tokens: None::<u64> };
    let _: fn(Box<dyn RepoOps>) -> Res<()> = seams::install_repo_ops;
    let _: fn() -> Res<&'static dyn RepoOps> = seams::repo_ops;
    let _: fn(&dyn RepoOps, &Path, &str) -> Res<RepoCheck> = |ops, dir, date| ops.check(dir, date);
    let _: fn(&dyn RepoOps, &RepoCheck) -> Res<()> = |ops, checked| ops.create_branch(checked);
    let _ = RepoCheck { root: PathBuf::new(), base_commit: String::new(), branch: String::new(), original_branch: String::new() };
    let _: fn(Box<dyn GraphTx>) -> Res<()> = seams::install_graph_tx;
    let _: fn() -> Res<&'static dyn GraphTx> = seams::graph_tx;
    let _: fn(&dyn GraphTx, &Transaction<'_>) -> Res<()> = |g, tx| g.migrate(tx);
    let _: fn(&dyn GraphTx, &Transaction<'_>, &Path, i64, &Value) -> Res<Value> = |g, tx, dir, id, typed| g.apply_typed(tx, dir, id, typed);
    let _: fn(&dyn GraphTx, &Path, &Path) -> Res<Vec<Value>> = |g, home, dir| g.lint(home, dir);
    let _: fn(u32, String, Vec<PacketLeaf>) -> PacketManifest = |version, session, leaves| PacketManifest { version, session, leaves };
    let _: fn(String, String) -> PacketLeaf = |path, sha256| PacketLeaf { path, sha256 };

    let _: fn(&str) -> Res<String> = pstack::skill;
    let _: fn(&str) -> Res<String> = pstack::role;
    let _: fn(&pstack::UnitAttrs) -> Vec<pstack::Selected> = pstack::select;
    let _: fn() -> Vec<String> = pstack::principle_ids;
    let _: fn(&str) -> Vec<String> = pstack::resolve_principles;
    let _: fn(&[String]) -> i32 = pstack::help_command;
    let _: fn(&[String]) -> i32 = pstack::sharpen_command;
    let pstack::UnitAttrs { risk, area, scope, mode, role, unattended } = pstack::UnitAttrs {
        risk: vec![], area: None, scope: vec![], mode: String::new(), role: String::new(), unattended: false,
    };
    let _: (Vec<String>, Option<String>, Vec<String>, String, String, bool) = (risk, area, scope, mode, role, unattended);
    let pstack::Selected { skill, lanes, text } = pstack::Selected { skill: String::new(), lanes: vec![], text: String::new() };
    let _: (String, Vec<String>, String) = (skill, lanes, text);
    let _: &[(&str, &str)] = pstack_files::FILES;
    let _: &[(&str, &str)] = axiom::engine::FILES;
    let _: for<'a, 'b, 'c> fn(&'a lanes::ReviewInput<'b>, &'c [lanes::Lane]) -> Res<Vec<lanes::LaneFinding>> = lanes::run;
    let _: fn(&Path, &Path, &lanes::LaneFinding) -> Res<bool> = lanes::rerun_proof;
    let _: fn(&Path, &Path) -> Res<Value> = lanes::close_audit;
    let _ = [lanes::Lane::Adversary, lanes::Lane::CommentSicko, lanes::Lane::Why, lanes::Lane::Judge, lanes::Lane::TrailAudit, lanes::Lane::BlastRadius];
    let lanes::LaneFinding { lane, severity, location, command, output, expected, confidence, text } = lanes::LaneFinding {
        lane: lanes::Lane::Why, severity: String::new(), location: None, command: None, output: None, expected: None, confidence: lanes::Confidence::Unknown, text: String::new(),
    };
    let _: (lanes::Lane, String, Option<String>, Option<String>, Option<String>, Option<String>, lanes::Confidence, String) = (lane, severity, location, command, output, expected, confidence, text);
    let _: fn(&Path, &arena::ArenaSpec) -> Res<String> = arena::start;
    let _: fn(&Path, &str, &Path) -> Res<()> = arena::close;
    let _: fn(&Path, &str) -> Res<Option<Value>> = arena::record;
    let _: fn(&Path, &[String]) -> i32 = arena::command;
    let arena::ArenaSpec { id, kind, task, rubric, runners, incumbent, references } = arena::ArenaSpec {
        id: String::new(), kind: String::new(), task: PathBuf::new(), rubric: PathBuf::new(), runners: vec![], incumbent: None, references: None,
    };
    let _: (String, String, PathBuf, PathBuf, Vec<String>, Option<PathBuf>, Option<PathBuf>) = (id, kind, task, rubric, runners, incumbent, references);
    let _: fn(playbook::Playbook) -> &'static str = playbook::id;
    let _: fn(&str) -> Option<playbook::Playbook> = playbook::parse;
    let _: fn(&str) -> playbook::Intake = playbook::intake;
    let _: fn(&str, &str) -> Option<playbook::Playbook> = playbook::classify;
    let _: fn(playbook::Playbook) -> Vec<&'static str> = playbook::reply_fields;
    let _: fn(&Path, &str) -> Res<()> = playbook::check_step;
    let _: fn(&Path) -> Res<()> = playbook::check_reply;
    let _: fn(&Path) -> Res<()> = playbook::done_gate;
    let playbook::Intake { done, proof, known, constraints, unattended } = playbook::intake("");
    let _: (Option<String>, Option<String>, Vec<String>, Vec<String>, bool) = (done, proof, known, constraints, unattended);
    let _ = [prose::Profile::En, prose::Profile::ZhTw, prose::Profile::Owner, prose::Profile::Docs, prose::Profile::PrBody, prose::Profile::Epistemics];
    let prose::Hit { rule, line, excerpt } = prose::Hit { rule: String::new(), line: 0, excerpt: String::new() };
    let _: (String, usize, String) = (rule, line, excerpt);
    let _: fn(&str, prose::Profile) -> Vec<prose::Hit> = prose::lint;
    let _: fn(&str, &str) -> Vec<prose::Hit> = prose::against_digest;
    let _: fn(&[String]) -> i32 = prose::command;
    let _: fn(&Path) -> Option<verify_harness::Harness> = verify_harness::detect;
    let _: fn(&Path) -> Res<Option<Value>> = verify_harness::proof;
    let _: fn(&Path, &str) -> Res<()> = verify_harness::smoke_ok;
    let verify_harness::Harness { dir, features } = verify_harness::Harness { dir: PathBuf::new(), features: vec![] };
    let _: (PathBuf, Vec<String>) = (dir, features);
    let _ = [feature_map::MapProfile::Verify, feature_map::MapProfile::Repro];
    let feature_map::MapIssue { file, rule } = feature_map::MapIssue { file: String::new(), rule: String::new() };
    let _: (String, String) = (file, rule);
    let _: fn(&Path, feature_map::MapProfile) -> Vec<feature_map::MapIssue> = feature_map::lint;
    struct Local;
    impl domain::DomainProgram for Local {
        fn id(&self) -> &'static str { "local" }
        fn gate(&self, store: &Path) -> Res<()> { let _ = store; Ok(()) }
        fn tools(&self) -> Vec<String> { vec![] }
        fn call(&self, tool: &str, args: &Value, host: &dyn domain::DomainHost) -> Res<Value> {
            let _ = (tool, args, host);
            Ok(Value::Null)
        }
    }
    let _: Arc<dyn domain::DomainProgram> = Arc::new(Local);
    let _: fn(Arc<dyn domain::DomainProgram>) = domain::install;
    let _: fn() -> Vec<Arc<dyn domain::DomainProgram>> = domain::installed;
    let slop::Violation { file, line, rule_id, why, how, example, kind } = slop::Violation { file: String::new(), line: 0, rule_id: String::new(), why: String::new(), how: String::new(), example: String::new(), kind: slop::ViolationKind::Slop };
    let _: (String, usize, String, String, String, String, slop::ViolationKind) = (file, line, rule_id, why, how, example, kind);
    let _: fn(&slop::Violation) -> String = slop::Violation::for_worker;
    let _: fn(&Path, &str, &str, Option<&Value>) -> Res<Vec<slop::Violation>> = slop::lint_diff;
    let _: fn(&[String]) -> i32 = slop::command;
    let sandbox::Policy { read, write, network } = sandbox::Policy { read: vec![], write: vec![], network: false };
    let _: (Vec<PathBuf>, Vec<PathBuf>, bool) = (read, write, network);
    let _: fn(&mut Command, &sandbox::Policy) -> Res<sandbox::Guard> = sandbox::readonly;
    let _: fn() -> Result<String, String> = sandbox::available;
    let _: fn(&str, &[String]) -> i32 = steer::command;
    let _: fn(&Path, &str, &[String]) -> Option<i32> = axiom::orch::ext::orch;
    let _: fn(&str, &[String]) -> Option<i32> = axiom::orch::ext::axiom;
    let _: fn(String) -> UnitId = UnitId::new;
    let _: fn(String) -> ModuleId = ModuleId::new;
    let _: fn(String) -> TreeSha = TreeSha::new;
    let _: fn(&UnitId) -> &str = UnitId::as_str;
    let _: fn(&ModuleId) -> &str = ModuleId::as_str;
    let _: fn(&TreeSha) -> &str = TreeSha::as_str;
    fn id_traits<T: std::fmt::Debug + Clone + Eq + std::hash::Hash + Ord + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Display>() {}
    id_traits::<UnitId>(); id_traits::<ModuleId>(); id_traits::<TreeSha>();
    let _: [RowKind; 6] = RowKind::ALL;
    let _: fn(RowKind) -> &'static str = RowKind::as_str;
    let _: fn(&str) -> Option<RowKind> = RowKind::parse;
    let _: fn(RowKind) -> bool = RowKind::needs_red;
    let TestRow { id, kind, class, file, case, assertion, command } = TestRow { id: String::new(), kind: RowKind::New, class: String::new(), file: String::new(), case: String::new(), assertion: String::new(), command: String::new() };
    let _: (String, RowKind, String, String, String, String, String) = (id, kind, class, file, case, assertion, command);
    let _: usize = CODEX_INPUT_LIMIT;
    let _: &str = INPUT_TOO_LARGE;
    let InputTooLarge { section, chars, limit } = InputTooLarge { section: String::new(), chars: 0, limit: 1 };
    let _: (String, usize, usize) = (section, chars, limit);
    fn error_trait<T: std::error::Error>() {}
    error_trait::<InputTooLarge>();
    let BridgeCall { tool, args } = BridgeCall { tool: String::new(), args: vec![] };
    let _: (String, Vec<String>) = (tool, args);
    let Requirement { unit, id, text, call } = Requirement { unit: UnitId::new("u"), id: String::new(), text: String::new(), call: BridgeCall { tool: String::new(), args: vec![] } };
    let _: (UnitId, String, String, BridgeCall) = (unit, id, text, call);
    fn wire_traits<T: std::fmt::Debug + Clone + Eq + serde::Serialize + serde::de::DeserializeOwned>() {}
    wire_traits::<BridgeCall>(); wire_traits::<Requirement>();
}

#[test]
fn domain_installed_is_empty() {
    assert!(axiom::seams::domain::installed().is_empty());
}

#[test]
fn sandbox_readonly_launches_a_managed_child() {
    use axiom::{base::proc, sandbox::{self, Policy, SandboxChild}};
    use std::io::Read;
    let home = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    let shell = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
    #[cfg(not(windows))]
    let shell = std::path::PathBuf::from("/bin/sh");
    let input = home.path().join("input");
    std::fs::create_dir(&input).unwrap();
    let exe = input.join(shell.file_name().unwrap());
    std::fs::copy(shell, &exe).unwrap();
    let mut cmd = proc::cmd(&exe);
    #[cfg(windows)]
    cmd.args(["/D", "/C", "echo sandbox fake"]);
    #[cfg(not(windows))]
    cmd.args(["-c", "echo sandbox fake"]);
    cmd.current_dir(&input).env("AXIOM_HOME", home.path());
    let mechanism = sandbox::available().expect("the test host provides a sandbox");
    assert!(!mechanism.is_empty());
    let policy = Policy { read: vec![input], write: vec![], network: false };
    let (mut child, guard): (SandboxChild, _) = sandbox::spawn_in(cmd, &policy, home.path()).unwrap();
    assert!(guard.opted_out_reason().is_none());
    assert!(child.wait().unwrap().success());
    let mut output = String::new();
    child.stdout.take().unwrap().read_to_string(&mut output).unwrap();
    assert!(output.contains("sandbox fake"));
}

#[test]
fn engine_files_still_install() {
    use axiom::engine::{self, pstack_files};
    let files: &[(&str, &str)] = engine::FILES;
    assert!(!files.is_empty());
    assert!(files.ends_with(pstack_files::FILES));
    assert!(files.iter().any(|(path, _)| *path == "agents/pm-qa.md"));
    assert_eq!(engine::content_id(files), engine::build_id());
    let home = tempfile::tempdir().unwrap();
    let dir = engine::install(home.path(), "test", files).unwrap();
    assert!(dir.starts_with(home.path()));
    for (path, text) in engine::FILES {
        assert_eq!(std::fs::read_to_string(dir.join(path)).unwrap(), *text);
    }
}

#[test]
fn for_worker_text_is_exact() {
    let violation = axiom::slop::Violation { file: "src/main.rs".into(), line: 42, rule_id: "R1".into(), why: "reason".into(), how: "repair".into(), example: "tests/examples.rs".into(), kind: axiom::slop::ViolationKind::Slop };
    assert_eq!(violation.for_worker(), "[RULE R1] at src/main.rs:42\nWHY: reason\nHOW TO FIX: repair\nEXAMPLE: tests/examples.rs\n");
}

#[test]
fn playbook_ids_round_trip() {
    use axiom::playbook::{id, parse, Playbook::*};
    let cases = [
        (AuthoringASkill, "authoring-a-skill"), (AutonomousRun, "autonomous-run"),
        (AutopilotFull, "autopilot-full"), (AutopilotStack, "autopilot-stack"),
        (Babysit, "babysit"), (BugFix, "bug-fix"), (Eval, "eval"), (Feature, "feature"),
        (Hillclimb, "hillclimb"), (Investigation, "investigation"),
        (MultiPhasePlan, "multi-phase-plan"), (OpeningAPr, "opening-a-pr"),
        (PauseSafely, "pause-safely"),
        (PerfIssue, "perf-issue"), (Prototype, "prototype"), (Refactoring, "refactoring"),
        (RuntimeForensics, "runtime-forensics"), (SessionPickup, "session-pickup"),
        (Shipping, "shipping"), (TraceForensics, "trace-forensics"),
        (VisualParity, "visual-parity"), (WorktreeCleanup, "worktree-cleanup"), (FigureItOut, "figure-it-out"),
    ];
    assert_eq!(cases.len(), 23);
    assert_eq!(parse("orchestrate"), None, "Orchestrate left upstream in 0.15.43");
    for (p, expected) in cases {
        assert_eq!(id(p), expected);
        assert_eq!(parse(id(p)), Some(p));
    }
    assert_eq!(parse("unknown"), None);
}

#[test]
fn confidence_has_three_tiers() {
    use axiom::engine::lanes::Confidence;
    fn tier(c: Confidence) -> usize {
        match c { Confidence::Direct => 0, Confidence::Inferred => 1, Confidence::Unknown => 2 }
    }
    assert_eq!([tier(Confidence::Direct), tier(Confidence::Inferred), tier(Confidence::Unknown)], [0, 1, 2]);
}

#[test]
fn prose_unknown_profile_refused() {
    let cli = Cli::new();
    std::fs::write(cli.root.path().join("text.md"), "mode: reference\n\nThe check passed.\n").unwrap();
    let output = cli.run(&["lint", "--prose", "text.md", "--profile", "unknown"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.lines().next(), Some("axiom: lint --prose: unknown profile unknown"));
    assert!(stderr.lines().nth(1).unwrap().starts_with("usage: axiom lint --prose <file>"));
    for profile in ["en", "zh-tw", "owner", "docs", "pr-body", "epistemics"] {
        let output = cli.run(&["lint", "--prose", "text.md", "--profile", profile]);
        assert_eq!(output.status.code(), Some(0), "{profile}: {}", combined(&output));
        assert!(output.stdout.is_empty());
        assert!(output.stderr.is_empty());
    }
}
