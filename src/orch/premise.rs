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
    let verify = rows[run + 1..].iter().rfind(|r| r.kind == "verify")?;
    if rows[run].exit_code != 0 || verify.exit_code != 0
        || rows[run + 1..].iter().any(|r| r.kind == "scope" && r.exit_code != 0)
    {
        return None;
    }
    Some((oid(&rows[run].commit)?, oid(&verify.commit)?))
}

fn bound_receipt(store: &Path, unit: &str, rows: &[super::Evidence]) -> Res<Option<(String, String)>> {
    let Some((_, head)) = trees(rows) else { return Ok(None) };
    let tree = format!("tree:{head}");
    let bytes = match fs::read(path(store, unit, "premise")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(e)),
    };
    let digest = crate::seams::sha256_hex(&bytes);
    let Some(row) = rows.iter().rev().take_while(|r| r.kind != "verify").find(|r| {
        r.kind == "premise" && r.commit == tree && r.command == digest
    }) else { return Ok(None) };
    let receipt: Value = serde_json::from_slice(&bytes).map_err(io)?;
    if receipt["engine_run"] != true || receipt["unit"] != unit || receipt["tree"] != tree
        || receipt["exit_code"].as_i64() != Some(i64::from(row.exit_code))
        || receipt["premise"].as_str().is_none_or(|s| s.trim().is_empty())
        || receipt["check"].as_str().is_none_or(|s| s.trim().is_empty())
    {
        return Ok(None);
    }
    Ok(Some((digest, String::from_utf8(bytes).map_err(io)?)))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StandingPremise {
    pub unit: String,
    pub tree: String,
    verify: usize,
    digest: String,
}

impl StandingPremise {
    pub(crate) fn binding(&self) -> Value {
        json!({"unit":self.unit,"tree":self.tree,"verify":self.verify,"sha256":self.digest})
    }
}

pub(crate) fn standing_receipt(store: &Path, unit: &str) -> Res<StandingPremise> {
    base::require_slug("unit", unit)?;
    let units = super::read_units(store)?;
    let original = units.iter().find(|row| row.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let standing = super::standing_unit(&units, original)
        .ok_or_else(|| Failure::new("not_found", format!("no standing unit for {unit}")))?;
    let rows = super::evidence(store, &standing.id)?;
    let (digest, _) = bound_receipt(store, &standing.id, &rows)?.ok_or_else(|| {
        Failure::new("premise_check", format!("run a premise check for {} on its current verified tree", standing.id))
    })?;
    let verify = rows.iter().rposition(|row| row.kind == "verify").unwrap();
    Ok(StandingPremise {
        unit: standing.id.clone(), tree: rows[verify].commit.clone(), verify, digest,
    })
}

pub(crate) fn require_standing_receipt(
    store: &Path,
    unit: &str,
    repo: Option<&Path>,
) -> Res<StandingPremise> {
    let receipt = standing_receipt(store, unit)?;
    let candidate = standing_candidate(store, &receipt)?;
    let scope = super::unit_brief(store, &receipt.unit)?.scope;
    if repo.map(Path::canonicalize).transpose().map_err(io)?.is_some_and(|path| path != candidate.repo)
        || super::snapshot(&candidate.repo, &scope) != receipt.tree
    {
        return Err(Failure::new(
            "premise_check",
            format!("the premise receipt for {} does not match the current candidate", receipt.unit),
        ));
    }
    Ok(receipt)
}

fn standing_candidate(store: &Path, receipt: &StandingPremise) -> Res<Candidate> {
    let candidate: Candidate =
        serde_json::from_slice(&fs::read(path(store, &receipt.unit, "candidate")).map_err(io)?)
            .map_err(io)?;
    if candidate.tree != receipt.tree {
        return Err(Failure::new("premise_check", "the candidate differs from the standing premise"));
    }
    Ok(candidate)
}

pub(super) fn standing_fence(
    store: &Path,
    unit: &str,
) -> Res<(StandingPremise, super::evidence::snapshots::PublicationFence)> {
    let receipt = standing_receipt(store, unit)?;
    let candidate = standing_candidate(store, &receipt)?;
    let scope = super::unit_brief(store, &receipt.unit)?.scope;
    let (fence, trees) = super::evidence::snapshots::PublicationFence::capture(
        &candidate.repo, std::iter::once(&scope),
    )?;
    if trees.first() != Some(&receipt.tree) {
        return Err(Failure::new("premise_check", "the prerequisite must match the current standing tree"));
    }
    Ok((receipt, fence))
}

pub(crate) fn publish_on_standing_premise<T>(
    store: &Path, unit: &str, binding: &Value, mut publish: impl FnMut() -> Res<T>,
) -> Res<T> {
    let (receipt, fence) = standing_fence(store, unit)?;
    if receipt.binding() != *binding {
        return Err(Failure::new("premise_check", "the standing premise changed before publication"));
    }
    fence.with_lock(store, || {
        if standing_receipt(store, unit)? != receipt {
            return Err(Failure::new("premise_check", "the standing premise changed during publication"));
        }
        publish()
    })
}

pub(crate) fn with_blocked_close<T>(
    store: &Path,
    mut publish: impl FnMut(&dyn Fn() -> Res<()>) -> Res<T>,
) -> Res<T> {
    use super::evidence::snapshots::PublicationFence;

    let fix_rounds = || -> Res<Vec<String>> {
        Ok(super::store::adjudication_entries(store)?.into_iter()
            .filter_map(|row| row.strip_prefix("fix_rounds ").map(str::to_owned))
            .collect())
    };
    let units = fix_rounds()?;
    let checked = units.iter().map(|unit| standing_fence(store, unit)).collect::<Res<Vec<_>>>()?;
    let fences = checked.iter().map(|(_, fence)| fence).collect::<Vec<_>>();
    let check = || {
        if fix_rounds()? != units {
            return Err(Failure::new("premise_check", "FixRounds changed during blocked close validation"));
        }
        for (unit, (before, fence)) in units.iter().zip(&checked) {
            if standing_receipt(store, unit)? != *before {
                return Err(Failure::new("premise_check", "the verified premise changed during blocked close validation"));
            }
            fence.check()?;
        }
        Ok(())
    };
    PublicationFence::with_fences(store, &fences, || publish(&check))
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
    let verify = rows.iter().rposition(|row| row.kind == "verify").unwrap();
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
    super::with_lock(store, false, || {
        let current = super::evidence(store, unit)?;
        if current.get(..=verify) != rows.get(..=verify)
            || current[verify + 1..].iter().any(|row| matches!(row.kind.as_str(), "run" | "verify"))
        {
            return Err(Failure::new("stale_premise_tree", "VERIFY changed during the premise check"));
        }
        let existing = bound_receipt(store, unit, &current)?;
        let sha = write(&path(store, unit, "premise"), &result)?;
        if existing.is_none_or(|(digest, _)| digest != sha) {
            super::append_evidence_locked(store, unit, &super::Evidence {
                kind: "premise".into(),
                command: sha,
                exit_code: run.exit_code,
                commit: candidate.tree,
                ts: base::now_iso(),
            })?;
        }
        Ok(())
    })?;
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
        let Some((_, receipt)) = bound_receipt(store, unit, &rows)? else {
            return Ok(FixRoute::PremiseCheck {
                tree: TreeSha::new(tree),
            });
        };
        reason.push_str(&format!("\nPremise check: {receipt}"));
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
