use super::{append_row, invalid, io, load_rows, parse_portable, tree_for, LinuxRunner};
use crate::base::{self, proc::ShellRun, Failure, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::Path, process::Stdio, sync::OnceLock, time::Duration};

const CT: &str = "cargo test --locked --offline --no-fail-fast";
const PLATFORMS: [&str; 2] = ["windows", "linux"];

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
    let script = "scratch=$(mktemp -d) || exit 125; trap 'rm -rf -- \"$scratch\"' EXIT; export AXIOM_HOME=\"$scratch\" TMPDIR=\"$scratch\"; sh -c \"$1\"";
    let child = base::proc::cmd("wsl.exe")
        .arg("--cd")
        .arg(repo)
        .args(["-e", "sh", "-c", script, "axiom-fulltest", text])
        .current_dir(repo)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            Failure::new(
                "platform_unavailable",
                format!("could not start Linux runner: {e}"),
            )
        })?;
    let run = base::proc::capture(child, timeout)?;
    let mut bytes = run.stdout;
    bytes.extend(run.stderr);
    Ok(ShellRun {
        exit_code: run.exit_code,
        output: String::from_utf8_lossy(&bytes).replace('\0', ""),
        timed_out: run.timed_out,
    })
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

fn suites(repo: &Path) -> Vec<String> {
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
    if repo.join("tests/engine_integration.rs").is_file()
        && repo.join("tests/pstack_drift.rs").is_file()
    {
        suites.push(format!("{CT} --test pstack_drift -- --ignored real_tree_"));
    }
    if ["formal_models", "formal_verify", "statechart"]
        .into_iter()
        .all(|target| repo.join(format!("tests/{target}.rs")).is_file())
    {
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

fn validate_coverage(store: &Path, repo: &Path, platform: &str, suites: &[String]) -> Res<()> {
    let registry: Registry =
        serde_json::from_slice(&fs::read(repo.join("engine/registry/gates.json")).map_err(io)?)
            .map_err(invalid)?;
    if registry.version != 1 || registry.ci_suites.is_empty() {
        return Err(invalid("unsupported or empty CI gate registry"));
    }
    let map = fs::read_to_string(store.join("modules.md")).map_err(io)?;
    let full = super::super::parse_map(&map)
        .map_err(invalid)?
        .full_test
        .ok_or_else(|| invalid("missing FULL TEST command"))?;
    let declared = parse_portable(&full)?;
    let planned = suites
        .iter()
        .map(|cmd| parse_portable(cmd))
        .collect::<Res<Vec<_>>>()?;
    for entry in registry.ci_suites {
        let Some(suite) = entry.command_for(platform) else {
            continue;
        };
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
        return run_fulltest(store, repo, platform, &default_linux_validation);
    }
    if platform != std::env::consts::OS {
        return run_fulltest(store, repo, platform, &|_, _, _| {
            Err(Failure::new(
                "platform_unavailable",
                format!("{platform} runner is unavailable"),
            ))
        });
    }
    let home = super::super::evidence::scratch_dir(store, &["fulltest", &base::unique()]);
    let (env, _) = super::isolated_env(&home, repo)?;
    let result = run_fulltest(store, repo, platform, &|dir, text, timeout| {
        super::run_portable_text(text, dir, timeout, &env)
    });
    let _ = fs::remove_dir_all(home);
    result
}

pub fn fulltest_with_linux_runner(
    store: &Path,
    repo: &Path,
    platform: Option<&str>,
    linux_runner: &dyn Fn(&Path, &str, Duration) -> Res<ShellRun>,
) -> Res<Value> {
    let platform = platform.unwrap_or(std::env::consts::OS);
    if platform == "linux" {
        run_fulltest(store, repo, platform, linux_runner)
    } else {
        fulltest(store, repo, Some(platform))
    }
}

fn run_fulltest(
    store: &Path,
    repo: &Path,
    platform: &str,
    run: &dyn Fn(&Path, &str, Duration) -> Res<ShellRun>,
) -> Res<Value> {
    if !PLATFORMS.contains(&platform) {
        return Err(invalid("platform must be windows or linux"));
    }
    let suites = suites(repo);
    let tree = tree_for(repo, &[".".into()])?;
    let mut row = json!({"tree": tree, "platform": platform, "toolchain": null,
        "command": suites.join(" && "), "status": "missing", "provenance": "local"});
    let mut log = String::new();
    let outcome = (|| {
        validate_coverage(store, repo, platform, &suites)?;
        let version = run(repo, "rustc -V && cargo -V", Duration::from_secs(30))?;
        if version.timed_out || version.exit_code != 0 || version.output.trim().is_empty() {
            return Err(Failure::new(
                "platform_unavailable",
                format!(
                    "{platform} Rust toolchain is unavailable: {}",
                    version.output.trim()
                ),
            ));
        }
        row["toolchain"] = json!(version.output.trim());
        for step in &suites {
            row["failed_step"] = json!(step);
            super::check_build_space()?;
            let result = run(repo, step, Duration::from_secs(1800))?;
            log.push_str(&format!("$ {step}\n{}\n", result.output));
            if result.timed_out || result.exit_code != 0 {
                let exit = if result.timed_out && result.exit_code == 0 {
                    124
                } else {
                    result.exit_code
                };
                let cause = if result.timed_out { "deadline" } else { "exit" };
                row["exit"] = json!(exit);
                row["status"] = json!("fail");
                row["cause"] = json!(cause);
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
    outcome.map(|()| row).map_err(|error| {
        Failure::new(
            &error.kind,
            format!("{}; see {}", error.message, path.display()),
        )
    })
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
    PLATFORMS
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

fn check_candidate_verdict(store: &Path, candidate: &str) -> Res<()> {
    let path = store.join("evidence/candidate-verdict.json");
    let text = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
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
    Ok(())
}

fn check_unit_verdicts(store: &Path, repo: &Path) -> Res<()> {
    if !store.join("units.tsv").is_file() {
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
        let current = super::super::snapshot(repo, &brief.scope);
        let rows = super::super::evidence(store, &unit.id)?;
        let latest_review = rows.iter().rev().find(|r| r.kind == "review");
        let reviewed = latest_review.is_some_and(|review| {
            review.exit_code == 0 && !current.is_empty() && same_tree(&current, &review.commit)
        });
        if !reviewed
            || super::super::derive_state(&rows, super::super::needs_accept(store, &unit.id)?)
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
    for platform in PLATFORMS {
        if let Some(failure) = rows.iter().rfind(|row| {
            row["exit"] != 0
                && row["platform"] == platform
                && row["tree"]
                    .as_str()
                    .is_some_and(|t| same_tree(candidate, t))
        }) {
            return Err(Failure::new(
                "integration_gate",
                format!(
                    "CI failure for {candidate} on {platform} (run {}) blocks integration",
                    failure["run_id"].as_str().unwrap_or("unknown")
                ),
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

pub fn integration_gate(store: &Path, repo: &Path, tree: &str) -> Res<()> {
    let candidate = tree_for(repo, &[".".into()])?;
    if !same_tree(&candidate, tree) {
        return Err(Failure::new(
            "integration_gate",
            "candidate differs from the worktree",
        ));
    }
    integration_passes(store, repo, &candidate, &records(store)?)?;
    Ok(())
}

fn integration_passes<'a>(
    store: &Path,
    repo: &Path,
    candidate: &str,
    rows: &'a [FullTestRecord],
) -> Res<Vec<&'a FullTestRecord>> {
    let passes = require_passes(rows, repo, candidate)?;
    check_candidate_verdict(store, candidate)?;
    check_unit_verdicts(store, repo)?;
    check_ci_observations(store, candidate)?;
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
    let passes = integration_passes(store, repo, &candidate, &rows)?;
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
