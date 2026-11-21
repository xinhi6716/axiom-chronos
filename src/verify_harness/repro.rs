use super::{
    argv_ok, artifact, artifact_path, commit, error, git, git_oid, hash, io, optional, portable,
    project, project_and_store, read_artifact, read_json, relative, run_dir, store_lock, tree_id,
    write_json, DriverExit, Execution,
};
use crate::base::{proc, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

const ADAPTER: [&str; 7] = [
    "bring_up",
    "drive_ui",
    "drive_feature",
    "inspect_state",
    "screenshot",
    "record",
    "cleanup",
];

pub fn repro_enabled(store: &Path, project: &Path) -> Res<()> {
    let repo = fs::canonicalize(project).map_err(io)?;
    let harness = project::locate(&repo)?;
    let spec = project::spec(&repo, harness.as_ref())?;
    let missing: Vec<_> = ADAPTER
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
    if super::proof_for_reuse(store)?.is_some_and(|record| {
        record["e04_proof"]["status"] == "PASS"
            && record["project"] == hash(repo.as_os_str().as_encoded_bytes())
            && record["driver_sha256"] == fingerprint
            && record["feature"] == feature
    }) {
        Ok(())
    } else {
        Err(error(
            "missing_check",
            "record a passing harmless check for this repro adapter",
        ))
    }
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

fn retained_observation(store: &Path, run: &Observation) -> Res<PathBuf> {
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
    Ok(path)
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
    if retained_observation(store, &pair[0])? == retained_observation(store, &pair[1])? {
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

fn registered(repo: &Path, checkout: &Path) -> Res<bool> {
    let listed = git(
        repo,
        &[
            "-c",
            "core.quotePath=false",
            "worktree",
            "list",
            "--porcelain",
        ],
    )?;
    let listed = String::from_utf8(listed).map_err(io)?;
    let target = worktree_name(checkout)?;
    let mut quoted = String::from("\"");
    for ch in target.chars() {
        match ch {
            '\\' => quoted.push_str(r"\\"),
            '"' => quoted.push_str(r#"\""#),
            '\t' => quoted.push_str(r"\t"),
            '\n' => quoted.push_str(r"\n"),
            '\r' => quoted.push_str(r"\r"),
            '\u{7}' => quoted.push_str(r"\a"),
            '\u{8}' => quoted.push_str(r"\b"),
            '\u{b}' => quoted.push_str(r"\v"),
            '\u{c}' => quoted.push_str(r"\f"),
            ch if ch.is_ascii_control() => quoted.push_str(&format!("\\{:03o}", ch as u32)),
            ch => quoted.push(ch),
        }
    }
    quoted.push('"');
    Ok(listed
        .lines()
        .filter_map(|row| row.strip_prefix("worktree "))
        .any(|path| {
            path == target || path == quoted || cfg!(windows) && path.eq_ignore_ascii_case(&target)
        }))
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
}

#[derive(Deserialize, Serialize)]
struct RecordedOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit: Option<i32>,
}

impl Comparison<'_> {
    fn measure(
        &self,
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
            let stdout = self.evidence.join(format!("{name}.stdout"));
            let stderr = self.evidence.join(format!("{name}.stderr"));
            let mut command = proc::checked_cmd(&self.argv[0])?;
            command
                .current_dir(&self.checkout)
                .args(&self.argv[1..])
                .env_clear()
                .envs(self.environment.iter().cloned())
                .stdin(Stdio::null())
                .stdout(fs::File::create(&stdout).map_err(io)?)
                .stderr(fs::File::create(&stderr).map_err(io)?);
            let exit = match execution.execute(&mut command)? {
                Ok(DriverExit::Exited(status)) => status.code(),
                Ok(DriverExit::Timeout) => {
                    return Err(error(
                        "verify_timeout",
                        format!("{name}: driver exceeded its deadline"),
                    ));
                }
                Err(err) => return Err(error("verify_driver", format!("{}: {err}", self.argv[0]))),
            };
            let body = RecordedOutput {
                stdout: fs::read(stdout).map_err(io)?,
                stderr: fs::read(stderr).map_err(io)?,
                exit,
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
            })
        })();
        remove_checkout(self.repo, &self.checkout)?;
        outcome
    }

    fn side(
        &self,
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

pub fn verify_existing_fix(
    store: &Path,
    project: &Path,
    base: &str,
    patched: &str,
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
    let _lock = store_lock(&store, "repro.lock")?;
    let checkout = store.join("verify/repro-checkout");
    let recovery = store.join("verify/repro-active.json");
    let binding = json!({"project":hash(repo.as_os_str().as_encoded_bytes())});
    if let Some(active) = read_json(&recovery)? {
        if active != binding {
            return Err(error(
                "verify_scope",
                "interrupted repro belongs to another project",
            ));
        }
        remove_checkout(&repo, &checkout)?;
    }
    if optional(fs::symlink_metadata(&checkout))?.is_some() || registered(&repo, &checkout)? {
        return Err(error(
            "verify_scope",
            "repro checkout already exists without a recovery record",
        ));
    }
    let evidence = run_dir(&store, "repro")?;
    let _lease = (execution.lease)(&evidence)?;
    write_json(&recovery, &binding)?;
    let comparison = Comparison {
        store: &store,
        repo: &repo,
        checkout,
        evidence,
        environment: std::env::vars_os().collect(),
        environment_id: crate::base::unique(),
        argv,
    };
    let result = (|| {
        let before = comparison.side(&base, "base", execution)?;
        let after = comparison.side(&patched, "patched", execution)?;
        let matching_red = before[0].exit.is_some_and(|exit| exit != 0)
            && before[0].exit == before[1].exit
            && before[0].output_sha256 == before[1].output_sha256;
        let outcome = if !matching_red || after.iter().any(|run| run.exit.is_none()) {
            "inconclusive"
        } else if after.iter().all(|run| run.exit == Some(0)) {
            "confirmed"
        } else {
            "insufficient_fix"
        };
        let result = json!({"mode":"verify","outcome":outcome,"base_revision":base,
            "patched_revision":patched, "base":before,"patched":after});
        write_json(&comparison.evidence.join("result.json"), &result)?;
        Ok(result)
    })();
    remove_checkout(&repo, &comparison.checkout)?;
    fs::remove_file(recovery).map_err(io)?;
    result
}
