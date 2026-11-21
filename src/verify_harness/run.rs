use crate::base::verify::{ProofBinding, Surface};
use super::{
    artifact, error, git, git_oid, hash, io, portable, project, project_and_store, proof_for_reuse,
    read_json, run_dir, store_lock, write_json, DriverExit, Execution, Harness, PROOF,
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
pub(super) const ADAPTER_STAGES: [&str; 7] = [
    "bring_up",
    "drive_ui",
    "drive_feature",
    "inspect_state",
    "screenshot",
    "record",
    "cleanup",
];

pub(crate) fn setup_available(project: &Path) -> Res<bool> {
    let root = fs::canonicalize(project).map_err(io)?;
    let declaration = project::declaration(&root)?;
    Ok(project::locate(&root)?.is_some()
        || declaration.is_some_and(|spec| spec.offers_generation()))
}

pub struct UnitProof<'a> {
    pub unit: &'a str,
    pub binding: &'a dyn Fn() -> Res<ProofBinding>,
    pub surface: Option<Surface>,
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

pub(super) fn matches_workspace(repo: &Path, record: &Value) -> Res<bool> {
    let current = Candidate::read(repo, None)?;
    Ok(record["tree"] == current.tree && record["workspace"] == current.workspace)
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

fn retained_path<'a>(proof: &'a Value, key: &str, family: &str) -> Res<&'a str> {
    proof[key]
        .as_str()
        .filter(|name| {
            name.strip_prefix("verify/")
                .and_then(|path| path.split_once('/'))
                .is_some_and(|(directory, _)| directory == family)
        })
        .ok_or_else(|| {
            error(
                "verify_record",
                format!("passing proof has no retained {key}"),
            )
        })
}

fn observed_journey(store: &Path, path: &str) -> Res<Value> {
    let bytes = artifact(store, path)?;
    let observation: Value = serde_json::from_slice(&bytes).map_err(|err| {
        error(
            "verify_record",
            format!("invalid journey observation: {err}"),
        )
    })?;
    let end_state = nonblank(&observation["end_state"])
        .ok_or_else(|| error("verify_record", "journey observation has no end state"))?;
    let writes = observation["writes"].as_bool().ok_or_else(|| {
        error(
            "verify_record",
            "journey observation does not report writes",
        )
    })?;
    let effects = &observation["side_effects"];
    if writes
        && (effects["checked"] != true
            || ["store_diff", "file_diff"]
                .iter()
                .all(|key| nonblank(&effects[*key]).is_none()))
    {
        return Err(error(
            "verify_record",
            "writing journey has no checked side effects",
        ));
    }
    Ok(json!({
        "end_state":end_state, "writes":writes, "side_effects":effects,
        "journey_stdout":path, "journey_sha256":hash(&bytes),
    }))
}

fn nonblank(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.trim().is_empty())
}

