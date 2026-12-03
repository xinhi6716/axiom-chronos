use super::{append_row, invalid, io, load_rows, parse_portable, tree_for, LinuxRunner, VALIDATION_COMMAND_TIMEOUT};
use crate::base::{self, proc::ShellRun, Failure, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

const CT: &str = "cargo test --locked --offline --no-fail-fast";
const PLATFORMS: [&str; 2] = ["windows", "linux"];
const RELEASE_PLATFORMS: [&str; 1] = ["windows"];
const TOOLCHAIN_TIMEOUT: Duration = Duration::from_secs(30);
const FULLTEST_ATTEMPTS: u32 = 2;

#[path = "full_budget.rs"]
mod budget;
pub use budget::fulltest_command_budget;

pub static LINUX_RUNNER: OnceLock<LinuxRunner> = OnceLock::new();

/// Verifies the full record against a trusted CI run for this repository.
pub static CI_FULL_PROVENANCE: OnceLock<fn(&Path, &FullTestRecord) -> Res<bool>> = OnceLock::new();

#[derive(Deserialize)]
#[serde(untagged)]
enum CiSuiteEntry {
    Command(String),
    Qualified {
        command: String,
        #[serde(default)]
        platforms: Vec<String>,
        #[serde(default)]
        platform: Option<String>,
        stage: Option<String>,
        when_path: Option<PathBuf>,
    },
}

impl CiSuiteEntry {
    fn command_for(&self, platform: &str) -> Option<&str> {
        match self {
            Self::Command(cmd) => Some(cmd.as_str()),
            Self::Qualified {
                command,
                platforms,
                platform: single,
                ..
            } => {
                if !platforms.is_empty() {
                    platforms.iter().any(|p| p == platform).then_some(command.as_str())
                } else if let Some(p) = single {
                    (p == platform).then_some(command.as_str())
                } else {
                    Some(command.as_str())
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct Registry {
    version: u32,
    ci_suites: Vec<CiSuiteEntry>,
}

fn default_linux_validation(repo: &Path, text: &str, timeout: Duration) -> Res<ShellRun> {
    if let Some(runner) = LINUX_RUNNER.get() {
        return runner(repo, text, timeout);
    }
    Err(Failure::new(
        "platform_unavailable",
        "Linux validation runner is not installed",
    ))
}

#[derive(Deserialize, PartialEq, Eq)]
pub struct FullTestRecord {
    pub tree: String,
    pub platform: String,
    pub toolchain: Option<String>,
    pub command: String,
    pub exit: Option<i32>,
    pub provenance: String,
    pub run_id: Option<String>,
    pub ts: Option<String>,
    #[serde(default)]
    pub release_gates: Vec<String>,
}

fn suites(repo: &Path, engine_integration: bool, formal_verify: bool) -> Vec<String> {
    let mut suites = vec![
        "python tools/render_readme_workflow.py --check".into(),
        "python -m unittest discover -s tests -p test_readme_workflow_assets.py".into(),
        "python -m unittest discover -s tests -p test_package_release.py".into(),
        "cargo build --locked --offline".into(),
        "cargo run --locked --offline -- --version".into(),
        CT.into(),
        format!("{CT} --features app --lib desktop::"),
        format!("{CT} --manifest-path tests/desktop-smoke/Cargo.toml -j 1"),
    ];
    for target in ["arch_gates", "perf_claims"] {
        if repo.join(format!("tests/{target}.rs")).is_file() {
            suites.push(format!("{CT} --test {target}"));
        }
    }
    for tool in ["ab", "pstack", "investigate"] {
        if repo.join("tools").join(tool).is_dir() {
            suites.push(format!(
                "python -m unittest discover -s tools/{tool} -p \"test_*.py\""
            ));
        }
    }
    if engine_integration {
        suites.push(format!("{CT} --test pstack_drift -- --ignored real_tree_"));
    }
    if formal_verify {
        suites.extend(
            ["formal_models", "formal_verify", "statechart"]
                .map(|target| format!("{CT} --test {target}")),
        );
        suites.push(format!("{CT} --features app --test formal_virtual_list"));
    }
    suites
}

fn normalized(step: &[String]) -> Vec<&str> {
    step.iter()
        .map(String::as_str)
        .filter(|word| *word != "--offline")
        .collect()
}

fn suite_plan(repo: &Path, platform: &str, release: bool) -> Res<(Vec<String>, Vec<String>)> {
    let registry: Registry =
        serde_json::from_slice(&fs::read(repo.join("engine/registry/gates.json")).map_err(io)?)
            .map_err(invalid)?;
    if registry.version != 1 || registry.ci_suites.is_empty() {
        return Err(invalid("unsupported or empty CI gate registry"));
    }
    let engine_integration = release || (repo.join("tests/engine_integration.rs").try_exists().map_err(io)?
        && repo.join("tests/pstack_drift.rs").try_exists().map_err(io)?);
    let formal_verify = release || (repo.join("tests/formal_models.rs").try_exists().map_err(io)?
        && repo.join("tests/formal_verify.rs").try_exists().map_err(io)?
        && repo.join("tests/statechart.rs").try_exists().map_err(io)?);
    let mut plan = suites(repo, engine_integration, formal_verify);
    let mut required = Vec::new();
    let mut has_release_suite = false;
    for entry in &registry.ci_suites {
        let Some(command) = entry.command_for(platform) else {
            continue;
        };
        let stage = if let CiSuiteEntry::Qualified { stage, when_path, .. } = entry {
            if let Some(path) = when_path {
                if !repo.join(path).try_exists().map_err(io)? {
                    continue;
                }
            }
            stage.as_deref()
        } else {
            None
        };
        let active = match stage {
            None => true,
            Some("engine-integration") => engine_integration,
            Some("formal-verify") => formal_verify,
            Some("F8") => release,
            Some(stage) => return Err(invalid(format!("unknown CI suite stage: {stage}"))),
        };
        if !active {
            continue;
        }
        let command = command.strip_suffix(" -p test_*.py").map_or_else(
            || command.to_owned(),
            |prefix| format!("{prefix} -p \"test_*.py\""),
        );
        if stage == Some("F8") {
            has_release_suite = true;
            if !plan.contains(&command) {
                plan.push(command.clone());
            }
        }
        required.push(command);
    }
    if release && !has_release_suite {
        return Err(invalid(format!("missing F8 CI suite for {platform}")));
    }
    Ok((plan, required))
}

fn validate_coverage(store: &Path, suites: &[String], required: &[String]) -> Res<()> {
    let map = crate::base::read_view::read_to_string(store.join("modules.md")).map_err(io)?;
    let full = super::super::parse_map(&map)
        .map_err(invalid)?
        .full_test
        .ok_or_else(|| invalid("missing FULL TEST command"))?;
    let declared = parse_portable(&full)?;
    let planned = suites
        .iter()
        .map(|cmd| parse_portable(cmd))
        .collect::<Res<Vec<_>>>()?;
    for suite in required {
        let candidate = parse_portable(suite)?;
        let covered = |step: &[String]| {
            declared
                .steps
                .iter()
                .any(|s| normalized(s) == normalized(step))
                && planned
                    .iter()
                    .any(|p| p.steps.iter().any(|s| normalized(s) == normalized(step)))
        };
        if !candidate.steps.iter().all(|step| covered(step)) {
            return Err(invalid(format!(
                "FULL TEST for this platform does not cover CI suite: {suite}"
            )));
        }
    }
    Ok(())
}

pub fn fulltest(store: &Path, repo: &Path, platform: Option<&str>) -> Res<Value> {
    let platform = platform.unwrap_or(std::env::consts::OS);
    if platform == "linux" && cfg!(windows) {
        return run_fulltest(store, repo, platform, Some(&default_linux_validation));
    }
    if platform != std::env::consts::OS {
        return run_fulltest(
            store,
            repo,
            platform,
            Some(&|_, _, _| {
                Err(Failure::new(
                    "platform_unavailable",
                    format!("{platform} runner is unavailable"),
                ))
            }),
        );
    }
    run_fulltest(store, repo, platform, None)
}

pub fn fulltest_with_linux_runner(
    store: &Path,
    repo: &Path,
    platform: Option<&str>,
    linux_runner: &dyn Fn(&Path, &str, Duration) -> Res<ShellRun>,
) -> Res<Value> {
    let platform = platform.unwrap_or(std::env::consts::OS);
    if platform == "linux" {
        run_fulltest(store, repo, platform, Some(linux_runner))
    } else {
        fulltest(store, repo, Some(platform))
    }
}

type FullRunner<'a> = dyn Fn(&Path, &str, Duration) -> Res<ShellRun> + 'a;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_fulltest(
    store: &Path,
    repo: &Path,
    platform: &str,
    remote: Option<&FullRunner<'_>>,
) -> Res<Value> {
    if !PLATFORMS.contains(&platform) {
        return Err(invalid("platform must be windows or linux"));
    }
    let tree = tree_for(repo, &[".".into()])?;
    let mut attempts = 0;
    let mut toolchain = None;
    let mut original_failure = None;
    loop {
        if attempts > 0 && tree_for(repo, &[".".into()])? != tree {
            return Err(Failure::new(
                "stale_validation",
                "candidate tree changed before FULL TEST retry",
            ));
        }
        let (row, outcome) = fulltest_attempt(
            store, repo, platform, &tree, remote, &mut toolchain, &mut original_failure,
        )?;
        attempts += 1;
        if attempts == FULLTEST_ATTEMPTS || row["class"] != "infra" {
            return outcome.map(|()| row);
        }
    }
}

fn fulltest_attempt(
    store: &Path,
    repo: &Path,
    platform: &str,
    tree: &str,
    remote: Option<&FullRunner<'_>>,
    toolchain: &mut Option<String>,
    original_failure: &mut Option<(String, i32, Vec<String>)>,
) -> Res<(Value, Res<()>)> {
    let mut row = json!({"tree": tree, "platform": platform, "toolchain": null,
        "command": "", "status": "missing", "provenance": "local"});
    let mut log = String::new();
    let outcome = (|| {
        let release = match std::env::var_os("AXIOM_FULLTEST_STAGE") {
            None => false,
            Some(stage) if stage == "F8" => true,
            Some(_) => return Err(invalid("AXIOM_FULLTEST_STAGE must be F8 or unset")),
        };
        let (suites, required) = suite_plan(repo, platform, release)?;
        row["command"] = json!(suites.join(" && "));
        validate_coverage(store, &suites, &required)?;
        let scratch;
        let env;
        let _build;
        let local;
        let (run, build_env): (&FullRunner<'_>, _) = match remote {
            Some(run) => (run, None),
            None => {
                scratch = Scratch(super::super::evidence::scratch_dir(
                    store,
                    &["fulltest", &base::unique()],
                ));
                let (mut scratch_env, _) = super::isolated_env(&scratch.0, repo)?;
                _build = super::super::evidence::full_build_hold(store, repo, &mut scratch_env)?;
                env = scratch_env;
                local = |dir: &Path, command: &str, timeout| {
                    super::run_portable_text(command, dir, timeout, &env)
                };
                (&local, Some(env.as_slice()))
            }
        };
        let version = run(repo, "rustc -V && cargo -V", TOOLCHAIN_TIMEOUT)?;
        if version.timed_out || version.exit_code != 0 || version.output.trim().is_empty() {
            return Err(Failure::new(
                "platform_unavailable",
                format!(
                    "{platform} Rust toolchain is unavailable: {}",
                    version.output.trim()
                ),
            ));
        }
        let version = version.output.trim();
        if toolchain.as_deref().is_some_and(|previous| previous != version) {
            return Err(Failure::new(
                "stale_validation",
                "toolchain changed before FULL TEST retry",
            ));
        }
        if toolchain.is_none() {
            *toolchain = Some(version.to_owned());
        }
        row["toolchain"] = json!(version);
        for step in &suites {
            row["failed_step"] = json!(step);
            if let Some(env) = build_env {
                super::check_build_env(repo, env)?;
            }
            let result = run(repo, step, VALIDATION_COMMAND_TIMEOUT)?;
            log.push_str(&format!("$ {step}\n{}\n", result.output));
            if result.timed_out || result.exit_code != 0 {
                let exit = if result.timed_out && result.exit_code == 0 {
                    124
                } else {
                    result.exit_code
                };
                let failure = super::gates::infra_signature(&result.output, result.timed_out)
                    .map(|signature| (step.clone(), exit, signature));
                let (class, status) = if let Some(failure) = failure {
                    if original_failure.as_ref() == Some(&failure) {
                        ("real", "fail")
                    } else {
                        *original_failure = Some(failure);
                        ("infra", "infra")
                    }
                } else {
                    (test_failure_class(repo, tree, &result)?, "fail")
                };
                let cause = if result.timed_out { "deadline" } else { "exit" };
                row["exit"] = json!(exit);
                row["status"] = json!(status);
                row["class"] = json!(class);
                row["cause"] = json!(cause);
                if class == "stale_base" {
                    return Err(Failure::new(
                        "stale_base",
                        format!("{platform} {cause} {exit} outside the candidate diff in {step}; rebase before fixing"),
                    ));
                }
                return Err(Failure::new(
                    "fulltest_failed",
                    format!("{platform} {cause} {exit} in {step}"),
                ));
            }
        }
        row.as_object_mut().unwrap().remove("failed_step");
        row["exit"] = json!(0);
        row["status"] = json!("pass");
        Ok(())
    })();
    if let Err(error) = &outcome {
        if row["cause"].is_null() {
            row["cause"] = json!(error.kind);
        }
        log.push_str(&error.message);
    }
    let _commit = super::Flight::reserve(store.join("evidence/full-commit.publish"))?;
    if tree_for(repo, &[".".into()])? != tree {
        return Err(Failure::new(
            "stale_validation",
            "candidate tree changed during FULL TEST",
        ));
    }
    let hash = super::digest(log.as_bytes());
    let path = store.join("evidence/full-logs").join(&hash);
    fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
    base::atomic_write(&path, log.as_bytes()).map_err(io)?;
    row["log_sha256"] = json!(hash);
    row["ts"] = json!(base::now_iso());
    append_row(&store.join("evidence/full.jsonl"), &row)?;
    let outcome = outcome.map_err(|error| {
        Failure::new(
            &error.kind,
            format!("{}; see {}", error.message, path.display()),
        )
    });
    Ok((row, outcome))
}

fn test_failure_class(repo: &Path, tree: &str, result: &ShellRun) -> Res<&'static str> {
    use super::gates::{classify_failure, extract_error_paths};
    let class = classify_failure(&[], &result.output, result.timed_out);
    if class == "infra" || extract_error_paths(&result.output).is_empty() {
        return Ok(class);
    }
    let git = |args: &[&str]| {
        base::proc::cmd("git")
            .current_dir(repo)
            .args(args)
            .output()
            .map_err(io)
    };
    let read = |args: &[&str]| {
        let output = git(args)?;
        if !output.status.success() {
            return Err(invalid(String::from_utf8_lossy(&output.stderr)));
        }
        String::from_utf8(output.stdout).map_err(invalid)
    };
    let head = git(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
    if head.status.code() == Some(1) && head.stderr.is_empty() && head.stdout.is_empty() {
        return Ok(class);
    }
    if !head.status.success() {
        return Err(invalid("could not resolve the FULL TEST baseline"));
    }
    let head = String::from_utf8(head.stdout).map_err(invalid)?;
    let tested = tree.strip_prefix("tree:").unwrap_or(tree);
    let head_tree = read(&["rev-parse", "HEAD^{tree}"])?;
    let parents;
    let baseline = if tested == head_tree.trim() {
        parents = read(&["rev-list", "--parents", "-n", "1", "HEAD"])?;
        let Some(parent) = parents.split_whitespace().nth(1) else {
            return Ok(class);
        };
        parent
    } else {
        head.trim()
    };
    let paths = read(&[
        "diff-tree",
        "-r",
        "--name-only",
        "--no-renames",
        "-z",
        baseline,
        tested,
    ])?;
    let paths: Vec<_> = paths.split_terminator('\0').map(str::to_owned).collect();
    Ok(classify_failure(&paths, &result.output, false))
}

fn records(store: &Path) -> Res<Vec<FullTestRecord>> {
    load_rows(&store.join("evidence/full.jsonl"))?
        .into_iter()
        .map(|row| serde_json::from_value(row).map_err(invalid))
        .collect()
}

fn require_passes<'a>(
    rows: &'a [FullTestRecord],
    repo: &Path,
    tree: &str,
) -> Res<Vec<&'a FullTestRecord>> {
    RELEASE_PLATFORMS
        .into_iter()
        .map(|platform| {
            let missing = || {
                Failure::new(
                    "integration_gate",
                    format!("missing passing {platform} full test for {tree}"),
                )
            };
            let row = rows
                .iter()
                .rfind(|row| row.tree == tree && row.platform == platform)
                .filter(|row| {
                    row.exit == Some(0)
                        && !row.command.trim().is_empty()
                        && row.toolchain.as_deref().is_some_and(|s| !s.trim().is_empty())
                })
                .ok_or_else(missing)?;
            let trusted = match row.provenance.as_str() {
                "local" => true,
                "ci" if row.run_id.as_deref().is_some_and(|id| !id.trim().is_empty()) => {
                    match CI_FULL_PROVENANCE.get() {
                        Some(verify) => verify(repo, row)?,
                        None => false,
                    }
                }
                _ => false,
            };
            trusted.then_some(row).ok_or_else(missing)
        })
        .collect()
}

fn same_tree(candidate: &str, tree: &str) -> bool {
    candidate == tree
        || candidate.strip_prefix("tree:") == Some(tree)
        || tree.strip_prefix("tree:") == Some(candidate)
}

fn check_candidate_verdict(store: &Path, candidate: &str, required: bool) -> Res<()> {
    let path = store.join("evidence/candidate-verdict.json");
    let text = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::new(
                "integration_gate",
                format!("missing candidate verdict for {candidate}"),
            ));
        }
        Err(e) => return Err(io(e)),
    };
    let verdict: Value = serde_json::from_str(&text).map_err(invalid)?;
    let recorded_tree = verdict["tree"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Failure::new("integration_gate", "candidate verdict missing tree"))?;
    if !same_tree(candidate, recorded_tree) {
        return Err(Failure::new(
            "integration_gate",
            format!("candidate verdict tree {recorded_tree} differs from {candidate}"),
        ));
    }
    let status = verdict["verdict"].as_str().unwrap_or("");
    if !matches!(status, "pass" | "approve" | "approved") {
        return Err(Failure::new(
            "integration_gate",
            format!("candidate verdict is not passing: {status}"),
        ));
    }
    let family = |field: &str| base::family_of(verdict[field].as_str().unwrap_or(""));
    let (reviewer, worker) = (family("reviewer"), family("worker"));
    if reviewer == base::Family::Unknown || worker == base::Family::Unknown || reviewer == worker {
        return Err(Failure::new(
            "integration_gate",
            format!("candidate verdict for {candidate} must name an independent reviewer and worker"),
        ));
    }
    Ok(())
}

fn check_unit_verdicts(store: &Path, repo: &Path) -> Res<()> {
    if !store.join("units.tsv").try_exists().map_err(io)? {
        return Ok(());
    }
    let units = super::super::read_units(store)?;
    for unit in units
        .iter()
        .filter(|u| u.superseded_by().is_none() && u.state == "verified")
    {
        super::gates::check_unit_ceiling(store, repo, &unit.id)?;
        if unit.brief.trim().is_empty() {
            return Err(Failure::new(
                "integration_gate",
                format!("unit {} has no review scope", unit.id),
            ));
        }
        let brief = super::super::unit_brief(store, &unit.id)?;
        let current = tree_for(repo, &brief.scope)?;
        let rows = super::super::evidence(store, &unit.id)?;
        let latest_review = rows.iter().rev().find(|r| r.kind == "review");
        let reviewed = latest_review.is_some_and(|review| {
            review.exit_code == 0 && same_tree(&current, &review.commit)
        });
        if !reviewed
            || super::super::derive_unit_state(store, &unit.id, &rows, super::super::needs_accept(store, &unit.id)?)
                != "verified"
        {
            return Err(Failure::new(
                "integration_gate",
                format!(
                    "unit {} needs a passing independent review for {current}",
                    unit.id
                ),
            ));
        }
    }
    Ok(())
}

fn check_ci_observations(store: &Path, candidate: &str) -> Res<()> {
    let rows = load_rows(&store.join("evidence/ci.jsonl"))?;
    for platform in RELEASE_PLATFORMS {
        let mut unknown_exit = false;
        for row in rows.iter().rev().filter(|row| {
            row["platform"] == platform
                && row["tree"]
                    .as_str()
                    .is_some_and(|t| same_tree(candidate, t))
        }) {
            match row["exit"].as_i64() {
                Some(0) => {}
                Some(_) => {
                    return Err(Failure::new(
                        "gate_red",
                        format!(
                            "CI failure for {candidate} on {platform} (run {}) blocks integration",
                            row["run_id"].as_str().unwrap_or("unknown")
                        ),
                    ));
                }
                None => unknown_exit = true,
            }
        }
        if unknown_exit {
            return Err(Failure::new(
                "integration_gate",
                format!("invalid CI exit for {candidate} on {platform}"),
            ));
        }
    }
    Ok(())
}

fn check_regression_blockers(store: &Path, candidate: &str) -> Res<()> {
    for row in load_rows(&store.join("evidence/regression.jsonl"))? {
        let matches = row["head_tree"]
            .as_str()
            .is_some_and(|t| same_tree(candidate, t));
        if matches
            && (row["classification"] == "base_failure"
                || row["head_exit"].as_i64().is_some_and(|c| c != 0)
                || row["base_exit"].as_i64().is_some_and(|c| c != 0))
        {
            return Err(Failure::new(
                "not_done",
                format!(
                    "regression lane recorded {} for {candidate}; base failures still block done",
                    row["classification"].as_str().unwrap_or("failure")
                ),
            ));
        }
    }
    Ok(())
}

fn integration_tree(repo: &Path, tree: &str) -> Res<String> {
    let candidate = tree_for(repo, &[".".into()])?;
    if !same_tree(&candidate, tree) {
        return Err(Failure::new(
            "integration_gate",
            "candidate differs from the worktree",
        ));
    }
    Ok(candidate)
}

pub fn integration_gate(store: &Path, repo: &Path, tree: &str) -> Res<()> {
    let candidate = integration_tree(repo, tree)?;
    integration_passes(store, repo, &candidate, &records(store)?, true)?;
    Ok(())
}

pub(crate) fn require_integration_suite(store: &Path, repo: &Path, tree: &str) -> Res<()> {
    let candidate = integration_tree(repo, tree)?;
    check_ci_observations(store, &candidate)?;
    require_passes(&records(store)?, repo, &candidate)?;
    Ok(())
}

fn integration_passes<'a>(
    store: &Path,
    repo: &Path,
    candidate: &str,
    rows: &'a [FullTestRecord],
    candidate_review_required: bool,
) -> Res<Vec<&'a FullTestRecord>> {
    check_ci_observations(store, candidate)?;
    let passes = require_passes(rows, repo, candidate)?;
    check_candidate_verdict(store, candidate, candidate_review_required)?;
    check_unit_verdicts(store, repo)?;
    if let Some(failure) = super::super::evidence::full_evidence(store)?
        .into_iter()
        .filter(|r| {
            r.kind == "full"
                && r.exit_code != 0
                && (r.commit.is_empty() || same_tree(&r.commit, candidate))
        })
        .map(|r| r.ts)
        .max()
    {
        require_newer_passes(&passes, &failure, "a failed full test")?;
    }
    Ok(passes)
}

