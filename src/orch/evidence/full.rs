use super::{append_row, invalid, io, load_rows, parse_portable, toolchain, tree_for};
use crate::base::{self, Failure, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

const CT: &str = "cargo test --locked --offline --no-fail-fast";
const PLATFORMS: [&str; 2] = ["windows", "linux"];

#[derive(Deserialize)]
struct Registry {
    version: u32,
    ci_suites: Vec<String>,
}

#[derive(Deserialize)]
struct FullRow {
    tree: String,
    platform: String,
    toolchain: String,
    command: String,
    exit: i32,
    provenance: String,
    #[serde(default)]
    release_gates: Vec<String>,
}

fn suites(repo: &Path, platform: &str) -> Vec<String> {
    let mut suites = vec![
        "python tools/render_readme_workflow.py --check".into(),
        "python -m unittest discover -s tests -p test_readme_workflow_assets.py".into(),
        "python -m unittest discover -s tests -p test_package_release.py".into(),
        "cargo build --locked --offline".into(),
        "cargo run --locked --offline -- --version".into(),
        CT.into(),
        format!("{CT} --features app --lib desktop::"),
    ];
    let smoke = format!("{CT} --manifest-path tests/desktop-smoke/Cargo.toml -j 1");
    if platform == "windows" {
        suites.push(smoke.clone());
    } else if let Ok(entries) = fs::read_dir(repo.join("tests/desktop-smoke/tests")) {
        let mut targets: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let stem = path.file_stem()?.to_str()?;
                (path.extension()?.to_str()? == "rs"
                    && !["isolation", "png_capture", "png_gates", "perf_run"].contains(&stem))
                .then(|| stem.to_owned())
            })
            .collect();
        targets.sort();
        suites.extend(
            targets
                .into_iter()
                .map(|name| format!("{smoke} --test {name}")),
        );
    }
    for tool in ["ab", "bench", "arch", "pstack", "investigate"] {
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
    }
    suites
}

fn normalized(step: &[String]) -> Vec<&str> {
    step.iter()
        .map(String::as_str)
        .filter(|word| *word != "--offline")
        .collect()
}

fn validate_coverage(store: &Path, repo: &Path, suites: &[String]) -> Res<()> {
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
    for suite in registry.ci_suites {
        let candidate = parse_portable(&suite)?;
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
    if !PLATFORMS.contains(&platform) {
        return Err(invalid("platform must be windows or linux"));
    }
    let suites = suites(repo, platform);
    validate_coverage(store, repo, &suites)?;
    let tree = tree_for(repo, &[".".into()])?;
    let command = suites.join(" && ");
    let remote = platform == "linux" && cfg!(windows);
    if platform != std::env::consts::OS && !remote {
        return Err(Failure::new(
            "platform_unavailable",
            format!("{platform} runner is unavailable"),
        ));
    }
    let toolchain = if remote {
        let result =
            crate::linux::run_validation(repo, "rustc -V && cargo -V", Duration::from_secs(30))?;
        if result.exit_code != 0 || result.output.trim().is_empty() {
            return Err(Failure::new(
                "platform_unavailable",
                "Linux Rust toolchain is unavailable",
            ));
        }
        result.output.trim().to_owned()
    } else {
        toolchain(repo)?
    };
    super::check_build_space()?;
    let result = if remote {
        crate::linux::run_validation(repo, &command, Duration::from_secs(1800))?
    } else {
        let home = super::super::evidence::scratch_dir(store, &["fulltest", &base::unique()]);
        let (env, _) = super::isolated_env(&home, repo)?;
        let result = super::run_portable(
            &parse_portable(&command)?,
            repo,
            Duration::from_secs(1800),
            &env,
        );
        let _ = fs::remove_dir_all(&home);
        result?
    };
    let _lock = super::acquire(&store.join("evidence/full-commit.lock"))?;
    if tree_for(repo, &[".".into()])? != tree {
        return Err(Failure::new(
            "stale_validation",
            "candidate tree changed during FULL TEST",
        ));
    }
    let exit = if result.timed_out && result.exit_code == 0 {
        124
    } else {
        result.exit_code
    };
    let hash = super::digest(result.output.as_bytes());
    let path = store.join("evidence/full-logs").join(&hash);
    fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
    base::atomic_write(&path, result.output.as_bytes()).map_err(io)?;
    let row = json!({"tree": tree, "platform": platform, "toolchain": toolchain, "command": command,
        "exit": exit, "provenance": "local", "log_sha256": hash });
    append_row(&store.join("evidence/full.jsonl"), &row)?;
    if exit != 0 {
        return Err(Failure::new(
            "fulltest_failed",
            format!("{platform} suite exited {exit}; see {}", path.display()),
        ));
    }
    Ok(row)
}

fn records(store: &Path) -> Res<Vec<FullRow>> {
    load_rows(&store.join("evidence/full.jsonl"))?
        .into_iter()
        .map(|row| serde_json::from_value(row).map_err(invalid))
        .collect()
}

fn require_passes<'a>(rows: &'a [FullRow], tree: &str) -> Res<Vec<&'a FullRow>> {
    PLATFORMS
        .into_iter()
        .map(|platform| {
            rows.iter()
                .rfind(|row| row.tree == tree && row.platform == platform)
                .filter(|row| {
                    row.exit == 0
                        && row.provenance == "local"
                        && !row.command.trim().is_empty()
                        && !row.toolchain.trim().is_empty()
                })
                .ok_or_else(|| {
                    Failure::new(
                        "integration_gate",
                        format!("missing passing {platform} full test for {tree}"),
                    )
                })
        })
        .collect()
}

pub fn integration_gate(store: &Path, repo: &Path, tree: &str) -> Res<()> {
    let candidate = tree_for(repo, &[".".into()])?;
    if candidate != tree && candidate.strip_prefix("tree:") != Some(tree) {
        return Err(Failure::new(
            "integration_gate",
            "candidate differs from the worktree",
        ));
    }
    require_passes(&records(store)?, &candidate)?;
    if super::super::evidence::full_evidence(store)?
        .last()
        .is_some_and(|row| row.commit == candidate && row.exit_code != 0)
    {
        return Err(Failure::new(
            "integration_gate",
            "latest external or legacy full test is red",
        ));
    }
    Ok(())
}

pub fn done_gate(store: &Path, repo: &Path) -> Res<()> {
    let candidate = tree_for(repo, &[".".into()])?;
    integration_gate(store, repo, &candidate)?;
    let rows = records(store)?;
    let passes = require_passes(&rows, &candidate)?;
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
        let platform = entry["value"]["platform"].as_str();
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
