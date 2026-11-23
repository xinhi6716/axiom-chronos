use super::{error, io, optional, relative, Harness};
use crate::base::{self, Res};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const PROJECT_SPEC: &str = ".axiom/verify-project.json";
pub(super) const GENERATED: &str = ".axiom/verify";
pub(super) const CHRONOS: &str = "tests/desktop-smoke/verify-chronos";
const SKILL: &str = "SKILL.md";
const DRIVER: &str = "driver.json";
const SECTIONS: [&str; 6] = [
    "Launch", "Doctor", "Drive", "Evidence", "Cleanup", "Helpers",
];

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Feature {
    name: String,
    purpose: String,
    entry: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Spec {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub surface: String,
    #[serde(default)]
    pub commands: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub features: BTreeMap<String, Feature>,
    #[serde(default)]
    pub artifact: String,
    #[serde(default)]
    pub adapter: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub harmless_feature: Option<String>,
}

impl Spec {
    pub fn offers_generation(&self) -> bool {
        self.mode == "change" && !self.surface.trim().is_empty()
    }
}

pub(super) fn root_path(root: &Path, path: &Path) -> Res<Option<PathBuf>> {
    let Some(path) = optional(fs::canonicalize(path))? else {
        return Ok(None);
    };
    if !path.starts_with(root) {
        return Err(error(
            "verify_scope",
            format!("{} escapes {}", path.display(), root.display()),
        ));
    }
    Ok(Some(path))
}

fn load_spec(root: &Path, path: &Path) -> Res<Option<Spec>> {
    let Some(path) = root_path(root, path)? else {
        return Ok(None);
    };
    let bytes = fs::read(&path).map_err(io)?;
    let spec: Spec = serde_json::from_slice(&bytes)
        .map_err(|err| error("verify_driver", format!("{}: {err}", path.display())))?;
    for (id, feature) in &spec.features {
        base::require_slug("verification feature", id)?;
        for value in [&feature.name, &feature.purpose, &feature.entry] {
            if value.trim().is_empty() || value.contains(['\r', '\n']) {
                return Err(error(
                    "verify_driver",
                    format!("feature {id} needs single-line name, purpose and entry"),
                ));
            }
        }
    }
    if !spec.artifact.is_empty() {
        relative(&spec.artifact)?;
    }
    for argv in spec.commands.values().chain(spec.adapter.values()) {
        super::argv_ok(argv)?;
    }
    Ok(Some(spec))
}

pub(super) fn declaration(root: &Path) -> Res<Option<Spec>> {
    load_spec(root, &root.join(PROJECT_SPEC))
}

pub(super) fn spec(root: &Path, harness: Option<&Harness>) -> Res<Option<Spec>> {
    if let Some(harness) = harness {
        if let Some(driver) = load_spec(root, &harness.dir.join(DRIVER))? {
            return Ok(Some(driver));
        }
    }
    declaration(root)
}

pub(crate) fn recovery_cleanup(root: &Path, dir: &Path) -> Res<Vec<String>> {
    let harness = locate(root)?;
    let adapter = dir
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "adapter");
    spec(root, harness.as_ref())?
        .and_then(|mut spec| {
            let commands = if adapter {
                &mut spec.adapter
            } else {
                &mut spec.commands
            };
            commands.remove("cleanup")
        })
        .ok_or_else(|| error("missing_check", "missing current recovery Cleanup command"))
}

fn skill(root: &Path, dir: &Path) -> Res<Option<Harness>> {
    let Some(dir) = root_path(root, dir)? else {
        return Ok(None);
    };
    let Some(path) = root_path(root, &dir.join(SKILL))? else {
        return Ok(None);
    };
    if !path.starts_with(&dir) {
        return Err(error(
            "verify_scope",
            format!("{} escapes the verify skill", path.display()),
        ));
    }
    fs::read_to_string(path).map_err(io)?;
    Ok(Some(Harness {
        features: feature_ids(root, &dir)?,
        dir,
    }))
}

pub(super) fn feature_ids(root: &Path, dir: &Path) -> Res<Vec<String>> {
    let Some(path) = root_path(root, &dir.join("features"))? else {
        return Ok(vec![]);
    };
    if !path.starts_with(dir) {
        return Err(error(
            "verify_scope",
            format!("{} escapes the verify skill", path.display()),
        ));
    }
    let mut features = Vec::new();
    for entry in fs::read_dir(path).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| error("verify_map", "non-UTF-8 feature name"))?;
        if let Some(id) = name.strip_suffix(".md").filter(|_| name != "README.md") {
            base::require_slug("verification feature", id)?;
            features.push(id.into());
        }
    }
    features.sort();
    Ok(features)
}

pub(super) fn skills(root: &Path) -> Res<Vec<Harness>> {
    let mut found = Vec::new();
    for dir in [GENERATED, CHRONOS] {
        if let Some(candidate) = skill(root, &root.join(dir))? {
            found.push(candidate);
        }
    }
    for parent in [".claude/skills", ".cursor/skills"] {
        let Some(path) = root_path(root, &root.join(parent))? else {
            continue;
        };
        let mut candidates = fs::read_dir(path)
            .map_err(io)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(io)?;
        candidates.sort_by_key(|entry| entry.file_name());
        for entry in candidates {
            if entry.file_name().to_string_lossy().starts_with("verify-") {
                if let Some(candidate) = skill(root, &entry.path())? {
                    found.push(candidate);
                }
            }
        }
    }
    Ok(found)
}

