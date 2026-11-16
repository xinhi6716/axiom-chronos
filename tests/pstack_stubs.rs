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
        "pub fn run(store:&Path, repo:&Path, unit:&str, lanes:&[Lane])->Res<Vec<LaneFinding>>",
        "pub fn rerun_proof(store:&Path, repo:&Path, f:&LaneFinding)->Res<bool>",
        "pub fn close_audit(store:&Path)->Res<Value>",
    ]);
}

#[test]
fn arena_signatures() {
    require("src/engine/arena.rs", &[
        "pub struct ArenaSpec{pub id:String, pub kind:String, pub task:PathBuf, pub rubric:PathBuf, pub runners:Vec<String>, pub incumbent:Option<PathBuf>, pub references:Option<PathBuf>",
        "pub fn start(store:&Path, spec:&ArenaSpec)->Res<String>",
        "pub fn close(store:&Path, id:&str, synthesis:&Path)->Res<()>",
        "pub fn record(store:&Path, scope:&str)->Res<Option<Value>>",
        "pub fn command(args:&[String])->i32",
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
        "Orchestrate",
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
        "src/seams/domain.rs",
        &[
            "pub trait DomainProgram: Send + Sync {",
            "fn id(&self)->&'static str",
            "fn gate(&self, store:&Path)->Res<()>",
            "fn tools(&self)->Vec<String>",
            "fn call(&self, tool:&str, args:&Value, store:&Path)->Res<Value>",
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
    require(
        "src/sandbox/mod.rs",
        &[
            "pub struct Policy{pub read:Vec<PathBuf>, pub write:Vec<PathBuf>, pub network:bool",
            "pub struct Guard",
            "pub fn readonly(cmd:&mut std::process::Command, p:&Policy)->Res<Guard>",
            "pub fn available()->Result<String, String>",
        ],
    );
}

#[test]
fn steer_signatures() {
    require(
        "src/service/steer.rs",
        &["pub fn command(cmd:&str, args:&[String])->i32"],
    );
}

#[test]
fn orch_arena_start_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> arena start",
        cli.run(&["orch", "--store", &store, "arena", "start"]),
    );
}

#[test]
fn orch_arena_close_reaches_stub() {
    let cli = Cli::new();
    let store = cli.init_store();
    assert_stub(
        "axiom orch --store <store> arena close",
        cli.run(&["orch", "--store", &store, "arena", "close"]),
    );
}

#[test]
fn axiom_help_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom help", cli.run(&["help"]));
}

#[test]
fn axiom_sharpen_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom sharpen", cli.run(&["sharpen"]));
}

#[test]
fn axiom_attach_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom attach", cli.run(&["attach"]));
}

#[test]
fn axiom_steer_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom steer", cli.run(&["steer"]));
}

#[test]
fn axiom_release_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom release", cli.run(&["release"]));
}

#[test]
fn axiom_lint_prose_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom lint --prose x", cli.run(&["lint", "--prose", "x"]));
}

#[test]
fn axiom_lint_prose_docs_reaches_stub() {
    let cli = Cli::new();
    assert_stub(
        "axiom lint --prose --profile docs x",
        cli.run(&["lint", "--prose", "--profile", "docs", "x"]),
    );
}

#[test]
fn axiom_lint_prose_pr_body_reaches_stub() {
    let cli = Cli::new();
    assert_stub(
        "axiom lint --prose --profile pr-body x",
        cli.run(&["lint", "--prose", "--profile", "pr-body", "x"]),
    );
}

#[test]
fn axiom_lint_prose_epistemics_reaches_stub() {
    let cli = Cli::new();
    assert_stub(
        "axiom lint --prose --profile epistemics x",
        cli.run(&["lint", "--prose", "--profile", "epistemics", "x"]),
    );
}

#[test]
fn axiom_lint_code_reaches_stub() {
    let cli = Cli::new();
    assert_stub("axiom lint --code", cli.run(&["lint", "--code"]));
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
