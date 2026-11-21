use super::{
    artifact, error, git, git_oid, hash, io, portable, project, project_and_store, read_json,
    run_dir, store_lock, write_json, DriverExit, Execution, Harness,
};
use crate::base::{self, proc, Res};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
};

const STAGES: [&str; 5] = ["launch", "doctor", "drive", "evidence", "cleanup"];
const PROOF: &str = "verify/proof.json";

pub(crate) fn setup_available(project: &Path) -> Res<bool> {
    let root = fs::canonicalize(project).map_err(io)?;
    let declaration = project::declaration(&root)?;
    Ok(project::locate(&root)?.is_some()
        || declaration.is_some_and(|spec| spec.offers_generation()))
}

#[derive(PartialEq, Eq)]
pub struct ProofBinding {
    pub tree: String,
    pub attempt: String,
}

pub struct UnitProof<'a> {
    pub unit: &'a str,
    pub binding: &'a dyn Fn() -> Res<ProofBinding>,
}

fn validate_binding(binding: &ProofBinding) -> Res<()> {
    if super::tree_id(&binding.tree) && !binding.attempt.trim().is_empty() {
        Ok(())
    } else {
        Err(error(
            "verify_record",
            "invalid verification tree or attempt",
        ))
    }
}

#[derive(PartialEq, Eq)]
struct Candidate {
    tree: String,
    workspace: String,
    attempt: Option<String>,
}

impl Candidate {
    fn read(repo: &Path, unit: Option<&UnitProof<'_>>) -> Res<Self> {
        let head = git_oid(repo, "HEAD^{tree}")?;
        let (tree, attempt) = match unit {
            Some(unit) => {
                base::require_slug("unit", unit.unit)?;
                let binding = (unit.binding)()?;
                validate_binding(&binding)?;
                (binding.tree, Some(binding.attempt))
            }
            None => (format!("tree:{head}"), None),
        };
        let changes = git(
            repo,
            &[
                "diff",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                "HEAD",
                "--",
            ],
        )?;
        let workspace = format!("{head}:{}:{}", hash(&changes), untracked_digest(repo)?);
        Ok(Self {
            tree,
            workspace,
            attempt,
        })
    }
}

fn untracked_digest(repo: &Path) -> Res<String> {
    let listed = git(
        repo,
        &["ls-files", "--others", "--exclude-standard", "-z", "--"],
    )?;
    let listed = String::from_utf8(listed).map_err(io)?;
    let mut workspace = Sha256::new();
    for name in listed.split('\0').filter(|name| !name.is_empty()) {
        let relative = Path::new(name);
        if !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err(error(
                "verify_scope",
                format!("invalid path from Git: {name:?}"),
            ));
        }
        let path = repo.join(relative);
        let kind = fs::symlink_metadata(&path).map_err(io)?.file_type();
        workspace.update(Sha256::digest(name.as_bytes()));
        if kind.is_symlink() {
            workspace.update([0]);
            workspace.update(Sha256::digest(
                fs::read_link(path)
                    .map_err(io)?
                    .as_os_str()
                    .as_encoded_bytes(),
            ));
        } else if kind.is_file() {
            workspace.update([1]);
            let mut file = fs::File::open(path).map_err(io)?;
            let mut digest = Sha256::new();
            let mut buffer = [0; 8192];
            loop {
                let count = file.read(&mut buffer).map_err(io)?;
                if count == 0 {
                    break;
                }
                digest.update(&buffer[..count]);
            }
            workspace.update(digest.finalize());
        } else {
            return Err(error(
                "verify_scope",
                format!("unsupported untracked file: {name:?}"),
            ));
        }
    }
    Ok(format!("{:x}", workspace.finalize()))
}

fn unit_record(store: &Path, unit: &str) -> PathBuf {
    store.join("verify").join(format!("unit-{unit}.json"))
}

