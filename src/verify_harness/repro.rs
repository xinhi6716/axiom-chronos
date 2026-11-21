use super::{
    argv_ok, artifact, artifact_path, commit, error, git, git_oid, hash, io, optional, portable,
    project, project_and_store, read_artifact, read_json, relative, resolved_path,
    run::{matches_workspace, ADAPTER_STAGES},
    run_dir, store_lock, tree_id, write_json, DriverExit, Execution,
};
use crate::base::{proc, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

const OBSERVATION_VERSION: u32 = 1;

pub fn repro_enabled(store: &Path, project: &Path) -> Res<()> {
    let (repo, store) = project_and_store(project, store)?;
    let harness = project::locate(&repo)?;
    let spec = project::spec(&repo, harness.as_ref())?;
    let missing: Vec<_> = ADAPTER_STAGES
        .into_iter()
        .filter(|key| {
            spec.as_ref()
                .is_none_or(|spec| !spec.adapter.contains_key(*key))
        })
        .collect();
    if !missing.is_empty() {
        return Err(error(
            "missing_check",
            format!("missing control adapter: {}", missing.join(", ")),
        ));
    }
    let spec = spec.expect("all capabilities require a spec");
    let fingerprint = hash(&serde_json::to_vec(&spec).map_err(io)?);
    let Some(feature) = spec.harmless_feature.as_deref() else {
        return Err(error(
            "missing_check",
            "declare a harmless entry point for the repro adapter",
        ));
    };
    if let Some(record) = super::proof_for_reuse(&store)? {
        if record["project"] == hash(repo.as_os_str().as_encoded_bytes())
            && record["driver_sha256"] == fingerprint
            && record["repro_adapter"]["feature"] == feature
            && super::run::adapter_passed(&record, &store)?
            && matches_workspace(&repo, &record)?
        {
            return Ok(());
        }
    }
    Err(error(
        "missing_check",
        "record a passing harmless check for this repro adapter",
    ))
}

#[derive(Debug, Deserialize, Serialize)]
struct Observation {
    tree: String,
    argv: Vec<String>,
    environment: String,
    exit: Option<i32>,
    output_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    artifact: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    symptom: Option<Symptom>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct Symptom {
    symptom_present: bool,
    end_state: String,
}

fn observation(row: &Observation) -> bool {
    tree_id(&row.tree)
        && argv_ok(&row.argv).is_ok()
        && !row.environment.trim().is_empty()
        && row.output_sha256.len() == 64
        && row.output_sha256.bytes().all(|b| b.is_ascii_hexdigit())
}

fn same_recipe(a: &Observation, b: &Observation) -> bool {
    a.argv == b.argv && a.environment == b.environment
}

fn retained_observation(store: &Path, run: &Observation) -> Res<(PathBuf, RecordedOutput)> {
    let path = run
        .artifact
        .as_deref()
        .ok_or_else(|| error("missing_repro", "repro observation has no retained output"))?;
    let path = artifact_path(store, path).map_err(|error| error_context(&error))?;
    let bytes = read_artifact(&path).map_err(|error| error_context(&error))?;
    let output: RecordedOutput = serde_json::from_slice(&bytes)
        .map_err(|err| error("missing_repro", format!("invalid retained output: {err}")))?;
    if hash(&bytes) != run.output_sha256 || output.exit != run.exit {
        return Err(error(
            "missing_repro",
            "retained output does not match the observed run",
        ));
    }
    Ok((path, output))
}

fn error_context(failure: &crate::base::Failure) -> crate::base::Failure {
    error(
        "missing_repro",
        format!("verification output: {}", failure.message),
    )
}

fn two_runs(store: &Path, value: &Value, tree: &str) -> Res<[Observation; 2]> {
    let pair: [Observation; 2] = serde_json::from_value(value.clone())
        .map_err(|err| error("missing_repro", err.to_string()))?;
    if pair
        .iter()
        .any(|run| !observation(run) || run.tree != tree || run.exit.is_none())
        || !same_recipe(&pair[0], &pair[1])
    {
        return Err(error(
            "missing_repro",
            "expected two runs using the same command, tree and environment",
        ));
    }
    if retained_observation(store, &pair[0])?.0 == retained_observation(store, &pair[1])?.0 {
        return Err(error(
            "missing_repro",
            "the two observations must retain separate outputs",
        ));
    }
    Ok(pair)
}

fn field<'a>(value: &'a Value, name: &str, kind: &str) -> Res<&'a str> {
    value[name]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| error(kind, format!("missing {name}")))
}

