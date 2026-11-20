use super::records::{ensure, nonempty, under, Plan, Unit};
use crate::base::{Failure, Res};
use regex::Regex;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::OnceLock,
};

#[derive(Deserialize)]
pub(super) struct AuthoredSkill {
    path: String,
    structural: bool,
    #[serde(default)]
    test_row: String,
}

fn normal(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.strip_prefix("./").unwrap_or(&path).to_owned()
}

fn unlisted_changed_skill(unit: &Unit) -> Option<&str> {
    let listed: BTreeSet<_> = unit
        .authored_skills
        .iter()
        .map(|skill| normal(&skill.path))
        .collect();
    unit.changed_files
        .iter()
        .map(String::as_str)
        .find(|changed| {
            let changed = normal(changed);
            changed.rsplit('/').next() == Some("SKILL.md") && !listed.contains(&changed)
        })
}

pub(super) fn validate(store: &Path, unit: &Unit, plan: &Plan) -> Res<()> {
    if let Some(changed) = unlisted_changed_skill(unit) {
        return Err(Failure::new(
            "skill_record_required",
            format!("{changed} changed in this unit but is not in its authored skill record"),
        ));
    }
    static LINK: OnceLock<Regex> = OnceLock::new();
    let link =
        LINK.get_or_init(|| Regex::new(r"\]\(<?([^\s)>]+)>?(?:\s+[^)]*)?\)").expect("link regex"));
    for skill in &unit.authored_skills {
        let error = || {
            Failure::new(
                "invalid_skill",
                format!(
                    "{} needs a readable SKILL.md with name and description",
                    skill.path
                ),
            )
        };
        let path = under(store, &skill.path)
            .filter(|p| p.file_name().is_some_and(|n| n == "SKILL.md"))
            .ok_or_else(error)?;
        let text = fs::read_to_string(&path).map_err(|_| error())?;
        let mut lines = text.lines();
        ensure(
            lines.next() == Some("---"),
            "invalid_skill",
            format!("missing frontmatter: {}", skill.path),
        )?;
        let mut fields = BTreeMap::new();
        loop {
            let line = lines.next().ok_or_else(error)?;
            if line == "---" {
                break;
            }
            if let Some((key, value)) = line.split_once(':') {
                if matches!(key, "name" | "description")
                    && fields.insert(key, value.trim()).is_some()
                {
                    return Err(error());
                }
            }
        }
        ensure(
            ["name", "description"].into_iter().all(|k| {
                fields
                    .get(k)
                    .is_some_and(|v| nonempty(v.trim_matches(['\'', '"'])))
            }),
            "invalid_skill",
            format!("name or description missing: {}", skill.path),
        )?;
        for capture in link.captures_iter(&text) {
            let target = &capture[1];
            if target.starts_with('#')
                || target.starts_with("https://")
                || target.starts_with("http://")
            {
                continue;
            }
            let target = target
                .split('#')
                .next()
                .unwrap_or_default()
                .replace("%20", " ");
            let resolved = path
                .parent()
                .and_then(|parent| parent.join(target).canonicalize().ok());
            let root = store.canonicalize().ok();
            ensure(
                resolved
                    .zip(root)
                    .is_some_and(|(p, root)| p.starts_with(root) && p.is_file()),
                "invalid_skill",
                format!("{} has unresolved local link {}", skill.path, &capture[1]),
            )?;
        }
        if skill.structural {
            ensure(
                nonempty(&skill.test_row)
                    && plan
                        .verifies
                        .iter()
                        .any(|r| r.id == skill.test_row && nonempty(&r.command)),
                "skill_test_required",
                format!("{} is structural and requires a test row", skill.path),
            )?;
        }
    }
    Ok(())
}