fn retained(record: &Value, store: &Path) -> Res<()> {
    let proof = &record["e04_proof"];
    if record["v"] != 1 || !matches!(proof["status"].as_str(), Some("PASS" | "FAIL" | "NOT_RUN")) {
        return Err(error("verify_record", "invalid verification proof record"));
    }
    if proof["status"] == "PASS" {
        let path = proof["artifact"]
            .as_str()
            .filter(|name| name.starts_with("verify/runs/"))
            .ok_or_else(|| error("verify_record", "passing proof has no retained artifact"))?;
        let checks = proof["checks"]
            .as_array()
            .ok_or_else(|| error("verify_record", "passing proof has no check records"))?;
        if !checks
            .iter()
            .map(|check| check["check"].as_str())
            .eq(STAGES.map(Some))
            || checks
                .iter()
                .any(|check| check["status"] != "PASS" || check["exit"] != 0)
            || proof["sha256"] != hash(&artifact(store, path)?)
        {
            return Err(error(
                "verify_record",
                "passing proof no longer matches its checks or artifact",
            ));
        }
    }
    Ok(())
}

pub fn proof(store: &Path) -> Res<Option<Value>> {
    let record = read_json(&store.join(PROOF))?;
    if let Some(record) = &record {
        retained(record, store)?;
    }
    Ok(record)
}

fn not_run(check: &str, missing_tool: &str, reason: &str) -> Value {
    json!({"check": check, "status": "NOT_RUN", "missing_tool": missing_tool, "reason": reason})
}

fn prerequisites(spec: &project::Spec) -> Vec<Value> {
    let mut missing = STAGES
        .into_iter()
        .filter(|stage| !spec.commands.contains_key(*stage))
        .map(|stage| not_run(stage, stage, "missing check"))
        .collect::<Vec<_>>();
    if missing.is_empty() && spec.features.is_empty() {
        missing.push(not_run("drive", "feature map", "missing check"));
    }
    if missing.is_empty() && spec.artifact.is_empty() {
        missing.push(not_run("evidence", "declared artifact", "missing check"));
    }
    missing
}

fn run_stage(
    repo: &Path,
    dir: &Path,
    feature: &str,
    stage: &str,
    argv: &[String],
    execution: &Execution<'_, impl Sized>,
) -> Res<Value> {
    let stdout = fs::File::create(dir.join(format!("{stage}.stdout"))).map_err(io)?;
    let stderr = fs::File::create(dir.join(format!("{stage}.stderr"))).map_err(io)?;
    let mut command = proc::checked_cmd(&argv[0])?;
    command
        .current_dir(repo)
        .args(&argv[1..])
        .env("AXIOM_VERIFY_OUT", dir)
        .env("AXIOM_VERIFY_FEATURE", feature)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    let check = match execution.execute(&mut command)? {
        Ok(DriverExit::Exited(status)) => json!({
            "check": stage, "status": if status.success() { "PASS" } else { "FAIL" },
            "argv": argv, "exit": status.code()
        }),
        Ok(DriverExit::Timeout) => {
            json!({"check": stage, "status": "FAIL", "argv": argv, "reason": "timeout"})
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            not_run(stage, &argv[0], "missing check")
        }
        Err(err) => {
            json!({"check": stage, "status": "FAIL", "argv": argv, "reason": err.to_string()})
        }
    };
    Ok(check)
}