pub fn repro_gate(store: &Path, record: &Value) -> Res<Value> {
    if !record["existing_fix"].is_null() {
        let fix = &record["existing_fix"];
        return Ok(
            json!({"mode": "verify", "base": field(fix, "base", "missing_repro")?,
            "patched": field(fix, "patched", "missing_repro")?}),
        );
    }
    let base = field(record, "base_tree", "missing_repro")?;
    let [first, second] = two_runs(store, &record["base"], base)?;
    if first.exit == Some(0)
        || first.exit != second.exit
        || first.output_sha256 != second.output_sha256
    {
        return Err(error(
            "missing_repro",
            "base tree needs two matching broken runs",
        ));
    }
    let qualification = &record["qualification"];
    match qualification.get("claimant") {
        Some(Value::Null) => (),
        Some(Value::String(owner)) if !owner.trim().is_empty() => {
            return Err(error("fix_owned", format!("the fix is owned by {owner}")));
        }
        _ => {
            return Err(error(
                "missing_qualification",
                "missing ownership observation",
            ))
        }
    }
    artifact(
        store,
        field(qualification, "broken_artifact", "missing_qualification")?,
    )
    .map_err(|err| {
        error(
            "missing_qualification",
            format!("missing broken-state evidence: {}", err.message),
        )
    })?;
    field(qualification, "root_cause", "missing_qualification")?;
    let scope = qualification["scope"]
        .as_array()
        .filter(|scope| !scope.is_empty())
        .ok_or_else(|| error("missing_qualification", "missing bounded fix scope"))?
        .iter()
        .map(|path| relative(path.as_str().unwrap_or("")))
        .collect::<Res<Vec<_>>>()?;
    match field(record, "phase", "missing_repro")? {
        "dispatch" => (),
        "finish" => {
            let fixed = field(record, "fixed_tree", "missing_repro")?;
            let [patch_a, patch_b] = two_runs(store, &record["fixed"], fixed)?;
            if base == fixed
                || !same_recipe(&first, &patch_a)
                || patch_a.exit != Some(0)
                || patch_b.exit != Some(0)
            {
                return Err(error(
                    "missing_repro",
                    "the same check must pass twice on the fixed tree",
                ));
            }
            let touched = record["changed_paths"]
                .as_array()
                .filter(|paths| !paths.is_empty())
                .ok_or_else(|| error("missing_qualification", "missing verified patch paths"))?;
            for path in touched {
                let path = relative(path.as_str().unwrap_or(""))?;
                if !scope.iter().any(|limit| path.starts_with(limit)) {
                    return Err(error(
                        "verify_scope",
                        format!("patch touches {}", path.display()),
                    ));
                }
            }
        }
        _ => return Err(error("missing_repro", "unsupported repro gate phase")),
    }
    Ok(json!({"mode": "fix", "base_tree": base}))
}

