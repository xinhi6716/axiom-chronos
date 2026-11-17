use super::{io, Brief, Failure, Path, Res, Unit, Value};
use crate::base::{self, Family};
use serde::Deserialize;
use std::{collections::BTreeSet, fs, sync::OnceLock};

fn invalid(s: impl ToString) -> Failure {
    Failure::new("invalid_report_record", s.to_string())
}
fn read(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}
fn json(path: &Path) -> Res<Option<Value>> {
    read(path)?
        .map(|s| serde_json::from_str(&s).map_err(|e| invalid(format!("{}: {e}", path.display()))))
        .transpose()
}
fn rows(path: &Path) -> Res<Vec<Value>> {
    read(path)?
        .unwrap_or_default()
        .lines()
        .enumerate()
        .map(|(i, s)| {
            serde_json::from_str(s)
                .map_err(|e| invalid(format!("{}:{}: {e}", path.display(), i + 1)))
        })
        .collect()
}
fn field<'a>(v: &'a Value, k: &str) -> Res<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("missing {k}")))
}

pub(super) fn stage_note(store: &Path) -> Res<Option<String>> {
    #[derive(Deserialize)]
    struct Position {
        member: String,
    }
    #[derive(Deserialize)]
    struct Round {
        positions: Vec<Position>,
    }
    #[derive(Deserialize)]
    struct Claim {
        status: String,
    }
    #[derive(Deserialize)]
    struct Council {
        rounds: Vec<Round>,
        claims: Vec<Claim>,
        degraded: bool,
    }
    let Some(s) = read(&store.join("astra/council.json"))? else {
        return Ok(None);
    };
    let c: Council = serde_json::from_str(&s).map_err(invalid)?;
    let sitting = c
        .rounds
        .iter()
        .flat_map(|r| &r.positions)
        .map(|p| p.member.as_str())
        .filter(|p| matches!(*p, "astra" | "fable" | "argon"))
        .collect::<BTreeSet<_>>()
        .len();
    if sitting < 2 {
        return Ok(Some("ordinary wish: no council".into()));
    }
    let agree = c.claims.iter().filter(|c| c.status == "consensus").count();
    let mut s = format!(
        "{agree} of {} claims agreed, {} disputed",
        c.claims.len(),
        c.claims.len() - agree
    );
    if c.degraded {
        s.push_str(&format!("; {sitting} of 3 members"));
    }
    Ok(Some(s))
}

pub(super) fn attention(store: &Path) -> Res<String> {
    let mut s = String::from("## Attention\n");
    let Some(a) = json(&store.join("attention.json"))? else {
        s.push_str("inconclusive: no trail audit recorded\n");
        return Ok(s);
    };
    let model = field(&a, "reviewed_by")?;
    let reviewer = base::family_of(model);
    let core = a["core_model"]
        .as_str()
        .map(base::family_of)
        .unwrap_or(Family::Unknown);
    if reviewer != Family::Unknown && core == reviewer {
        return Err(Failure::new(
            "invalid_close_audit",
            "An independent close audit must be reviewed by a different model family",
        ));
    }
    if reviewer == Family::Unknown || core == Family::Unknown {
        s.push_str("inconclusive: cross-family review not established\n");
    } else {
        s.push_str(&format!("reviewed by {model}\n"));
    }
    for f in a["flags"]
        .as_array()
        .ok_or_else(|| invalid("audit flags"))?
    {
        let pointer = f
            .get("row")
            .or_else(|| f.get("event"))
            .filter(|v| v.is_number() || v.as_str().is_some_and(|s| !s.is_empty()))
            .ok_or_else(|| invalid("audit flag has no row or event"))?;
        s.push_str(&format!("- {pointer}: {}\n", field(f, "why")?));
    }
    Ok(s)
}