fn replay(
    store: &Path,
    repo: &Path,
    spec: &project::Spec,
    feature: &str,
    execution: &Execution<'_, impl Sized>,
) -> Res<(Vec<Value>, Option<(String, String)>)> {
    let dir = run_dir(store, "runs")?;
    let _lease = (execution.lease)(&dir)?;
    let mut checks = Vec::new();
    let mut blocked = false;
    let mut before_cleanup = None;
    let mut local_error = None;
    for stage in STAGES {
        if stage != "cleanup" && blocked {
            checks.push(not_run(
                stage,
                &spec.commands[stage][0],
                "earlier check did not pass",
            ));
            continue;
        }
        match run_stage(repo, &dir, feature, stage, &spec.commands[stage], execution) {
            Ok(check) => {
                blocked |= check["status"] != "PASS";
                checks.push(check);
            }
            Err(err) => {
                if err.kind == "setup_cancelled" {
                    return Err(err);
                }
                blocked = true;
                local_error.get_or_insert(err);
            }
        }
        if stage == "evidence" && !blocked {
            match artifact(&dir, &spec.artifact) {
                Ok(bytes) => before_cleanup = Some(hash(&bytes)),
                Err(err) => {
                    checks
                        .push(json!({"check":"artifact","status":"FAIL","reason":err.to_string()}));
                }
            }
        }
    }
    if let Some(error) = local_error {
        return Err(error);
    }
    let proof = if let Some(before) = before_cleanup {
        match artifact(&dir, &spec.artifact) {
            Ok(bytes) if hash(&bytes) == before => {
                let path = dir.join(&spec.artifact);
                Some((portable(path.strip_prefix(store).map_err(io)?)?, before))
            }
            other => {
                checks.push(json!({"check":"artifact","status":"FAIL",
                    "reason":"evidence did not survive cleanup",
                    "detail":other.err().map(|error| error.to_string())}));
                None
            }
        }
    } else {
        None
    };
    Ok((checks, proof))
}

fn checked_map(repo: &Path, harness: &Harness, spec: &project::Spec) -> Res<()> {
    if harness.dir == repo {
        return Ok(());
    }
    project::check_skill(repo, &harness.dir)?;
    if !project::root_path(repo, &harness.dir.join("features"))?
        .is_some_and(|p| p.starts_with(&harness.dir))
    {
        return Err(error(
            "verify_map",
            "features directory escapes the skill or is missing",
        ));
    }
    let issues = super::feature_map::lint(
        &harness.dir.join("features"),
        super::feature_map::MapProfile::Verify,
    );
    if !issues.is_empty() || !harness.features.iter().eq(spec.features.keys()) {
        return Err(error(
            "verify_map",
            format!("feature map and driver must agree: {issues:?}"),
        ));
    }
    Ok(())
}

fn record(
    store: &Path,
    repo: &Path,
    unit: Option<UnitProof<'_>>,
    requested_feature: Option<&str>,
    harness: Option<Harness>,
    spec: Option<project::Spec>,
    execution: &Execution<'_, impl Sized>,
) -> Res<Value> {
    let candidate = Candidate::read(repo, unit.as_ref())?;
    let unit_id = unit.as_ref().map(|target| target.unit);
    let target = harness.as_ref().map(|h| h.dir.as_path()).unwrap_or(repo);
    let harness_id = portable(target.strip_prefix(repo).map_err(io)?)?;
    let project_id = hash(repo.as_os_str().as_encoded_bytes());
    let driver_id = spec
        .as_ref()
        .map(|spec| serde_json::to_vec(spec).map(|v| hash(&v)))
        .transpose()
        .map_err(io)?;
    let feature =
        requested_feature.or_else(|| spec.as_ref()?.features.keys().next().map(String::as_str));
    let mut row = json!({
        "v": 1, "unit": unit_id, "feature": feature, "tree": candidate.tree,
        "attempt_id": candidate.attempt, "workspace": candidate.workspace,
        "harness": harness_id, "project": project_id, "driver_sha256": driver_id,
    });
    let mut artifact = None;
    let checks = match (harness.as_ref(), spec.as_ref()) {
        (_, None) => vec![not_run("journey", "surface driver", "missing check")],
        (harness, Some(spec)) => {
            if let Some(harness) = harness {
                if harness.dir != repo && !spec.features.is_empty() {
                    checked_map(repo, harness, spec)?;
                }
            }
            let missing = prerequisites(spec);
            if !missing.is_empty() {
                missing
            } else if let Some(feature) =
                feature.filter(|feature| spec.features.contains_key(*feature))
            {
                if unit.is_none() {
                    if let Some(old) = proof(store)? {
                        const KEYS: [&str; 6] = [
                            "tree",
                            "workspace",
                            "feature",
                            "project",
                            "harness",
                            "driver_sha256",
                        ];
                        if old["e04_proof"]["status"] == "PASS"
                            && KEYS.iter().all(|&key| old[key] == row[key])
                        {
                            execution.control.publish(&old, &mut || Ok(()))?;
                            return Ok(old);
                        }
                    }
                }
                let (checks, retained) = replay(store, repo, spec, feature, execution)?;
                artifact = retained;
                checks
            } else {
                vec![not_run(
                    "journey",
                    "requested feature driver",
                    "missing check",
                )]
            }
        }
    };
    let limits: Vec<_> = checks
        .iter()
        .filter(|check| check["status"] == "NOT_RUN")
        .collect();
    let status = if checks.iter().any(|check| check["status"] == "FAIL") {
        "FAIL"
    } else if !limits.is_empty() {
        "NOT_RUN"
    } else {
        "PASS"
    };
    row["e04_proof"] = json!({"kind":"harness","status":status,"feature":feature,"checks":checks});
    row["e05_limits"] = json!({"status":"PASS","not_run":limits});
    if let Some((path, digest)) = artifact {
        row["e04_proof"]["artifact"] = json!(path);
        row["e04_proof"]["sha256"] = json!(digest);
    }
    if candidate != Candidate::read(repo, unit.as_ref())? {
        return Err(error(
            "verify_stale",
            "candidate changed during verification",
        ));
    }
    retained(&row, store)?;
    let output = unit_id.map_or_else(|| store.join(PROOF), |unit| unit_record(store, unit));
    execution
        .control
        .publish(&row, &mut || write_json(&output, &row))?;
    Ok(row)
}