fn worktree_name(path: &Path) -> Res<String> {
    let name = path
        .to_str()
        .ok_or_else(|| error("git", "non-UTF-8 worktree path"))?;
    #[cfg(windows)]
    {
        let name = name.strip_prefix(r"\\?\").unwrap_or(name);
        Ok(name.replace('\\', "/"))
    }
    #[cfg(not(windows))]
    Ok(name.to_owned())
}

pub(super) fn registered(repo: &Path, checkout: &Path) -> Res<bool> {
    let listed = git(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let listed = String::from_utf8(listed).map_err(io)?;
    let target = worktree_name(checkout)?;
    Ok(listed
        .split('\0')
        .filter_map(|row| row.strip_prefix("worktree "))
        .any(|path| path == target || cfg!(windows) && path.eq_ignore_ascii_case(&target)))
}

fn remove_checkout(repo: &Path, checkout: &Path) -> Res<()> {
    if registered(repo, checkout)? {
        git(
            repo,
            &[
                "worktree",
                "remove",
                "--force",
                "--",
                &worktree_name(checkout)?,
            ],
        )?;
    }
    if optional(fs::symlink_metadata(checkout))?.is_some() {
        return Err(error(
            "verify_scope",
            format!("unregistered repro checkout {}", checkout.display()),
        ));
    }
    Ok(())
}

struct Comparison<'a> {
    store: &'a Path,
    repo: &'a Path,
    checkout: PathBuf,
    evidence: PathBuf,
    environment: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    environment_id: String,
    argv: &'a [String],
    inputs: RecipeInputs,
    input_fingerprint: Option<Vec<String>>,
}

struct RecipeInputs {
    files: BTreeSet<PathBuf>,
    local_program: Option<PathBuf>,
}

impl RecipeInputs {
    fn read(repo: &Path, store: &Path, base: &str, patched: &str, argv: &[String]) -> Res<Self> {
        let mut inputs = Self {
            files: BTreeSet::new(),
            local_program: None,
        };
        for (index, argument) in argv.iter().enumerate() {
            let operand = if index > 0 && argument.starts_with('-') {
                let Some((_, value)) = argument.split_once('=') else {
                    continue;
                };
                value
            } else {
                argument
            };
            let path = Path::new(operand);
            if path.is_absolute() {
                let resolved = resolved_path(path)?;
                if resolved.starts_with(repo)
                    || resolved.starts_with(store.join("verify/repro-checkout"))
                {
                    return Err(error(
                        "verify_driver",
                        format!("use a revision-relative recipe input: {operand}"),
                    ));
                }
                if optional(fs::metadata(path))?.is_some_and(|metadata| metadata.is_file()) {
                    inputs.files.insert(path.into());
                }
                continue;
            }
            if (index == 0 && !operand.contains(['/', '\\']))
                || operand.is_empty()
                || path.components().any(|component| {
                    !matches!(
                        component,
                        std::path::Component::CurDir | std::path::Component::Normal(_)
                    )
                })
            {
                continue;
            }
            let name = portable(path)?;
            if relative(&name).is_err() {
                continue;
            }
            let entries = |revision| {
                git(
                    repo,
                    &[
                        "--literal-pathspecs",
                        "ls-tree",
                        "-r",
                        "-z",
                        revision,
                        "--",
                        &name,
                    ],
                )
            };
            let baseline = entries(base)?;
            if baseline != entries(patched)? {
                return Err(error(
                    "verify_driver",
                    format!("comparison input differs between revisions: {name}"),
                ));
            }
            for row in baseline
                .split(|&byte| byte == 0)
                .filter(|row| !row.is_empty())
            {
                let row = std::str::from_utf8(row).map_err(io)?;
                let Some((metadata, file)) = row.split_once('\t') else {
                    return Err(error("git", "invalid comparison input tree entry"));
                };
                if !metadata.starts_with("100644 blob ") && !metadata.starts_with("100755 blob ") {
                    return Err(error(
                        "verify_driver",
                        format!("comparison input must be a regular file: {file}"),
                    ));
                }
                if index == 0 && file == name {
                    inputs.local_program = Some(relative(file)?.into());
                }
                inputs.files.insert(relative(file)?.into());
            }
        }
        Ok(inputs)
    }

    fn fingerprint(&self, checkout: &Path) -> Res<Vec<String>> {
        self.files
            .iter()
            .map(|path| {
                let candidate = checkout.join(path);
                let resolved = fs::canonicalize(&candidate).map_err(io)?;
                if !path.is_absolute() && !resolved.starts_with(checkout) {
                    return Err(error(
                        "verify_driver",
                        format!("comparison input escapes its checkout: {}", path.display()),
                    ));
                }
                let mut digest = Sha256::new();
                std::io::copy(&mut fs::File::open(&resolved).map_err(io)?, &mut digest)
                    .map_err(io)?;
                Ok(format!("{:x}", digest.finalize()))
            })
            .collect()
    }
}

#[derive(Deserialize, Serialize)]
struct RecordedOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    launch_error: Option<String>,
}

impl RecordedOutput {
    fn symptom(&self) -> Option<Symptom> {
        let exit = self.exit?;
        let observed: Symptom = serde_json::from_slice(&self.stdout).ok()?;
        (!observed.end_state.trim().is_empty() && observed.symptom_present == (exit != 0))
            .then_some(observed)
    }
}

