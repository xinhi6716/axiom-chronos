use super::{
    artifact, commit, error, git, hash, io, portable, project, project_and_store, relative,
    write_json,
};
use crate::base::{events, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

pub fn maintenance_policy(store: &Path, repo: &Path, owner_enabled: bool) -> Res<Value> {
    let repo = fs::canonicalize(repo).map_err(io)?;
    let mut directories = Vec::new();
    for harness in project::skills(&repo)? {
        directories.push(portable(harness.dir.strip_prefix(&repo).map_err(io)?)?);
    }
    let files = git(
        &repo,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            "SKILL.md",
            ":(glob)**/SKILL.md",
        ],
    )?;
    for file in String::from_utf8(files)
        .map_err(io)?
        .split('\0')
        .filter(|file| !file.is_empty())
    {
        let path = repo.join(relative(file)?);
        let Some(dir) = path.parent().filter(|path| *path != repo) else {
            continue;
        };
        if project::root_path(&repo, &path)?.is_none() {
            continue;
        }
        match project::check_skill(&repo, dir) {
            Ok(()) => directories.push(portable(dir.strip_prefix(&repo).map_err(io)?)?),
            Err(err) if err.kind == "verify_driver" => (),
            Err(err) => return Err(err),
        }
    }
    directories.sort();
    directories.dedup();
    let pd10 = if directories.iter().any(|dir| dir == project::CHRONOS) {
        chronos(&repo)?
            && super::proof_for_reuse(store)?.is_some_and(|proof| {
                proof["project"] == hash(repo.as_os_str().as_encoded_bytes())
                    && proof["harness"] == project::CHRONOS
                    && proof["e04_proof"]["status"] == "PASS"
            })
    } else {
        false
    };
    Ok(json!({
        "template":"maintain-verify", "cadence":"daily", "enabled":owner_enabled || pd10,
        "directories":directories, "outcomes":["clean","changed","blocked"]
    }))
}

fn chronos(repo: &Path) -> Res<bool> {
    let remotes = String::from_utf8(git(repo, &["remote"])?).map_err(io)?;
    if !remotes.lines().any(|remote| remote == "origin") {
        return Ok(false);
    }
    let url = String::from_utf8(git(repo, &["remote", "get-url", "origin"])?).map_err(io)?;
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    Ok(matches!(
        url,
        "https://github.com/xinhi6716/axiom-chronos"
            | "ssh://git@github.com/xinhi6716/axiom-chronos"
            | "git@github.com:xinhi6716/axiom-chronos"
    ))
}

#[derive(Deserialize)]
struct Audit {
    directory: String,
    base: String,
    head: String,
    features: BTreeMap<String, Observation>,
}

#[derive(Deserialize, Serialize)]
struct Observation {
    source_read: String,
    live_driven: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    triage: Option<Triage>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Triage {
    DocDrift,
    HarnessGap,
    ProductGap,
}

pub fn maintenance(store: &Path, repo: &Path, args: &Value) -> Res<Value> {
    let audit: Audit = serde_json::from_value(args.clone())
        .map_err(|err| error("verify_maintenance", err.to_string()))?;
    let path = relative(&audit.directory)?;
    let (repo, store) = project_and_store(repo, store)?;
    let dir = project::root_path(&repo, &repo.join(path))?
        .ok_or_else(|| error("verify_scope", "verification directory is missing"))?;
    if dir != repo.join(path) {
        return Err(error(
            "verify_scope",
            "verification directory must be a direct project path",
        ));
    }
    project::check_skill(&repo, &dir)?;
    let base = commit(&repo, &audit.base)?;
    let head = commit(&repo, &audit.head)?;
    let diff = git(
        &repo,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &base,
            &head,
            "--",
        ],
    )?;
    let paths = String::from_utf8(diff).map_err(io)?;
    for touched in paths.split('\0').filter(|path| !path.is_empty()) {
        if !relative(touched)?.starts_with(path) || touched == audit.directory {
            return Err(error(
                "verify_scope",
                format!("maintenance branch changes {touched}"),
            ));
        }
    }
    let skill = format!("{}/SKILL.md", audit.directory);
    let baseline = git(
        &repo,
        &["--literal-pathspecs", "ls-tree", "-z", &base, "--", &skill],
    )?;
    if !(baseline.starts_with(b"100644 blob ") || baseline.starts_with(b"100755 blob ")) {
        return Err(error(
            "verify_scope",
            "verification directory must already be present at the base revision",
        ));
    }
    let baseline =
        String::from_utf8(git(&repo, &["show", &format!("{base}:{skill}")])?).map_err(io)?;
    project::check_skill_contents(&baseline).map_err(|err| {
        error(
            "verify_scope",
            format!(
                "invalid verification skill at the base revision: {}",
                err.message
            ),
        )
    })?;
    if commit(&repo, "HEAD")? != head
        || !git(
            &repo,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--",
                &audit.directory,
            ],
        )?
        .is_empty()
    {
        return Err(error(
            "verify_stale",
            "maintenance must inspect the checked-out report head",
        ));
    }
    let issues = super::feature_map::lint(
        &dir.join("features"),
        super::feature_map::MapProfile::Verify,
    );
    if !issues.is_empty() {
        return Err(error("verify_map", format!("{issues:?}")));
    }
    if !project::feature_ids(&repo, &dir)?
        .iter()
        .eq(audit.features.keys())
    {
        return Err(error(
            "verify_maintenance",
            "record source and live evidence for every mapped feature",
        ));
    }
    for observation in audit.features.values() {
        artifact(&store, &observation.source_read)?;
        artifact(&store, &observation.live_driven)?;
    }
    let blocked = audit.features.values().any(|entry| match entry.triage {
        Some(Triage::HarnessGap | Triage::ProductGap) => true,
        Some(Triage::DocDrift) => paths.is_empty(),
        None => false,
    });
    let outcome = if blocked {
        "blocked"
    } else if !paths.is_empty() {
        "changed"
    } else {
        "clean"
    };
    let result = json!({
        "directory":audit.directory, "base":base, "head":head,
        "outcome":outcome, "features":audit.features
    });
    let id = hash(&serde_json::to_vec(&result).map_err(io)?);
    let out = store.join("verify/maintenance");
    fs::create_dir_all(&out).map_err(io)?;
    write_json(&out.join(format!("{id}.json")), &result)?;
    for (feature, observation) in audit.features {
        if observation.triage != Some(Triage::ProductGap) {
            continue;
        }
        let request = format!("maintain-verify-{id}-{feature}");
        let appended = events::append_if(
            &store,
            "person_request",
            None,
            None,
            json!({
                "id": request, "reason":"product_gap", "feature":feature,
                "evidence":observation.live_driven, "source_read":observation.source_read,
                "directory":audit.directory, "head":head,
            }),
            |events| {
                if events
                    .iter()
                    .any(|event| event.kind == "person_request" && event.data["id"] == request)
                {
                    return Err(error(
                        "verify_request_exists",
                        "product gap already reported",
                    ));
                }
                Ok(())
            },
        );
        match appended {
            Ok(_) => (),
            Err(err) if err.kind == "verify_request_exists" => (),
            Err(err) => return Err(err),
        }
    }
    Ok(result)
}