pub(super) fn retained(record: &Value, store: &Path) -> Res<()> {
    let proof = &record["e04_proof"];
    if record["v"] != 1 || !matches!(proof["status"].as_str(), Some("PASS" | "FAIL" | "NOT_RUN")) {
        return Err(error("verify_record", "invalid verification proof record"));
    }
    if proof["status"] == "PASS" {
        retained_checks(proof, store, &STAGES, "runs")?;
        if record["unit"].is_string() || record["strict_journey"] == true {
            let observed =
                observed_journey(store, retained_path(proof, "journey_stdout", "runs")?)?;
            if proof["kind"] != "journey"
                || nonblank(&proof["feature"]).is_none()
                || observed
                    .as_object()
                    .is_none_or(|fields| fields.iter().any(|(key, value)| proof[key] != *value))
            {
                return Err(error(
                    "verify_record",
                    "passing proof no longer matches its journey",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn adapter_passed(record: &Value, store: &Path) -> Res<bool> {
    let adapter = &record["repro_adapter"];
    if record["e04_proof"]["status"] != "PASS" || adapter["status"] != "PASS" {
        return Ok(false);
    }
    match retained_checks(adapter, store, &ADAPTER_STAGES, "adapter") {
        Ok(()) => Ok(true),
        Err(err) if super::invalid_retained_proof(&err) => Ok(false),
        Err(err) => Err(err),
    }
}

fn retained_checks(proof: &Value, store: &Path, stages: &[&str], family: &str) -> Res<()> {
    let path = retained_path(proof, "artifact", family)?;
    let checks = proof["checks"]
        .as_array()
        .ok_or_else(|| error("verify_record", "passing proof has no check records"))?;
    if !checks
        .iter()
        .map(|check| check["check"].as_str())
        .eq(stages.iter().copied().map(Some))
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
    Ok(())
}

fn not_run(check: &str, missing_tool: &str, reason: &str) -> Value {
    json!({"check": check, "status": "NOT_RUN", "missing_tool": missing_tool, "reason": reason})
}

pub(super) fn prerequisites(spec: &project::Spec) -> Vec<Value> {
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
    if stage == "cleanup" && check["status"] != "PASS" {
        execution.control.cleanup_failed()?;
    }
    Ok(check)
}

pub(crate) fn cleanup_interrupted(
    store: &Path,
    repo: &Path,
    dir: &Path,
    feature: &str,
    argv: &[String],
    execution: &Execution<'_, impl Sized>,
) -> Res<()> {
    let _lock = store_lock(store, "harness.lock")?;
    let verify = store.join("verify");
    let parent = dir.parent();
    if (parent != Some(verify.join("runs").as_path())
        && parent != Some(verify.join("adapter").as_path()))
        || fs::canonicalize(dir).map_err(io)? != dir
    {
        return Err(error(
            "verify_scope",
            "interrupted verification directory is invalid",
        ));
    }
    super::argv_ok(argv)?;
    let _lease = (execution.lease)(dir)?;
    let check = run_stage(repo, dir, feature, "cleanup", argv, execution)?;
    if check["status"] != "PASS" {
        return Err(error(
            "verify_driver",
            format!("interrupted verification Cleanup: {check}"),
        ));
    }
    Ok(())
}

fn collect_evidence(store: &Path, dir: &Path, spec: &project::Spec, journey: bool) -> Res<Value> {
    let relative = |path: &Path| portable(path.strip_prefix(store).map_err(io)?);
    let mut evidence = if journey {
        observed_journey(store, &relative(&dir.join("evidence.stdout"))?)?
    } else {
        json!({})
    };
    evidence["artifact"] = json!(relative(&dir.join(&spec.artifact))?);
    evidence["sha256"] = json!(hash(&artifact(dir, &spec.artifact)?));
    Ok(evidence)
}

enum Replay {
    Harness { journey: bool },
    Adapter,
}

fn replay(
    store: &Path,
    repo: &Path,
    spec: &project::Spec,
    feature: &str,
    mode: Replay,
    execution: &Execution<'_, impl Sized>,
) -> Res<(Vec<Value>, Value)> {
    let (stages, commands, evidence_stage, journey, family) = match mode {
        Replay::Harness { journey } => (&STAGES[..], &spec.commands, "evidence", journey, "runs"),
        Replay::Adapter => (
            &ADAPTER_STAGES[..],
            &spec.adapter,
            "record",
            false,
            "adapter",
        ),
    };
    let dir = run_dir(store, family)?;
    let _lease = (execution.lease)(&dir)?;
    execution.control.begin_replay(repo, &dir, feature, &commands["cleanup"])?;
    let mut checks = Vec::new();
    let mut blocked = false;
    let mut before_cleanup = None;
    let mut local_error = None;
    for &stage in stages {
        if stage != "cleanup" && blocked {
            checks.push(not_run(
                stage,
                &commands[stage][0],
                "earlier check did not pass",
            ));
            continue;
        }
        let cleanup;
        let execution = if let Some(control) = execution
            .control
            .cleanup_control()
            .filter(|_| stage == "cleanup")
        {
            cleanup = Execution {
                control,
                ..*execution
            };
            &cleanup
        } else {
            execution
        };
        match run_stage(repo, &dir, feature, stage, &commands[stage], execution) {
            Ok(check) => {
                blocked |= check["status"] != "PASS";
                checks.push(check);
            }
            Err(err) => {
                blocked = true;
                local_error.get_or_insert(err);
            }
        }
        if stage == evidence_stage && !blocked {
            match collect_evidence(store, &dir, spec, journey) {
                Ok(evidence) => before_cleanup = Some(evidence),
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
        match collect_evidence(store, &dir, spec, journey) {
            Ok(after) if after == before => after,
            other => {
                checks.push(json!({"check":"artifact","status":"FAIL",
                    "reason":"evidence did not survive cleanup",
                    "detail":other.err().map(|error| error.to_string())}));
                json!({})
            }
        }
    } else {
        json!({})
    };
    Ok((checks, proof))
}

fn check_status(checks: &[Value]) -> &'static str {
    if checks.iter().any(|check| check["status"] == "FAIL") {
        "FAIL"
    } else if checks.iter().any(|check| check["status"] == "NOT_RUN") {
        "NOT_RUN"
    } else {
        "PASS"
    }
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
    strict_journey: bool,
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
    let harmless_feature = spec.as_ref().and_then(|spec| {
        spec.harmless_feature.as_deref().filter(|feature| {
            unit.is_none()
                && spec.features.contains_key(*feature)
                && ADAPTER_STAGES
                    .iter()
                    .all(|stage| spec.adapter.contains_key(*stage))
        })
    });
    let mut row = json!({
        "v": 1, "unit": unit_id, "feature": feature, "tree": candidate.tree,
        "attempt_id": candidate.attempt, "workspace": candidate.workspace,
        "harness": harness_id, "project": project_id, "driver_sha256": driver_id,
    });
    if strict_journey {
        row["strict_journey"] = json!(true);
    }
    let mut proof = json!({});
    let surface = unit.as_ref().and_then(|target| target.surface);
    if let Some(surface) = surface {
        row["required_surface"] = json!(surface.as_str());
        row["driver_surface"] = json!(spec.as_ref().map(|spec| &spec.surface));
    }
    let checks = match spec.as_ref() {
        Some(spec) if surface.is_none_or(|surface| spec.surface == surface.as_str()) => {
            if let Some(harness) = harness.as_ref() {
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
                    if let Some(old) = proof_for_reuse(store)? {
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
                            && (!strict_journey || old["strict_journey"] == true)
                            && (harmless_feature.is_none() || adapter_passed(&old, store)?)
                        {
                            execution.control.publish(&old, &mut || Ok(()))?;
                            return Ok(old);
                        }
                    }
                }
                let (checks, evidence) = replay(
                    store,
                    repo,
                    spec,
                    feature,
                    Replay::Harness {
                        journey: strict_journey || unit.is_some(),
                    },
                    execution,
                )?;
                proof = evidence;
                checks
            } else {
                vec![not_run(
                    "journey",
                    "requested feature driver",
                    "missing check",
                )]
            }
        }
        _ => {
            let tool = surface.map_or_else(
                || "surface driver".into(),
                |surface| format!("{} surface driver", surface.as_str()),
            );
            vec![not_run("journey", &tool, "missing check")]
        }
    };
    let limits: Vec<_> = checks
        .iter()
        .filter(|check| check["status"] == "NOT_RUN")
        .map(|check| {
            let mut limit = check.clone();
            if check["reason"] == "missing check" {
                limit["stage"] = check["check"].clone();
                limit["check"] = json!("journey");
            }
            limit
        })
        .collect();
    let status = check_status(&checks);
    if status == "PASS" {
        if let Some((spec, feature)) = spec.as_ref().zip(harmless_feature) {
            let (checks, mut adapter) =
                replay(store, repo, spec, feature, Replay::Adapter, execution)?;
            adapter["status"] = json!(check_status(&checks));
            adapter["feature"] = json!(feature);
            adapter["checks"] = json!(checks);
            row["repro_adapter"] = adapter;
        }
    }
    proof["kind"] = json!("journey");
    proof["status"] = json!(status);
    proof["feature"] = json!(feature);
    if let Some(surface) = surface {
        proof["required_surface"] = json!(surface.as_str());
        proof["driver_surface"] = row["driver_surface"].clone();
    }
    proof["checks"] = json!(checks);
    row["e04_proof"] = proof;
    row["e05_limits"] = json!({"status":"PASS","not_run":limits});
    if candidate != Candidate::read(repo, unit.as_ref())? {
        return Err(error(
            "verify_stale",
            "candidate changed during verification",
        ));
    }
    retained(&row, store)?;
    if row["repro_adapter"]["status"] == "PASS" {
        retained_checks(&row["repro_adapter"], store, &ADAPTER_STAGES, "adapter")?;
    }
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
    record(
        &store, &repo, unit, feature, harness, spec, false, execution,
    )
}

pub fn setup(
    store: &Path,
    project: &Path,
    template: Option<&[u8]>,
    execution: &Execution<'_, impl Sized>,
) -> Res<Option<Value>> {
    setup_with_policy(store, project, template, false, execution)
}

pub(crate) fn setup_with_policy(
    store: &Path,
    project: &Path,
    template: Option<&[u8]>,
    strict_journey: bool,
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
    record(
        &store,
        &repo,
        None,
        None,
        harness,
        spec,
        strict_journey,
        execution,
    )
    .map(Some)
}

pub(crate) fn unit_proof(store: &Path, unit: &str, binding: &ProofBinding) -> Res<Option<Value>> {
    base::require_slug("unit", unit)?;
    validate_binding(binding)?;
    let Some(record) = read_json(&unit_record(store, unit))? else {
        return Ok(None);
    };
    if record["unit"] != unit || record["tree"] != binding.tree || record["attempt_id"] != binding.attempt {
        return Ok(None);
    }
    retained(&record, store)?;
    Ok(Some(record))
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