impl Comparison<'_> {
    fn measure(
        &mut self,
        revision: &str,
        tree: &str,
        name: &str,
        execution: &Execution<'_, impl Sized>,
    ) -> Res<Observation> {
        let path = worktree_name(&self.checkout)?;
        let outcome = (|| {
            git(
                self.repo,
                &["worktree", "add", "--detach", "--", &path, revision],
            )?;
            let inputs = self.inputs.fingerprint(&self.checkout)?;
            if self
                .input_fingerprint
                .as_ref()
                .is_some_and(|expected| *expected != inputs)
            {
                return Err(error(
                    "verify_driver",
                    "comparison inputs changed between measurements",
                ));
            }
            let stdout = self.evidence.join(format!("{name}.stdout"));
            let stderr = self.evidence.join(format!("{name}.stderr"));
            let local_program = self
                .inputs
                .local_program
                .as_ref()
                .map(|path| self.checkout.join(path));
            let program = local_program
                .as_deref()
                .map(Path::as_os_str)
                .unwrap_or_else(|| self.argv[0].as_ref());
            let mut command = proc::checked_cmd(program)?;
            command
                .current_dir(&self.checkout)
                .args(&self.argv[1..])
                .env_clear()
                .envs(self.environment.iter().cloned())
                .stdin(Stdio::null())
                .stdout(fs::File::create(&stdout).map_err(io)?)
                .stderr(fs::File::create(&stderr).map_err(io)?);
            let (exit, launch_error) = match execution.execute(&mut command)? {
                Ok(DriverExit::Exited(status)) => (status.code(), None),
                Ok(DriverExit::Timeout) => {
                    return Err(error(
                        "verify_timeout",
                        format!("{name}: driver exceeded its deadline"),
                    ));
                }
                Err(err) => (None, Some(err.to_string())),
            };
            if self.inputs.fingerprint(&self.checkout)? != inputs {
                return Err(error(
                    "verify_driver",
                    "comparison inputs changed during measurement",
                ));
            }
            self.input_fingerprint.get_or_insert(inputs);
            let body = RecordedOutput {
                stdout: fs::read(stdout).map_err(io)?,
                stderr: fs::read(stderr).map_err(io)?,
                exit,
                launch_error,
            };
            let bytes = serde_json::to_vec(&body).map_err(io)?;
            let artifact = self.evidence.join(format!("{name}.json"));
            crate::base::atomic_write(&artifact, &bytes).map_err(io)?;
            Ok(Observation {
                tree: tree.into(),
                argv: self.argv.to_vec(),
                environment: self.environment_id.clone(),
                exit,
                output_sha256: hash(&bytes),
                artifact: Some(portable(artifact.strip_prefix(self.store).map_err(io)?)?),
                symptom: body.symptom(),
            })
        })();
        remove_checkout(self.repo, &self.checkout)?;
        outcome
    }

    fn side(
        &mut self,
        revision: &str,
        name: &str,
        execution: &Execution<'_, impl Sized>,
    ) -> Res<[Observation; 2]> {
        let tree = format!(
            "tree:{}",
            git_oid(self.repo, &format!("{revision}^{{tree}}"))?
        );
        Ok([
            self.measure(revision, &tree, &format!("{name}-1"), execution)?,
            self.measure(revision, &tree, &format!("{name}-2"), execution)?,
        ])
    }
}

fn comparison_outcome(before: &[Observation; 2], after: &[Observation; 2]) -> &'static str {
    let matching_red = before[0]
        .symptom
        .as_ref()
        .is_some_and(|observed| observed.symptom_present)
        && before[0].symptom == before[1].symptom
        && before[0].exit == before[1].exit
        && before[0].output_sha256 == before[1].output_sha256;
    if !matching_red || after.iter().any(|run| run.symptom.is_none()) {
        "inconclusive"
    } else if after.iter().all(|run| run.exit == Some(0)) {
        "confirmed"
    } else {
        "insufficient_fix"
    }
}

fn recover_result(
    store: &Path,
    repo: &Path,
    evidence: &Path,
    binding: &Value,
) -> Res<Option<Value>> {
    let Some(result) = read_json(&evidence.join("result.json"))? else {
        return Ok(None);
    };
    let validated = |side: &str, revision: &str| -> Res<[Observation; 2]> {
        let revision = field(binding, revision, "missing_repro")?;
        let tree = format!("tree:{}", git_oid(repo, &format!("{revision}^{{tree}}"))?);
        let runs: [Observation; 2] = serde_json::from_value(result[side].clone())
            .map_err(|err| error("missing_repro", err.to_string()))?;
        for (run, sample) in runs.iter().zip(["1", "2"]) {
            let (path, output) = retained_observation(store, run)?;
            if !observation(run)
                || run.tree != tree
                || json!(run.argv) != binding["argv"]
                || path != evidence.join(format!("{side}-{sample}.json"))
                || run.symptom != output.symptom()
            {
                return Err(error(
                    "missing_repro",
                    "retained comparison does not match its recovery record",
                ));
            }
        }
        Ok(runs)
    };
    let before = validated("base", "base")?;
    let after = validated("patched", "patched")?;
    if result["mode"] != "verify"
        || result["observation_version"] != binding["observation_version"]
        || result["base_revision"] != binding["base"]
        || result["patched_revision"] != binding["patched"]
        || result["product_paths"] != binding["product_paths"]
        || result["outcome"] != comparison_outcome(&before, &after)
        || before
            .iter()
            .chain(&after)
            .any(|run| !same_recipe(run, &before[0]))
    {
        return Err(error(
            "missing_repro",
            "invalid published comparison result",
        ));
    }
    Ok(Some(result))
}