pub(super) fn locate(root: &Path) -> Res<Option<Harness>> {
    if let Some(harness) = skills(root)?.into_iter().next() {
        return Ok(Some(harness));
    }
    for name in [
        "playwright.config.ts",
        "playwright.config.js",
        "playwright.config.mjs",
        "cypress.config.ts",
        "cypress.config.js",
        "cypress.config.mjs",
    ] {
        if let Some(path) = root_path(root, &root.join(name))? {
            if !fs::metadata(path).map_err(io)?.is_file() {
                return Err(error(
                    "verify_driver",
                    format!("{name} must be a regular file"),
                ));
            }
            let spec = load_spec(root, &root.join(DRIVER))?
                .map_or_else(|| declaration(root), |spec| Ok(Some(spec)))?;
            return Ok(spec
                .filter(|spec| super::run::prerequisites(spec).is_empty())
                .map(|spec| Harness {
                    dir: root.into(),
                    features: spec.features.into_keys().collect(),
                }));
        }
    }
    Ok(None)
}

pub(super) fn check_skill(root: &Path, dir: &Path) -> Res<()> {
    let path = root_path(root, &dir.join(SKILL))?
        .filter(|path| path.starts_with(dir))
        .ok_or_else(|| error("verify_driver", "missing SKILL.md"))?;
    let text = fs::read_to_string(path).map_err(io)?;
    check_skill_contents(&text)
}

pub(super) fn check_skill_contents(text: &str) -> Res<()> {
    let sections = super::feature_map::headings(text)
        .filter(|(_, level, _)| *level == 2)
        .map(|(_, _, name)| name);
    let mut next = SECTIONS.into_iter();
    let mut expected = next.next();
    for name in sections {
        if expected == Some(name) {
            expected = next.next();
        }
    }
    if let Some(missing) = expected {
        return Err(error(
            "verify_driver",
            format!("missing or out-of-order skill section: {missing}"),
        ));
    }
    Ok(())
}

fn generate_files(stage: &Path, spec: &Spec, template: &[u8]) -> Res<()> {
    let template_hash = super::hash(template);
    let mut markdown = format!(
        "---\nname: verify-project\ndescription: Drive the declared project surface and retain verification evidence.\n---\n\n# Verify project\n\nGenerated from the shipped create-verification-skill ({template_hash}). Run commands from the project root. Use a fresh AXIOM_VERIFY_OUT directory for each run.\n"
    );
    for section in SECTIONS {
        markdown.push_str(&format!("\n## {section}\n\n"));
        if let Some(command) = spec.commands.get(&section.to_ascii_lowercase()) {
            let argv = serde_json::to_string(command).map_err(io)?;
            markdown.push_str(&format!("Run this argument vector: {argv}.\n"));
        } else {
            markdown.push_str("The exact argument vectors are in driver.json. Feature IDs and observable checks are in features/.\n");
        }
    }
    let dir = stage.join("features");
    fs::create_dir(&dir).map_err(io)?;
    fs::write(stage.join(SKILL), markdown).map_err(io)?;
    super::write_json(
        &stage.join(DRIVER),
        &serde_json::to_value(spec).map_err(io)?,
    )?;
    let mut index = String::from(
        "# Verification feature map\n\n## Baseline preconditions\n\nRun launch and doctor first.\n\n## Driving conventions\n\nSet AXIOM_VERIFY_FEATURE before running the driver.\n\n## Proof and skip reporting\n\nRetain the declared artifact through cleanup. Record any missing driver.\n\n## Feature entry contract\n\nEach file describes one user entry point and its driver.\n\n## Features\n\n",
    );
    for (id, feature) in &spec.features {
        index.push_str(&format!("- [{}](./{id}.md)\n", feature.name));
        let recipe = format!(
            "# {}\n\n{}\n\n## Sub-features\n\n- {id}\n\n## How to get to it (user POV)\n\n{}\n\n## Driving it with the project driver\n\nSet AXIOM_VERIFY_FEATURE to {id}; run drive then evidence from driver.json.\n\n## Gotchas\n\nRequire a successful doctor check and keep the evidence when cleaning up.\n",
            feature.name, feature.purpose, feature.entry,
        );
        fs::write(dir.join(format!("{id}.md")), recipe).map_err(io)?;
    }
    fs::write(dir.join("README.md"), index).map_err(io)
}

pub(super) fn generate(root: &Path, spec: &Spec, template: &[u8]) -> Res<Harness> {
    let output = root.join(GENERATED);
    let parent = output.parent().expect("generated directory has a parent");
    let parent = root_path(root, parent)?
        .ok_or_else(|| error("verify_scope", "missing project configuration directory"))?;
    let stage = parent.join(format!(".verify-{}", base::unique()));
    fs::create_dir(&stage).map_err(io)?;
    let result = generate_files(&stage, spec, template).and_then(|()| {
        let issues = super::feature_map::lint(
            &stage.join("features"),
            super::feature_map::MapProfile::Verify,
        );
        if !issues.is_empty() {
            return Err(error("verify_map", format!("{issues:?}")));
        }
        match fs::rename(&stage, &output) {
            Ok(()) => Ok(()),
            Err(_) if skill(root, &output)?.is_some() => Ok(()),
            Err(err) => Err(io(err)),
        }
    });
    if optional(fs::symlink_metadata(&stage))?.is_some() {
        fs::remove_dir_all(&stage).map_err(io)?;
    }
    result?;
    skill(root, &output)?.ok_or_else(|| error("verify_driver", "generated skill missing"))
}
