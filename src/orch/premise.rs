use crate::{
    base::{self, Failure, Res},
    seams::contracts::{FixRoute, TreeSha},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn io(e: impl std::fmt::Display) -> Failure {
    Failure::new("io", e.to_string())
}
fn path(store: &Path, unit: &str, suffix: &str) -> PathBuf {
    store.join("reports").join(format!("{unit}.{suffix}.json"))
}
fn write<T: Serialize>(path: &Path, value: &T) -> Res<String> {
    fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
    let bytes = serde_json::to_vec(value).map_err(io)?;
    base::atomic_write(path, &bytes).map_err(io)?;
    Ok(crate::seams::sha256_hex(&bytes))
}

#[derive(Serialize, Deserialize)]
struct Candidate {
    repo: PathBuf,
    tree: String,
    original: String,
    diff: String,
}

fn oid(s: &str) -> Option<&str> {
    s.strip_prefix("tree:")
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn trees(rows: &[super::Evidence]) -> Option<(&str, &str)> {
    let run = rows.iter().rposition(|r| r.kind == "run")?;
    let head = &rows[run + 1..]
        .iter()
        .rev()
        .find(|r| r.kind == "verify" && r.exit_code == 0)?
        .commit;
    Some((oid(&rows[run].commit)?, oid(head)?))
}

pub(super) fn capture_candidate(
    store: &Path,
    unit: &str,
    repo: &Path,
) -> Res<Option<(String, String)>> {
    let rows = super::evidence(store, unit)?;
    let Some((base, head)) = trees(&rows) else {
        return Ok(None);
    };
    let units = super::read_units(store)?;
    let mut id = unit.to_string();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(parent) = super::fixed_unit(store, &id)? {
        if !seen.insert(id) {
            return Err(Failure::new("invalid_evidence", "fix ancestry cycle"));
        }
        id = parent;
    }
    let row = units
        .iter()
        .find(|u| u.id == id)
        .ok_or_else(|| Failure::new("not_found", format!("missing original unit {id}")))?;
    let diff = super::report::git(
        repo,
        &[
            "diff",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            base,
            head,
        ],
    )?;
    write(
        &path(store, unit, "candidate"),
        &Candidate {
            repo: repo.canonicalize().map_err(io)?,
            tree: format!("tree:{head}"),
            original: fs::read_to_string(&row.brief).map_err(io)?,
            diff: String::from_utf8(diff).map_err(io)?,
        },
    )?;
    Ok(Some((base.to_owned(), head.to_owned())))
}

pub fn record(store: &Path, unit: &str, premise: &str, check: &str) -> Res<Value> {
    base::require_slug("unit", unit)?;
    if premise.trim().is_empty() || premise.lines().count() != 1 || check.trim().is_empty() {
        return Err(Failure::new(
            "invalid_premise",
            "need one premise sentence and a rerunnable check",
        ));
    }
    let steps = super::brief_gate::portable_steps(check)?;
    let rows = super::evidence(store, unit)?;
    let Some((_, head)) = trees(&rows) else {
        let spec = json!({"unit":unit,"premise":premise,"check":check,"engine_run":false});
        write(&path(store, unit, "premise"), &spec)?;
        return Ok(spec);
    };
    let candidate: Candidate =
        serde_json::from_slice(&fs::read(path(store, unit, "candidate")).map_err(io)?)
            .map_err(io)?;
    let scope = super::unit_brief(store, unit)?.scope;
    let check_tree = || {
        if oid(&candidate.tree) != Some(head)
            || super::snapshot(&candidate.repo, &scope) != candidate.tree
        {
            Err(Failure::new(
                "stale_premise_tree",
                "premise check needs the failed candidate tree",
            ))
        } else {
            Ok(())
        }
    };
    check_tree()?;
    let command = super::validation::PortableCommand {
        text: check.into(),
        steps,
    };
    let run = super::validation::run_portable(
        &command,
        &candidate.repo,
        std::time::Duration::from_secs(1800),
        &[],
    )?;
    check_tree()?;
    if run.timed_out || matches!(run.exit_code, 126 | 127 | 9009) {
        return Err(Failure::new("premise_not_run", run.output));
    }
    let result = json!({"unit":unit,"premise":premise,"check":check,"tree":candidate.tree,"engine_run":true,"exit_code":run.exit_code,"output":run.output});
    let sha = write(&path(store, unit, "premise"), &result)?;
    super::append_evidence(
        store,
        unit,
        &super::Evidence {
            kind: "premise".into(),
            command: sha,
            exit_code: run.exit_code,
            commit: candidate.tree,
            ts: base::now_iso(),
        },
    )?;
    Ok(result)
}

pub(super) fn route(
    store: &Path,
    unit: &str,
    failed_fixes: u32,
    findings: &[Value],
) -> Res<FixRoute> {
    base::require_slug("unit", unit)?;
    let classes = findings
        .iter()
        .map(|f| {
            match f["class"]
                .as_str()
                .or(f["kind"].as_str())
                .or(f["check"].as_str())
            {
                Some("scope_rule" | "scope" | "out_of_scope") => "scope_rule",
                Some("architecture_rule" | "slop" | "architecture") => "architecture_rule",
                Some("flaky_environment" | "timeout" | "environment") => "flaky_environment",
                Some("real_defect" | "correctness" | "bug") => "real_defect",
                _ => "missing_context",
            }
        })
        .collect::<Vec<_>>();
    write(
        &path(store, unit, "failure-classes"),
        &json!({"classes":classes,"findings":findings}),
    )?;
    let class = classes
        .iter()
        .find(|s| **s != "real_defect")
        .copied()
        .unwrap_or(if classes.is_empty() {
            "missing_context"
        } else {
            "real_defect"
        });
    if failed_fixes < 2 && class == "real_defect" {
        return Ok(FixRoute::Fix);
    }
    let rows = super::evidence(store, unit)?;
    let mut reason = format!("{class}: rebrief unit {unit} without escalating");
    if failed_fixes >= 2 {
        let (_, head) = trees(&rows)
            .ok_or_else(|| Failure::new("missing_premise_tree", "no verified candidate tree"))?;
        let tree = format!("tree:{head}");
        let receipt = match fs::read(path(store, unit, "premise")) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io(e)),
        };
        let bound = receipt.filter(|bytes| {
            rows.iter()
                .rev()
                .take_while(|r| r.kind != "verify")
                .any(|r| {
                    r.kind == "premise"
                        && r.commit == tree
                        && r.command == crate::seams::sha256_hex(bytes)
                })
        });
        let Some(bytes) = bound else {
            return Ok(FixRoute::PremiseCheck {
                tree: TreeSha::new(tree),
            });
        };
        reason.push_str(&format!(
            "\nPremise check: {}",
            String::from_utf8(bytes).map_err(io)?
        ));
    }
    match fs::read(path(store, unit, "candidate")) {
        Ok(bytes) => {
            let candidate: Candidate = serde_json::from_slice(&bytes).map_err(io)?;
            if trees(&rows).map(|(_, h)| h) != oid(&candidate.tree) {
                return Err(Failure::new(
                    "stale_rebrief",
                    "failed diff does not match verified tree",
                ));
            }
            reason.push_str(&format!(
                "\nOriginal brief:\n{}\nFailed diff:\n{}",
                candidate.original, candidate.diff
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && failed_fixes < 2 => (),
        Err(e) => return Err(io(e)),
    }
    reason.push_str(&format!(
        "\nFindings:\n{}",
        serde_json::to_string(findings).map_err(io)?
    ));
    Ok(FixRoute::Rebrief { reason })
}