/// `product_paths` must come from the trusted fix scope, frozen before comparing revisions.
/// All other tracked paths, including the comparison driver and its fixtures, stay pinned.
///
/// The driver writes one JSON observation to stdout after driving the reported path.
/// It reports `symptom_present` and a nonblank `end_state`. A nonzero exit accompanies
/// an observed symptom. Exit zero accompanies the observed expected state.
pub fn verify_existing_fix(
    store: &Path,
    project: &Path,
    base: &str,
    patched: &str,
    product_paths: &[&str],
    argv: &[String],
    execution: &Execution<'_, impl Sized>,
) -> Res<Value> {
    argv_ok(argv)?;
    let (repo, store) = project_and_store(project, store)?;
    let base = commit(&repo, base)?;
    let patched = commit(&repo, patched)?;
    if base == patched {
        return Err(error(
            "missing_repro",
            "existing fix needs distinct base and patched revisions",
        ));
    }
    let product_paths = product_paths
        .iter()
        .map(|path| relative(path).map(|_| *path))
        .collect::<Res<BTreeSet<_>>>()?;
    let inputs = RecipeInputs::read(&repo, &store, &base, &patched, argv)?;
    let changed = git(
        &repo,
        &[
            "diff", "--name-only", "-z", "--no-renames", "--no-ext-diff",
            "--ignore-submodules=none", &base, &patched, "--",
        ],
    )?;
    for path in changed.split(|&byte| byte == 0).filter(|part| !part.is_empty()) {
        let path = std::str::from_utf8(path).map_err(io)?;
        if !product_paths.contains(path) {
            return Err(error(
                "verify_driver",
                format!("comparison input differs outside the fixed product scope: {path}"),
            ));
        }
    }
    let _lock = store_lock(&store, "repro.lock")?;
    let checkout = store.join("verify/repro-checkout");
    let recovery = store.join("verify/repro-active.json");
    let mut binding = json!({"project":hash(repo.as_os_str().as_encoded_bytes()),
        "base":base, "patched":patched, "argv":argv, "product_paths":product_paths,
        "observation_version":OBSERVATION_VERSION});
    let mut pending_evidence = None;
    if let Some(active) = read_json(&recovery)? {
        if active["project"] != binding["project"] {
            return Err(error(
                "verify_scope",
                "interrupted repro belongs to another project",
            ));
        }
        remove_checkout(&repo, &checkout)?;
        if ["base", "patched", "argv", "product_paths", "observation_version"]
            .iter()
            .all(|&field| active[field] == binding[field])
        {
            let id = field(&active, "run", "missing_repro")?;
            crate::base::require_slug("comparison run", id)?;
            let evidence = store.join("verify/repro").join(id);
            if resolved_path(&evidence)? != evidence {
                return Err(error(
                    "verify_scope",
                    "comparison evidence directory is redirected",
                ));
            }
            let lease = (execution.lease)(&evidence)?;
            if let Some(result) = recover_result(&store, &repo, &evidence, &binding)? {
                fs::remove_file(&recovery).map_err(io)?;
                return Ok(result);
            }
            pending_evidence = Some((evidence, lease));
        }
    }
    if optional(fs::symlink_metadata(&checkout))?.is_some() || registered(&repo, &checkout)? {
        return Err(error(
            "verify_scope",
            "repro checkout already exists without a recovery record",
        ));
    }
    let (evidence, _lease) = match pending_evidence {
        Some(pending) => pending,
        None => {
            let evidence = run_dir(&store, "repro")?;
            let lease = (execution.lease)(&evidence)?;
            (evidence, lease)
        }
    };
    binding["run"] = json!(evidence.file_name().and_then(|name| name.to_str()));
    write_json(&recovery, &binding)?;
    let mut comparison = Comparison {
        store: &store,
        repo: &repo,
        checkout,
        evidence,
        environment: std::env::vars_os().collect(),
        environment_id: crate::base::unique(),
        argv,
        inputs,
        input_fingerprint: None,
    };
    let result = (|| {
        let before = comparison.side(&base, "base", execution)?;
        let after = comparison.side(&patched, "patched", execution)?;
        let outcome = comparison_outcome(&before, &after);
        let result = json!({"mode":"verify","observation_version":OBSERVATION_VERSION,
            "outcome":outcome,"base_revision":base,
            "patched_revision":patched, "product_paths":product_paths,"base":before,"patched":after});
        write_json(&comparison.evidence.join("result.json"), &result)?;
        Ok(result)
    })();
    remove_checkout(&repo, &comparison.checkout)?;
    fs::remove_file(recovery).map_err(io)?;
    result
}