pub fn run(
    store: &Path,
    project: &Path,
    unit: Option<UnitProof<'_>>,
    feature: Option<&str>,
    execution: &Execution<'_, impl Sized>,
) -> Res<Value> {
    let (repo, store) = project_and_store(project, store)?;
    let _lock = store_lock(&store, "harness.lock")?;
    let harness = project::locate(&repo)?;
    let spec = project::spec(&repo, harness.as_ref())?;
    record(&store, &repo, unit, feature, harness, spec, execution)
}

pub fn setup(
    store: &Path,
    project: &Path,
    template: Option<&[u8]>,
    execution: &Execution<'_, impl Sized>,
) -> Res<Option<Value>> {
    let (repo, store) = project_and_store(project, store)?;
    let harness = project::locate(&repo)?;
    let declaration = project::declaration(&repo)?;
    if harness.is_none()
        && !declaration
            .as_ref()
            .is_some_and(project::Spec::offers_generation)
    {
        return Ok(None);
    }
    let _lock = store_lock(&store, "harness.lock")?;
    let mut harness = project::locate(&repo)?;
    let mut spec = project::spec(&repo, harness.as_ref())?;
    if harness.is_none() {
        if let Some(declaration) = declaration.filter(project::Spec::offers_generation) {
            if prerequisites(&declaration).is_empty() {
                let template = template
                    .filter(|bytes| !bytes.is_empty())
                    .ok_or_else(|| error("verify_driver", "missing shipped verification skill"))?;
                harness = Some(project::generate(&repo, &declaration, template)?);
                spec = project::spec(&repo, harness.as_ref())?;
            }
        }
    }
    record(&store, &repo, None, None, harness, spec, execution).map(Some)
}

/// The scaffold entry lacks an authoritative tree and attempt, so it fails closed.
pub fn smoke_ok(store: &Path, unit: &str) -> Res<()> {
    smoke_ok_for(store, unit, "", None)
}

pub fn smoke_ok_for(
    store: &Path,
    unit: &str,
    verdict_tree: &str,
    current: Option<&ProofBinding>,
) -> Res<()> {
    base::require_slug("unit", unit)?;
    if let Some(current) = current {
        validate_binding(current)?;
        let record = read_json(&unit_record(store, unit))?;
        if let Some(record) = record {
            retained(&record, store)?;
            if current.tree == verdict_tree
                && record["unit"] == unit
                && record["tree"] == current.tree
                && record["attempt_id"] == current.attempt
                && record["e04_proof"]["status"] == "PASS"
            {
                return Ok(());
            }
        }
    }
    Err(error(
        "missing_check",
        format!("{unit}: missing check from the surface driver on the current tree"),
    ))
}