fn require_newer_passes(passes: &[&FullTestRecord], after: &str, event: &str) -> Res<()> {
    for row in passes {
        if !row.ts.as_deref().is_some_and(|ts| ts > after) {
            return Err(Failure::new(
                "not_done",
                format!("{} full test must be newer than {event} ({after})", row.platform),
            ));
        }
    }
    Ok(())
}

pub fn done_gate(store: &Path, repo: &Path) -> Res<()> {
    let candidate = tree_for(repo, &[".".into()])?;
    let rows = records(store)?;
    let passes = integration_passes(store, repo, &candidate, &rows, false)?;
    if store.join("units.tsv").try_exists().map_err(io)? {
        let mut latest = None;
        for unit in super::super::read_units(store)? {
            let rows = super::super::evidence(store, &unit.id)?;
            latest = latest.max(rows.into_iter().map(|r| r.ts).max());
        }
        if let Some(ts) = latest {
            require_newer_passes(&passes, &ts, "unit evidence")?;
        }
    }
    check_regression_blockers(store, &candidate)?;
    super::gates::check_active_breaks(store, repo)?;
    let registry: Value =
        serde_json::from_slice(&fs::read(repo.join("engine/registry/gates.json")).map_err(io)?)
            .map_err(invalid)?;
    let entries = registry["entries"]
        .as_array()
        .ok_or_else(|| invalid("missing registry entries"))?;
    for entry in entries
        .iter()
        .filter(|entry| entry["kind"] == "gate" && entry["value"]["release"] == true)
    {
        let id = entry["id"]
            .as_str()
            .ok_or_else(|| invalid("release gate without ID"))?;
        let platform = match &entry["value"]["platform"] {
            Value::Null => None,
            Value::String(p) if PLATFORMS.contains(&p.as_str()) => Some(p.as_str()),
            other => {
                return Err(Failure::new(
                    "not_done",
                    format!("invalid platform {other} for release gate: {id}"),
                ))
            }
        };
        if platform.is_some_and(|platform| !RELEASE_PLATFORMS.contains(&platform)) {
            continue;
        }
        if entry["value"]["ignored"] == true
            || entry["value"]["waived"] == true
            || !passes
                .iter()
                .filter(|row| platform.is_none_or(|p| p == row.platform))
                .all(|row| row.release_gates.iter().any(|gate| gate == id))
        {
            return Err(Failure::new(
                "not_done",
                format!("unverified release gate: {id}"),
            ));
        }
    }
    Ok(())
}