pub(super) fn receipts(
    store: &Path,
    units: &[&Unit],
    module: Option<&str>,
    s: &mut String,
) -> Res<()> {
    s.push_str("\n## Proof receipts\n");
    let mut seen = BTreeSet::new();
    for r in rows(&store.join("evidence/proof.jsonl"))? {
        let unit = field(&r, "unit")?;
        if module.is_some() && !units.iter().any(|u| u.id == unit) {
            continue;
        }
        seen.insert(unit.to_owned());
        s.push_str(&format!(
            "{unit} / {} / {}\n",
            field(&r, "attempt_id")?,
            field(&r, "tree")?
        ));
        for (key, label) in [
            ("e01_revision", "E01 REVISION"),
            ("e02_repro", "E02 REPRO"),
            ("e03_run", "E03 RUN"),
            ("e04_proof", "E04 PROOF"),
            ("e05_limits", "E05 LIMITS"),
        ] {
            match r.get(key) {
                Some(value) if !value.is_null() => s.push_str(&format!("  {label}: {value}\n")),
                _ => s.push_str(&format!("  {label}: inconclusive (missing)\n")),
            }
        }
        for n in r["e05_limits"]["not_run"].as_array().into_iter().flatten() {
            s.push_str(&format!(
                "  NOT_RUN {}: {} (missing: {})\n",
                field(n, "check")?,
                field(n, "reason")?,
                field(n, "missing_tool")?
            ));
        }
    }
    for u in units.iter().filter(|u| !seen.contains(&u.id)) {
        s.push_str(&format!("{}: inconclusive (no proof receipt)\n", u.id));
    }
    for r in rows(&store.join("evidence/mutations.jsonl"))? {
        if units.iter().any(|u| r["unit"] == u.id) {
            let label = if r["status"] == "NOT_RUN" {
                "E05 LIMITS"
            } else {
                "mutation"
            };
            s.push_str(&format!("{label}: {r}\n"));
        }
    }
    if module.is_none() {
        for env in rows(&store.join("evidence/environment.jsonl"))? {
            if env["runtime"]["ort_runtime"] == "missing" {
                s.push_str(&format!(
                    "E05 LIMITS: {}: {}\n",
                    env["command"], env["runtime"]
                ));
            }
        }
        if let Some(status) = json(&store.join("status.json"))? {
            if !status["ci_watch"].is_null() {
                s.push_str(&format!("CI observation: {}\n", status["ci_watch"]));
            }
            for (key, label) in [
                ("waiting_on_owner", "waiting on owner"),
                ("inconclusive_checks", "inconclusive"),
            ] {
                for r in status[key].as_array().into_iter().flatten() {
                    s.push_str(&format!("{label}: {r}\n"));
                }
            }
        }
    }
    for r in rows(&store.join("merge-queue.jsonl"))? {
        if r["state"] == "merged" && module.is_none_or(|m| r["module"] == m) {
            s.push_str(&format!(
                "rollback point for {}: {}\n",
                field(&r, "module")?,
                field(&r, "pre_ref")?
            ));
        }
    }
    Ok(())
}

pub(super) fn reply(store: &Path, s: &mut String) -> Res<()> {
    s.push_str("\n## Reply\n");
    let (home, _) = crate::orch::store::storage_context(store);
    let dir = home.join("goals");
    if dir.try_exists().map_err(io)? {
        for entry in fs::read_dir(dir).map_err(io)? {
            let path = entry.map_err(io)?.path();
            if !path.extension().is_some_and(|e| e == "json") {
                continue;
            }
            let Some(goal) = json(&path)? else { continue };
            let Ok(g) = serde_json::from_value::<base::goal::Goal>(goal.clone()) else {
                continue;
            };
            if !crate::orch::store_for_goal(&home, &g).is_ok_and(|p| p == store) {
                continue;
            }
            s.push_str(&format!("Goal: {}\n", g.wish));
            if let Some(p) = goal["playbook"].as_str().and_then(crate::playbook::parse) {
                s.push_str(&format!("Playbook: {}\n", crate::playbook::id(p)));
                let fields = crate::playbook::reply_fields(p);
                if fields.is_empty() {
                    s.push_str("inconclusive: no reply contract published\n");
                }
                let digest = s.clone();
                for k in fields {
                    let value = goal["reply"][k].as_str().filter(|text| {
                        !text.trim().is_empty()
                            && crate::prose::against_digest(text, &digest).is_empty()
                    });
                    s.push_str(&format!(
                        "- {k}: {}\n",
                        value.unwrap_or("inconclusive: no grounded reply record")
                    ));
                }
            } else {
                s.push_str("inconclusive: playbook not recorded\n");
            }
            return Ok(());
        }
    }
    s.push_str("inconclusive: no goal record\n");
    Ok(())
}

pub type ReviewMaterial = fn(&Path, &str, &Brief) -> Res<String>;
pub static REVIEW_MATERIAL: OnceLock<ReviewMaterial> = OnceLock::new();

pub(super) fn review_material(
    store: &Path,
    repo: &Path,
    unit: &Unit,
    brief: &Brief,
    s: &mut String,
) -> Res<()> {
    if let Some(material) = REVIEW_MATERIAL.get() {
        s.push_str(&material(store, &unit.id, brief)?);
    } else {
        s.push_str("\nReview skills: NOT_RUN (no review material provider)\n");
    }
    s.push_str("\n## Blast radius\n");
    let Some(oracle) = crate::seams::conflict_oracle() else {
        s.push_str("NOT_RUN: no graph conflict oracle installed\n");
        return Ok(());
    };
    for other in crate::orch::read_units(store)?
        .iter()
        .filter(|o| o.id != unit.id && o.superseded_by().is_none())
    {
        let scope = crate::orch::unit_brief(store, &other.id)?.scope;
        match oracle.check(repo, &brief.scope, &scope) {
            crate::seams::ConflictVerdict::Overlap { paths } => {
                s.push_str(&format!("{}: {}\n", other.id, paths.join(", ")))
            }
            crate::seams::ConflictVerdict::Unknown { reason } => {
                s.push_str(&format!("{}: inconclusive ({reason})\n", other.id))
            }
            crate::seams::ConflictVerdict::Disjoint => {}
        }
    }
    Ok(())
}
